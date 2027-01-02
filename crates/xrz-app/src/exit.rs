use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use nsh_core::time::Instant;

use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::proxy::{ProxyOp, ProxyService, RestoreJob, RestoreOutcome, RestorePoll, RestoreStart};
use crate::session::{KernelSession, StopOutcome};

pub const STOP_CONFIRM_TIMEOUT: Duration = Duration::from_secs(10);

pub const PROXY_RESTORE_TIMEOUT: Duration = Duration::from_secs(10);
const INSTALL_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default)]
pub struct ExitGate(Arc<AtomicU8>);

const EXITING: u8 = 1;
const INSTALLING: u8 = 2;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct InstallGuard<'a>(&'a AtomicU8);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for InstallGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_and(!INSTALLING, Ordering::SeqCst);
    }
}

impl ExitGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin(&self) {
        self.0.fetch_or(EXITING, Ordering::SeqCst);
    }

    pub fn cancel(&self) {
        self.0.fetch_and(!EXITING, Ordering::SeqCst);
    }

    pub fn is_exiting(&self) -> bool {
        self.0.load(Ordering::SeqCst) & EXITING != 0
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn begin_install(&self) -> Result<InstallGuard<'_>, String> {
        self.0
            .compare_exchange(0, INSTALLING, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| InstallGuard(&self.0))
            .map_err(|_| "应用正在退出或内核安装尚未完成，已取消本次安装".to_owned())
    }

    pub(crate) fn installing(&self) -> bool {
        self.0.load(Ordering::SeqCst) & INSTALLING != 0
    }

    pub fn allow_work(&self) -> bool {
        !self.is_exiting()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_opens_and_closes() {
        let gate = ExitGate::new();
        assert!(gate.allow_work());
        gate.begin();
        assert!(gate.is_exiting());
        assert!(!gate.allow_work());
        gate.cancel();
        assert!(!gate.is_exiting());
        assert!(gate.allow_work());
    }

    #[test]
    fn begin_is_idempotent() {
        let gate = ExitGate::new();
        gate.begin();
        gate.begin();
        assert!(gate.is_exiting());
    }

    #[test]
    fn clones_share_state() {
        let gate = ExitGate::new();
        let clone = gate.clone();
        gate.begin();
        assert!(clone.is_exiting(), "克隆体必须看到同一闸门");
        clone.cancel();
        assert!(!gate.is_exiting());
    }

    #[test]
    fn worker_thread_sees_the_closed_gate() {
        let gate = ExitGate::new();
        let worker = gate.clone();
        let handle = std::thread::spawn(move || worker.allow_work());
        assert!(handle.join().expect("worker"), "退出前应放行工作");

        let worker = gate.clone();
        gate.begin();
        let handle = std::thread::spawn(move || worker.allow_work());
        assert!(!handle.join().expect("worker"), "退出中工作线程也必须拒绝");
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernelStep {
    Idle,
    Running { request: u64, deadline: Instant },
    Confirmed,
    Failed { request: u64, reason: String },
    Unknown { request: u64, reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyStep {
    Idle,
    Waiting { op: ProxyOp, timed_out: bool },
    Running { deadline: Instant },
    Unknown { reason: String },
    NotNeeded,
    Restored,
    RestoredMarkerFailed(String),
    MarkerOnly(String),
    NoSnapshot,
    Superseded { marker_error: Option<String> },
    Failed(String),
}

impl ProxyStep {
    pub(crate) fn marker_pending(&self) -> bool {
        matches!(
            self,
            Self::RestoredMarkerFailed(_)
                | Self::MarkerOnly(_)
                | Self::Superseded {
                    marker_error: Some(_)
                }
        )
    }

    fn settle_marker(&mut self, result: Result<(), String>) {
        *self = match (&*self, result) {
            (Self::Superseded { .. }, result) => Self::Superseded {
                marker_error: result.err(),
            },
            (Self::RestoredMarkerFailed(_), Ok(())) => Self::Restored,
            (Self::RestoredMarkerFailed(_), Err(error)) => Self::RestoredMarkerFailed(error),
            (_, Ok(())) => Self::NotNeeded,
            (_, Err(error)) => Self::MarkerOnly(error),
        };
    }

    fn is_settled(&self) -> bool {
        matches!(
            self,
            Self::NotNeeded | Self::Restored | Self::Superseded { marker_error: None }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitAction {
    SendStop,
    RestoreProxy,
    RetryMarker,
    Proceed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitMachine {
    kernel: KernelStep,
    proxy: ProxyStep,
    started: bool,
    install_deadline: Option<Instant>,
    install_timed_out: bool,
}

impl Default for ExitMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl ExitMachine {
    pub fn new() -> Self {
        Self {
            kernel: KernelStep::Idle,
            proxy: ProxyStep::Idle,
            started: false,
            install_deadline: None,
            install_timed_out: false,
        }
    }

    pub fn begin(&mut self, proxy_needed: bool) -> Vec<ExitAction> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        self.kernel = KernelStep::Idle;
        self.proxy = if proxy_needed {
            ProxyStep::Idle
        } else {
            ProxyStep::NotNeeded
        };
        self.next_actions()
    }

    pub fn kernel(&self) -> &KernelStep {
        &self.kernel
    }

    pub fn proxy(&self) -> &ProxyStep {
        &self.proxy
    }

    pub fn next_actions(&self) -> Vec<ExitAction> {
        if !self.started {
            return Vec::new();
        }
        if self.can_proceed() {
            return vec![ExitAction::Proceed];
        }
        let mut actions = Vec::new();
        if self.kernel == KernelStep::Idle {
            actions.push(ExitAction::SendStop);
        }
        if self.proxy == ProxyStep::Idle {
            actions.push(ExitAction::RestoreProxy);
        }
        actions
    }

    pub fn on_stop_sent(&mut self, request: u64, now: Instant) {
        if self.kernel == KernelStep::Idle {
            self.kernel = KernelStep::Running {
                request,
                deadline: now + STOP_CONFIRM_TIMEOUT,
            };
        }
    }

    pub fn on_stop_send_failed(&mut self, reason: String) {
        if self.kernel == KernelStep::Idle {
            self.kernel = KernelStep::Failed { request: 0, reason };
        }
    }

    pub fn on_stop_result(&mut self, request: u64, outcome: &StopOutcome) -> bool {
        if self.pending_request() != Some(request) {
            return false;
        }
        self.kernel = match outcome {
            StopOutcome::Confirmed => KernelStep::Confirmed,
            StopOutcome::Failed(reason) => KernelStep::Failed {
                request,
                reason: reason.clone(),
            },
        };
        true
    }

    pub fn on_timeout(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if !self.install_timed_out
            && self
                .install_deadline
                .is_some_and(|deadline| now >= deadline)
        {
            self.install_timed_out = true;
            changed = true;
        }
        if let KernelStep::Running { request, deadline } = self.kernel
            && now >= deadline
        {
            self.kernel = KernelStep::Unknown {
                request,
                reason: format!(
                    "等待停止确认超时（{} 秒）；仍在接收迟到结果",
                    STOP_CONFIRM_TIMEOUT.as_secs()
                ),
            };
            changed = true;
        }
        if let ProxyStep::Running { deadline } = self.proxy
            && now >= deadline
        {
            self.proxy = ProxyStep::Unknown {
                reason: format!(
                    "等待恢复结果超时（{} 秒）；仍在接收迟到结果",
                    PROXY_RESTORE_TIMEOUT.as_secs()
                ),
            };
            changed = true;
        }
        changed
    }

    fn observe_pending(
        &mut self,
        pending: Option<ProxyOp>,
        timed_out: bool,
        completed: Option<RestoreOutcome>,
    ) {
        let ProxyStep::Waiting {
            op,
            timed_out: false,
        } = self.proxy
        else {
            return;
        };
        if let Some(op) = pending {
            self.proxy = ProxyStep::Waiting { op, timed_out };
        } else if matches!(op, ProxyOp::TurningOff | ProxyOp::RestoringAuto) {
            match completed {
                Some(outcome) => self.settle_restore(&outcome),
                None => {
                    self.proxy =
                        ProxyStep::Failed("未收到还原结果，请核对系统代理设置后重试".into())
                }
            }
        } else {
            self.proxy = ProxyStep::Idle;
        }
    }

    pub fn on_proxy_started(&mut self, now: Instant) {
        if self.proxy == ProxyStep::Idle {
            self.proxy = ProxyStep::Running {
                deadline: now + PROXY_RESTORE_TIMEOUT,
            };
        }
    }

    fn resume_proxy_job(&mut self, started: Instant, now: Instant) {
        self.on_proxy_started(started);
        self.on_timeout(now);
    }

    pub fn on_proxy_outcome(&mut self, outcome: &RestoreOutcome) {
        if matches!(self.proxy, ProxyStep::Idle | ProxyStep::Waiting { .. }) {
            return;
        }
        self.settle_restore(outcome);
    }

    fn settle_restore(&mut self, outcome: &RestoreOutcome) {
        self.proxy = match outcome {
            RestoreOutcome::NotNeeded | RestoreOutcome::Unchanged { marker_error: None } => {
                ProxyStep::NotNeeded
            }
            RestoreOutcome::Unchanged {
                marker_error: Some(error),
            } => ProxyStep::MarkerOnly(format!("状态标记保存失败：{error}")),
            RestoreOutcome::Restored => ProxyStep::Restored,
            RestoreOutcome::MarkerFailed(reason) => ProxyStep::RestoredMarkerFailed(reason.clone()),
            RestoreOutcome::Superseded { marker_error } => ProxyStep::Superseded {
                marker_error: marker_error.clone(),
            },
            RestoreOutcome::NoSnapshot => ProxyStep::NoSnapshot,
            RestoreOutcome::Failed(reason) => ProxyStep::Failed(reason.clone()),
        };
    }

    pub fn pending_request(&self) -> Option<u64> {
        match &self.kernel {
            KernelStep::Running { request, .. } | KernelStep::Unknown { request, .. } => {
                Some(*request)
            }
            _ => None,
        }
    }

    pub fn retry(&mut self) -> Vec<ExitAction> {
        let marker_failed = self.proxy.marker_pending();
        if matches!(
            self.kernel,
            KernelStep::Failed { .. } | KernelStep::Unknown { .. }
        ) {
            self.kernel = KernelStep::Idle;
        }
        if matches!(
            self.proxy,
            ProxyStep::Failed(_)
                | ProxyStep::Waiting {
                    timed_out: true,
                    ..
                }
        ) {
            self.proxy = ProxyStep::Idle;
        }
        let mut actions = self.next_actions();
        if matches!(self.proxy, ProxyStep::Unknown { .. }) {
            actions.push(ExitAction::RestoreProxy);
        } else if marker_failed {
            actions.push(ExitAction::RetryMarker);
        }
        actions
    }

    pub fn can_proceed(&self) -> bool {
        self.started
            && !self.installing()
            && self.kernel == KernelStep::Confirmed
            && self.proxy.is_settled()
    }

    pub(crate) fn installing(&self) -> bool {
        self.install_deadline.is_some()
    }

    pub(crate) fn install_timed_out(&self) -> bool {
        self.install_timed_out
    }

    fn observe_install(&mut self, gate: &ExitGate) {
        if gate.installing() {
            self.install_deadline
                .get_or_insert_with(|| Instant::now() + INSTALL_WAIT_TIMEOUT);
        } else {
            self.install_deadline = None;
            self.install_timed_out = false;
        }
    }

    pub fn needs_attention(&self) -> bool {
        self.started && !self.can_proceed()
    }

    pub fn retryable(&self) -> bool {
        matches!(
            self.kernel,
            KernelStep::Failed { .. } | KernelStep::Unknown { .. }
        ) || matches!(
            self.proxy,
            ProxyStep::Failed(_)
                | ProxyStep::Unknown { .. }
                | ProxyStep::Waiting {
                    timed_out: true,
                    ..
                }
        ) || self.proxy.marker_pending()
    }

    pub fn force_available(&self) -> bool {
        self.needs_attention()
            && (self.install_timed_out
                || self.retryable()
                || matches!(self.proxy, ProxyStep::NoSnapshot))
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    #[cfg(test)]
    pub(crate) fn seeded(kernel: KernelStep, proxy: ProxyStep) -> Self {
        Self {
            kernel,
            proxy,
            started: true,
            ..Self::new()
        }
    }
}

#[cfg(test)]
mod machine_tests {
    use super::*;

    fn began(proxy_needed: bool) -> ExitMachine {
        let mut machine = ExitMachine::new();
        machine.begin(proxy_needed);
        machine
    }

    #[test]
    fn begin_sends_stop_and_starts_proxy_once() {
        let mut machine = ExitMachine::new();
        assert_eq!(
            machine.begin(true),
            vec![ExitAction::SendStop, ExitAction::RestoreProxy]
        );
        assert!(machine.begin(true).is_empty(), "重复请求不新建流程");
        assert!(machine.needs_attention());
        assert!(!machine.can_proceed());
    }

    #[test]
    fn proxy_not_needed_lets_kernel_alone_decide() {
        let mut machine = ExitMachine::new();
        machine.begin(false);
        assert_eq!(machine.proxy(), &ProxyStep::NotNeeded);
        machine.on_stop_sent(1, Instant::now());
        assert!(machine.on_stop_result(1, &StopOutcome::Confirmed));
        assert_eq!(machine.next_actions(), vec![ExitAction::Proceed]);
        assert!(machine.can_proceed());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn exit_waits_for_the_file_worker_even_after_stop_confirmation() {
        let gate = ExitGate::new();
        let worker = gate.clone();
        let guard = worker.begin_install().unwrap();
        gate.begin();
        let mut machine = began(false);
        machine.observe_install(&gate);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Confirmed);
        assert!(machine.next_actions().is_empty());
        assert!(!machine.force_available());
        assert!(machine.on_timeout(Instant::now() + INSTALL_WAIT_TIMEOUT));
        assert!(machine.force_available());
        assert!(!machine.retryable());
        assert!(!machine.can_proceed());
        gate.cancel();
        assert!(gate.installing());
        assert!(gate.begin_install().is_err());
        gate.begin();
        drop(guard);
        assert!(gate.begin_install().is_err());
        machine.observe_install(&gate);
        assert!(!machine.force_available());
        assert_eq!(machine.next_actions(), [ExitAction::Proceed]);
    }

    #[test]
    fn stop_failure_blocks_exit_and_retry_only_resends_stop() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::Restored);
        assert!(machine.on_stop_result(1, &StopOutcome::Failed("注入".into())));
        assert!(!machine.can_proceed());
        assert!(machine.retryable());
        assert_eq!(machine.retry(), vec![ExitAction::SendStop]);
        assert_eq!(machine.proxy(), &ProxyStep::Restored);
    }

    #[test]
    fn timeout_is_unknown_and_late_confirmation_settles() {
        let mut machine = began(true);
        let started = Instant::now();
        machine.on_stop_sent(7, started);
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::Restored);
        let later = started + STOP_CONFIRM_TIMEOUT;
        assert!(machine.on_timeout(later));
        assert!(matches!(
            machine.kernel(),
            KernelStep::Unknown { request: 7, .. }
        ));
        assert!(!machine.can_proceed(), "超时不得当作已停止");
        assert!(machine.next_actions().is_empty(), "不发重复停止");
        assert_eq!(machine.pending_request(), Some(7));
        assert!(machine.on_stop_result(7, &StopOutcome::Confirmed));
        assert_eq!(machine.next_actions(), vec![ExitAction::Proceed]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cancel_and_timeout_retry_retire_only_the_replaced_stop() {
        use crate::session::KernelEvent;

        let runtime = nsh_core::element::reactive::Runtime::default();
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let session = KernelSession::start();
            let flow = ExitFlow::new();
            let confirm = |request| {
                session.apply(KernelEvent::StopResult {
                    request,
                    outcome: StopOutcome::Confirmed,
                });
            };
            let start = Instant::now();
            let mut machine = began(false);
            let old = session.request_stop().unwrap();
            machine.on_stop_sent(old, start);
            assert!(machine.on_timeout(start + STOP_CONFIRM_TIMEOUT));
            flow.machine.set(machine.clone());
            assert_eq!(machine.retry(), vec![ExitAction::SendStop]);
            flow.replace_cleanup(&session, machine);

            let current = session.request_stop().unwrap();
            let mut machine = flow.machine();
            machine.on_stop_sent(current, start);
            machine.proxy = ProxyStep::Failed("代理".into());
            flow.machine.set(machine.clone());
            confirm(old);
            assert_eq!(session.take_stop_result(old), None);
            assert_eq!(machine.retry(), vec![ExitAction::RestoreProxy]);
            flow.replace_cleanup(&session, machine);
            confirm(current);
            assert_eq!(
                session.take_stop_result(current),
                Some(StopOutcome::Confirmed)
            );

            let cancelled = session.request_stop().unwrap();
            let mut machine = began(false);
            machine.on_stop_sent(cancelled, start);
            flow.machine.set(machine);
            confirm(cancelled);
            flow.replace_cleanup(&session, ExitMachine::new());
            assert_eq!(session.take_stop_result(cancelled), None);
            confirm(cancelled);
            assert_eq!(session.take_stop_result(cancelled), None);
        });
    }

    #[test]
    fn stale_results_are_ignored_after_retry() {
        let mut machine = began(false);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Failed("第一次".into()));
        assert_eq!(machine.retry(), vec![ExitAction::SendStop]);
        machine.on_stop_sent(2, Instant::now());
        assert!(
            !machine.on_stop_result(1, &StopOutcome::Confirmed),
            "旧请求的结果不得让新请求成功"
        );
        assert!(!machine.can_proceed());
        assert!(machine.on_stop_result(2, &StopOutcome::Confirmed));
        assert!(machine.can_proceed());
    }

    #[test]
    fn send_failure_is_not_a_confirmation() {
        let mut machine = began(false);
        machine.on_stop_send_failed("命令通道已断开".into());
        assert!(matches!(
            machine.kernel(),
            KernelStep::Failed { request: 0, .. }
        ));
        assert!(!machine.can_proceed());
        assert!(machine.retryable());
        assert_eq!(machine.retry(), vec![ExitAction::SendStop]);
    }

    #[test]
    fn proxy_failure_retries_only_the_proxy() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Confirmed);
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::Failed("注入".into()));
        assert!(!machine.can_proceed());
        assert_eq!(machine.retry(), vec![ExitAction::RestoreProxy]);
        assert_eq!(machine.kernel(), &KernelStep::Confirmed);
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::Restored);
        assert!(machine.can_proceed());
    }

    #[test]
    fn marker_retry_preserves_third_party_ownership() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Confirmed);
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::Superseded {
            marker_error: Some("磁盘满".into()),
        });
        assert!(machine.retryable());
        assert_eq!(machine.retry(), vec![ExitAction::RetryMarker]);
        machine.proxy.settle_marker(Ok(()));
        assert_eq!(
            machine.proxy(),
            &ProxyStep::Superseded { marker_error: None }
        );
    }

    #[test]
    fn marker_failure_is_retryable_and_only_rewrites_marker() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Confirmed);
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::MarkerFailed("注入".into()));
        assert!(!machine.can_proceed(), "标记未保存时不得自动退出");
        assert!(machine.needs_attention());
        assert!(machine.retryable());
        assert!(machine.force_available());
        assert_eq!(
            machine.proxy(),
            &ProxyStep::RestoredMarkerFailed("注入".into())
        );
        assert_eq!(
            machine.retry(),
            vec![ExitAction::RetryMarker],
            "重试只重写标记，不重复系统写入"
        );
        machine.on_proxy_outcome(&RestoreOutcome::Restored);
        assert!(machine.can_proceed());
    }

    #[test]
    fn no_snapshot_requires_manual_handling() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Confirmed);
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::NoSnapshot);
        assert!(!machine.can_proceed(), "无快照不得当作可确认成功");
        assert!(machine.needs_attention());
        assert!(!machine.retryable(), "没有可自动重试的系统写入");
        assert!(machine.force_available(), "必须提供知情后的退出路径");
        assert!(machine.next_actions().is_empty(), "不得自动 clear");
        assert_eq!(machine.proxy(), &ProxyStep::NoSnapshot);
    }

    #[test]
    fn pending_proxy_timeout_requires_retry_even_after_late_completion() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Confirmed);
        let op = ProxyOp::Checking;
        machine.proxy = ProxyStep::Waiting {
            op,
            timed_out: false,
        };
        assert!(machine.next_actions().is_empty());
        assert!(!machine.retryable());
        assert!(!machine.force_available());
        machine.on_proxy_outcome(&RestoreOutcome::Restored);
        assert_eq!(
            machine.proxy(),
            &ProxyStep::Waiting {
                op,
                timed_out: false
            }
        );

        machine.observe_pending(Some(op), true, None);
        assert!(machine.retryable());
        assert!(machine.force_available());
        assert!(!machine.can_proceed());
        assert!(machine.next_actions().is_empty());
        assert_eq!(machine.retry(), vec![ExitAction::RestoreProxy]);
        machine.proxy = ProxyStep::Waiting {
            op,
            timed_out: true,
        };
        machine.observe_pending(None, false, None);
        assert_eq!(
            machine.proxy(),
            &ProxyStep::Waiting {
                op,
                timed_out: true
            }
        );
        assert!(machine.next_actions().is_empty());
        assert_eq!(machine.retry(), vec![ExitAction::RestoreProxy]);
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::NotNeeded);
        assert!(machine.can_proceed());
    }

    #[test]
    fn proxy_job_timeout_is_unknown_but_force_unlocks() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Confirmed);
        let started = Instant::now();
        machine.on_proxy_started(started);
        assert!(!machine.on_timeout(started));
        assert!(matches!(machine.proxy(), ProxyStep::Running { .. }));
        assert!(!machine.force_available(), "进行中不得跳过等待");

        let after = started + PROXY_RESTORE_TIMEOUT;
        assert!(machine.on_timeout(after));
        assert!(matches!(machine.proxy(), ProxyStep::Unknown { .. }));
        assert!(!machine.can_proceed(), "未知不得当作已还原");
        assert!(machine.retryable());
        assert!(machine.force_available(), "卡死的恢复必须留知情退出");
        assert_eq!(machine.retry(), vec![ExitAction::RestoreProxy]);
        machine.resume_proxy_job(started, after);
        assert!(matches!(machine.proxy(), ProxyStep::Unknown { .. }));
        assert!(machine.force_available());
        machine.on_proxy_outcome(&RestoreOutcome::Restored);
        assert!(machine.can_proceed());
    }

    #[test]
    fn re_exit_uses_the_original_restore_deadline() {
        let started = Instant::now();
        let deadline = started + PROXY_RESTORE_TIMEOUT;
        let mut machine = began(true);
        machine.resume_proxy_job(started, started + Duration::from_secs(9));
        assert_eq!(machine.proxy(), &ProxyStep::Running { deadline });
        machine.reset();
        machine.begin(true);
        machine.resume_proxy_job(started, deadline);
        assert!(matches!(machine.proxy(), ProxyStep::Unknown { .. }));
        assert!(machine.force_available());
        machine.on_proxy_outcome(&RestoreOutcome::Failed("迟到失败".into()));
        assert_eq!(
            machine.retry(),
            vec![ExitAction::SendStop, ExitAction::RestoreProxy]
        );
        assert_eq!(machine.proxy(), &ProxyStep::Idle);
    }

    #[test]
    fn retry_covers_kernel_and_marker_failure_together() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_stop_result(1, &StopOutcome::Failed("内核".into()));
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::MarkerFailed("标记".into()));
        assert_eq!(
            machine.retry(),
            vec![ExitAction::SendStop, ExitAction::RetryMarker]
        );
        machine.on_stop_sent(2, Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::Restored);
        assert!(!machine.can_proceed(), "内核未确认时不得退出");
        machine.on_stop_result(2, &StopOutcome::Confirmed);
        assert!(machine.can_proceed());
    }

    #[test]
    fn both_failed_retries_only_incomplete_items() {
        let mut machine = began(true);
        machine.on_stop_sent(1, Instant::now());
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::Failed("代理".into()));
        machine.on_stop_result(1, &StopOutcome::Failed("内核".into()));
        assert_eq!(
            machine.retry(),
            vec![ExitAction::SendStop, ExitAction::RestoreProxy]
        );
        machine.on_stop_sent(2, Instant::now());
        machine.on_proxy_started(Instant::now());
        machine.on_proxy_outcome(&RestoreOutcome::Restored);
        assert!(!machine.can_proceed(), "内核未确认时不得因代理成功而退出");
        machine.on_stop_result(2, &StopOutcome::Confirmed);
        assert!(machine.can_proceed());
    }

    #[test]
    fn idle_machine_does_nothing_and_reset_clears() {
        let mut machine = ExitMachine::new();
        assert!(machine.next_actions().is_empty());
        assert!(!machine.can_proceed());
        machine.begin(true);
        machine.on_stop_sent(1, Instant::now());
        machine.reset();
        assert_eq!(machine, ExitMachine::new());
    }
}

