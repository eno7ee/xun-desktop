use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use nsh_core::prelude::*;
use xrz_core::{
    ControlPlane, ExitInfo, ExitKind, KernelProcess, KernelState, LogRing, Readiness, SpawnError,
    SpawnSpec, StopError, WaitReadyError, locator::locate_kernel, probe::probe_socks5_inbound,
};
use xrz_model::{AssembledConfig, LOCAL_INBOUND_TAGS};

use crate::data::DataStore;
use crate::exit::ExitGate;
use crate::install::{self, InstallEvent, InstallOutcome, InstallPlan, InstallStage, RollbackPlan};
use crate::kernel_error;

mod monitor;
use monitor::Monitor;
#[cfg(not(target_arch = "wasm32"))]
mod transition;
#[cfg(not(target_arch = "wasm32"))]
pub use transition::NodeRestart;

pub const PUMP_INTERVAL: Duration = Duration::from_millis(200);
pub const READY_TIMEOUT: Duration = Duration::from_secs(15);
const STOP_GRACE: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const LOG_TAIL_CAP: usize = 2000;
const HEALTH_CHECK_TICKS: u32 = 25;
const HEALTH_MAX_MISSES: u32 = 3;
const UPTIME_EVERY_TICKS: u32 = 10;
const KERNEL_UNRESPONSIVE: &str = "内核已无响应（控制面持续不可达）";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Stopped,
    Starting,
    Running,
    Stopping,
    StopUnconfirmed(String),
    Failed(FailureOrigin, Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartStep {
    Prepare,
    Launch,
    WaitReady,
}

impl StartStep {
    pub fn label(self) -> &'static str {
        match self {
            Self::Prepare => "正在准备配置",
            Self::Launch => "正在启动内核",
            Self::WaitReady => "等待内核就绪",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureOrigin {
    Start,
    Runtime,
}

impl Phase {
    pub(crate) fn may_have_process(&self) -> bool {
        !matches!(self, Self::Stopped | Self::Failed(..))
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Stopped => "已停止",
            Self::Starting => "启动中",
            Self::Running => "运行中",
            Self::Stopping => "停止中",
            Self::StopUnconfirmed(_) => "停止未确认",
            Self::Failed(FailureOrigin::Start, _) => "启动失败",
            Self::Failed(FailureOrigin::Runtime, _) => "异常",
        }
    }

    pub fn failed_start(reason: impl Into<String>) -> Self {
        Self::Failed(FailureOrigin::Start, Some(reason.into()))
    }

    pub fn failed_runtime(reason: impl Into<String>) -> Self {
        Self::Failed(FailureOrigin::Runtime, Some(reason.into()))
    }
}

#[derive(Debug)]
pub enum KernelCommand {
    Start(SpawnSpec),
    Restart(SpawnSpec),
    #[cfg(not(target_arch = "wasm32"))]
    Switch(Box<NodeRestart>),
    Install(Box<InstallPlan>),
    Rollback(Box<RollbackPlan>),
    Stop,
    StopTracked(u64),
    Shutdown,
}

#[derive(Debug)]
pub enum KernelEvent {
    StateChanged(Phase),
    StartStep(StartStep),
    Traffic(Option<TrafficTotals>, TrafficTime),
    Uptime(Option<u64>),
    Logs {
        lines: Vec<String>,
        dropped_total: u64,
    },
    StartFailed(String),
    #[cfg(not(target_arch = "wasm32"))]
    Restoring(String),
    Install(InstallEvent),
    Exited(ExitInfo),
    StopResult {
        request: u64,
        outcome: StopOutcome,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopOutcome {
    Confirmed,
    Failed(String),
}

static LOCAL_INBOUND_PATTERN: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!("^inbound>>>({})>>>traffic>>>", LOCAL_INBOUND_TAGS.join("|"))
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrafficTotals {
    pub up_bytes: u64,
    pub down_bytes: u64,
}

#[derive(Debug)]
pub struct TrafficTime {
    instant: Instant,
    day: String,
}

impl TrafficTime {
    pub fn now() -> Self {
        Self {
            instant: Instant::now(),
            day: crate::traffic::today(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrafficBaseline {
    Empty,
    Gap(TrafficTotals),
    Sample(TrafficTotals, Instant),
}

impl TrafficBaseline {
    fn totals(self) -> Option<TrafficTotals> {
        match self {
            Self::Empty => None,
            Self::Gap(totals) | Self::Sample(totals, _) => Some(totals),
        }
    }
}

impl TrafficTotals {
    pub fn from_entries(entries: &[xrz_core::control_plane::StatEntry]) -> Self {
        let mut totals = Self {
            up_bytes: 0,
            down_bytes: 0,
        };
        for tag in LOCAL_INBOUND_TAGS {
            let prefix = format!("inbound>>>{tag}>>>traffic>>>");
            for entry in entries {
                if !entry.name.starts_with(&prefix) {
                    continue;
                }
                let value = entry.value.max(0) as u64;
                if entry.name.ends_with(">>>uplink") {
                    totals.up_bytes = totals.up_bytes.saturating_add(value);
                } else if entry.name.ends_with(">>>downlink") {
                    totals.down_bytes = totals.down_bytes.saturating_add(value);
                }
            }
        }
        totals
    }
}

pub trait KernelHandle {
    fn state(&mut self) -> KernelState;
    fn wait_ready(&mut self, timeout: Duration) -> Result<(), WaitReadyError>;
    fn wait_ready_cancellable(
        &mut self,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), WaitReadyError> {
        let _ = cancel;
        self.wait_ready(timeout)
    }
    fn stop(&mut self, grace: Duration) -> Result<ExitInfo, StopError>;
    fn logs(&self) -> Arc<LogRing>;
    fn exited(&mut self) -> Option<ExitInfo> {
        match self.state() {
            KernelState::Exited(exit) => Some(exit),
            _ => None,
        }
    }
}

impl KernelHandle for KernelProcess {
    fn state(&mut self) -> KernelState {
        KernelProcess::state(self)
    }

    fn exited(&mut self) -> Option<ExitInfo> {
        KernelProcess::exited(self)
    }

    fn wait_ready(&mut self, timeout: Duration) -> Result<(), WaitReadyError> {
        KernelProcess::wait_ready(self, timeout)
    }

    fn wait_ready_cancellable(
        &mut self,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), WaitReadyError> {
        KernelProcess::wait_ready_cancellable(self, timeout, cancel)
    }

    fn stop(&mut self, grace: Duration) -> Result<ExitInfo, StopError> {
        KernelProcess::stop(self, grace)
    }

    fn logs(&self) -> Arc<LogRing> {
        KernelProcess::logs(self)
    }
}

pub trait KernelFactory {
    type Kernel: KernelHandle;

    fn spawn(&self, spec: SpawnSpec) -> Result<Self::Kernel, SpawnError>;
    fn preflight(&self, spec: &SpawnSpec) -> Result<(), String> {
        let _ = spec;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RealKernelFactory;

impl KernelFactory for RealKernelFactory {
    type Kernel = KernelProcess;

    fn spawn(&self, spec: SpawnSpec) -> Result<KernelProcess, SpawnError> {
        KernelProcess::spawn(spec)
    }

    fn preflight(&self, spec: &SpawnSpec) -> Result<(), String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::update::check_spawn_compatibility(&spec.kernel_path, &spec.config_path)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = spec;
            Ok(())
        }
    }
}

fn startup_logs(batch: xrz_core::logs::LogBatch) -> KernelEvent {
    KernelEvent::Logs {
        dropped_total: batch.next_cursor.saturating_sub(batch.lines.len() as u64),
        lines: batch.lines,
    }
}

struct HeldProcess<K> {
    process: K,
    log_cursor: u64,
    control: ControlPlane,
    monitor: Box<Monitor>,
    health_misses: u32,
}

impl<K: KernelHandle> HeldProcess<K> {
    fn adopt(process: K, control: ControlPlane, log_cursor: u64) -> Self {
        Self {
            process,
            log_cursor,
            control,
            monitor: Box::default(),
            health_misses: 0,
        }
    }
}

enum HostState<K> {
    Idle,
    Running(HeldProcess<K>),
    Unconfirmed {
        held: HeldProcess<K>,
        error: String,
        pending: Option<PathBuf>,
    },
}

impl<K> HostState<K> {
    fn unconfirmed_error(&self) -> Option<&str> {
        match self {
            Self::Unconfirmed { error, .. } => Some(error),
            _ => None,
        }
    }

    fn admit_restart(&mut self, events: &HostEvents, failure: &str) -> bool
    where
        K: KernelHandle,
    {
        match self {
            Self::Running(held) => {
                let Some(exit) = held.process.exited() else {
                    return true;
                };
                held.monitor.finish(events);
                *self = Self::Idle;
                events.send(KernelEvent::Exited(exit)).ok();
            }
            Self::Idle => {}
            Self::Unconfirmed { error, .. } => {
                events.stop_unconfirmed(error);
                return false;
            }
        }
        events.send(KernelEvent::StartFailed(failure.into())).ok();
        false
    }
}

enum StartFailure<K> {
    Reaped(String),
    Cancelled,
    Held { held: HeldProcess<K>, error: String },
}

pub fn run_host_loop(events: Sender<KernelEvent>, commands: Receiver<KernelCommand>) {
    run_host_loop_with_cancel(events, commands, Arc::new(AtomicBool::new(false)))
}

pub fn run_host_loop_with_cancel(
    events: Sender<KernelEvent>,
    commands: Receiver<KernelCommand>,
    start_cancel: Arc<AtomicBool>,
) {
    host_loop(
        &RealKernelFactory,
        commands,
        events.into(),
        HostPolicy::production(),
        &start_cancel,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostPolicy {
    pub health_check_ticks: Option<u32>,
    pub health_max_misses: u32,
}

impl HostPolicy {
    pub const fn production() -> Self {
        Self {
            health_check_ticks: Some(HEALTH_CHECK_TICKS),
            health_max_misses: HEALTH_MAX_MISSES,
        }
    }
}

pub fn run_host_loop_with_policy<F: KernelFactory>(
    factory: F,
    commands: Receiver<KernelCommand>,
    events: Sender<KernelEvent>,
    policy: HostPolicy,
) {
    run_host_loop_with_policy_and_cancel(
        factory,
        commands,
        events,
        policy,
        Arc::new(AtomicBool::new(false)),
    )
}

pub fn run_host_loop_with_policy_and_cancel<F: KernelFactory>(
    factory: F,
    commands: Receiver<KernelCommand>,
    events: Sender<KernelEvent>,
    policy: HostPolicy,
    start_cancel: Arc<AtomicBool>,
) {
    host_loop(&factory, commands, events.into(), policy, &start_cancel)
}

struct HostEvents {
    tx: Sender<KernelEvent>,
    background: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    wake: Option<Arc<tokio::sync::Notify>>,
    switching: bool,
}

impl From<Sender<KernelEvent>> for HostEvents {
    fn from(tx: Sender<KernelEvent>) -> Self {
        Self {
            tx,
            background: Arc::default(),
            #[cfg(not(target_arch = "wasm32"))]
            wake: None,
            switching: false,
        }
    }
}

impl HostEvents {
    fn stop_unconfirmed(&self, reason: &str) {
        self.send(KernelEvent::StateChanged(Phase::StopUnconfirmed(
            reason.into(),
        )))
        .ok();
    }

    fn send(&self, event: KernelEvent) -> Result<(), std::sync::mpsc::SendError<KernelEvent>> {
        if self.switching
            && matches!(
                event,
                KernelEvent::StateChanged(Phase::Stopped) | KernelEvent::StartFailed(_)
            )
        {
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        let urgent = !matches!(
            event,
            KernelEvent::Traffic(..) | KernelEvent::Uptime(_) | KernelEvent::Logs { .. }
        );
        self.tx.send(event)?;
        #[cfg(not(target_arch = "wasm32"))]
        if urgent && let Some(wake) = &self.wake {
            wake.notify_one();
        }
        Ok(())
    }
}

fn host_loop<F: KernelFactory>(
    factory: &F,
    commands: Receiver<KernelCommand>,
    events: HostEvents,
    policy: HostPolicy,
    start_cancel: &AtomicBool,
) {
    let mut state: HostState<F::Kernel> = HostState::Idle;
    loop {
        let command = if matches!(state, HostState::Idle) {
            match commands.recv() {
                Ok(command) => command,
                Err(_) => return,
            }
        } else {
            match commands.recv_timeout(PUMP_INTERVAL) {
                Ok(command) => command,
                Err(RecvTimeoutError::Timeout) => {
                    state = tick(state, &events, policy);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = stop_held(state, &events);
                    return;
                }
            }
        };

        if let Some(reason) = state.unconfirmed_error() {
            match command {
                KernelCommand::Stop | KernelCommand::StopTracked(_) | KernelCommand::Shutdown => {}
                KernelCommand::Install(_) | KernelCommand::Rollback(_) => {
                    install_done(
                        &events,
                        InstallOutcome::Failed(format!("内核文件未替换，请先重试停止：{reason}")),
                    );
                    continue;
                }
                _ => {
                    events.stop_unconfirmed(reason);
                    continue;
                }
            }
        }
        match command {
            KernelCommand::Restart(spec) => {
                if !state.admit_restart(&events, "原内核已退出，重启未开始") {
                    continue;
                }
                state = stop_for_restart(state, &events);
                if matches!(state, HostState::Idle) {
                    state = start_kernel(factory, &events, spec, Some(start_cancel));
                }
            }
            KernelCommand::Start(spec) => {
                if matches!(state, HostState::Idle) {
                    state = start_kernel(factory, &events, spec, Some(start_cancel));
                }
            }
            KernelCommand::Install(plan) => state = run_install(factory, state, &events, *plan),
            KernelCommand::Rollback(plan) => state = run_rollback(factory, state, &events, *plan),
            #[cfg(not(target_arch = "wasm32"))]
            KernelCommand::Switch(request) => {
                state = transition::replace(factory, state, &events, *request, start_cancel);
            }
            KernelCommand::Stop => {
                state = stop_held(state, &events);
            }
            KernelCommand::StopTracked(request) => {
                let next = stop_held(state, &events);
                let outcome = stop_outcome(&next);
                events
                    .send(KernelEvent::StopResult { request, outcome })
                    .ok();
                state = next;
            }
            KernelCommand::Shutdown => {
                stop_held(state, &events);
                return;
            }
        }
    }
}

fn tick<K: KernelHandle>(
    state: HostState<K>,
    events: &HostEvents,
    policy: HostPolicy,
) -> HostState<K> {
    match state {
        HostState::Idle => HostState::Idle,
        HostState::Running(mut held) => match tick_running(&mut held, events, policy) {
            TickVerdict::Keep => HostState::Running(held),
            TickVerdict::Gone | TickVerdict::Reclaimed => HostState::Idle,
            TickVerdict::ReclaimHeld(error) => HostState::Unconfirmed {
                held,
                error,
                pending: None,
            },
        },
        HostState::Unconfirmed {
            mut held,
            error,
            pending,
        } => {
            if held.process.exited().is_some() {
                events.send(KernelEvent::StateChanged(Phase::Stopped)).ok();
                settle_pending_install(pending, events);
                HostState::Idle
            } else {
                HostState::Unconfirmed {
                    held,
                    error,
                    pending,
                }
            }
        }
    }
}

enum TickVerdict {
    Keep,
    Gone,
    Reclaimed,
    ReclaimHeld(String),
}

fn tick_running<K: KernelHandle>(
    held: &mut HeldProcess<K>,
    events: &HostEvents,
    policy: HostPolicy,
) -> TickVerdict {
    if let Some(exit) = held.process.exited() {
        held.monitor.finish(events);
        events.send(KernelEvent::Exited(exit)).ok();
        return TickVerdict::Gone;
    }
    let batch = held.process.logs().snapshot_since(held.log_cursor);
    if batch.next_cursor != held.log_cursor {
        held.log_cursor = batch.next_cursor;
        events
            .send(KernelEvent::Logs {
                lines: batch.lines,
                dropped_total: batch.dropped_total,
            })
            .ok();
    }
    match held
        .monitor
        .poll(&held.control, policy, events, &held.process.logs())
    {
        Some(readiness) => health_check(held, events, policy, readiness),
        None => TickVerdict::Keep,
    }
}

fn health_check<K: KernelHandle>(
    held: &mut HeldProcess<K>,
    events: &HostEvents,
    policy: HostPolicy,
    readiness: Readiness,
) -> TickVerdict {
    match readiness {
        Readiness::Ready | Readiness::NotReady => {
            held.health_misses = 0;
            TickVerdict::Keep
        }
        Readiness::Unreachable => {
            held.health_misses += 1;
            if held.health_misses < policy.health_max_misses {
                return TickVerdict::Keep;
            }
            held.monitor.finish(events);
            events.send(KernelEvent::StateChanged(Phase::Stopping)).ok();
            match held.process.stop(STOP_GRACE) {
                Ok(_) => {
                    events
                        .send(KernelEvent::StateChanged(Phase::failed_runtime(format!(
                            "{KERNEL_UNRESPONSIVE}，客户端已停止该内核；可重试连接"
                        ))))
                        .ok();
                    TickVerdict::Reclaimed
                }
                Err(error) => {
                    let reason = format!("{KERNEL_UNRESPONSIVE}；{error}");
                    events.stop_unconfirmed(&reason);
                    TickVerdict::ReclaimHeld(reason)
                }
            }
        }
    }
}

fn start_kernel<F: KernelFactory>(
    factory: &F,
    events: &HostEvents,
    spec: SpawnSpec,
    cancel: Option<&AtomicBool>,
) -> HostState<F::Kernel> {
    match try_start(factory, events, spec, cancel) {
        Ok(held) => HostState::Running(held),
        Err(StartFailure::Reaped(_)) => HostState::Idle,
        Err(StartFailure::Cancelled) => HostState::Idle,
        Err(StartFailure::Held { held, error }) => HostState::Unconfirmed {
            held,
            error,
            pending: None,
        },
    }
}

fn try_start<F: KernelFactory>(
    factory: &F,
    events: &HostEvents,
    spec: SpawnSpec,
    cancel: Option<&AtomicBool>,
) -> Result<HeldProcess<F::Kernel>, StartFailure<F::Kernel>> {
    events.send(KernelEvent::StateChanged(Phase::Starting)).ok();
    events.send(KernelEvent::StartStep(StartStep::Launch)).ok();
    if !events.switching
        && let Err(message) = factory.preflight(&spec)
    {
        events.send(KernelEvent::StartFailed(message.clone())).ok();
        return Err(StartFailure::Reaped(message));
    }
    if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        events.send(KernelEvent::StateChanged(Phase::Stopped)).ok();
        return Err(StartFailure::Cancelled);
    }
    let control = ControlPlane::new(spec.api_addr.clone(), spec.bearer.clone());
    let mut process = match factory.spawn(spec) {
        Ok(process) => process,
        Err(error) => {
            let message = error.to_string();
            events.send(KernelEvent::StartFailed(message.clone())).ok();
            return Err(StartFailure::Reaped(message));
        }
    };
    events
        .send(KernelEvent::StartStep(StartStep::WaitReady))
        .ok();
    let ready = match cancel {
        Some(flag) => process.wait_ready_cancellable(READY_TIMEOUT, flag),
        None => process.wait_ready(READY_TIMEOUT),
    };
    let ready = if ready.is_ok() && cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        Err(WaitReadyError::Cancelled)
    } else {
        ready
    };
    match ready {
        Ok(()) => {
            let snapshot = process.logs().snapshot_tail(LOG_TAIL_CAP);
            let cursor = snapshot.next_cursor;
            events.send(startup_logs(snapshot)).ok();
            events.send(KernelEvent::StateChanged(Phase::Running)).ok();
            Ok(HeldProcess::adopt(process, control, cursor))
        }
        Err(WaitReadyError::Cancelled) => {
            let snapshot = process.logs().snapshot_tail(LOG_TAIL_CAP);
            let cursor = snapshot.next_cursor;
            events.send(startup_logs(snapshot)).ok();
            match process.stop(Duration::from_secs(1)) {
                Ok(_) => {
                    events.send(KernelEvent::StateChanged(Phase::Stopped)).ok();
                    Err(StartFailure::Cancelled)
                }
                Err(stop_error) => {
                    let message = format!("启动已取消；{stop_error}");
                    events.stop_unconfirmed(&message);
                    Err(StartFailure::Held {
                        held: HeldProcess::adopt(process, control, cursor),
                        error: message,
                    })
                }
            }
        }
        Err(error) => {
            let (message, log_tail) = start_failure_details(&error);
            let cleanup = process.stop(Duration::from_secs(1));
            let mut snapshot = process.logs().snapshot_tail(LOG_TAIL_CAP);
            let cursor = snapshot.next_cursor;
            if snapshot.lines.is_empty() {
                snapshot.lines = log_tail.unwrap_or_default();
            }
            if !snapshot.lines.is_empty() {
                events.send(startup_logs(snapshot)).ok();
            }
            match cleanup {
                Ok(_) => {
                    events.send(KernelEvent::StartFailed(message.clone())).ok();
                    Err(StartFailure::Reaped(message))
                }
                Err(stop_error) => {
                    let message = format!("{message}；{stop_error}");
                    events.stop_unconfirmed(&message);
                    Err(StartFailure::Held {
                        held: HeldProcess::adopt(process, control, cursor),
                        error: message,
                    })
                }
            }
        }
    }
}

fn log_body(line: &str) -> &str {
    line.strip_prefix(xrz_core::logs::STDERR_PREFIX)
        .unwrap_or(line)
        .trim()
}

fn start_failure_details(error: &WaitReadyError) -> (String, Option<Vec<String>>) {
    match error {
        WaitReadyError::ExitedEarly { exit, log_tail } => {
            let mut message = exit.to_string();
            if mentions_bind_error(log_tail) {
                message.push_str(BIND_HINT);
            }
            (message, Some(log_tail.clone()))
        }
        WaitReadyError::Timeout { log_tail } => (error.to_string(), Some(log_tail.clone())),
        WaitReadyError::Cancelled => (error.to_string(), None),
        WaitReadyError::Internal(_) => (error.to_string(), None),
    }
}

const BIND_ERROR_KEYWORDS: [&str; 3] = [
    "address already in use",
    "only one usage of each socket address",
    "access a socket in a way forbidden",
];

const BIND_HINT: &str =
    "；提示：入站端口可能被其他程序或残留的内核进程占用，可在设置中更换端口后重试";

fn mentions_bind_error(lines: &[String]) -> bool {
    bind_issue(lines, None).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortIssue {
    Socks(u16),
    Http(u16),
    Unknown,
}

impl PortIssue {
    fn matches_ports(self, socks: u16, http: u16) -> bool {
        match self {
            Self::Socks(port) => port == socks,
            Self::Http(port) => port == http,
            Self::Unknown => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartDiagnosis {
    Inactive,
    Collecting(Option<PortIssue>),
    Failed(PortIssue),
}

impl StartDiagnosis {
    fn failed(self) -> Self {
        match self {
            Self::Collecting(Some(issue)) => Self::Failed(issue),
            _ => Self::Inactive,
        }
    }
}

fn bind_issue(lines: &[String], ports: Option<(u16, u16)>) -> Option<PortIssue> {
    let mut issue = None;
    for line in lines {
        let body = log_body(line).to_ascii_lowercase();
        if !BIND_ERROR_KEYWORDS.iter().any(|kw| body.contains(kw)) {
            continue;
        }
        let target = ports
            .and_then(|(socks, http)| {
                let mut fields = body.split_whitespace().filter_map(|word| {
                    let addr = word
                        .trim_end_matches([':', ',', ';'])
                        .parse::<std::net::SocketAddr>()
                        .ok()?;
                    match addr.port() {
                        port if port == socks => Some(PortIssue::Socks(port)),
                        port if port == http => Some(PortIssue::Http(port)),
                        _ => None,
                    }
                });
                let first = fields.next()?;
                fields.all(|other| other == first).then_some(first)
            })
            .unwrap_or(PortIssue::Unknown);
        if issue.is_some_and(|previous| previous != target) {
            return Some(PortIssue::Unknown);
        }
        issue = Some(target);
    }
    issue
}

fn run_install<F: KernelFactory>(
    factory: &F,
    state: HostState<F::Kernel>,
    events: &HostEvents,
    plan: InstallPlan,
) -> HostState<F::Kernel> {
    if let Err(error) = install::ensure_writable_target(&plan.target) {
        install_done(events, InstallOutcome::Failed(error.to_string()));
        return state;
    }
    let was_running = matches!(state, HostState::Running(_));
    install_stage(events, InstallStage::Stopping);
    let state = stop_held(state, events);
    if let Some(reason) = state.unconfirmed_error() {
        install_done(
            events,
            InstallOutcome::Failed(format!(
                "内核未能确认停止（{reason}），安装已取消；请重试停止后再安装"
            )),
        );
        return state;
    }

    install_stage(events, InstallStage::BackingUp);
    if let Err(error) = install::repair(&plan.target) {
        return abort_install(factory, events, &plan, was_running, error.to_string());
    }

    install_stage(events, InstallStage::Swapping);
    if let Err(error) = install::swap(&plan.staged, &plan.target) {
        if let Err(restore) = install::repair(&plan.target) {
            install_done(
                events,
                InstallOutcome::RestoreFailed(format!(
                    "{error}；还原备份失败（{restore}）。请在内核段通过从文件安装重新选择内核文件"
                )),
            );
            return state;
        }
        return abort_install(factory, events, &plan, was_running, error.to_string());
    }

    install_stage(events, InstallStage::Starting);
    let running = match try_start(factory, events, restart_spec(&plan), None) {
        Ok(running) => running,
        Err(StartFailure::Reaped(reason)) => {
            return roll_back(factory, events, &plan, was_running, HostState::Idle, reason);
        }
        Err(StartFailure::Cancelled) => {
            return roll_back(
                factory,
                events,
                &plan,
                was_running,
                HostState::Idle,
                "安装重启的启动步骤已取消".to_owned(),
            );
        }
        Err(StartFailure::Held { held, error }) => {
            install_done(
                events,
                InstallOutcome::Unresolved(format!(
                    "新内核启动失败（{error}）；未能确认退出，文件未回滚（备份保留），请先重试停止"
                )),
            );
            return HostState::Unconfirmed {
                held,
                error,
                pending: Some(plan.target),
            };
        }
    };

    install_stage(events, InstallStage::Probing);
    let health = probe_socks5_inbound(&format!("127.0.0.1:{}", plan.socks_port), PROBE_TIMEOUT);
    if health.handshake_ok() {
        let state = settle_install(was_running, HostState::Running(running), events);
        let outcome = match state.unconfirmed_error() {
            Some(error) => InstallOutcome::InstalledWithWarning(format!(
                "内核已更新，但自检进程未能确认停止（{error}）；请重试停止"
            )),
            None => InstallOutcome::Installed,
        };
        install_done(events, outcome);
        return state;
    }
    let reason = format!("新内核自检失败：{health}");
    roll_back(
        factory,
        events,
        &plan,
        was_running,
        HostState::Running(running),
        reason,
    )
}

fn run_rollback<F: KernelFactory>(
    factory: &F,
    state: HostState<F::Kernel>,
    events: &HostEvents,
    plan: RollbackPlan,
) -> HostState<F::Kernel> {
    if let Err(error) = install::ensure_writable_target(&plan.target) {
        install_done(events, InstallOutcome::Failed(error.to_string()));
        return state;
    }
    let install_plan = InstallPlan {
        staged: install::backup_path(&plan.target),
        target: plan.target.clone(),
        spec: plan.spec.clone(),
        socks_port: plan.socks_port,
    };
    let was_running = matches!(state, HostState::Running(_));
    install_stage(events, InstallStage::Stopping);
    let state = stop_held(state, events);
    if let Some(reason) = state.unconfirmed_error() {
        install_done(
            events,
            InstallOutcome::Failed(format!(
                "内核未能确认停止（{reason}），回退已取消；请重试停止后再回退"
            )),
        );
        return state;
    }
    install_stage(events, InstallStage::Swapping);
    if let Err(error) = install::swap_backup(&plan.target) {
        if let Err(restore) = install::repair(&plan.target) {
            install_done(
                events,
                InstallOutcome::RestoreFailed(format!(
                    "回退失败（{error}）；还原文件失败（{restore}），请检查内核文件"
                )),
            );
            return state;
        }
        return abort_install(
            factory,
            events,
            &install_plan,
            was_running,
            format!("无法恢复旧内核文件：{error}"),
        );
    }
    install_stage(events, InstallStage::Starting);
    let running = match try_start(factory, events, restart_spec(&install_plan), None) {
        Ok(running) => running,
        Err(StartFailure::Reaped(reason)) => {
            return roll_back(
                factory,
                events,
                &install_plan,
                was_running,
                HostState::Idle,
                format!("回退后的内核启动失败：{reason}"),
            );
        }
        Err(StartFailure::Cancelled) => {
            return roll_back(
                factory,
                events,
                &install_plan,
                was_running,
                HostState::Idle,
                "回退后的启动步骤已取消".to_owned(),
            );
        }
        Err(StartFailure::Held { held, error }) => {
            install_done(
                events,
                InstallOutcome::Unresolved(format!(
                    "回退后的内核启动失败（{error}）；未能确认退出，文件未回滚（备份保留），请先重试停止"
                )),
            );
            return HostState::Unconfirmed {
                held,
                error,
                pending: Some(install_plan.target),
            };
        }
    };
    install_stage(events, InstallStage::Probing);
    let health = probe_socks5_inbound(&format!("127.0.0.1:{}", plan.socks_port), PROBE_TIMEOUT);
    if health.handshake_ok() {
        install::commit(&plan.target);
        let state = settle_install(was_running, HostState::Running(running), events);
        let outcome = match state.unconfirmed_error() {
            Some(error) => InstallOutcome::InstalledWithWarning(format!(
                "内核已回退，但自检进程未能确认停止（{error}）；请重试停止"
            )),
            None => InstallOutcome::Installed,
        };
        install_done(events, outcome);
        return state;
    }
    let reason = format!("回退后的内核自检失败：{health}");
    roll_back(
        factory,
        events,
        &install_plan,
        was_running,
        HostState::Running(running),
        reason,
    )
}

fn abort_install<F: KernelFactory>(
    factory: &F,
    events: &HostEvents,
    plan: &InstallPlan,
    was_running: bool,
    message: String,
) -> HostState<F::Kernel> {
    let state = resume_previous(factory, events, plan, was_running);
    install_done(events, InstallOutcome::Failed(message));
    state
}

fn roll_back<F: KernelFactory>(
    factory: &F,
    events: &HostEvents,
    plan: &InstallPlan,
    was_running: bool,
    state: HostState<F::Kernel>,
    reason: String,
) -> HostState<F::Kernel> {
    install_stage(events, InstallStage::Restoring);
    let state = stop_held(state, events);
    if let Some(stop_error) = state.unconfirmed_error() {
        install_done(
            events,
            InstallOutcome::Unresolved(format!(
                "{reason}；内核未能确认停止（{stop_error}），文件未回滚（备份保留），请先重试停止"
            )),
        );
        return with_pending_install(state, plan.target.clone());
    }
    if let Err(error) = install::rollback(&plan.target) {
        install_done(
            events,
            InstallOutcome::RestoreFailed(format!(
                "{reason}；还原备份失败（{error}）。请在内核段通过从文件安装重新选择内核文件"
            )),
        );
        return state;
    }
    let state = resume_previous(factory, events, plan, was_running);
    install_done(events, InstallOutcome::RolledBack(reason));
    state
}

fn resume_previous<F: KernelFactory>(
    factory: &F,
    events: &HostEvents,
    plan: &InstallPlan,
    was_running: bool,
) -> HostState<F::Kernel> {
    if was_running {
        start_kernel(factory, events, restart_spec(plan), None)
    } else {
        HostState::Idle
    }
}

fn settle_install<K: KernelHandle>(
    was_running: bool,
    state: HostState<K>,
    events: &HostEvents,
) -> HostState<K> {
    if was_running {
        return state;
    }
    stop_held(state, events)
}

fn stop_held<K: KernelHandle>(state: HostState<K>, events: &HostEvents) -> HostState<K> {
    stop_process(state, events, true)
}

fn stop_for_restart<K: KernelHandle>(state: HostState<K>, events: &HostEvents) -> HostState<K> {
    stop_process(state, events, false)
}

fn stop_process<K: KernelHandle>(
    state: HostState<K>,
    events: &HostEvents,
    publish_stopped: bool,
) -> HostState<K> {
    let (mut held, pending) = match state {
        HostState::Idle => return HostState::Idle,
        HostState::Running(held) => (held, None),
        HostState::Unconfirmed { held, pending, .. } => (held, pending),
    };
    held.monitor.finish(events);
    events.send(KernelEvent::StateChanged(Phase::Stopping)).ok();
    match held.process.stop(STOP_GRACE) {
        Ok(_exit) => {
            if publish_stopped {
                events.send(KernelEvent::StateChanged(Phase::Stopped)).ok();
            }
            settle_pending_install(pending, events);
            HostState::Idle
        }
        Err(error) => {
            let error = error.to_string();
            events.stop_unconfirmed(&error);
            HostState::Unconfirmed {
                held,
                error,
                pending,
            }
        }
    }
}

fn stop_outcome<K>(state: &HostState<K>) -> StopOutcome {
    match state {
        HostState::Idle => StopOutcome::Confirmed,
        HostState::Unconfirmed { error, .. } => StopOutcome::Failed(error.clone()),
        HostState::Running(_) => StopOutcome::Failed("内部错误：停止后仍持有运行中进程".into()),
    }
}

fn restart_spec(plan: &InstallPlan) -> SpawnSpec {
    SpawnSpec {
        kernel_path: plan.target.clone(),
        ..plan.spec.clone()
    }
}

fn with_pending_install<K>(state: HostState<K>, target: PathBuf) -> HostState<K> {
    match state {
        HostState::Unconfirmed { held, error, .. } => HostState::Unconfirmed {
            held,
            error,
            pending: Some(target),
        },
        other => other,
    }
}

fn settle_pending_install(pending: Option<PathBuf>, events: &HostEvents) {
    let Some(target) = pending else { return };
    install_stage(events, InstallStage::Restoring);
    let outcome = match install::rollback(&target) {
        Ok(()) => InstallOutcome::RolledBack("新内核未能确认停止，已还原旧内核".into()),
        Err(error) => InstallOutcome::RestoreFailed(format!(
            "内核未能确认停止；还原备份失败（{error}）。请在内核段通过从文件安装重新选择内核文件"
        )),
    };
    install_done(events, outcome);
}

fn install_stage(events: &HostEvents, stage: InstallStage) {
    events
        .send(KernelEvent::Install(InstallEvent::Stage(stage)))
        .ok();
}

fn install_done(events: &HostEvents, outcome: InstallOutcome) {
    events
        .send(KernelEvent::Install(InstallEvent::Done(outcome)))
        .ok();
}

#[derive(Debug, Default)]
struct StopLedger {
    next_id: u64,
    requests: std::collections::BTreeMap<u64, Option<StopOutcome>>,
}

impl StopLedger {
    fn allocate(&mut self) -> u64 {
        self.next_id = self.next_id.checked_add(1).expect("停止请求号已耗尽");
        self.requests.insert(self.next_id, None);
        self.next_id
    }

    fn settle(&mut self, request: u64, outcome: StopOutcome) {
        if let Some(slot) = self.requests.get_mut(&request) {
            slot.get_or_insert(outcome);
        }
    }

    fn take(&mut self, request: u64) -> Option<StopOutcome> {
        self.requests.get(&request)?.as_ref()?;
        self.requests.remove(&request).flatten()
    }

    fn forget(&mut self, request: u64) {
        self.requests.remove(&request);
    }
}

pub(crate) struct Launch {
    pub node: xrz_model::Node,
    #[cfg(not(target_arch = "wasm32"))]
    pub kernel: PathBuf,
    #[cfg(not(target_arch = "wasm32"))]
    pub config: serde_json::Value,
    #[cfg(not(target_arch = "wasm32"))]
    spec: SpawnSpec,
    #[cfg(not(target_arch = "wasm32"))]
    ports: (u16, u16),
    #[cfg(not(target_arch = "wasm32"))]
    pub geo_revision: Option<u64>,
}

#[derive(Clone, Default, PartialEq)]
struct RecentNodes {
    latest: Option<String>,
    previous: Option<String>,
}

impl RecentNodes {
    fn record(&mut self, id: &str) {
        if self.latest.as_deref() != Some(id) {
            self.previous = self.latest.replace(id.to_owned());
        }
    }
}

#[derive(Clone, Default)]
struct LogTail {
    lines: Rc<Vec<String>>,
    cleared: u64,
    cursor: u64,
    epoch: u64,
}

impl LogTail {
    fn append(&mut self, lines: Vec<String>, dropped_total: u64) {
        self.cursor = self.cursor.max(dropped_total) + lines.len() as u64;
        let tail = Rc::make_mut(&mut self.lines);
        tail.extend(lines);
        let overflow = tail.len().saturating_sub(LOG_TAIL_CAP);
        tail.drain(..overflow);
    }
}

#[derive(Clone)]
pub struct KernelSession {
    recovering: Signal<bool>,
    #[cfg(not(target_arch = "wasm32"))]
    background: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    wake: Arc<tokio::sync::Notify>,
    #[cfg(not(target_arch = "wasm32"))]
    owner: Owner,
    #[cfg(not(target_arch = "wasm32"))]
    previous_launch: Signal<Option<Arc<Launch>>>,
    #[cfg(not(target_arch = "wasm32"))]
    selection: Stored<Option<(xrz_model::Settings, xrz_model::store::PreparedWrite)>>,
    restoration: Signal<Option<String>>,
    recent_nodes: Signal<RecentNodes>,
    phase: Signal<Phase>,
    start_step: Signal<Option<StartStep>>,
    start_generation: Signal<u64>,
    pending_launch: Signal<Option<Arc<Launch>>>,
    launch: Signal<Option<Arc<Launch>>>,
    diagnosis: Signal<StartDiagnosis>,
    pending_ports: Signal<Option<(u16, u16)>>,
    socks_port: Signal<Option<u16>>,
    http_port: Signal<Option<u16>>,
    baseline: Signal<TrafficBaseline>,
    rate_history: Signal<crate::ui::RateHistory>,
    day: Signal<crate::traffic::DayReading>,
    uptime_secs: Signal<Option<u64>>,
    daily: Stored<crate::traffic::DailyTraffic>,
    log_tail: Signal<LogTail>,
    install_stage: Signal<Option<InstallStage>>,
    install_outcomes: Signal<VecDeque<InstallOutcome>>,
    commands: Sender<KernelCommand>,
    events: Stored<Receiver<KernelEvent>>,
    stop_ledger: Stored<StopLedger>,
    exit_gate: ExitGate,
    exit_gate_changed: Signal<()>,
    start_cancel: Arc<AtomicBool>,
}

impl KernelSession {
    pub fn start() -> Self {
        let (commands, command_rx) = channel();
        let (event_tx, events) = channel();
        let start_cancel = Arc::new(AtomicBool::new(false));
        #[cfg(not(target_arch = "wasm32"))]
        let wake = Arc::new(tokio::sync::Notify::new());
        #[cfg(not(target_arch = "wasm32"))]
        let background = Arc::new(AtomicBool::new(false));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let events = HostEvents {
                wake: Some(wake.clone()),
                background: background.clone(),
                ..event_tx.into()
            };
            let host_cancel = Arc::clone(&start_cancel);
            std::thread::Builder::new()
                .name("kernel-host".into())
                .spawn(move || {
                    host_loop(
                        &RealKernelFactory,
                        command_rx,
                        events,
                        HostPolicy::production(),
                        &host_cancel,
                    )
                })
                .expect("拉起内核宿主线程");
        }
        #[cfg(target_arch = "wasm32")]
        drop((event_tx, command_rx));
        Self {
            recovering: signal(false),
            #[cfg(not(target_arch = "wasm32"))]
            background,
            #[cfg(not(target_arch = "wasm32"))]
            wake,
            #[cfg(not(target_arch = "wasm32"))]
            owner: Owner::current(),
            #[cfg(not(target_arch = "wasm32"))]
            selection: stored(None),
            #[cfg(not(target_arch = "wasm32"))]
            previous_launch: signal_with(None, SignalEquals::Never),
            restoration: signal(None),
            recent_nodes: signal(RecentNodes::default()),
            phase: signal(Phase::Stopped),
            start_step: signal(None),
            start_generation: signal(0),
            pending_launch: signal_with(None, SignalEquals::Never),
            launch: signal_with(None, SignalEquals::Never),
            diagnosis: signal(StartDiagnosis::Inactive),
            pending_ports: signal(None),
            socks_port: signal(None),
            http_port: signal(None),
            baseline: signal(TrafficBaseline::Empty),
            rate_history: signal_with(crate::ui::RateHistory::new(), SignalEquals::Never),
            day: signal(crate::traffic::DayReading::default()),
            uptime_secs: signal(None),
            daily: stored(crate::traffic::DailyTraffic::load(None)),
            log_tail: signal_with(LogTail::default(), SignalEquals::Never),
            install_stage: signal(None),
            install_outcomes: signal(VecDeque::new()),
            commands,
            events: stored(events),
            stop_ledger: stored(StopLedger::default()),
            exit_gate: ExitGate::new(),
            exit_gate_changed: signal_with((), SignalEquals::Never),
            start_cancel,
        }
    }

    fn port_issue(&self) -> Option<PortIssue> {
        match self.diagnosis.get() {
            StartDiagnosis::Failed(issue) => Some(issue),
            _ => None,
        }
    }

    pub(crate) fn port_issue_for(&self, settings: &xrz_model::Settings) -> Option<PortIssue> {
        self.port_issue()
            .filter(|issue| issue.matches_ports(settings.socks_port, settings.http_port))
    }

    pub(crate) fn ports_saved(&self, before: (u16, u16), after: (u16, u16)) {
        if before != after
            && let Some(issue) = self.port_issue()
            && issue.matches_ports(before.0, before.1)
            && !issue.matches_ports(after.0, after.1)
            && matches!(self.phase(), Phase::Failed(FailureOrigin::Start, _))
        {
            self.diagnosis.set(StartDiagnosis::Inactive);
            self.phase.set(Phase::Stopped);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn begin_start(&self, step: StartStep) {
        self.start_cancel.store(false, Ordering::SeqCst);
        self.diagnosis.set(StartDiagnosis::Inactive);
        self.start_step.set(Some(step));
        self.phase.set(Phase::Starting);
    }

    pub fn recovering(&self) -> bool {
        self.recovering.get()
    }
    pub(crate) fn restoration(&self) -> Option<String> {
        self.restoration.get()
    }
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    pub(crate) fn set_recovering(&self, value: bool) {
        self.recovering.set(value);
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn observe_events(&self) {
        let background = self.background.clone();
        effect(move || {
            background.store(
                lifecycle() == nsh_core::platform::Lifecycle::Background,
                Ordering::Relaxed,
            );
        });
        let session = self.clone();
        spawn(async move {
            loop {
                session.wake.notified().await;
                session.pump();
            }
        });
    }

    pub fn phase(&self) -> Phase {
        self.phase.get()
    }

    pub(crate) fn previous_node_id(&self) -> Option<String> {
        let launch = self.running_launch()?;
        self.recent_nodes.with(|recent| {
            if recent.latest.as_ref() == Some(&launch.node.id) {
                recent.previous.clone()
            } else {
                None
            }
        })
    }

    pub(crate) fn running_node(&self) -> Option<xrz_model::Node> {
        self.running_launch().map(|launch| launch.node.clone())
    }

    pub(crate) fn running_launch(&self) -> Option<Arc<Launch>> {
        (self.phase() == Phase::Running)
            .then(|| self.launch.get())
            .flatten()
    }

    pub(crate) fn display_node(&self, data: &DataStore) -> Option<xrz_model::Node> {
        let saved = data.current_node();
        self.running_node()
            .filter(|active| saved.as_ref().is_none_or(|s| s.id != active.id))
            .or(saved)
    }

    pub(crate) fn holds_selection(&self) -> bool {
        self.phase().may_have_process() || self.install_stage().is_some() || self.recovering()
    }

    pub(crate) fn holds_launch_node(&self, id: &str) -> bool {
        self.phase().may_have_process()
            && self
                .launch
                .with(|launch| launch.as_ref().is_some_and(|launch| launch.node.id == id))
    }

    pub(crate) fn stage_launch(
        &self,
        data: &DataStore,
        assembled: &AssembledConfig,
        kernel: &Path,
    ) {
        #[cfg(target_arch = "wasm32")]
        let _ = kernel;
        self.pending_launch.set(data.current_node().map(|node| {
            Arc::new(Launch {
                node,
                #[cfg(not(target_arch = "wasm32"))]
                kernel: kernel.to_owned(),
                #[cfg(not(target_arch = "wasm32"))]
                spec: launch_spec(kernel, &data.dir(), assembled),
                #[cfg(not(target_arch = "wasm32"))]
                ports: (assembled.socks_port, assembled.http_port),
                #[cfg(not(target_arch = "wasm32"))]
                config: assembled.json.clone(),
                #[cfg(not(target_arch = "wasm32"))]
                geo_revision: crate::geo_manager::asset_revision(),
            })
        }));
        self.queue_ports(assembled.socks_port, assembled.http_port);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn can_install(&self) -> bool {
        !self.is_exiting()
            && !self.recovering()
            && self.previous_launch.get().is_none()
            && self.install_stage().is_none()
            && self.pending_launch.get().is_none()
            && !matches!(
                self.phase(),
                Phase::Starting | Phase::Stopping | Phase::StopUnconfirmed(_)
            )
    }

    pub fn start_step(&self) -> Option<StartStep> {
        self.start_step.get()
    }

    pub fn start_generation(&self) -> u64 {
        self.start_generation.get()
    }

    pub fn exit_gate(&self) -> ExitGate {
        self.exit_gate.clone()
    }

    pub fn is_exiting(&self) -> bool {
        self.exit_gate_changed.get();
        self.exit_gate.is_exiting()
    }

    pub fn begin_exit(&self) {
        self.exit_gate.begin();
        self.start_cancel.store(true, Ordering::SeqCst);
        self.exit_gate_changed.set(());
        self.flush_traffic();
    }

    pub fn cancel_exit(&self) {
        self.exit_gate.cancel();
        self.exit_gate_changed.set(());
    }

    pub fn socks_port(&self) -> Option<u16> {
        self.socks_port.get()
    }

    pub fn http_port(&self) -> Option<u16> {
        self.http_port.get()
    }

    pub(crate) fn rate_available(&self) -> bool {
        self.phase() == Phase::Running
            && self
                .rate_history
                .with(crate::ui::RateHistory::latest)
                .is_some()
    }

    pub fn rate_up(&self) -> f64 {
        self.rate_history
            .with(crate::ui::RateHistory::latest)
            .map_or(0.0, |rate| rate.up)
    }

    pub fn rate_down(&self) -> f64 {
        self.rate_history
            .with(crate::ui::RateHistory::latest)
            .map_or(0.0, |rate| rate.down)
    }

    pub fn rate_history(&self) -> Rc<Vec<crate::ui::sparkline::RateSample>> {
        Rc::new(self.rate_history.get().samples())
    }

    pub(crate) fn rate_slots(&self) -> Rc<Vec<Option<crate::ui::RateSample>>> {
        self.rate_history.get().shared_slots()
    }

    pub fn total_up(&self) -> u64 {
        self.baseline.get().totals().map_or(0, |t| t.up_bytes)
    }

    pub fn total_down(&self) -> u64 {
        self.baseline.get().totals().map_or(0, |t| t.down_bytes)
    }

    pub(crate) fn attach_traffic_dir(&self, dir: &Path) {
        self.update_day(|daily| *daily = crate::traffic::DailyTraffic::load(Some(dir)));
    }

    fn update_day<T>(&self, change: impl FnOnce(&mut crate::traffic::DailyTraffic) -> T) -> T {
        let (result, reading) = self.daily.with(|daily| (change(daily), daily.reading()));
        self.day.set(reading);
        result
    }

    pub(crate) fn day_incomplete(&self) -> bool {
        self.day.get().incomplete
    }

    pub fn day_up(&self) -> u64 {
        self.day.get().up
    }

    pub fn day_down(&self) -> u64 {
        self.day.get().down
    }

    pub fn uptime_secs(&self) -> Option<u64> {
        self.uptime_secs.get()
    }

    pub fn refresh_day(&self) {
        self.update_day(|daily| {
            if daily.check_day() {
                daily.flush();
            }
        });
    }

    pub(crate) fn flush_traffic(&self) {
        self.update_day(crate::traffic::DailyTraffic::flush);
    }

    fn start_traffic_flush(&self, flush: crate::traffic::PendingFlush) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let token = flush.token();
            let session = self.clone();
            self.owner.run(|| {
                spawn(async move {
                    let staged = blocking(move || flush.stage())
                        .await
                        .unwrap_or_else(|_| Err(std::io::Error::other("流量保存任务未完成")));
                    session.finish_traffic_flush(token, staged);
                });
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let token = flush.token();
            let staged = flush.stage();
            self.finish_traffic_flush(token, staged);
        }
    }

    fn finish_traffic_flush(
        &self,
        token: crate::traffic::FlushToken,
        staged: std::io::Result<xrz_model::store::PreparedWrite>,
    ) {
        self.daily
            .with(|daily| daily.finish_background(token, staged));
    }

    pub fn log_lines(&self) -> Rc<Vec<String>> {
        self.log_tail.with(|tail| tail.lines.clone())
    }

    pub(crate) fn log_epoch(&self) -> u64 {
        self.log_tail.with(|tail| tail.epoch)
    }

    pub fn clear_logs(&self) {
        self.reset_logs(false);
    }

    fn reset_logs(&self, restarting: bool) {
        self.log_tail.update(|tail| {
            let cursor = if restarting { 0 } else { tail.cursor };
            *tail = LogTail {
                epoch: tail.epoch + 1,
                cursor,
                cleared: cursor,
                ..LogTail::default()
            };
        });
    }

    pub fn logs_dropped(&self) -> u64 {
        self.log_tail
            .with(|tail| tail.cursor - tail.cleared - tail.lines.len() as u64)
    }

    pub fn install_stage(&self) -> Option<InstallStage> {
        self.install_stage.get()
    }

    pub fn install_outcome(&self) -> Option<InstallOutcome> {
        self.install_outcomes
            .with(|outcomes| outcomes.front().cloned())
    }

    pub fn clear_install_outcome(&self) {
        self.install_outcomes.update(|outcomes| {
            outcomes.pop_front();
        });
    }

    pub fn launch_assembled(
        &self,
        assembled: &AssembledConfig,
        config_path: &Path,
        data: &DataStore,
    ) {
        if self.holds_selection() || self.is_exiting() {
            return;
        }
        let spec = match Self::spawn_spec(assembled, config_path, &data.dir()) {
            Ok(spec) => spec,
            Err(error) => return self.fail(&error),
        };
        self.stage_launch(data, assembled, &spec.kernel_path);
        self.start_kernel(spec, assembled.socks_port, assembled.http_port);
    }

    pub fn switch_to(
        &self,
        assembled: &AssembledConfig,
        config_path: &Path,
        data: &DataStore,
    ) -> Result<(), String> {
        if !self.exit_gate.allow_work()
            || self.phase() != Phase::Running
            || self.install_stage().is_some()
        {
            return Err("内核运行状态已变化，请稍后重试".into());
        }
        let spec = Self::spawn_spec(assembled, config_path, &data.dir())?;
        let kernel = spec.kernel_path.clone();
        self.start_cancel.store(false, Ordering::SeqCst);
        self.commands
            .send(KernelCommand::Restart(spec))
            .map_err(|_| "无法发送重启请求，请重新打开应用")?;
        self.stage_launch(data, assembled, &kernel);
        Ok(())
    }

    fn spawn_spec(
        assembled: &AssembledConfig,
        config_path: &Path,
        data_dir: &Path,
    ) -> Result<SpawnSpec, String> {
        let kernel = locate_kernel(data_dir).map_err(|error| kernel_error::describe(&error))?;
        let mut spec = launch_spec(&kernel, data_dir, assembled);
        spec.config_path = config_path.to_owned();
        Ok(spec)
    }

    pub fn stop_kernel(&self) {
        if matches!(self.phase(), Phase::Running | Phase::StopUnconfirmed(_))
            && !self.is_exiting()
            && self.install_stage().is_none()
            && self.commands.send(KernelCommand::Stop).is_ok()
        {
            self.phase.set(Phase::Stopping);
        }
    }

    pub fn request_stop(&self) -> Option<u64> {
        let request = self.stop_ledger.with(StopLedger::allocate);
        match self.commands.send(KernelCommand::StopTracked(request)) {
            Ok(()) => Some(request),
            Err(_) => {
                self.forget_stop(request);
                None
            }
        }
    }

    pub fn take_stop_result(&self, request: u64) -> Option<StopOutcome> {
        self.stop_ledger.with(|ledger| ledger.take(request))
    }

    pub(crate) fn forget_stop(&self, request: u64) {
        self.stop_ledger.with(|ledger| ledger.forget(request));
    }

    pub fn install_kernel(&self, plan: InstallPlan) {
        if !self.exit_gate.allow_work() {
            return;
        }
        if self
            .commands
            .send(KernelCommand::Install(Box::new(plan)))
            .is_ok()
        {
            self.install_stage.set(Some(InstallStage::Stopping));
        } else {
            self.apply(KernelEvent::Install(InstallEvent::Done(
                InstallOutcome::Failed("无法发送安装请求，请重新打开应用".into()),
            )));
        }
    }

    pub fn rollback_kernel(&self, plan: RollbackPlan) {
        if !self.exit_gate.allow_work() {
            return;
        }
        if self
            .commands
            .send(KernelCommand::Rollback(Box::new(plan)))
            .is_ok()
        {
            self.install_stage.set(Some(InstallStage::Stopping));
        } else {
            self.apply(KernelEvent::Install(InstallEvent::Done(
                InstallOutcome::Failed("无法发送回退请求，请重新打开应用".into()),
            )));
        }
    }

    pub fn start_kernel(&self, spec: SpawnSpec, socks_port: u16, http_port: u16) {
        if self.holds_selection() || !self.exit_gate.allow_work() {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (spec, socks_port, http_port);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.queue_ports(socks_port, http_port);
            self.begin_start(StartStep::Launch);
            if self.commands.send(KernelCommand::Start(spec)).is_err() {
                self.pending_launch.set(None);
                self.pending_ports.set(None);
                self.fail("无法发送启动请求，请重新打开应用");
            }
        }
    }

    pub fn cancel_start(&self) {
        if self.phase.get() == Phase::Starting {
            self.start_cancel.store(true, Ordering::SeqCst);
        }
    }

    fn queue_ports(&self, socks_port: u16, http_port: u16) {
        self.pending_ports.set(Some((socks_port, http_port)));
    }

    pub fn pump(&self) {
        loop {
            let event = self.events.with(|rx| rx.try_recv().ok());
            let Some(event) = event else { break };
            self.apply(event);
        }
    }

    pub(crate) fn apply(&self, event: KernelEvent) {
        match event {
            KernelEvent::StateChanged(phase) => {
                self.diagnosis.set(if phase == Phase::Starting {
                    StartDiagnosis::Collecting(None)
                } else {
                    StartDiagnosis::Inactive
                });
                if let Some((socks_port, http_port)) =
                    ports_to_publish(&phase, self.pending_ports.get())
                {
                    self.pending_ports.set(None);
                    self.socks_port.set(Some(socks_port));
                    self.http_port.set(Some(http_port));
                }
                if phase == Phase::Starting {
                    self.launch.set(self.pending_launch.get());
                    if self.install_stage().is_none() {
                        self.pending_launch.set(None);
                    }
                    self.start_generation.set(self.start_generation.get() + 1);
                    self.reset_logs(true);
                    self.reset_traffic();
                    self.start_step.set(Some(StartStep::Launch));
                } else {
                    self.start_step.set(None);
                }
                if phase == Phase::Running
                    && let Some(launch) = self.launch.get()
                {
                    self.recent_nodes
                        .update(|recent| recent.record(&launch.node.id));
                }
                if phase == Phase::Stopped
                    || matches!(
                        phase,
                        Phase::Failed(FailureOrigin::Runtime, _) | Phase::StopUnconfirmed(_)
                    )
                {
                    self.flush_traffic();
                }
                if matches!(phase, Phase::StopUnconfirmed(_))
                    || (matches!(phase, Phase::Failed(..) | Phase::Stopped)
                        && self.install_stage().is_none())
                {
                    self.pending_launch.set(None);
                    self.pending_ports.set(None);
                }
                self.phase.set(phase);
            }
            KernelEvent::StartStep(step) => {
                self.start_step.set(Some(step));
            }
            #[cfg(not(target_arch = "wasm32"))]
            KernelEvent::Restoring(reason) => {
                if let Some(previous) = self.previous_launch.get() {
                    self.queue_ports(previous.ports.0, previous.ports.1);
                    self.pending_launch.set(Some(previous));
                }
                self.restoration.set(Some(reason));
            }
            KernelEvent::StartFailed(message) => {
                self.diagnosis.set(self.diagnosis.get_untracked().failed());
                if self.install_stage().is_none() {
                    self.pending_launch.set(None);
                }
                self.pending_ports.set(None);
                self.start_step.set(None);
                self.phase.set(Phase::failed_start(message));
            }
            KernelEvent::Install(event) => match event {
                InstallEvent::Stage(stage) => self.install_stage.set(Some(stage)),
                InstallEvent::Done(outcome) => {
                    self.pending_launch.set(None);
                    self.pending_ports.set(None);
                    self.install_stage.set(None);
                    self.install_outcomes
                        .update(|outcomes| outcomes.push_back(outcome));
                }
            },
            KernelEvent::Exited(exit) => {
                let phase = match exit.kind {
                    ExitKind::Clean => Phase::Stopped,
                    _ => Phase::failed_runtime(exit.to_string()),
                };
                self.apply(KernelEvent::StateChanged(phase));
            }
            KernelEvent::Traffic(traffic, sampled_at) => {
                self.apply_traffic(traffic, sampled_at);
            }
            KernelEvent::Uptime(uptime) => {
                self.uptime_secs.set(uptime);
            }
            KernelEvent::StopResult { request, outcome } => {
                self.stop_ledger
                    .with(|ledger| ledger.settle(request, outcome));
            }
            KernelEvent::Logs {
                lines,
                dropped_total,
            } => {
                if let StartDiagnosis::Collecting(previous) = self.diagnosis.get_untracked()
                    && let Some(issue) = bind_issue(&lines, self.socks_port().zip(self.http_port()))
                {
                    let issue = if previous.is_some_and(|old| old != issue) {
                        PortIssue::Unknown
                    } else {
                        issue
                    };
                    self.diagnosis.set(StartDiagnosis::Collecting(Some(issue)));
                }
                self.log_tail
                    .update(|tail| tail.append(lines, dropped_total));
            }
        }
    }

    pub fn fail(&self, message: &str) {
        self.diagnosis.set(StartDiagnosis::Inactive);
        self.start_step.set(None);
        self.phase.set(Phase::failed_start(message));
    }

    fn reset_traffic(&self) {
        self.baseline.set(TrafficBaseline::Empty);
        self.rate_history.update(crate::ui::RateHistory::clear);
        self.uptime_secs.set(None);
    }

    fn apply_traffic(&self, traffic: Option<TrafficTotals>, sampled_at: TrafficTime) {
        let baseline = self.baseline.get();
        let Some(totals) = traffic else {
            if let Some(last) = baseline.totals() {
                self.baseline.set(TrafficBaseline::Gap(last));
            }
            self.rate_history.update(crate::ui::RateHistory::push_gap);
            return;
        };
        let previous = baseline.totals().unwrap_or(totals);
        let up_delta = totals.up_bytes.saturating_sub(previous.up_bytes);
        let down_delta = totals.down_bytes.saturating_sub(previous.down_bytes);
        self.baseline
            .set(TrafficBaseline::Sample(totals, sampled_at.instant));
        self.rate_history.update(|history| {
            if let TrafficBaseline::Sample(_, at) = baseline {
                history.push(crate::ui::RateSample {
                    up: rate_bytes(up_delta, sampled_at.instant - at),
                    down: rate_bytes(down_delta, sampled_at.instant - at),
                });
            } else {
                history.push_gap();
            }
        });
        let flush = self.update_day(|daily| {
            daily.add_sample(&sampled_at.day, up_delta, down_delta);
            daily.begin_flush_if_due()
        });
        if let Some(flush) = flush {
            self.start_traffic_flush(flush);
        }
    }
}

fn ports_to_publish(phase: &Phase, pending: Option<(u16, u16)>) -> Option<(u16, u16)> {
    match phase {
        Phase::Starting => pending,
        _ => None,
    }
}

fn launch_spec(kernel: &Path, dir: &Path, assembled: &AssembledConfig) -> SpawnSpec {
    SpawnSpec {
        kernel_path: kernel.to_owned(),
        config_path: dir.join("config.json"),
        api_addr: assembled.api_addr.clone(),
        bearer: Some(assembled.token.clone()),
        log_level: assembled.log_level.as_cli_str().to_owned(),
        pidfile: Some(dir.join(xrz_core::PIDFILE_NAME)),
    }
}

pub fn connect_current(session: &KernelSession, data: &DataStore) {
    if session.holds_selection() || session.is_exiting() {
        return;
    }
    let Some(node) = data.current_node() else {
        let reason = if data.nodes().is_empty() {
            "还没有可用节点——先导入一条分享链接"
        } else {
            "还没有选择节点——先选一个节点，或导入新的分享链接"
        };
        session.fail(reason);
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    session.prepare_start(data, node);
    #[cfg(target_arch = "wasm32")]
    let _ = node;
    #[cfg(target_arch = "wasm32")]
    match data.assemble_for_launch() {
        Ok((assembled, config_path)) => session.launch_assembled(&assembled, &config_path, data),
        Err(message) => session.fail(&message),
    }
}

fn rate_bytes(delta: u64, dt: Duration) -> f64 {
    let secs = dt.as_secs_f64();
    if secs <= 0.0 {
        0.0
    } else {
        delta as f64 / secs
    }
}

#[cfg(test)]
mod traffic_tests {
    use super::*;

    fn entry(name: &str, value: i64) -> xrz_core::control_plane::StatEntry {
        xrz_core::control_plane::StatEntry {
            name: name.to_string(),
            value,
        }
    }

    #[test]
    fn traffic_totals_pick_inbound_uplink_and_downlink() {
        let totals = TrafficTotals::from_entries(&[
            entry("inbound>>>socks-in>>>traffic>>>uplink", 1024),
            entry("inbound>>>socks-in>>>traffic>>>downlink", 4096),
            entry("outbound>>>proxy>>>traffic>>>uplink", 999),
        ]);
        assert_eq!(totals.up_bytes, 1024);
        assert_eq!(totals.down_bytes, 4096);
    }

    #[test]
    fn traffic_totals_sum_http_and_socks_inbounds() {
        let totals = TrafficTotals::from_entries(&[
            entry("inbound>>>socks-in>>>traffic>>>uplink", 100),
            entry("inbound>>>http-in>>>traffic>>>uplink", 23),
            entry("inbound>>>socks-in>>>traffic>>>downlink", 500),
            entry("inbound>>>http-in>>>traffic>>>downlink", 77),
        ]);
        assert_eq!(totals.up_bytes, 123);
        assert_eq!(totals.down_bytes, 577);
    }

    #[test]
    fn traffic_totals_missing_counters_are_zero_and_negative_clamps() {
        let totals =
            TrafficTotals::from_entries(&[entry("inbound>>>socks-in>>>traffic>>>uplink", -5)]);
        assert_eq!(totals.up_bytes, 0);
        assert_eq!(totals.down_bytes, 0);
        assert_eq!(TrafficTotals::from_entries(&[]).up_bytes, 0);
    }

    #[test]
    fn rate_bytes_divides_and_guards_zero_dt() {
        assert_eq!(rate_bytes(1000, Duration::from_secs(2)), 500.0);
        assert_eq!(rate_bytes(1000, Duration::ZERO), 0.0);
        assert_eq!(rate_bytes(0, Duration::from_secs(1)), 0.0);
    }

    #[test]
    fn day_totals_add_each_sessions_delta() {
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        let dir = std::env::temp_dir().join(format!(
            "xrz-day-totals-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let session = Owner::detached().run(KernelSession::start);
        session.attach_traffic_dir(&dir);

        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::Traffic(
            Some(TrafficTotals {
                up_bytes: 100,
                down_bytes: 1_000,
            }),
            TrafficTime::now(),
        ));
        session.apply(KernelEvent::Traffic(
            Some(TrafficTotals {
                up_bytes: 500,
                down_bytes: 3_000,
            }),
            TrafficTime::now(),
        ));
        assert_eq!(session.day_up(), 400, "首拍建立基线，第二拍起计增量");
        assert_eq!(session.day_down(), 2_000);

        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::Traffic(
            Some(TrafficTotals {
                up_bytes: 70,
                down_bytes: 80,
            }),
            TrafficTime::now(),
        ));
        session.apply(KernelEvent::Traffic(
            Some(TrafficTotals {
                up_bytes: 1_070,
                down_bytes: 1_080,
            }),
            TrafficTime::now(),
        ));
        assert_eq!(session.day_up(), 1_400, "新会话在旧增量上继续累计");
        assert_eq!(session.day_down(), 3_000);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_restart_snapshot_never_counts_backwards() {
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        let dir = std::env::temp_dir().join(format!(
            "xrz-day-back-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let session = Owner::detached().run(KernelSession::start);
        session.attach_traffic_dir(&dir);
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::Traffic(
            Some(TrafficTotals {
                up_bytes: 5_000,
                down_bytes: 9_000,
            }),
            TrafficTime::now(),
        ));
        session.apply(KernelEvent::Traffic(
            Some(TrafficTotals {
                up_bytes: 10,
                down_bytes: 20,
            }),
            TrafficTime::now(),
        ));
        assert_eq!(session.day_up(), 0, "计数回落只表示内核重启，不得倒扣");
        assert_eq!(session.day_down(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod ports_tests {
    use super::*;

    #[test]
    fn ports_publish_only_when_the_new_kernel_starts() {
        assert_eq!(
            ports_to_publish(&Phase::Starting, Some((10808, 10809))),
            Some((10808, 10809))
        );
    }

    #[test]
    fn running_and_transition_phases_keep_the_old_ports() {
        for phase in [
            Phase::Running,
            Phase::Stopping,
            Phase::Stopped,
            Phase::Failed(FailureOrigin::Start, None),
        ] {
            assert_eq!(
                ports_to_publish(&phase, Some((10808, 10809))),
                None,
                "{phase:?}"
            );
        }
        assert_eq!(ports_to_publish(&Phase::Starting, None), None);
    }

    fn bare_session() -> (nsh_core::element::reactive::Entered, KernelSession) {
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let entered = runtime.enter();
        let session = Owner::detached().run(KernelSession::start);
        (entered, session)
    }

    #[test]
    fn log_tail_counts_startup_rotation_and_clear_once() {
        let (_runtime, session) = bare_session();
        let ring = LogRing::new(xrz_core::logs::DEFAULT_CAPACITY);
        let append_since = |cursor| {
            let batch = ring.snapshot_since(cursor);
            session.apply(KernelEvent::Logs {
                lines: batch.lines,
                dropped_total: batch.dropped_total,
            });
        };
        for i in 0..2100 {
            ring.push(i.to_string());
        }
        session.apply(startup_logs(ring.snapshot_tail(LOG_TAIL_CAP)));
        assert_eq!(session.logs_dropped(), 100);
        assert_eq!(session.log_lines().len(), 2000);
        assert_eq!(session.log_lines()[0], "100");
        for i in 2100..6000 {
            ring.push(i.to_string());
        }
        append_since(2100);
        assert_eq!(session.logs_dropped(), 4000);
        assert_eq!(session.log_lines()[0], "4000");
        let epoch = session.log_epoch();
        session.clear_logs();
        assert_ne!(session.log_epoch(), epoch);
        assert_eq!(session.logs_dropped(), 0);
        assert!(session.log_lines().is_empty());
        ring.push("after clear");
        append_since(6000);
        assert_eq!(session.logs_dropped(), 0);
        assert_eq!(session.log_lines().len(), 1);
        for _ in 0..6000 {
            ring.push("duplicate");
        }
        append_since(6001);
        assert_eq!(session.logs_dropped(), 4001);
        let epoch = session.log_epoch();
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        assert_ne!(session.log_epoch(), epoch);
        assert_eq!(session.logs_dropped(), 0);
        assert!(session.log_lines().is_empty());
        session.apply(startup_logs(ring.snapshot_tail(LOG_TAIL_CAP)));
        assert_eq!(session.logs_dropped(), 10001);
    }

    #[test]
    fn midnight_publishes_the_same_day_for_every_flush_order() {
        for flush_first in [true, false] {
            let (_runtime, session) = bare_session();
            let clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
            let _entered = clock.enter();
            let dir = std::env::temp_dir().join(xrz_model::Node::new_id());
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join(crate::traffic::DAILY_FILE);
            std::fs::write(
                &path,
                format!(
                    r#"{{"date":"{}","up_bytes":111,"down_bytes":222,"incomplete":true}}"#,
                    crate::traffic::today()
                ),
            )
            .unwrap();
            session.attach_traffic_dir(&dir);
            assert_eq!(
                (
                    session.day_up(),
                    session.day_down(),
                    session.day_incomplete()
                ),
                (111, 222, true)
            );
            let pending = session.update_day(|daily| {
                daily.add(1, 2);
                daily.due_flush()
            });
            let token = pending.token();
            let staged = pending.stage().unwrap();
            clock.advance_to(clock.now() + Duration::from_secs(90000));
            if flush_first {
                session.flush_traffic();
            } else {
                session.refresh_day();
            }
            session.finish_traffic_flush(token, Ok(staged));
            for _ in 0..3 {
                assert_eq!(
                    (
                        session.day_up(),
                        session.day_down(),
                        session.day_incomplete()
                    ),
                    (0, 0, false)
                );
                session.refresh_day();
            }
            let saved: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(saved["date"], crate::traffic::today());
            assert_eq!(saved["up_bytes"], 0);
            assert_eq!(saved["down_bytes"], 0);
            assert_eq!(saved["incomplete"], false);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn gaps_never_change_accounted_bytes_and_restarts_isolate_samples() {
        let (_runtime, session) = bare_session();
        let clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
        let _entered = clock.enter();
        session.apply(KernelEvent::StateChanged(Phase::Running));
        for mut sequence in 0..3_u32.pow(7) {
            session.reset_traffic();
            let (up, down) = (session.day_up(), session.day_down());
            let mut completed = 0;
            let mut first = None;
            let mut last = 0;
            let mut consecutive = false;
            for step in 1..=7 {
                match sequence % 3 {
                    0 => session.apply_traffic(None, TrafficTime::now()),
                    1 => {
                        session.reset_traffic();
                        completed += last - first.take().unwrap_or(last);
                    }
                    _ => {
                        session.apply_traffic(
                            Some(TrafficTotals {
                                up_bytes: step,
                                down_bytes: 2 * step,
                            }),
                            TrafficTime::now(),
                        );
                        last = step;
                        first.get_or_insert(step);
                    }
                }
                let valid = sequence % 3 == 2;
                assert_eq!(session.rate_available(), valid && consecutive);
                consecutive = valid;
                let expected = completed + last - first.unwrap_or(last);
                assert_eq!(
                    (session.day_up() - up, session.day_down() - down),
                    (expected, 2 * expected)
                );
                sequence /= 3;
            }
        }
    }

    #[test]
    fn queued_traffic_uses_collection_intervals_not_pump_time() {
        let (_runtime, session) = bare_session();
        let (tx, rx) = channel();
        session.events.replace(rx);
        session.apply(KernelEvent::StateChanged(Phase::Running));
        let start = Instant::now();
        for (ms, up, down) in [(0, 100, 200), (200, 200, 600), (700, 400, 850)] {
            tx.send(KernelEvent::Traffic(
                Some(TrafficTotals {
                    up_bytes: up,
                    down_bytes: down,
                }),
                TrafficTime {
                    instant: start + Duration::from_millis(ms),
                    day: crate::traffic::today(),
                },
            ))
            .unwrap();
        }
        session.pump();
        let slots = session.rate_slots();
        assert_eq!(
            slots[1],
            Some(crate::ui::RateSample {
                up: 500.0,
                down: 2000.0
            })
        );
        assert_eq!(
            slots[2],
            Some(crate::ui::RateSample {
                up: 400.0,
                down: 500.0
            })
        );
        assert_eq!((session.day_up(), session.day_down()), (300, 650));
    }

    #[test]
    fn queued_yesterdays_counters_advance_the_baseline_but_not_today() {
        let (_runtime, session) = bare_session();
        let clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
        let _entered = clock.enter();
        let sample = |up_bytes| {
            KernelEvent::Traffic(
                Some(TrafficTotals {
                    up_bytes,
                    down_bytes: 2 * up_bytes,
                }),
                TrafficTime::now(),
            )
        };
        session.apply(sample(10));
        let delayed = sample(100);
        clock.advance_to(clock.now() + Duration::from_secs(90000));
        session.apply(delayed);
        assert_eq!((session.day_up(), session.day_down()), (0, 0));
        session.apply(sample(107));
        assert_eq!((session.day_up(), session.day_down()), (7, 14));
    }

    #[test]
    fn missing_samples_are_not_zero_rates_or_a_previous_sessions_reading() {
        let (_runtime, session) = bare_session();
        let sample = || {
            KernelEvent::Traffic(
                Some(TrafficTotals {
                    up_bytes: 120,
                    down_bytes: 240,
                }),
                TrafficTime::now(),
            )
        };
        session.apply(KernelEvent::StateChanged(Phase::Running));
        session.apply(sample());
        assert!(!session.rate_available());
        session.apply(sample());
        assert!(session.rate_available());
        assert_eq!((session.rate_down(), session.rate_up()), (0.0, 0.0));
        session.apply(KernelEvent::Traffic(None, TrafficTime::now()));
        assert!(!session.rate_available());
        assert_eq!((session.total_up(), session.total_down()), (120, 240));
        let recovered = || {
            KernelEvent::Traffic(
                Some(TrafficTotals {
                    up_bytes: 150,
                    down_bytes: 310,
                }),
                TrafficTime::now(),
            )
        };
        session.clone().apply(recovered());
        assert!(!session.rate_available());
        assert_eq!((session.day_up(), session.day_down()), (30, 70));
        session.apply(recovered());
        assert!(session.rate_available());
        assert_eq!((session.day_up(), session.day_down()), (30, 70));
        let slots = session.rate_slots();
        assert_eq!(slots.len(), 5);
        assert!(slots[0].is_none() && slots[1].is_some());
        assert!(slots[2].is_none() && slots[3].is_none());
        assert_eq!(slots[4], Some(crate::ui::RateSample { up: 0.0, down: 0.0 }));
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::StateChanged(Phase::Running));
        assert!(!session.rate_available());
        assert!(session.rate_slots().is_empty());
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn port_diagnosis_is_retired_before_the_next_configuration_is_prepared() {
        let (_runtime, session) = bare_session();
        let logs = || KernelEvent::Logs {
            lines: vec!["listen tcp 127.0.0.1:9090: bind: address already in use".into()],
            dropped_total: 0,
        };
        session.queue_ports(8080, 9090);
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(logs());
        assert_eq!(session.port_issue(), None);
        session.apply(KernelEvent::StartFailed("绑定失败".into()));
        assert_eq!(session.port_issue(), Some(PortIssue::Http(9090)));
        let generation = session.start_generation();
        let epoch = session.log_epoch();

        session.begin_start(StartStep::Prepare);
        assert_eq!(session.port_issue(), None);
        assert_eq!(session.log_lines().len(), 1);
        session.apply(logs());
        session.apply(KernelEvent::StartFailed("写入配置失败".into()));
        assert_eq!(session.phase(), Phase::failed_start("写入配置失败"));
        assert_eq!(session.port_issue(), None);
        assert_eq!(session.start_generation(), generation);
        assert_eq!(session.log_epoch(), epoch);

        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(logs());
        session.apply(KernelEvent::StateChanged(Phase::Stopped));
        assert_eq!(session.port_issue(), None);
    }

    #[test]
    fn deferred_install_results_survive_a_single_pump_in_order() {
        let (_runtime, session) = bare_session();
        let (tx, rx) = channel();
        session.events.replace(rx);
        let waiting = InstallOutcome::Unresolved("等待停止".into());
        let restored = InstallOutcome::RolledBack("已还原".into());
        for event in [
            InstallEvent::Done(waiting.clone()),
            InstallEvent::Stage(InstallStage::Restoring),
            InstallEvent::Done(restored.clone()),
        ] {
            tx.send(KernelEvent::Install(event)).unwrap();
        }
        session.pump();
        assert_eq!(session.install_stage(), None);
        assert_eq!(session.install_outcome(), Some(waiting));
        session.clear_install_outcome();
        assert_eq!(session.install_outcome(), Some(restored));
        session.clear_install_outcome();
        assert_eq!(session.install_outcome(), None);
    }

    #[test]
    fn only_saving_the_failed_port_retires_its_diagnosis_and_preserves_logs() {
        for (port, unrelated, changed) in [
            (8080, (8080, 9091), (8081, 9091)),
            (9090, (8081, 9090), (8081, 9091)),
        ] {
            let (_runtime, session) = bare_session();
            let line = format!("listen tcp 127.0.0.1:{port}: bind: address already in use");
            session.queue_ports(8080, 9090);
            session.apply(KernelEvent::StateChanged(Phase::Starting));
            session.apply(KernelEvent::Logs {
                lines: vec![line.clone()],
                dropped_total: 0,
            });
            session.apply(KernelEvent::StartFailed("绑定失败".into()));
            let issue = session.port_issue().unwrap();
            let generation = session.start_generation();
            session.ports_saved((8080, 9090), unrelated);
            assert_eq!(session.phase(), Phase::failed_start("绑定失败"));
            assert_eq!(session.port_issue(), Some(issue));
            session.ports_saved(unrelated, changed);
            assert_eq!(session.phase(), Phase::Stopped);
            assert_eq!(session.port_issue(), None);
            assert_eq!(session.start_generation(), generation);
            assert_eq!(*session.log_lines(), [line]);
        }
    }

    #[test]
    fn saving_ports_cannot_resolve_an_unidentified_bind_failure() {
        let (_runtime, session) = bare_session();
        session.queue_ports(8080, 9090);
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::Logs {
            lines: vec!["bind: address already in use".into()],
            dropped_total: 0,
        });
        session.apply(KernelEvent::StartFailed("绑定失败".into()));
        session.ports_saved((8080, 9090), (8081, 9091));
        assert_eq!(session.phase(), Phase::failed_start("绑定失败"));
        assert_eq!(session.port_issue(), Some(PortIssue::Unknown));
    }

    #[test]
    fn port_diagnosis_requires_matching_evidence_from_this_start() {
        let (_runtime, session) = bare_session();
        let ports = Some((8080, 9090));
        let socks = "listen tcp [::1]:8080: bind: address already in use".to_owned();
        let http = "listen tcp 127.0.0.1:9090: bind: address already in use".to_owned();
        assert_eq!(
            bind_issue(&[socks.clone(), http], ports),
            Some(PortIssue::Unknown)
        );
        assert_eq!(
            bind_issue(
                &["listen tcp 127.0.0.1:80801: address already in use".into()],
                ports
            ),
            Some(PortIssue::Unknown)
        );
        session.queue_ports(8080, 9090);
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::Logs {
            lines: vec![socks],
            dropped_total: 0,
        });
        session.apply(KernelEvent::StartFailed("绑定失败".into()));
        assert_eq!(session.port_issue(), Some(PortIssue::Socks(8080)));
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::StartFailed("其他错误".into()));
        assert_eq!(session.port_issue(), None);
    }

    #[test]
    fn failed_start_discards_queued_ports() {
        let (_runtime, session) = bare_session();
        session.queue_ports(20001, 20002);
        session.apply(KernelEvent::StartFailed("回收未能确认退出".into()));
        assert_eq!(
            session.phase(),
            Phase::Failed(FailureOrigin::Start, Some("回收未能确认退出".into()))
        );
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        assert_eq!(
            session.socks_port(),
            None,
            "失败启动的排队端口必须作废，不能被无关启动发布"
        );
        assert_eq!(session.http_port(), None);
        session.queue_ports(30001, 30002);
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        assert_eq!(session.socks_port(), Some(30001));
        assert_eq!(session.http_port(), Some(30002));
    }
}

#[cfg(test)]
mod stop_ledger_tests {
    use super::*;

    #[test]
    fn allocate_is_monotonic_from_one() {
        let mut ledger = StopLedger::default();
        assert_eq!(ledger.allocate(), 1);
        assert_eq!(ledger.allocate(), 2);
        assert_eq!(ledger.allocate(), 3);
    }

    #[test]
    fn settled_result_is_taken_once() {
        let mut ledger = StopLedger::default();
        let request = ledger.allocate();
        assert_eq!(ledger.take(request), None, "未落定应为 None");
        ledger.settle(request, StopOutcome::Confirmed);
        assert_eq!(ledger.take(request), Some(StopOutcome::Confirmed));
        ledger.settle(request, StopOutcome::Failed("重复".into()));
        assert_eq!(ledger.take(request), None);
    }

    #[test]
    fn late_result_survives_an_earlier_empty_take() {
        let mut ledger = StopLedger::default();
        let request = ledger.allocate();
        assert_eq!(ledger.take(request), None);
        ledger.settle(request, StopOutcome::Failed("迟到".into()));
        assert_eq!(
            ledger.take(request),
            Some(StopOutcome::Failed("迟到".into()))
        );
    }

    #[test]
    fn results_stay_bound_to_their_request() {
        let mut ledger = StopLedger::default();
        let old = ledger.allocate();
        ledger.settle(old, StopOutcome::Confirmed);
        let new = ledger.allocate();
        assert_eq!(ledger.take(new), None, "旧请求的落定不得被当成新请求的确认");
        assert_eq!(ledger.take(old), Some(StopOutcome::Confirmed));
    }

    #[test]
    fn duplicate_and_unknown_results_are_ignored() {
        let mut ledger = StopLedger::default();
        let request = ledger.allocate();
        ledger.settle(request, StopOutcome::Failed("第一次".into()));
        ledger.settle(request, StopOutcome::Confirmed);
        assert_eq!(
            ledger.take(request),
            Some(StopOutcome::Failed("第一次".into()))
        );
        ledger.settle(99, StopOutcome::Confirmed);
        assert_eq!(ledger.take(99), None);
        ledger.settle(0, StopOutcome::Confirmed);
        assert_eq!(ledger.take(0), None);
    }

    #[test]
    fn forget_drops_undelivered_request() {
        let mut ledger = StopLedger::default();
        let request = ledger.allocate();
        ledger.forget(request);
        ledger.settle(request, StopOutcome::Confirmed);
        assert_eq!(ledger.take(request), None);
    }

    #[test]
    fn repeated_consumption_and_abandonment_release_every_slot() {
        let mut ledger = StopLedger::default();
        for _ in 0..100 {
            let pending = ledger.allocate();
            let ready = ledger.allocate();
            let consumed = ledger.allocate();
            ledger.settle(ready, StopOutcome::Confirmed);
            ledger.settle(consumed, StopOutcome::Confirmed);
            ledger.forget(pending);
            ledger.forget(ready);
            assert_eq!(ledger.take(consumed), Some(StopOutcome::Confirmed));
            for request in [pending, ready, consumed] {
                ledger.settle(request, StopOutcome::Confirmed);
            }
            assert!(ledger.requests.is_empty());
        }
    }
}

#[cfg(test)]
mod failure_message_tests {
    use super::start_failure_details;
    use xrz_core::{ExitInfo, ExitKind, WaitReadyError, logs::STDERR_PREFIX};

    fn tail(lines: &[&str]) -> Vec<String> {
        lines
            .iter()
            .map(|line| format!("{STDERR_PREFIX}{line}"))
            .collect()
    }

    fn early_exit(log_tail: Vec<String>) -> WaitReadyError {
        WaitReadyError::ExitedEarly {
            exit: ExitInfo {
                kind: ExitKind::Error(1),
            },
            log_tail,
        }
    }

    #[test]
    fn conclusion_never_carries_raw_kernel_log_lines() {
        let log_tail = tail(&[
            "INFO starting proxy server",
            "Error: Invalid configuration: geosite:missing",
        ]);
        let (message, kept) = start_failure_details(&early_exit(log_tail.clone()));
        assert_eq!(
            message,
            "内核异常退出（代码 1，常见为配置错误或端口被占用）"
        );
        assert!(
            !message.contains("Invalid configuration"),
            "失败行不带英文技术原文：{message}"
        );
        assert_eq!(kept, Some(log_tail), "日志尾仍交给诊断页");
    }

    #[test]
    fn timeout_points_at_configuration_and_ports() {
        let (message, kept) = start_failure_details(&WaitReadyError::Timeout { log_tail: vec![] });
        assert!(message.contains("配置与端口"), "{message}");
        assert_eq!(kept, Some(Vec::new()));
    }

    #[test]
    fn blank_log_tail_keeps_the_conclusion_alone() {
        let (message, _) = start_failure_details(&early_exit(vec![String::new()]));
        assert_eq!(
            message,
            "内核异常退出（代码 1，常见为配置错误或端口被占用）"
        );
    }
}

#[cfg(test)]
mod bind_hint_tests {
    use super::{BIND_HINT, start_failure_details};
    use xrz_core::{ExitInfo, ExitKind, WaitReadyError, logs::STDERR_PREFIX};

    fn tail(lines: &[&str]) -> Vec<String> {
        lines
            .iter()
            .map(|line| format!("{STDERR_PREFIX}{line}"))
            .collect()
    }

    fn early_exit(log_tail: Vec<String>) -> WaitReadyError {
        WaitReadyError::ExitedEarly {
            exit: ExitInfo {
                kind: ExitKind::Error(1),
            },
            log_tail,
        }
    }

    #[test]
    fn bind_failure_appends_the_port_hint() {
        let log_tail = tail(&[
            "INFO [proxy] sniffing enabled",
            "ERROR [proxy] infra: listen tcp 127.0.0.1:10808: bind: address already in use",
        ]);
        let (message, _) = start_failure_details(&early_exit(log_tail.clone()));
        assert!(
            message.contains(BIND_HINT.trim_start_matches("；")),
            "{message}"
        );
        assert!(
            !message.contains("address already in use"),
            "提示只给中文结论：{message}"
        );
        assert!(super::mentions_bind_error(&log_tail));
    }

    #[test]
    fn unrelated_failures_get_no_hint() {
        let log_tail = tail(&["ERROR [proxy] Invalid configuration: geosite:missing"]);
        assert!(!super::mentions_bind_error(&log_tail));
    }

    #[test]
    fn windows_bind_wording_is_recognized() {
        let log_tail = tail(&[
            "ERROR [proxy] infra: Only one usage of each socket address (protocol/network address/port) is normally permitted",
        ]);
        assert!(super::mentions_bind_error(&log_tail));
    }

    #[test]
    fn hint_follows_the_conclusion() {
        let log_tail = tail(&["ERROR [proxy] bind: address already in use"]);
        let (message, _) = start_failure_details(&early_exit(log_tail));
        assert!(
            message.starts_with("内核异常退出"),
            "提示接在结论之后：{message}"
        );
    }
}
