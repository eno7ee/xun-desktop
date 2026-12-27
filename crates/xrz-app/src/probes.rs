use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use nsh_core::time::Instant;

use nsh_core::prelude::*;
use xrz_core::connectivity::{
    self, DnsFamily, DnsOutcome, LayerEvent, PingOutcome, ProbePlan, ProbeReport, TOTAL_TIMEOUT,
    TcpOutcome, TunnelOutcome, reply_detail,
};
use xrz_model::Node;
use xrz_model::settings::ProbeMode;

use crate::data::DataStore;
use crate::session::{KernelSession, Phase};
use crate::switch::SwitchFlow;
use crate::ui::Toasts;

pub const STALE_AFTER: Duration = Duration::from_secs(5 * 60);
const DEADLINE: Duration = Duration::from_secs(TOTAL_TIMEOUT.as_secs() + 2);
pub const RELATIVE_TIME_PERIOD: Duration = Duration::from_secs(60);
pub const MAX_CONCURRENT: usize = 4;
pub const MULTI_ROUNDS: usize = 5;
pub const MAX_ROUNDS: usize = 9;
#[cfg(not(target_arch = "wasm32"))]
const ROUND_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy)]
pub struct RelativeTimeTick(Signal<u64>);

impl RelativeTimeTick {
    pub fn new() -> Self {
        Self(signal(0))
    }

    pub fn nonce(&self) -> u64 {
        self.0.get()
    }

    pub fn advance(&self) {
        self.0.update(|n| *n += 1);
    }
}

impl Default for RelativeTimeTick {
    fn default() -> Self {
        Self::new()
    }
}

type Backend = Arc<dyn Fn(&str, u16, Option<u16>, ProbePlan, Sender<LayerEvent>) + Send + Sync>;

fn backend_slot() -> &'static Mutex<Option<Backend>> {
    static SLOT: OnceLock<Mutex<Option<Backend>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

#[doc(hidden)]
pub fn set_backend(backend: Backend) {
    *backend_slot().lock().expect("backend slot") = Some(backend);
}

#[doc(hidden)]
pub fn clear_backend() {
    *backend_slot().lock().expect("backend slot") = None;
}

#[cfg(not(target_arch = "wasm32"))]
fn backend_override() -> Option<Backend> {
    backend_slot().lock().expect("backend slot").clone()
}