#[derive(Clone)]
pub struct ExitFlow {
    open: Signal<bool>,
    machine: Signal<ExitMachine>,
    confirm_force: Signal<bool>,
    proxy_job: Stored<Option<RestoreJob>>,
    busy: Stored<Option<Rc<dyn Fn() -> bool>>>,
    drafts: Stored<Option<Rc<dyn Fn() -> String>>>,
    prompting: Stored<bool>,
    executed: Stored<bool>,
    executor: Rc<dyn Fn()>,
}

impl ExitFlow {
    pub fn new() -> Self {
        Self::with_executor(Rc::new(|| {
            #[cfg(not(target_arch = "wasm32"))]
            nsh_core::element::desktop::quit();
        }))
    }

    pub fn with_executor(executor: Rc<dyn Fn()>) -> Self {
        Self {
            open: signal(false),
            machine: signal(ExitMachine::new()),
            confirm_force: signal(false),
            proxy_job: stored(None),
            busy: stored(None),
            drafts: stored(None),
            prompting: stored(false),
            executed: stored(false),
            executor,
        }
    }

    pub fn watch_drafts(&self, probe: Rc<dyn Fn() -> String>) {
        self.drafts.replace(Some(probe));
    }

    pub fn watch_busy(&self, probe: Rc<dyn Fn() -> bool>) {
        self.busy.replace(Some(probe));
    }