pub fn probe_plan(mode: ProbeMode) -> connectivity::ProbePlan {
    match mode {
        ProbeMode::Full => ProbePlan::FULL,
        ProbeMode::Quick => ProbePlan::QUICK,
        ProbeMode::TunnelExit => ProbePlan::TUNNEL_EXIT,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn proxy_route(
    config: &serde_json::Value,
    geo_revision: Option<u64>,
    kernel: &std::path::Path,
    host: &str,
    port: u16,
    plan: ProbePlan,
) -> bool {
    use xrz_core::{
        ExplainCertainty, ExplainRequest, Network, TempConfig, explain_route_with_timeout,
    };
    if config["inbounds"].as_array().is_none_or(|inbounds| {
        inbounds
            .iter()
            .any(|inbound| inbound["sniffing"]["enabled"].as_bool() == Some(true))
    }) {
        return false;
    }
    if config["routing"]["rules"].is_null() {
        return config["outbounds"][0]["tag"] == xrz_model::PROXY_OUTBOUND_TAG;
    }
    if config["routing"]["rules"]
        .as_array()
        .is_none_or(|rules| rules.iter().any(|rule| !rule["sourcePort"].is_null()))
    {
        return false;
    }
    let assets_match = || {
        config["routing"]["geoAssetDir"].is_null()
            || (geo_revision.is_some() && geo_revision == crate::geo_manager::asset_revision())
    };
    if !assets_match() {
        return false;
    }
    let (host, port) = plan.tunnel_target(host, port);
    let to = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let Ok(bytes) = serde_json::to_vec(config) else {
        return false;
    };
    let Ok(temp) = TempConfig::write(&bytes) else {
        return false;
    };
    let result = explain_route_with_timeout(
        kernel,
        temp.path(),
        ExplainRequest {
            to: &to,
            network: Network::Tcp,
            resolve: false,
        },
        Duration::from_secs(2),
    );
    result.ok
        && assets_match()
        && result.report.is_some_and(|r| {
            r.certainty == ExplainCertainty::Definitive
                && r.input.inbound == xrz_model::SOCKS_INBOUND_TAG
                && r.input.network == "tcp"
                && r.decision.outbound == xrz_model::PROXY_OUTBOUND_TAG
                && r.decision.balancer.is_none()
        })
}

struct ProbeJob {
    cancel: Arc<AtomicBool>,
    check_route: bool,
    node_id: String,
    seq: u64,
    receiver: Receiver<LayerEvent>,
    deadline: Instant,
}

impl Drop for ProbeJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct BatchRun {
    mode: ProbeMode,
    queued: VecDeque<String>,
    active: HashSet<String>,
    done: HashSet<String>,
}

impl BatchRun {
    fn dequeue(&mut self, node_id: &str) {
        if let Some(index) = self.queued.iter().position(|id| id == node_id) {
            self.queued.remove(index);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LayerStats {
    pub attempts: usize,
    pub successes: usize,
    pub timeouts: usize,
    pub failures: usize,
    pub failure_reasons: Vec<(String, usize)>,
    samples_ms: Vec<u128>,
}

impl LayerStats {
    fn record_success(&mut self, sample: Option<Duration>) {
        self.attempts += 1;
        self.successes += 1;
        if let Some(duration) = sample {
            self.samples_ms.push(duration.as_millis());
        }
    }

    fn record_timeout(&mut self) {
        self.attempts += 1;
        self.timeouts += 1;
    }

    fn record_failure(&mut self, reason: &str) {
        self.attempts += 1;
        self.failures += 1;
        if let Some((_, count)) = self
            .failure_reasons
            .iter_mut()
            .find(|(existing, _)| existing.as_str() == reason)
        {
            *count += 1;
        } else {
            self.failure_reasons.push((reason.to_owned(), 1));
        }
    }

    pub fn median_ms(&self) -> Option<u128> {
        if self.samples_ms.is_empty() {
            return None;
        }
        let mut samples = self.samples_ms.clone();
        samples.sort_unstable();
        let middle = samples.len() / 2;
        if samples.len().is_multiple_of(2) {
            Some(samples[middle - 1].midpoint(samples[middle]))
        } else {
            Some(samples[middle])
        }
    }

    pub fn jitter_ms(&self) -> Option<u128> {
        if self.samples_ms.len() < 2 {
            return None;
        }
        let min = self.samples_ms.iter().min().copied()?;
        let max = self.samples_ms.iter().max().copied()?;
        Some(max.saturating_sub(min))
    }

    pub fn success_rate(&self) -> u32 {
        if self.attempts == 0 {
            return 0;
        }
        ((self.successes as u128 * 100 + (self.attempts as u128 / 2)) / self.attempts as u128)
            as u32
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProbeStats {
    pub total: usize,
    pub completed: usize,
    pub link_attempts: usize,
    pub link_successes: usize,
    pub icmp: LayerStats,
    pub tcp: LayerStats,
    pub tunnel: LayerStats,
}

impl ProbeStats {
    pub fn record(&mut self, report: &ProbeReport) {
        self.completed = self.completed.saturating_add(1);
        match &report.icmp {
            PingOutcome::Reachable {
                avg: Some(duration),
            } => self.icmp.record_success(Some(*duration)),
            PingOutcome::Reachable { avg: None } => self.icmp.record_success(None),
            PingOutcome::NoResponse => self.icmp.record_timeout(),
            PingOutcome::Unavailable(_) => self.icmp.record_failure("无法执行"),
            PingOutcome::Skipped => {}
        }
        match &report.tcp {
            TcpOutcome::Connected { rtt } => self.tcp.record_success(Some(*rtt)),
            TcpOutcome::TimedOut => self.tcp.record_timeout(),
            TcpOutcome::Refused => self.tcp.record_failure("被拒绝"),
            TcpOutcome::ResolveFailed(_) => self.tcp.record_failure("解析失败"),
            TcpOutcome::Failed(_) => self.tcp.record_failure("连接失败"),
        }
        match report.tunnel.as_ref() {
            Some(TunnelOutcome::Connected { rtt }) => {
                self.tunnel.record_success(Some(*rtt));
                self.link_attempts = self.link_attempts.saturating_add(1);
                if matches!(&report.tcp, TcpOutcome::Connected { .. }) {
                    self.link_successes = self.link_successes.saturating_add(1);
                }
            }
            Some(TunnelOutcome::TimedOut) => {
                self.tunnel.record_timeout();
                self.link_attempts = self.link_attempts.saturating_add(1);
            }
            Some(TunnelOutcome::Rejected { .. }) => {
                self.tunnel.record_failure("被拒绝");
                self.link_attempts = self.link_attempts.saturating_add(1);
            }
            Some(TunnelOutcome::Failed(_)) => {
                self.tunnel.record_failure("隧道失败");
                self.link_attempts = self.link_attempts.saturating_add(1);
            }
            Some(TunnelOutcome::Unverified) | None => {}
        }
    }

    pub fn success_metric(&self) -> &'static str {
        if self.tunnel.attempts == 0 {
            "TCP 成功率"
        } else {
            "链路成功率"
        }
    }

    pub fn success_rate(&self) -> u32 {
        let (successes, attempts) = if self.tunnel.attempts == 0 {
            (self.tcp.successes, self.tcp.attempts)
        } else {
            (self.link_successes, self.link_attempts)
        };
        if attempts == 0 {
            return 0;
        }
        let scaled = successes as u128 * 100 + attempts as u128 / 2;
        (scaled / attempts as u128) as u32
    }

    pub fn timeouts(&self) -> usize {
        self.icmp.timeouts + self.tcp.timeouts + self.tunnel.timeouts
    }

    pub fn failures(&self) -> usize {
        self.icmp.failures + self.tcp.failures + self.tunnel.failures
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundProgress {
    pub completed: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartialProbe {
    pub icmp: Option<PingOutcome>,
    pub tcp: Option<TcpOutcome>,
    pub tunnel: Option<TunnelOutcome>,
    pub tunnel_applicable: bool,
    pub icmp_skipped: bool,
}

#[cfg(any(test, not(target_arch = "wasm32")))]
impl PartialProbe {
    fn fresh(socks: bool, plan: ProbePlan) -> Self {
        Self {
            icmp: None,
            tcp: None,
            tunnel: None,
            tunnel_applicable: socks,
            icmp_skipped: !plan.run_icmp,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProbeState {
    Running(PartialProbe),
    Done(ProbeReport),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeProbe {
    pub mode: ProbeMode,
    pub state: ProbeState,
    pub at: Option<SystemTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartOutcome {
    Started,
    AlreadyRunning,
    Busy,
    Exiting,
    NothingToProbe,
    Unsupported,
}

#[cfg(not(target_arch = "wasm32"))]
enum SpawnOutcome {
    Started,
    FailedToSpawn,
    AlreadyRunning,
    Busy,
    Exiting,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
struct RoundTarget {
    backend: Option<Backend>,
    host: String,
    port: u16,
    socks: Option<u16>,
    plan: ProbePlan,
}

#[cfg(not(target_arch = "wasm32"))]
impl RoundTarget {
    fn run(&self, events: Sender<LayerEvent>, cancel: Arc<AtomicBool>) {
        if let Some(backend) = self.backend.clone() {
            backend(&self.host, self.port, self.socks, self.plan, events);
        } else {
            let _ = connectivity::probe_streaming_cancellable(
                &self.host, self.port, self.socks, self.plan, events, cancel,
            );
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run_rounds(
    target: RoundTarget,
    rounds: usize,
    outer: Sender<LayerEvent>,
    cancel: Arc<AtomicBool>,
) {
    for round in 0..rounds {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        if outer
            .send(LayerEvent::Progress {
                completed: round,
                total: rounds,
            })
            .is_err()
        {
            return;
        }
        let (inner, receiver) = channel();
        let round_cancel = cancel.clone();
        let round_target = target.clone();
        let spawned = std::thread::Builder::new()
            .name("xrz-probe-round".into())
            .spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if round_cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    round_target.run(inner, round_cancel);
                }));
            });
        if spawned.is_err() {
            return;
        }
        loop {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            match receiver.recv_timeout(ROUND_POLL_INTERVAL) {
                Ok(LayerEvent::Done(report)) => {
                    if outer.send(LayerEvent::Round(report.clone())).is_err() {
                        return;
                    }
                    if round + 1 == rounds {
                        let _ = outer.send(LayerEvent::Done(report));
                        return;
                    }
                    break;
                }
                Ok(LayerEvent::Progress { .. }) | Ok(LayerEvent::Round(_)) => {}
                Ok(event) => {
                    if outer.send(event).is_err() {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct ProbeService {
    entries: Signal<Vec<(String, NodeProbe)>>,
    inflight: Signal<Vec<(String, u64)>>,
    generation: Stored<u64>,
    jobs: Stored<Vec<ProbeJob>>,
    batch: Signal<Option<BatchRun>>,
    progress: Signal<Vec<(String, RoundProgress)>>,
    stats: Signal<Vec<(String, ProbeStats)>>,
    dns: Signal<Vec<(String, DnsOutcome)>>,
}

impl ProbeService {
    pub fn new() -> Self {
        Self {
            entries: signal(Vec::new()),
            inflight: signal(Vec::new()),
            generation: stored(0),
            jobs: stored(Vec::new()),
            batch: signal(None),
            progress: signal(Vec::new()),
            stats: signal(Vec::new()),
            dns: signal(Vec::new()),
        }
    }

    pub fn start(&self, node: &Node, session: &KernelSession, data: &DataStore) -> StartOutcome {
        self.start_rounds(node, session, data, 1)
    }

    pub fn start_rounds(
        &self,
        node: &Node,
        session: &KernelSession,
        data: &DataStore,
        rounds: usize,
    ) -> StartOutcome {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (node, session, data, rounds);
            StartOutcome::Unsupported
        }
        #[cfg(not(target_arch = "wasm32"))]
        match self.spawn_job(node, session, data.settings().probe.mode, rounds) {
            SpawnOutcome::Started | SpawnOutcome::FailedToSpawn => {
                self.update_batch(|batch| batch.dequeue(&node.id));
                StartOutcome::Started
            }
            SpawnOutcome::AlreadyRunning => StartOutcome::AlreadyRunning,
            SpawnOutcome::Busy => StartOutcome::Busy,
            SpawnOutcome::Exiting => StartOutcome::Exiting,
        }
    }

    pub fn start_batch(&self, session: &KernelSession, data: &DataStore) -> StartOutcome {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (session, data);
            return StartOutcome::Unsupported;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if session.is_exiting() {
                return StartOutcome::Exiting;
            }
            if self.batch_progress().is_some() {
                return StartOutcome::AlreadyRunning;
            }
            if session.install_stage().is_some()
                || matches!(session.phase(), Phase::Starting | Phase::Stopping)
            {
                return StartOutcome::Busy;
            }
            let queued: VecDeque<String> = data
                .nodes()
                .iter()
                .filter(|node| !self.is_inflight(&node.id))
                .map(|node| node.id.clone())
                .collect();
            if queued.is_empty() {
                return StartOutcome::NothingToProbe;
            }
            self.batch.set(Some(BatchRun {
                mode: data.settings().probe.mode,
                queued,
                active: HashSet::new(),
                done: HashSet::new(),
            }));
            StartOutcome::Started
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn spawn_job(
        &self,
        node: &Node,
        session: &KernelSession,
        mode: ProbeMode,
        rounds: usize,
    ) -> SpawnOutcome {
        if session.is_exiting() {
            return SpawnOutcome::Exiting;
        }
        if session.install_stage().is_some()
            || matches!(session.phase(), Phase::Starting | Phase::Stopping)
        {
            return SpawnOutcome::Busy;
        }
        if self.is_inflight(&node.id) {
            return SpawnOutcome::AlreadyRunning;
        }

        let rounds = rounds.clamp(1, MAX_ROUNDS);
        let seq = self.generation.with(|generation| {
            *generation += 1;
            *generation
        });
        let socks = (session.phase() == Phase::Running)
            .then(|| session.socks_port())
            .flatten();
        let host = node.address.clone();
        let port = node.port;
        let plan = probe_plan(mode);
        let launch = session
            .running_launch()
            .filter(|l| l.node.same_target(node));
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let backend = backend_override();
        let (sender, receiver) = channel();
        let spawned = std::thread::Builder::new()
            .name("xrz-probe".into())
            .spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let verified = socks.filter(|_| {
                        launch.is_some_and(|l| {
                            proxy_route(&l.config, l.geo_revision, &l.kernel, &host, port, plan)
                        })
                    });
                    if worker_cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    if socks.is_some() && verified.is_none() {
                        let _ = sender.send(LayerEvent::Tunnel(TunnelOutcome::Unverified));
                    }
                    if rounds <= 1 {
                        if let Some(backend) = backend {
                            backend(&host, port, verified, plan, sender);
                        } else {
                            let _ = connectivity::probe_streaming_cancellable(
                                &host,
                                port,
                                verified,
                                plan,
                                sender,
                                worker_cancel,
                            );
                        }
                    } else {
                        let target = RoundTarget {
                            backend,
                            host,
                            port,
                            socks: verified,
                            plan,
                        };
                        run_rounds(target, rounds, sender, worker_cancel);
                    }
                }));
            });
        if let Err(error) = spawned {
            self.clear_sidecars(&node.id);
            self.begin(
                &node.id,
                mode,
                ProbeState::Failed(crate::io_copy::thread_spawn("检测", &error)),
            );
            return SpawnOutcome::FailedToSpawn;
        }

        self.inflight
            .update(|list| list.push((node.id.clone(), seq)));
        self.clear_sidecars(&node.id);
        if rounds > 1 {
            self.progress.update(|list| {
                list.push((
                    node.id.clone(),
                    RoundProgress {
                        completed: 0,
                        total: rounds,
                    },
                ))
            });
            self.stats.update(|list| {
                list.push((
                    node.id.clone(),
                    ProbeStats {
                        total: rounds,
                        ..ProbeStats::default()
                    },
                ))
            });
        }
        self.begin(
            &node.id,
            mode,
            ProbeState::Running(PartialProbe::fresh(socks.is_some(), plan)),
        );
        self.jobs.with(|jobs| {
            jobs.push(ProbeJob {
                cancel,
                check_route: socks.is_some(),
                node_id: node.id.clone(),
                seq,
                receiver,
                deadline: Instant::now() + DEADLINE,
            })
        });
        SpawnOutcome::Started
    }

    pub fn pump(&self, session: &KernelSession, data: &DataStore) {
        loop {
            self.fill_batch(session, data);
            let Some((index, tick)) = self.poll_once() else {
                return;
            };
            match tick {
                Poll::Event(event) => self.apply(index, event),
                Poll::Deadline => self.settle(
                    index,
                    ProbeState::Failed(format!("检测超时：{} 秒内未返回结果", DEADLINE.as_secs())),
                ),
                Poll::Disconnected => {
                    self.settle(index, ProbeState::Failed("检测线程异常退出".to_owned()))
                }
            }
        }
    }

    fn poll_once(&self) -> Option<(usize, Poll)> {
        self.jobs.with(|jobs| {
            for (index, job) in jobs.iter().enumerate() {
                match job.receiver.try_recv() {
                    Ok(event) => return Some((index, Poll::Event(event))),
                    Err(TryRecvError::Empty) => {
                        if Instant::now() >= job.deadline {
                            return Some((index, Poll::Deadline));
                        }
                    }
                    Err(TryRecvError::Disconnected) => return Some((index, Poll::Disconnected)),
                }
            }
            None
        })
    }

    fn apply(&self, index: usize, event: LayerEvent) {
        let Some((node_id, seq)) = self.job_ident(index) else {
            return;
        };
        if !self.accepts(&node_id, seq) {
            self.remove_job(index);
            return;
        }
        match event {
            LayerEvent::Done(mut report) => {
                if report.tunnel.is_none() && self.jobs.with(|jobs| jobs[index].check_route) {
                    report.tunnel = Some(TunnelOutcome::Unverified);
                }
                self.store(&node_id, ProbeState::Done(report));
                self.retire(index, &node_id, seq);
            }
            LayerEvent::Dns(outcome) => {
                self.dns.update(|list| {
                    list.retain(|(id, _)| id != &node_id);
                    list.push((node_id.clone(), outcome));
                });
            }
            LayerEvent::Progress { completed, total } => {
                self.progress.update(|list| {
                    if let Some((_, progress)) = list.iter_mut().find(|(id, _)| id == &node_id) {
                        progress.completed = completed;
                        progress.total = total;
                    } else {
                        list.push((node_id.clone(), RoundProgress { completed, total }));
                    }
                });
                if completed > 0 {
                    self.jobs
                        .with(|jobs| jobs[index].deadline = Instant::now() + DEADLINE);
                    self.dns
                        .update(|list| list.retain(|(id, _)| id != &node_id));
                    self.entries.update(|entries| {
                        let Some((_, probe)) = entries.iter_mut().find(|(id, _)| id == &node_id)
                        else {
                            return;
                        };
                        let ProbeState::Running(partial) = &mut probe.state else {
                            return;
                        };
                        partial.icmp = None;
                        partial.tcp = None;
                        if !matches!(partial.tunnel, Some(TunnelOutcome::Unverified)) {
                            partial.tunnel = None;
                        }
                    });
                }
            }
            LayerEvent::Round(report) => {
                let mut completed = None;
                self.stats.update(|list| {
                    if let Some((_, stats)) = list.iter_mut().find(|(id, _)| id == &node_id) {
                        stats.record(&report);
                        completed = Some(stats.completed);
                    }
                });
                if let Some(completed) = completed {
                    self.progress.update(|list| {
                        if let Some((_, progress)) = list.iter_mut().find(|(id, _)| id == &node_id)
                        {
                            progress.completed = completed.min(progress.total);
                        }
                    });
                }
            }
            layer => {
                self.entries.update(|entries| {
                    let Some((_, probe)) = entries.iter_mut().find(|(id, _)| id == &node_id) else {
                        return;
                    };
                    let ProbeState::Running(partial) = &mut probe.state else {
                        return;
                    };
                    match layer {
                        LayerEvent::Icmp(outcome) => partial.icmp = Some(outcome.clone()),
                        LayerEvent::Tcp(outcome) => partial.tcp = Some(outcome.clone()),
                        LayerEvent::Tunnel(outcome) => partial.tunnel = Some(outcome.clone()),
                        LayerEvent::Dns(_)
                        | LayerEvent::Progress { .. }
                        | LayerEvent::Round(_)
                        | LayerEvent::Done(_) => {}
                    }
                });
            }
        }
    }

    fn settle(&self, index: usize, state: ProbeState) {
        let Some((node_id, seq)) = self.job_ident(index) else {
            return;
        };
        if self.accepts(&node_id, seq) {
            let failed = matches!(state, ProbeState::Failed(_));
            if failed {
                self.clear_sidecars(&node_id);
            }
            self.store(&node_id, state);
            self.retire(index, &node_id, seq);
        } else {
            self.remove_job(index);
        }
    }

    fn retire(&self, index: usize, node_id: &str, seq: u64) {
        self.remove_job(index);
        self.inflight.update(|list| {
            list.retain(|(id, s)| !(id == node_id && *s == seq));
        });
        self.progress
            .update(|list| list.retain(|(id, _)| id != node_id));
        self.update_batch(|batch| {
            if let Some(id) = batch.active.take(node_id) {
                batch.done.insert(id);
            }
        });
    }

    fn remove_job(&self, index: usize) {
        self.jobs.with(|jobs| {
            jobs.remove(index);
        });
    }

    fn job_ident(&self, index: usize) -> Option<(String, u64)> {
        self.jobs
            .with(|jobs| jobs.get(index).map(|job| (job.node_id.clone(), job.seq)))
    }

    fn fill_batch(&self, session: &KernelSession, data: &DataStore) {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (session, data);
        }
        #[cfg(not(target_arch = "wasm32"))]
        loop {
            let Some(outcome) = self.batch.with(|slot| {
                let batch = slot.as_ref()?;
                if batch.active.len() >= MAX_CONCURRENT {
                    return None;
                }
                let next = batch.queued.front()?;
                let nodes = data.nodes();
                let node = nodes.iter().find(|node| &node.id == next);
                Some(node.map(|node| self.spawn_job(node, session, batch.mode, 1)))
            }) else {
                return;
            };
            if matches!(outcome, Some(SpawnOutcome::Busy | SpawnOutcome::Exiting)) {
                self.invalidate();
                return;
            }
            self.update_batch(|batch| {
                let Some(id) = batch.queued.pop_front() else {
                    return;
                };
                match outcome {
                    Some(SpawnOutcome::Started) => {
                        batch.active.insert(id);
                    }
                    Some(SpawnOutcome::FailedToSpawn) => {
                        batch.done.insert(id);
                    }
                    _ => {}
                }
            });
        }
    }

    fn update_batch(&self, change: impl FnOnce(&mut BatchRun)) {
        self.batch.update(|slot| {
            let Some(batch) = slot.as_mut() else { return };
            change(batch);
            if batch.queued.is_empty() && batch.active.is_empty() {
                *slot = None;
            }
        });
    }

    pub fn batch_progress(&self) -> Option<(usize, usize)> {
        self.batch.with(|slot| {
            let batch = slot.as_ref()?;
            let done = batch.done.len();
            Some((done, done + batch.active.len() + batch.queued.len()))
        })
    }

    pub(crate) fn untested_nodes(&self, nodes: &mut Vec<xrz_model::Node>) {
        self.entries.with(|entries| {
            let known: HashSet<_> = entries.iter().map(|(id, _)| id.as_str()).collect();
            nodes.retain(|node| !known.contains(node.id.as_str()));
        });
    }

    pub fn state_of(&self, node_id: &str) -> Option<NodeProbe> {
        self.entries.with(|entries| {
            entries
                .iter()
                .find(|(id, _)| id == node_id)
                .map(|(_, probe)| probe.clone())
        })
    }

    pub fn is_inflight(&self, node_id: &str) -> bool {
        self.inflight
            .with(|jobs| jobs.iter().any(|(id, _)| id == node_id))
    }

    pub fn round_progress(&self, node_id: &str) -> Option<(usize, usize)> {
        self.progress.with(|list| {
            list.iter()
                .find(|(id, _)| id == node_id)
                .map(|(_, progress)| (progress.completed, progress.total))
        })
    }

    pub fn stats_of(&self, node_id: &str) -> Option<ProbeStats> {
        self.stats.with(|list| {
            list.iter()
                .find(|(id, _)| id == node_id)
                .map(|(_, stats)| stats.clone())
        })
    }

    pub fn dns_of(&self, node_id: &str) -> Option<DnsOutcome> {
        self.dns.with(|list| {
            list.iter()
                .find(|(id, _)| id == node_id)
                .map(|(_, dns)| dns.clone())
        })
    }

    pub fn cancel_node(&self, node_id: &str) -> bool {
        if !self.is_inflight(node_id) {
            return false;
        }
        self.clear_node(node_id);
        self.update_batch(|batch| {
            batch.active.remove(node_id);
        });
        true
    }

    pub fn cancel_batch(&self) {
        let mut cancelled = None;
        self.batch.update(|slot| cancelled = slot.take());
        if let Some(batch) = cancelled {
            for id in batch.active {
                self.clear_node(&id);
            }
        }
    }

    pub(crate) fn forget_target(self, node_id: &str) {
        self.clear_node(node_id);
        self.update_batch(|batch| {
            if !batch.active.remove(node_id) && !batch.done.remove(node_id) {
                batch.dequeue(node_id);
            }
        });
    }

    fn clear_node(&self, node_id: &str) {
        self.entries
            .update(|entries| entries.retain(|(id, _)| id != node_id));
        self.inflight
            .update(|jobs| jobs.retain(|(id, _)| id != node_id));
        self.jobs
            .with(|jobs| jobs.retain(|job| job.node_id != node_id));
        self.clear_sidecars(node_id);
    }

    fn cancel_all(&self) {
        self.generation.with(|generation| *generation += 1);
        self.jobs.with(Vec::clear);
        self.inflight.set(Vec::new());
        self.batch.set(None);
        self.progress.set(Vec::new());
    }

    pub fn invalidate(&self) {
        self.cancel_all();
        let running: Vec<String> = self.entries.with(|entries| {
            entries
                .iter()
                .filter(|(_, probe)| matches!(probe.state, ProbeState::Running(_)))
                .map(|(id, _)| id.clone())
                .collect()
        });
        self.entries.update(|entries| {
            entries.retain(|(_, probe)| !matches!(probe.state, ProbeState::Running(_)));
            for (_, probe) in entries {
                if let ProbeState::Done(report) = &mut probe.state {
                    report.tunnel = None;
                    report.tunnel_probes_exit = false;
                }
            }
        });
        self.stats.update(|entries| {
            for (_, stats) in entries {
                stats.tunnel = LayerStats::default();
                stats.link_attempts = 0;
                stats.link_successes = 0;
            }
        });
        for id in running {
            self.clear_sidecars(&id);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn network_changed(&self) {
        self.cancel_all();
        self.entries.set(Vec::new());
        self.stats.set(Vec::new());
        self.dns.set(Vec::new());
    }

    fn clear_sidecars(&self, node_id: &str) {
        self.progress
            .update(|list| list.retain(|(id, _)| id != node_id));
        self.stats
            .update(|list| list.retain(|(id, _)| id != node_id));
        self.dns.update(|list| list.retain(|(id, _)| id != node_id));
    }

    fn store(&self, node_id: &str, state: ProbeState) {
        let at = Some(SystemTime::now());
        self.entries.update(|entries| {
            if let Some((_, probe)) = entries.iter_mut().find(|(id, _)| id == node_id) {
                probe.state = state;
                probe.at = at;
            }
        });
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    fn begin(&self, node_id: &str, mode: ProbeMode, state: ProbeState) {
        let fresh = NodeProbe {
            mode,
            state,
            at: Some(SystemTime::now()),
        };
        self.entries.update(|entries| {
            if let Some((_, probe)) = entries.iter_mut().find(|(id, _)| id == node_id) {
                *probe = fresh;
            } else {
                entries.push((node_id.to_owned(), fresh));
            }
        });
    }

    fn accepts(&self, node_id: &str, seq: u64) -> bool {
        self.inflight.with(|jobs| {
            jobs.iter()
                .any(|(id, current)| id == node_id && *current == seq)
        })
    }
}

enum Poll {
    Event(LayerEvent),
    Deadline,
    Disconnected,
}

impl Default for ProbeService {
    fn default() -> Self {
        Self::new()
    }
}

pub fn observe_invalidation(service: &ProbeService, session: &KernelSession, flow: &SwitchFlow) {
    let service = *service;
    let session = session.clone();
    let flow = flow.clone();
    let previous = std::cell::Cell::new(None);
    effect(move || {
        let phase = session.phase();
        let pending = flow.pending().is_some() || session.install_stage().is_some();
        let generation = session.start_generation();
        let running = phase == Phase::Running;
        let changed = previous
            .replace(Some((generation, running)))
            .is_some_and(|(last, was_running)| last != generation || (was_running && !running));
        let transitional = matches!(phase, Phase::Starting | Phase::Stopping);
        if pending || changed || transitional || session.is_exiting() {
            untracked(|| service.invalidate());
        }
    });
}

pub fn details(report: &ProbeReport) -> String {
    let [icmp, tcp, tunnel] = layer_details(report);
    let verdict = if report.tunnel.is_some() {
        report.verdict().label()
    } else {
        probe_summary(report).0
    };
    format!("{verdict}\nICMP：{icmp}\nTCP：{tcp}\n隧道：{tunnel}")
}

pub(crate) fn layer_details(report: &ProbeReport) -> [String; 3] {
    [
        icmp_full(&report.icmp),
        tcp_full(&report.tcp),
        report
            .tunnel
            .as_ref()
            .map_or_else(|| "未检测".to_owned(), tunnel_full),
    ]
}

fn icmp_full(outcome: &PingOutcome) -> String {
    match outcome {
        PingOutcome::Reachable { avg: Some(avg) } => {
            format!("网络延迟 {}ms", avg.as_millis())
        }
        PingOutcome::Reachable { avg: None } => "可达（延迟未解析）".to_owned(),
        PingOutcome::NoResponse => "无响应（超时或不可达）".to_owned(),
        PingOutcome::Unavailable(reason) => format!("无法执行 ping：{reason}"),
        PingOutcome::Skipped => "该档位未检测 ICMP".to_owned(),
    }
}

fn tcp_full(outcome: &TcpOutcome) -> String {
    match outcome {
        TcpOutcome::Connected { rtt } => format!("端口延迟 {}ms", rtt.as_millis()),
        TcpOutcome::ResolveFailed(reason) => format!("域名解析失败：{reason}"),
        TcpOutcome::Refused => "连接被拒绝（端口未监听或被防火墙拒绝）".to_owned(),
        TcpOutcome::TimedOut => "连接超时".to_owned(),
        TcpOutcome::Failed(reason) => format!("连接失败：{reason}"),
    }
}

fn tunnel_full(outcome: &TunnelOutcome) -> String {
    match outcome {
        TunnelOutcome::Unverified => "未发送请求，无法确认代理出站".to_owned(),
        TunnelOutcome::Connected { rtt } => format!("隧道建立耗时 {}ms", rtt.as_millis()),
        TunnelOutcome::Rejected { reply } => {
            format!("本地入站拒绝了到目标的连接：{}", reply_detail(*reply))
        }
        TunnelOutcome::TimedOut => "SOCKS5 握手或回执超时".to_owned(),
        TunnelOutcome::Failed(reason) => format!("隧道失败：{reason}"),
    }
}

fn dns_family_text(name: &str, family: &DnsFamily) -> String {
    match family {
        DnsFamily::Resolved(ips) => format!("{name} {} 个地址", ips.len()),
        DnsFamily::NoRecord => format!("{name} 无记录"),
        DnsFamily::Skipped => format!("{name} 不适用"),
        DnsFamily::Failed(reason) => format!("{name} 失败：{reason}"),
    }
}

pub fn dns_text(outcome: &DnsOutcome) -> String {
    if !outcome.failed()
        && (matches!(outcome.ipv4, DnsFamily::Skipped)
            || matches!(outcome.ipv6, DnsFamily::Skipped))
    {
        return if matches!(outcome.ipv4, DnsFamily::Skipped) {
            "IPv6 地址 · 无需 DNS 解析"
        } else {
            "IPv4 地址 · 无需 DNS 解析"
        }
        .into();
    }
    let ipv4 = dns_family_text("IPv4", &outcome.ipv4);
    let ipv6 = dns_family_text("IPv6", &outcome.ipv6);
    let elapsed = outcome.duration.as_millis();
    match &outcome.failure {
        Some(reason) => format!("DNS {elapsed} ms · 失败：{reason} · {ipv4} · {ipv6}"),
        None => format!("DNS {elapsed} ms · {ipv4} · {ipv6}"),
    }
}

pub fn dns_failed(outcome: &DnsOutcome) -> bool {
    outcome.failed()
}

pub fn latency_cell(probe: Option<&NodeProbe>) -> crate::ui::latency::LatencyCell {
    use crate::ui::latency::LatencyCell;
    let Some(probe) = probe else {
        return LatencyCell::Untested;
    };
    match &probe.state {
        ProbeState::Running(_) => LatencyCell::Probing,
        ProbeState::Failed(_) => LatencyCell::Failed,
        ProbeState::Done(report) => match &report.tcp {
            TcpOutcome::Connected { rtt } => LatencyCell::Value(rtt.as_millis() as u32),
            TcpOutcome::TimedOut => LatencyCell::TimedOut,
            _ => LatencyCell::Unreachable,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadingAge {
    Recent,
    Stale,
    Historical,
    Unknown,
}

impl ReadingAge {
    pub(crate) fn at(at: Option<SystemTime>) -> Self {
        Self::from_elapsed(at.and_then(|time| time.elapsed().ok()))
    }

    fn from_elapsed(elapsed: Option<Duration>) -> Self {
        match elapsed {
            None => Self::Unknown,
            Some(age) if age >= Duration::from_secs(3600) => Self::Historical,
            Some(age) if age >= STALE_AFTER => Self::Stale,
            Some(_) => Self::Recent,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Recent => "",
            Self::Stale => "已过期",
            Self::Historical => "历史",
            Self::Unknown => "时间未知",
        }
    }
}

impl NodeProbe {
    pub(crate) fn age(&self) -> ReadingAge {
        if matches!(self.state, ProbeState::Running(_)) {
            return ReadingAge::Recent;
        }
        ReadingAge::at(self.at)
    }

    pub(crate) fn recorded_at(&self) -> Option<String> {
        if matches!(self.state, ProbeState::Running(_)) {
            return None;
        }
        let timestamp = jiff::Timestamp::try_from(self.at?).ok()?;
        let local = timestamp.to_zoned(crate::clock::system_zone().clone());
        Some(format!("检测时间：{}", local.strftime("%Y-%m-%d %H:%M:%S")))
    }
}
pub fn relative_label(at: SystemTime) -> String {
    let Ok(age) = at.elapsed() else {
        return "时间未知".into();
    };
    let label = if age < Duration::from_secs(60) {
        "刚刚".to_owned()
    } else if age < Duration::from_secs(3600) {
        format!("{} 分钟前", age.as_secs() / 60)
    } else if age < Duration::from_secs(24 * 3600) {
        format!("{} 小时前", age.as_secs() / 3600)
    } else {
        format!("{} 天前", age.as_secs() / (24 * 3600))
    };
    match ReadingAge::from_elapsed(Some(age)) {
        ReadingAge::Historical => format!("{label} · 历史读数"),
        ReadingAge::Stale => format!("{label} · 可能已过期"),
        _ => label,
    }
}

pub(crate) fn probe_summary(report: &ProbeReport) -> (&'static str, crate::ui::VisualRole) {
    use crate::ui::VisualRole;
    match (&report.tcp, report.tunnel.as_ref()) {
        (TcpOutcome::Refused, _) => ("TCP 端口被拒绝", VisualRole::Destructive),
        (TcpOutcome::ResolveFailed(_), _) => ("域名解析失败", VisualRole::Destructive),
        (TcpOutcome::TimedOut, _) => ("TCP 连接超时", VisualRole::Destructive),
        (TcpOutcome::Failed(_), _) => ("TCP 连接失败", VisualRole::Destructive),
        (_, Some(TunnelOutcome::Rejected { .. })) => ("隧道被拒绝", verdict_role(report)),
        _ => (report.verdict().short_label(), verdict_role(report)),
    }
}

pub fn verdict_role(report: &ProbeReport) -> crate::ui::VisualRole {
    use crate::ui::VisualRole;
    match report.verdict() {
        xrz_core::connectivity::Verdict::Full
        | xrz_core::connectivity::Verdict::LayersAvailable => VisualRole::Success,
        xrz_core::connectivity::Verdict::RouteUnverified
        | xrz_core::connectivity::Verdict::IcmpBlocked => VisualRole::Warning,
        xrz_core::connectivity::Verdict::TunnelNotApplicable => VisualRole::Muted,
        _ => VisualRole::Destructive,
    }
}

fn report_start(outcome: StartOutcome, toasts: &Toasts) -> bool {
    match outcome {
        StartOutcome::Started => return true,
        StartOutcome::AlreadyRunning => toasts.info("检测已在进行，等结果出来再试"),
        StartOutcome::Busy => toasts.info("内核正在启动或停止，稍后再检测"),
        StartOutcome::NothingToProbe => toasts.info("没有需要检测的节点"),
        StartOutcome::Exiting => toasts.info("正在退出，无法发起检测"),
        StartOutcome::Unsupported => {
            toasts.info("浏览器预览不支持检测（无线程与原始套接字）");
        }
    }
    false
}

pub fn request(
    service: &ProbeService,
    node: &Node,
    session: &KernelSession,
    data: &DataStore,
    toasts: &Toasts,
    switching: bool,
) -> bool {
    if switching {
        toasts.info("切换进行中，完成后再检测");
        return false;
    }
    report_start(service.start(node, session, data), toasts)
}

pub fn request_rounds(
    service: &ProbeService,
    node: &Node,
    session: &KernelSession,
    data: &DataStore,
    toasts: &Toasts,
    switching: bool,
) -> bool {
    if switching {
        toasts.info("切换进行中，完成后再检测");
        return false;
    }
    report_start(
        service.start_rounds(node, session, data, MULTI_ROUNDS),
        toasts,
    )
}

pub fn request_all(
    service: &ProbeService,
    session: &KernelSession,
    data: &DataStore,
    toasts: &Toasts,
) -> bool {
    report_start(service.start_batch(session, data), toasts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    mod batch {
        use super::*;

        type Events = Sender<LayerEvent>;

        fn with_batch(
            run: impl FnOnce(ProbeService, &KernelSession, &DataStore, Vec<Events>, &dyn Fn() -> Events),
        ) {
            static LOCK: Mutex<()> = Mutex::new(());
            let _guard = LOCK.lock().unwrap();
            let dir = std::env::temp_dir().join(Node::new_id());
            let nodes: Vec<_> = (1..=5).map(|i| {
                let link = format!("vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.{i}:443?encryption=none");
                Node::from(xrz_share::parse(&link).unwrap())
            }).collect();
            xrz_model::Store::new(&dir).save_nodes(&nodes).unwrap();
            let (tx, rx) = channel();
            set_backend(Arc::new(move |_, _, _, _, events| tx.send(events).unwrap()));
            struct Reset;
            impl Drop for Reset {
                fn drop(&mut self) {
                    clear_backend();
                }
            }
            let _reset = Reset;
            let runtime = nsh_core::element::reactive::Runtime::default();
            let _entered = runtime.enter();
            Owner::detached().run(|| {
                let data = DataStore::open_in(&dir);
                let session = KernelSession::start();
                let probes = ProbeService::new();
                let receive = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
                assert_eq!(probes.start_batch(&session, &data), StartOutcome::Started);
                probes.pump(&session, &data);
                let first = (0..4).map(|_| receive()).collect();
                assert_eq!(probes.batch_progress(), Some((0, 5)));
                assert!(!probes.is_inflight(&data.nodes()[4].id));
                run(probes, &session, &data, first, &receive);
            });
            std::fs::remove_dir_all(dir).unwrap();
        }

        fn done(events: &Events) {
            events.send(LayerEvent::Done(stub_report_shape())).unwrap();
        }

        #[test]
        fn standalone_claims_queued_node_before_either_completion() {
            for standalone_first in [true, false] {
                with_batch(|probes, session, data, mut first, receive| {
                    let nodes = data.nodes();
                    let e = &nodes[4];
                    assert_eq!(
                        probes.start(&nodes[0], session, data),
                        StartOutcome::AlreadyRunning
                    );
                    assert_eq!(probes.batch_progress(), Some((0, 5)));
                    assert_eq!(probes.start(e, session, data), StartOutcome::Started);
                    let independent = receive();
                    assert_eq!(probes.batch_progress(), Some((0, 4)));
                    if standalone_first {
                        done(&independent);
                        probes.pump(session, data);
                        assert_eq!(probes.batch_progress(), Some((0, 4)));
                    }
                    done(&first.pop().unwrap());
                    probes.pump(session, data);
                    assert_eq!(probes.batch_progress(), Some((1, 4)));
                    if standalone_first {
                        assert!(!probes.is_inflight(&e.id));
                        for events in first {
                            done(&events);
                        }
                    } else {
                        probes.cancel_batch();
                        assert!(probes.is_inflight(&e.id));
                        done(&independent);
                    }
                    probes.pump(session, data);
                    assert_eq!(probes.batch_progress(), None);
                    assert_eq!(
                        probes.state_of(&e.id).unwrap().state,
                        ProbeState::Done(stub_report_shape())
                    );
                });
            }
        }

        #[test]
        fn forgetting_targets_shrinks_queued_and_completed_members_only_once() {
            with_batch(|probes, session, data, mut first, receive| {
                let nodes = data.nodes();
                probes.forget_target(&nodes[4].id);
                assert_eq!(probes.batch_progress(), Some((0, 4)));
                done(&first.pop().unwrap());
                probes.pump(session, data);
                let finished = nodes[..4]
                    .iter()
                    .find(|node| !probes.is_inflight(&node.id))
                    .unwrap();
                assert_eq!(probes.start(finished, session, data), StartOutcome::Started);
                let _retry = receive();
                assert!(probes.cancel_node(&finished.id));
                assert_eq!(probes.batch_progress(), Some((1, 4)));
                probes.forget_target(&finished.id);
                probes.forget_target(&finished.id);
                assert_eq!(probes.batch_progress(), Some((0, 3)));
            });
        }

        #[test]
        fn cancelling_standalone_does_not_requeue_it() {
            with_batch(|probes, session, data, first, receive| {
                let nodes = data.nodes();
                let e = &nodes[4];
                assert_eq!(probes.start(e, session, data), StartOutcome::Started);
                let _independent = receive();
                assert!(probes.cancel_node(&e.id));
                assert_eq!(probes.batch_progress(), Some((0, 4)));
                assert!(probes.cancel_node(&nodes[0].id));
                probes.pump(session, data);
                assert_eq!(probes.batch_progress(), Some((0, 3)));
                assert!(probes.state_of(&e.id).is_none());
                drop(first);
            });
        }

        #[test]
        fn network_change_drops_batch_and_rejects_late_events_after_restart() {
            with_batch(|probes, session, data, first, receive| {
                let nodes = data.nodes();
                let e = &nodes[4];
                assert_eq!(probes.start(e, session, data), StartOutcome::Started);
                let old = receive();
                old.send(LayerEvent::Tcp(TcpOutcome::TimedOut)).unwrap();
                done(&first[0]);
                probes.pump(session, data);
                assert_eq!(probes.batch_progress(), Some((1, 4)));
                probes.network_changed();
                assert_eq!(probes.batch_progress(), None);
                assert!(
                    nodes
                        .iter()
                        .all(|n| !probes.is_inflight(&n.id) && probes.state_of(&n.id).is_none())
                );
                assert_eq!(probes.start(e, session, data), StartOutcome::Started);
                let fresh = receive();
                for events in first.iter().chain([&old]) {
                    assert!(events.send(LayerEvent::Done(stub_report_shape())).is_err());
                }
                probes.pump(session, data);
                assert!(probes.is_inflight(&e.id));
                done(&fresh);
                probes.pump(session, data);
                assert_eq!(
                    probes.state_of(&e.id).unwrap().state,
                    ProbeState::Done(stub_report_shape())
                );
            });
        }
    }

    #[test]
    fn coalesced_restart_invalidates_the_previous_generation_while_still_running() {
        use crate::session::KernelEvent;
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        let (service, session) = Owner::detached().run(|| {
            let service = ProbeService::new();
            let session = KernelSession::start();
            session.apply(KernelEvent::StateChanged(Phase::Running));
            observe_invalidation(&service, &session, &SwitchFlow::new());
            (service, session)
        });
        let mut report = stub_report_shape();
        report.tunnel = Some(TunnelOutcome::Connected {
            rtt: Duration::from_millis(120),
        });
        service.begin("a", ProbeMode::Full, ProbeState::Done(report));
        Owner::detached().run(|| {
            session.apply(KernelEvent::StateChanged(Phase::Starting));
            session.apply(KernelEvent::StateChanged(Phase::Running));
        });
        assert_eq!(
            service.state_of("a").unwrap().state,
            ProbeState::Done(stub_report_shape())
        );
    }

    #[test]
    fn kernel_invalidation_retires_tunnels_but_preserves_dated_host_readings() {
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let service = ProbeService::new();
            let mut report = stub_report_shape();
            report.tunnel = Some(TunnelOutcome::Connected {
                rtt: Duration::from_millis(210),
            });
            report.tunnel_probes_exit = true;
            let mut stats = ProbeStats {
                total: 2,
                ..Default::default()
            };
            stats.record(&report);
            stats.record(&ProbeReport {
                tunnel: Some(TunnelOutcome::TimedOut),
                ..report.clone()
            });
            let dns = DnsOutcome {
                duration: Duration::from_millis(4),
                ipv4: DnsFamily::Skipped,
                ipv6: DnsFamily::Skipped,
                failure: None,
            };
            let at = Some(SystemTime::now() - STALE_AFTER);
            service.entries.set(vec![(
                "a".into(),
                NodeProbe {
                    mode: ProbeMode::TunnelExit,
                    state: ProbeState::Done(report),
                    at,
                },
            )]);
            service.stats.set(vec![("a".into(), stats.clone())]);
            service.dns.set(vec![("a".into(), dns.clone())]);
            service.invalidate();
            let probe = service.state_of("a").unwrap();
            assert_eq!(probe.mode, ProbeMode::TunnelExit);
            assert_eq!(probe.at, at);
            assert_eq!(probe.state, ProbeState::Done(stub_report_shape()));
            assert_eq!(service.dns_of("a"), Some(dns));
            let after = service.stats_of("a").unwrap();
            assert_eq!(after.icmp, stats.icmp);
            assert_eq!(after.tcp, stats.tcp);
            assert_eq!(after.tunnel, LayerStats::default());
            assert_eq!((after.link_attempts, after.link_successes), (0, 0));
            assert_eq!(after.success_metric(), "TCP 成功率");
            assert_eq!(after.success_rate(), 100);
            assert_eq!(after.completed, 2);
            assert!(!service.is_inflight("a"));
        });
    }

    #[test]
    fn probe_plan_maps_each_mode_explicitly() {
        assert_eq!(
            probe_plan(ProbeMode::Full),
            connectivity::ProbePlan {
                run_icmp: true,
                tunnel_probes_exit: false,
            }
        );
        assert_eq!(
            probe_plan(ProbeMode::Quick),
            connectivity::ProbePlan {
                run_icmp: false,
                tunnel_probes_exit: false,
            }
        );
        assert_eq!(
            probe_plan(ProbeMode::TunnelExit),
            connectivity::ProbePlan {
                run_icmp: false,
                tunnel_probes_exit: true,
            }
        );
    }

    #[test]
    fn reading_age_distinguishes_stale_history_and_clock_rollback() {
        assert_eq!(
            ReadingAge::from_elapsed(Some(STALE_AFTER)),
            ReadingAge::Stale
        );
        assert_eq!(
            ReadingAge::from_elapsed(Some(Duration::from_secs(3600))),
            ReadingAge::Historical
        );
        assert_eq!(
            relative_label(SystemTime::now() + Duration::from_secs(600)),
            "时间未知"
        );
        let mut report = stub_report_shape();
        report.tcp = TcpOutcome::TimedOut;
        let probe = NodeProbe {
            mode: ProbeMode::Full,
            state: ProbeState::Done(report),
            at: None,
        };
        assert_eq!(probe.age(), ReadingAge::Unknown);
        assert_eq!(latency_cell(Some(&probe)), crate::ui::LatencyCell::TimedOut);
    }

    #[test]
    fn relative_labels_mark_stale_after_five_minutes() {
        let now = SystemTime::now();
        let stale = |secs: u64| relative_label(now - Duration::from_secs(secs)).contains(" · ");
        assert!(!stale(0));
        assert!(!stale(3 * 60));
        assert!(!stale(STALE_AFTER.as_secs() - 1));
        assert!(stale(STALE_AFTER.as_secs() + 1));
        assert!(stale(2 * 3600));
    }

    #[test]
    fn latency_cell_maps_each_probe_state() {
        use crate::ui::latency::LatencyCell;
        assert_eq!(latency_cell(None), LatencyCell::Untested);

        let running = NodeProbe {
            mode: ProbeMode::Full,
            state: ProbeState::Running(PartialProbe {
                icmp: Some(PingOutcome::Reachable { avg: None }),
                ..PartialProbe::fresh(false, ProbePlan::FULL)
            }),
            at: None,
        };
        assert_eq!(latency_cell(Some(&running)), LatencyCell::Probing);

        let done = NodeProbe {
            mode: ProbeMode::Full,
            state: ProbeState::Done(stub_report_shape()),
            at: Some(SystemTime::now()),
        };
        assert_eq!(latency_cell(Some(&done)), LatencyCell::Value(35));

        let mut unreachable_report = stub_report_shape();
        unreachable_report.tcp = TcpOutcome::Refused;
        let unreachable = NodeProbe {
            mode: ProbeMode::Full,
            state: ProbeState::Done(unreachable_report),
            at: None,
        };
        assert_eq!(latency_cell(Some(&unreachable)), LatencyCell::Unreachable);

        let failed = NodeProbe {
            mode: ProbeMode::Full,
            state: ProbeState::Failed("超时".to_owned()),
            at: None,
        };
        assert_eq!(latency_cell(Some(&failed)), LatencyCell::Failed);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn tunnel_uses_exact_exit_target_and_requires_definitive_proxy() {
        let kernel = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/xun");
        let mut config = serde_json::json!({
            "inbounds":[{"tag":"socks-in","listen":"127.0.0.1","port":10808,"protocol":"socks","settings":{}}],
            "outbounds":[{"tag":"proxy","protocol":"blackhole","settings":{}},{"tag":"direct","protocol":"freedom","settings":{}}],
            "routing":{"domainStrategy":"AsIs"}
        });
        let permitted = |json: &serde_json::Value, plan| {
            proxy_route(json, None, &kernel, "example.org", 443, plan)
        };
        assert!(permitted(&config, ProbePlan::FULL));
        config["routing"]["rules"] =
            serde_json::json!([{"type":"field","port":"80","outboundTag":"direct"}]);
        assert!(!permitted(&config, ProbePlan::TUNNEL_EXIT));
        let mut sniffed = config.clone();
        sniffed["routing"]["rules"] =
            serde_json::json!([{"type":"field","port":"443","outboundTag":"proxy"}]);
        sniffed["inbounds"][0]["sniffing"] =
            serde_json::json!({"enabled":true,"routeOnly":true,"destOverride":["http","tls"]});
        assert!(!permitted(&sniffed, ProbePlan::FULL));
        if kernel.is_file() {
            assert!(permitted(&config, ProbePlan::FULL));
            let mut selective = config.clone();
            selective["outbounds"].as_array_mut().unwrap().swap(0, 1);
            selective["routing"]["rules"] =
                serde_json::json!([{"type":"field","port":"443","outboundTag":"proxy"}]);
            assert!(permitted(&selective, ProbePlan::FULL));
            assert!(!permitted(&selective, ProbePlan::TUNNEL_EXIT));
            selective["routing"]["rules"][0]["sourcePort"] = serde_json::json!("1-65535");
            assert!(!permitted(&selective, ProbePlan::FULL));
            config["routing"]["geoAssetDir"] = serde_json::json!(".");
            assert!(!permitted(&config, ProbePlan::FULL));
        }
        let mut report = stub_report_shape();
        report.tunnel = Some(TunnelOutcome::Unverified);
        assert_ne!(report.verdict().short_label(), "全链路可用");
    }

    #[test]
    fn multi_round_stats_track_median_jitter_success_timeouts_and_failures() {
        let mut stats = ProbeStats {
            total: 4,
            ..ProbeStats::default()
        };
        let report = |icmp, tcp, tunnel| ProbeReport {
            tunnel_probes_exit: false,
            icmp,
            tcp,
            tunnel,
        };
        stats.record(&report(
            PingOutcome::Reachable {
                avg: Some(Duration::from_millis(10)),
            },
            TcpOutcome::Connected {
                rtt: Duration::from_millis(20),
            },
            Some(TunnelOutcome::Connected {
                rtt: Duration::from_millis(100),
            }),
        ));
        stats.record(&report(
            PingOutcome::NoResponse,
            TcpOutcome::Connected {
                rtt: Duration::from_millis(40),
            },
            Some(TunnelOutcome::TimedOut),
        ));
        stats.record(&report(
            PingOutcome::Unavailable("缺少 ping".to_owned()),
            TcpOutcome::Connected {
                rtt: Duration::from_millis(60),
            },
            Some(TunnelOutcome::Rejected { reply: 0x05 }),
        ));
        stats.record(&report(
            PingOutcome::Reachable {
                avg: Some(Duration::from_millis(30)),
            },
            TcpOutcome::TimedOut,
            None,
        ));
        assert_eq!(stats.completed, 4);
        assert_eq!(stats.icmp.attempts, 4);
        assert_eq!(stats.icmp.successes, 2);
        assert_eq!(stats.icmp.timeouts, 1);
        assert_eq!(stats.icmp.failures, 1);
        assert_eq!(stats.icmp.median_ms(), Some(20));
        assert_eq!(stats.icmp.jitter_ms(), Some(20));
        assert_eq!(stats.icmp.success_rate(), 50);
        assert_eq!(stats.icmp.failure_reasons, vec![("无法执行".to_owned(), 1)]);
        assert_eq!(stats.tcp.median_ms(), Some(40));
        assert_eq!(stats.tcp.jitter_ms(), Some(40));
        assert_eq!(stats.tcp.timeouts, 1);
        assert_eq!(stats.tcp.success_rate(), 75);
        assert_eq!(stats.tunnel.median_ms(), Some(100));
        assert_eq!(stats.tunnel.jitter_ms(), None);
        assert_eq!(stats.tunnel.timeouts, 1);
        assert_eq!(stats.tunnel.failures, 1);
        assert_eq!(stats.timeouts(), 3);
        assert_eq!(stats.failures(), 2);
        assert_eq!(stats.success_metric(), "链路成功率");
        assert_eq!(stats.link_attempts, 3);
        assert_eq!(stats.link_successes, 1);
        assert_eq!(stats.success_rate(), 33);
    }

    #[test]
    fn stats_use_tcp_success_without_tunnel_and_exclude_unverified_from_both_sides() {
        let mut stopped = ProbeStats {
            total: 5,
            ..ProbeStats::default()
        };
        for round in 0..5 {
            stopped.record(&ProbeReport {
                tunnel_probes_exit: false,
                icmp: PingOutcome::Skipped,
                tcp: if round < 4 {
                    TcpOutcome::Connected {
                        rtt: Duration::from_millis(20),
                    }
                } else {
                    TcpOutcome::Refused
                },
                tunnel: None,
            });
        }
        assert_eq!(stopped.success_metric(), "TCP 成功率");
        assert_eq!(stopped.tcp.successes, 4);
        assert_eq!(stopped.tcp.attempts, 5);
        assert_eq!(stopped.success_rate(), 80);
        assert_eq!(stopped.tunnel.attempts, 0);

        let mut unverified = ProbeStats {
            total: 2,
            ..ProbeStats::default()
        };
        let connected = ProbeReport {
            tunnel_probes_exit: false,
            icmp: PingOutcome::Skipped,
            tcp: TcpOutcome::Connected {
                rtt: Duration::from_millis(20),
            },
            tunnel: Some(TunnelOutcome::Unverified),
        };
        unverified.record(&connected);
        unverified.record(&connected);
        assert_eq!(unverified.tunnel.attempts, 0);
        assert_eq!(unverified.tunnel.successes, 0);
        assert_eq!(unverified.tunnel.failures, 0);
        assert_eq!(unverified.success_metric(), "TCP 成功率");
        assert_eq!(unverified.success_rate(), 100);

        let mut mixed = ProbeStats {
            total: 2,
            ..ProbeStats::default()
        };
        mixed.record(&connected);
        mixed.record(&ProbeReport {
            tunnel: Some(TunnelOutcome::Connected {
                rtt: Duration::from_millis(100),
            }),
            ..connected
        });
        assert_eq!(mixed.success_metric(), "链路成功率");
        assert_eq!(mixed.link_attempts, 1);
        assert_eq!(mixed.link_successes, 1);
        assert_eq!(mixed.success_rate(), 100);
    }

    #[test]
    fn dns_text_reports_latency_failure_and_dual_stack_results() {
        let dns = DnsOutcome {
            duration: Duration::from_millis(12),
            ipv4: DnsFamily::Resolved(vec!["127.0.0.1".parse().expect("ipv4")]),
            ipv6: DnsFamily::NoRecord,
            failure: None,
        };
        assert_eq!(dns_text(&dns), "DNS 12 ms · IPv4 1 个地址 · IPv6 无记录");
        assert!(!dns_failed(&dns));
        let failed = DnsOutcome {
            duration: Duration::from_millis(5),
            ipv4: DnsFamily::Failed("系统错误".to_owned()),
            ipv6: DnsFamily::Skipped,
            failure: Some("本地解析器查不到这个域名".to_owned()),
        };
        assert!(dns_failed(&failed));
        assert_eq!(
            dns_text(&failed),
            "DNS 5 ms · 失败：本地解析器查不到这个域名 · IPv4 失败：系统错误 · IPv6 不适用"
        );
    }

    fn stub_report_shape() -> ProbeReport {
        ProbeReport {
            tunnel_probes_exit: false,
            icmp: PingOutcome::Reachable {
                avg: Some(Duration::from_millis(32)),
            },
            tcp: TcpOutcome::Connected {
                rtt: Duration::from_millis(35),
            },
            tunnel: None,
        }
    }
}