    pub fn busy(&self) -> bool {
        self.busy
            .with(|probe| probe.as_ref().is_some_and(|probe| probe()))
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    pub fn request_in_progress(&self) -> bool {
        self.open.get() || self.prompting.get() || self.executed.get()
    }

    pub fn open_signal(&self) -> Signal<bool> {
        self.open
    }

    pub fn machine(&self) -> ExitMachine {
        self.machine.get()
    }

    pub fn confirming_force(&self) -> bool {
        self.confirm_force.get()
    }

    pub fn begin(&self, session: &KernelSession, proxy: &ProxyService, data: &DataStore) {
        if self.request_in_progress() {
            if Self::save_pending(data) {
                nsh_core::element::desktop::cancel_quit_request();
            }
            return;
        }
        if self.defer_exit_for_save(data) {
            return;
        }
        let scopes = self
            .drafts
            .with(|probe| probe.as_ref().map(|probe| probe()).unwrap_or_default());
        if scopes.is_empty() {
            self.begin_cleanup(session, proxy, data);
            return;
        }
        self.prompting.replace(true);
        let (flow, session, proxy, data) =
            (self.clone(), session.clone(), proxy.clone(), data.clone());
        spawn(async move {
            let answer = nsh_base::alert_dialog()
                .title("放弃未保存的更改并退出？")
                .description(format!("{scopes}尚未保存。退出应用后无法恢复这些编辑。"))
                .cancel("cancel", "返回编辑")
                .destructive("discard", "放弃并退出")
                .show()
                .await;
            flow.prompting.replace(false);
            if matches!(answer, Ok(result) if result.action.as_deref() == Some("discard")) {
                flow.begin_cleanup(&session, &proxy, &data);
            } else {
                nsh_core::element::desktop::cancel_quit_request();
            }
        });
    }

    fn begin_cleanup(&self, session: &KernelSession, proxy: &ProxyService, data: &DataStore) {
        if self.defer_exit_for_save(data) {
            return;
        }
        session.begin_exit();
        self.confirm_force.set(false);
        let sysproxy = &data.settings().sysproxy;
        let proxy_needed = proxy.active()
            || proxy.state_blocked()
            || sysproxy.enabled
            || sysproxy.pending
            || proxy.pending().is_some();
        let mut machine = ExitMachine::new();
        machine.observe_install(&session.exit_gate());
        let actions = machine.begin(proxy_needed);
        self.machine.set(machine);
        self.open.set(true);
        self.perform(actions, session, proxy, data);
    }

    fn save_pending(data: &DataStore) -> bool {
        data.node_save_pending() || data.preference_save_pending()
    }

    fn defer_exit_for_save(&self, data: &DataStore) -> bool {
        if data.node_save_pending() {
            self.notice_node_saving();
            return true;
        }
        if data.preference_save_pending() {
            self.notice_saving("偏好正在保存", "请等待偏好保存完成后再退出。");
            return true;
        }
        false
    }

    fn notice_node_saving(&self) {
        self.notice_saving("节点正在保存", "请等待保存完成或取消保存后再退出。");
    }

    fn notice_saving(&self, title: &'static str, description: &'static str) {
        nsh_core::element::desktop::cancel_quit_request();
        let prompting = self.prompting;
        prompting.replace(true);
        spawn(async move {
            let _ = nsh_base::alert_dialog()
                .title(title)
                .description(description)
                .cancel("ok", "知道了")
                .show()
                .await;
            prompting.replace(false);
        });
    }

    pub fn pump(&self, session: &KernelSession, proxy: &ProxyService, data: &DataStore) {
        let open = self.open.get();
        if open {
            let mut machine = self.machine.get();
            machine.observe_install(&session.exit_gate());
            if let Some(request) = machine.pending_request()
                && let Some(outcome) = session.take_stop_result(request)
            {
                machine.on_stop_result(request, &outcome);
            }
            machine.on_timeout(Instant::now());
            machine.observe_pending(
                proxy.pending(),
                proxy.timed_out(),
                proxy.take_completed_restore(),
            );
            self.machine.set(machine);
        }
        self.poll_proxy_job(proxy, data, open);
        if open {
            self.perform(self.machine.get().next_actions(), session, proxy, data);
        }
    }

    pub fn retry(&self, session: &KernelSession, proxy: &ProxyService, data: &DataStore) {
        if !self.open.get() {
            return;
        }
        let mut machine = self.machine.get();
        let actions = machine.retry();
        self.replace_cleanup(session, machine);
        self.perform(actions, session, proxy, data);
    }

    fn replace_cleanup(&self, session: &KernelSession, machine: ExitMachine) {
        if let Some(request) = self.machine.with(ExitMachine::pending_request)
            && machine.pending_request() != Some(request)
        {
            session.forget_stop(request);
        }
        self.machine.set(machine);
        self.confirm_force.set(false);
    }

    pub fn cancel(&self, session: &KernelSession) {
        if !self.open.get() {
            return;
        }
        session.cancel_exit();
        nsh_core::element::desktop::cancel_quit_request();
        self.open.set(false);
        self.replace_cleanup(session, ExitMachine::new());
    }

    pub fn ask_force(&self) {
        if self.open.get() {
            self.confirm_force.set(true);
        }
    }

    pub fn cancel_force(&self) {
        self.confirm_force.set(false);
    }

    pub fn force_exit(&self) {
        if !self.open.get() || !self.confirm_force.get() {
            return;
        }
        self.emit_exit();
    }

    fn perform(
        &self,
        actions: Vec<ExitAction>,
        session: &KernelSession,
        proxy: &ProxyService,
        data: &DataStore,
    ) {
        for action in actions {
            match action {
                ExitAction::SendStop => {
                    let mut machine = self.machine.get();
                    match session.request_stop() {
                        Some(request) => machine.on_stop_sent(request, Instant::now()),
                        None => machine.on_stop_send_failed(
                            "无法向宿主发送停止请求（命令通道已断开）".to_owned(),
                        ),
                    }
                    self.machine.set(machine);
                }
                ExitAction::RestoreProxy => {
                    let mut machine = self.machine.get();
                    if let Some(op) = proxy.pending() {
                        machine.proxy = ProxyStep::Waiting {
                            op,
                            timed_out: proxy.timed_out(),
                        };
                        self.machine.set(machine);
                        continue;
                    }
                    if let Some(started) = self
                        .proxy_job
                        .with(|slot| slot.as_ref().map(|job| job.started))
                    {
                        machine.resume_proxy_job(started, Instant::now());
                    } else {
                        machine.proxy = ProxyStep::Idle;
                        machine.on_proxy_started(Instant::now());
                        match proxy.start_exit_restore(data) {
                            RestoreStart::Running(job) => {
                                self.proxy_job.replace(Some(job));
                            }
                            RestoreStart::MarkerOnly => {
                                if let Some(outcome) = proxy.pending_restore_marker() {
                                    machine.on_proxy_outcome(&outcome);
                                } else {
                                    machine.proxy =
                                        ProxyStep::MarkerOnly("请重试保存状态标记".to_owned());
                                }
                            }
                            RestoreStart::NotNeeded => {
                                machine.on_proxy_outcome(&RestoreOutcome::NotNeeded);
                            }
                            RestoreStart::NoSnapshot => {
                                machine.on_proxy_outcome(&RestoreOutcome::NoSnapshot);
                            }
                        }
                    }
                    self.machine.set(machine);
                }
                ExitAction::RetryMarker => {
                    let mut machine = self.machine.get();
                    machine.proxy.settle_marker(proxy.retry_marker(data));
                    self.machine.set(machine);
                }
                ExitAction::Proceed => {
                    self.emit_exit();
                }
            }
        }
        if self.machine.get().can_proceed() {
            self.emit_exit();
        }
    }

    fn poll_proxy_job(&self, proxy: &ProxyService, data: &DataStore, apply_to_machine: bool) {
        let polled = self
            .proxy_job
            .with(|slot| slot.as_ref().map(RestoreJob::poll));
        let result = match polled {
            None | Some(RestorePoll::Pending) => return,
            Some(RestorePoll::Done(result)) => result,
        };
        self.proxy_job.replace(None);
        let outcome = proxy.finish_restore(data, result);
        if apply_to_machine {
            let mut machine = self.machine.get();
            machine.on_proxy_outcome(&outcome);
            self.machine.set(machine);
        }
    }

    fn emit_exit(&self) {
        if self.executed.replace(true) {
            return;
        }
        (self.executor)();
    }
}

impl Default for ExitFlow {
    fn default() -> Self {
        Self::new()
    }
}
