use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::Duration;

use nsh_core::prelude::*;
use nsh_core::time::Instant;
use xrz_model::SysProxyPrefs;
use xrz_sysproxy::{
    ProxyConfig, ProxyConflict, ProxySnapshot, SysProxy, conflict_reason, platform_backend,
};

use crate::data::DataStore;
use crate::session::{KernelSession, Phase};
use crate::ui::Toasts;

pub(crate) const TOGGLE_TIMEOUT: Duration = Duration::from_secs(10);

const CONFLICT_HINT: &str =
    "系统已启用 PAC 或自动发现，本应用不会覆盖；请先在系统设置关闭或使用本地端口";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyOp {
    Checking,
    TurningOn,
    TurningOff,
    RestoringAuto,
    UpdatingPrefs,
    ClearingLeftover,
    ClearingWithoutSnapshot,
}

impl ProxyOp {
    pub fn hint(self) -> &'static str {
        #[cfg(target_os = "macos")]
        let hint = match self {
            Self::Checking => "正在核对系统代理…",
            Self::TurningOn => "正在开启…（系统可能弹出授权）",
            Self::TurningOff => "正在关闭…（系统可能弹出授权）",
            Self::RestoringAuto => "正在还原…（系统可能弹出授权）",
            Self::UpdatingPrefs => "正在更新代理设置…（系统可能弹出授权）",
            Self::ClearingLeftover => "正在关闭残留代理…（系统可能弹出授权）",
            Self::ClearingWithoutSnapshot => "正在关闭系统代理…（系统可能弹出授权）",
        };
        #[cfg(not(target_os = "macos"))]
        let hint = match self {
            Self::Checking => "正在核对系统代理…",
            Self::TurningOn => "正在开启…",
            Self::TurningOff => "正在关闭…",
            Self::RestoringAuto => "正在还原…",
            Self::UpdatingPrefs => "正在更新代理设置…",
            Self::ClearingLeftover => "正在关闭残留代理…",
            Self::ClearingWithoutSnapshot => "正在关闭系统代理…",
        };
        hint
    }

    fn timeout_title(self) -> &'static str {
        match self {
            Self::Checking => "系统代理核对超时（10 秒无响应）",
            Self::TurningOn => "系统代理开启超时（10 秒无响应）",
            Self::TurningOff => "系统代理还原超时（10 秒无响应）",
            Self::RestoringAuto => "系统代理自动还原超时（10 秒无响应）",
            Self::UpdatingPrefs => "系统代理设置更新超时（10 秒无响应）",
            Self::ClearingLeftover => "关闭残留代理超时（10 秒无响应）",
            Self::ClearingWithoutSnapshot => "关闭系统代理超时（10 秒无响应）",
        }
    }

    fn disconnected_title(self) -> &'static str {
        match self {
            Self::Checking => "系统代理核对失败",
            Self::TurningOn => "系统代理开启失败",
            Self::TurningOff => "系统代理还原失败（可重试）",
            Self::RestoringAuto => "系统代理自动还原失败",
            Self::UpdatingPrefs => "系统代理设置更新失败",
            Self::ClearingLeftover => "关闭残留代理失败（可重试）",
            Self::ClearingWithoutSnapshot => "关闭系统代理失败（可重试）",
        }
    }
}

#[derive(Debug)]
enum PreferenceFailure {
    Unchanged,
    OwnershipCheck,
    RollbackFailed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ObservedState {
    snapshot: ProxySnapshot,
    conflicts: Vec<ProxyConflict>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProxyInspection {
    Disabled,
    Owned,
    Original,
    Changed,
    Conflicted(Vec<ProxyConflict>),
    Unreadable(String),
}

impl ProxyInspection {
    pub fn label(&self) -> String {
        match self {
            Self::Disabled => "系统代理已关闭".to_owned(),
            Self::Owned => "系统配置仍与本应用写入一致".to_owned(),
            Self::Original => "系统配置与接管前记录一致".to_owned(),
            Self::Changed => "系统配置已变化，可能由其他程序接管".to_owned(),
            Self::Conflicted(conflicts) => format!(
                "系统已启用 {}，本应用不会覆盖",
                xrz_sysproxy::conflict_labels(conflicts)
            ),
            Self::Unreadable(error) => format!("无法读取系统代理：{error}"),
        }
    }

    fn failure_suffix(&self) -> String {
        format!("；回读：{}", self.label())
    }
}

fn aggregate_hint_for(
    conflicts: &[ProxyConflict],
    readonly_checking: bool,
    readonly_result: Option<&ProxyInspection>,
    network_changed: bool,
) -> Option<String> {
    if !conflicts.is_empty() {
        return Some(format!(
            "检测到系统已启用 {}；本应用不会改写或关闭，请在系统设置中处理后重新核对，或使用本地端口。",
            xrz_sysproxy::conflict_labels(conflicts)
        ));
    }
    if readonly_checking {
        return Some(
            if network_changed {
                "网络已变化 · 正在只读核对…"
            } else {
                "正在只读核对系统代理…"
            }
            .to_owned(),
        );
    }
    if let Some(result) = readonly_result
        && !matches!(result, ProxyInspection::Owned)
    {
        return Some(format!(
            "只读核对未确认本次接管：{}；请核对系统设置后再操作。",
            result.label()
        ));
    }
    if network_changed {
        return Some("网络已变化 · 接管待确认".to_owned());
    }
    None
}

fn read_state(backend: &dyn SysProxy) -> Result<ObservedState, String> {
    let snapshot = backend.snapshot().map_err(|error| error.to_string())?;
    let mut conflicts = snapshot.conflicts();
    for conflict in backend.conflicts().map_err(|error| error.to_string())? {
        if !conflicts.contains(&conflict) {
            conflicts.push(conflict);
        }
    }
    conflicts.sort();
    conflicts.dedup();
    Ok(ObservedState {
        snapshot,
        conflicts,
    })
}

#[derive(Debug)]
enum JobOutcome {
    Checked(Result<ObservedState, String>),
    OnApplied {
        snapshot: ProxySnapshot,
        applied: Option<ProxySnapshot>,
        config: ProxyConfig,
    },
    OnFailedBeforeApply {
        error: String,
        readback: Result<ObservedState, String>,
    },
    OnFailedRolledBack {
        error: String,
        snapshot: ProxySnapshot,
        readback: Result<ObservedState, String>,
    },
    OnFailedDirty {
        error: String,
        snapshot: ProxySnapshot,
        rollback_error: String,
        readback: Result<ObservedState, String>,
    },
    Restored {
        auto: bool,
        receipt: RestoreReceipt,
    },
    PrefsApplied {
        applied: Option<ProxySnapshot>,
    },
    PrefsFailed {
        reason: PreferenceFailure,
        detail: String,
        previous: SysProxyPrefs,
        readback: Result<ObservedState, String>,
    },
    LeftoverCleared {
        result: Result<(), String>,
        readback: Result<ObservedState, String>,
    },
    OffCleared {
        result: Result<(), String>,
        readback: Result<ObservedState, String>,
    },
}

fn turn_on_outcome(
    backend: &dyn SysProxy,
    snapshot: ProxySnapshot,
    config: ProxyConfig,
) -> JobOutcome {
    match backend.apply(&config) {
        Ok(()) => match backend.applied_snapshot(&config) {
            Ok(applied) => JobOutcome::OnApplied {
                snapshot,
                applied: Some(applied),
                config,
            },
            Err(error) => {
                let readback = read_state(backend);
                JobOutcome::OnFailedDirty {
                    error: format!("系统代理已写入但回读核对失败：{error}"),
                    snapshot,
                    rollback_error: "未自动写回原设置，请核对系统设置".to_owned(),
                    readback,
                }
            }
        },
        Err(error) => {
            let readback = read_state(backend);
            let unchanged = matches!(
                &readback,
                Ok(observed) if observed.snapshot == snapshot
            );
            if unchanged {
                JobOutcome::OnFailedRolledBack {
                    error: error.to_string(),
                    snapshot,
                    readback,
                }
            } else {
                JobOutcome::OnFailedDirty {
                    error: error.to_string(),
                    snapshot,
                    rollback_error: "系统配置与写入前不一致或读取失败，未自动写回原设置".to_owned(),
                    readback,
                }
            }
        }
    }
}

fn update_prefs_outcome(
    backend: &dyn SysProxy,
    expected: Option<&ProxySnapshot>,
    previous: SysProxyPrefs,
    next_config: ProxyConfig,
) -> JobOutcome {
    if let Err(error) = backend.apply(&next_config) {
        let readback = read_state(backend);
        let unchanged = matches!(
            &readback,
            Ok(observed) if Some(&observed.snapshot) == expected
        );
        let (reason, detail) = if unchanged {
            (
                PreferenceFailure::Unchanged,
                format!("{error}（系统配置保持不变）"),
            )
        } else {
            (
                PreferenceFailure::RollbackFailed,
                format!(
                    "{error}；当前系统配置未确认仍由本应用接管，未自动写回（请在控制台核对并重试还原）"
                ),
            )
        };
        return JobOutcome::PrefsFailed {
            reason,
            detail,
            previous,
            readback,
        };
    }
    match backend.applied_snapshot(&next_config) {
        Ok(applied) => JobOutcome::PrefsApplied {
            applied: Some(applied),
        },
        Err(error) => JobOutcome::PrefsFailed {
            reason: PreferenceFailure::RollbackFailed,
            detail: format!("代理设置已写入但回读核对失败：{error}；未自动写回，请核对系统设置"),
            previous,
            readback: read_state(backend),
        },
    }
}

enum JobPoll {
    None,
    Waiting,
    TimedOut(ProxyOp),
    Disconnected(ProxyOp),
    Done(Box<JobOutcome>),
}

struct ProxyJob {
    op: ProxyOp,
    started: Instant,
    timeout: Duration,
    timed_out: std::cell::Cell<bool>,
    receiver: Receiver<JobOutcome>,
}

fn poll_state(job: &ProxyJob) -> JobPoll {
    match job.receiver.try_recv() {
        Ok(outcome) => JobPoll::Done(Box::new(outcome)),
        Err(TryRecvError::Empty) => {
            if !job.timed_out.get() && job.started.elapsed() >= job.timeout {
                job.timed_out.set(true);
                JobPoll::TimedOut(job.op)
            } else {
                JobPoll::Waiting
            }
        }
        Err(TryRecvError::Disconnected) => JobPoll::Disconnected(job.op),
    }
}

struct ReadonlyJob {
    started: Instant,
    receiver: Receiver<Result<ObservedState, String>>,
}

enum ReadonlyPoll {
    Pending,
    Done(Result<ObservedState, String>),
}

fn poll_readonly(job: &ReadonlyJob) -> ReadonlyPoll {
    match job.receiver.try_recv() {
        Ok(result) => ReadonlyPoll::Done(result),
        Err(TryRecvError::Empty) if job.started.elapsed() >= TOGGLE_TIMEOUT => {
            ReadonlyPoll::Done(Err("系统代理只读核对超时，请稍后重试".to_owned()))
        }
        Err(TryRecvError::Empty) => ReadonlyPoll::Pending,
        Err(TryRecvError::Disconnected) => {
            ReadonlyPoll::Done(Err("系统代理只读核对线程异常结束，未收到结果".to_owned()))
        }
    }
}

struct CapabilityJob {
    started: Instant,
    receiver: Receiver<xrz_sysproxy::ProxyCapability>,
}

enum CapabilityPoll {
    Waiting { slow: bool },
    Done(xrz_sysproxy::ProxyCapability),
    Disconnected,
}

fn poll_capability(job: &CapabilityJob) -> CapabilityPoll {
    match job.receiver.try_recv() {
        Ok(value) => CapabilityPoll::Done(value),
        Err(TryRecvError::Empty) => CapabilityPoll::Waiting {
            slow: job.started.elapsed() >= TOGGLE_TIMEOUT,
        },
        Err(TryRecvError::Disconnected) => CapabilityPoll::Disconnected,
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Leftover {
    None,
    Unreadable,
    Recheck,
    Changed,
    Confirmed {
        snapshot: ProxySnapshot,
        matches_last_write: bool,
    },
}

#[derive(Clone, PartialEq, Eq)]
enum MarkerFailure {
    Local,
    Restore(RestoreOutcome),
}

#[derive(Clone)]
pub struct ProxyService {
    capability: Signal<xrz_sysproxy::ProxyCapability>,
    capability_job: Stored<Option<CapabilityJob>>,
    capability_checking: Signal<bool>,
    capability_slow: Signal<bool>,
    active: Signal<bool>,
    recovery: Signal<bool>,
    marker_failure: Signal<Option<MarkerFailure>>,
    exit_restore: Signal<bool>,
    leftover: Signal<Leftover>,
    conflicts: Signal<Vec<ProxyConflict>>,
    pending: Signal<Option<ProxyOp>>,
    completed_restore: Stored<Option<RestoreOutcome>>,
    timeout_visible: Signal<bool>,
    job: Stored<Option<ProxyJob>>,
    readonly_job: Stored<Option<ReadonlyJob>>,
    readonly_checking: Signal<bool>,
    readonly_result: Signal<Option<ProxyInspection>>,
    last_readback: Signal<Option<ProxyInspection>>,
    network_changed: Signal<bool>,
    snapshot: Stored<Option<ProxySnapshot>>,
    applied: Stored<Option<ProxySnapshot>>,
    backend: Arc<dyn SysProxy + Send + Sync>,
}

pub(crate) fn toggle_allowed(
    active: bool,
    phase: &Phase,
    pending: bool,
    switching: bool,
    exiting: bool,
) -> bool {
    (active || *phase == Phase::Running) && !pending && !switching && !exiting
}

fn accepts_toggle(active: bool, pending: Option<ProxyOp>, turning_on: bool) -> bool {
    if pending.is_some() {
        return false;
    }
    if turning_on { !active } else { active }
}

impl ProxyService {
    pub fn new(data: &DataStore) -> Self {
        let service = Self::construct(data, Arc::new(platform_backend()), false);
        service.refresh_capability();
        if data.settings().sysproxy.enabled || data.settings().sysproxy.pending {
            service.start_check();
        }
        service
    }

    #[doc(hidden)]
    pub fn with_backend(data: &DataStore, backend: Arc<dyn SysProxy + Send + Sync>) -> Self {
        Self::construct(data, backend, true)
    }

    fn construct(
        data: &DataStore,
        backend: Arc<dyn SysProxy + Send + Sync>,
        synchronous: bool,
    ) -> Self {
        let service = Self {
            capability: signal(if synchronous {
                xrz_sysproxy::ProxyCapability::Available
            } else {
                xrz_sysproxy::ProxyCapability::Unavailable
            }),
            capability_job: stored(None),
            capability_checking: signal(false),
            capability_slow: signal(false),
            active: signal(false),
            recovery: signal(false),
            marker_failure: signal(None),
            exit_restore: signal(false),
            leftover: signal(Leftover::None),
            conflicts: signal(Vec::new()),
            pending: signal(None),
            completed_restore: stored(None),
            timeout_visible: signal(false),
            job: stored(None),
            readonly_job: stored(None),
            readonly_checking: signal(false),
            readonly_result: signal(None),
            last_readback: signal(None),
            network_changed: signal(false),
            snapshot: stored(None),
            applied: stored(None),
            backend,
        };
        if synchronous && (data.settings().sysproxy.enabled || data.settings().sysproxy.pending) {
            match read_state(service.backend.as_ref()) {
                Ok(observed) => service.settle_checked(data, observed, None),
                Err(_) => service.leftover.set(Leftover::Unreadable),
            }
        }
        service
    }

    fn settle_checked(&self, data: &DataStore, observed: ObservedState, toasts: Option<&Toasts>) {
        self.conflicts.set(observed.conflicts);
        if self.has_conflicts() {
            self.leftover.set(Leftover::Recheck);
        } else if observed.snapshot.enabled() {
            let fingerprint = data.settings().sysproxy.applied_fingerprint;
            let state = match fingerprint {
                Some(expected) if expected != observed.snapshot.fingerprint() => Leftover::Changed,
                _ => Leftover::Confirmed {
                    snapshot: observed.snapshot,
                    matches_last_write: fingerprint.is_some(),
                },
            };
            self.leftover.set(state);
        } else {
            self.leftover.set(Leftover::None);
            if let Err(error) = retry_marker_with(data) {
                self.marker_failure.set(Some(MarkerFailure::Local));
                if let Some(toasts) = toasts {
                    toasts.failure("状态标记保存失败", error);
                }
            }
        }
    }

    pub(crate) fn refresh_capability(&self) {
        if self.capability_checking.get_untracked() {
            return;
        }
        let (sender, receiver) = channel();
        self.capability_checking.set(true);
        self.capability_slow.set(false);
        let started = Instant::now();
        match thread::Builder::new()
            .name("proxy-capability".into())
            .spawn(move || {
                let _ = sender.send(xrz_sysproxy::platform_capability());
            }) {
            Ok(_) => {
                self.capability_job
                    .replace(Some(CapabilityJob { started, receiver }));
            }
            Err(_) => {
                self.capability
                    .set(xrz_sysproxy::ProxyCapability::Unavailable);
                self.capability_checking.set(false);
            }
        }
    }

    fn start_check(&self) {
        self.leftover.set(Leftover::Unreadable);
        self.pending.set(Some(ProxyOp::Checking));
        match self.spawn_write_job("proxy-check", |backend, sender| {
            let _ = sender.send(JobOutcome::Checked(read_state(backend.as_ref())));
        }) {
            Ok(receiver) => self.register_job(ProxyOp::Checking, receiver),
            Err(_) => {
                self.pending.set(None);
            }
        }
    }

    pub(crate) fn port_hint(&self) -> Option<&'static str> {
        if self.has_conflicts() {
            return Some(CONFLICT_HINT);
        }
        if self.blocked() || self.active() || self.pending().is_some() || self.needs_recovery() {
            return None;
        }
        match self.capability.get() {
            xrz_sysproxy::ProxyCapability::Available => None,
            xrz_sysproxy::ProxyCapability::Unsupported => Some("当前桌面不支持系统代理"),
            xrz_sysproxy::ProxyCapability::Unavailable => {
                Some("系统代理不可用，请检查会话和写入权限")
            }
        }
    }

    pub fn active(&self) -> bool {
        self.active.get()
    }

    pub fn takeover_unconfirmed(&self) -> bool {
        self.active()
            && (self.needs_recovery()
                || self.pending().is_some()
                || self.exit_restore.get()
                || self.has_conflicts()
                || self.network_changed()
                || self.readonly_checking()
                || self
                    .readonly_result
                    .with(|result| !matches!(result, None | Some(ProxyInspection::Owned))))
    }

    pub(crate) fn checking_capability(&self) -> bool {
        self.capability_checking.get()
    }

    pub(crate) fn slow_capability(&self) -> bool {
        self.capability_slow.get()
    }

    pub(crate) fn timed_out(&self) -> bool {
        self.timeout_visible.get()
    }

    pub fn pending(&self) -> Option<ProxyOp> {
        self.pending.get()
    }

    pub(crate) fn take_completed_restore(&self) -> Option<RestoreOutcome> {
        self.completed_restore.replace(None)
    }

    pub fn leftover(&self) -> bool {
        self.leftover.with(|state| {
            matches!(
                state,
                Leftover::Confirmed { .. } | Leftover::Recheck | Leftover::Changed
            )
        })
    }

    pub(crate) fn needs_leftover_recheck(&self) -> bool {
        self.leftover
            .with(|state| matches!(state, Leftover::Recheck | Leftover::Changed))
    }

    pub(crate) fn leftover_changed(&self) -> bool {
        self.leftover
            .with(|state| matches!(state, Leftover::Changed))
    }

    pub(crate) fn matches_last_write(&self) -> bool {
        self.leftover.with(|state| {
            matches!(
                state,
                Leftover::Confirmed {
                    matches_last_write: true,
                    ..
                }
            )
        })
    }

    pub(crate) fn has_conflicts(&self) -> bool {
        self.conflicts.with(|conflicts| !conflicts.is_empty())
    }

    pub(crate) fn conflict_list(&self) -> Vec<ProxyConflict> {
        self.conflicts.get()
    }

    pub(crate) fn readonly_checking(&self) -> bool {
        self.readonly_checking.get()
    }

    pub(crate) fn readonly_result(&self) -> Option<ProxyInspection> {
        self.readonly_result.get()
    }

    pub(crate) fn last_readback(&self) -> Option<ProxyInspection> {
        self.last_readback.get()
    }

    pub(crate) fn network_changed(&self) -> bool {
        self.network_changed.get()
    }

    pub(crate) fn aggregate_hint(&self) -> Option<String> {
        let inspection = self.readonly_result().filter(|result| {
            !matches!(result, ProxyInspection::Disabled)
                || self.active()
                || self.needs_recovery()
                || self.state_blocked()
                || self.pending().is_some()
        });
        aggregate_hint_for(
            &self.conflict_list(),
            self.readonly_checking(),
            inspection.as_ref(),
            self.network_changed(),
        )
    }

    pub(crate) fn can_readonly_check(&self) -> bool {
        !self.readonly_checking.get() && self.pending().is_none() && !self.exit_restore.get()
    }

    pub fn note_network_change(&self) {
        self.network_changed.set(true);
        self.invalidate_readonly_check();
    }

    fn invalidate_readonly_check(&self) {
        self.readonly_job.replace(None);
        self.readonly_checking.set(false);
        self.readonly_result.set(None);
    }

    pub fn readonly_check(&self, toasts: &Toasts) {
        if !self.can_readonly_check() {
            toasts.info("系统代理正在操作或核对，请稍后再试");
            return;
        }
        self.readonly_checking.set(true);
        self.readonly_result.set(None);
        let backend = Arc::clone(&self.backend);
        let (sender, receiver) = channel();
        match thread::Builder::new()
            .name("proxy-readonly-check".into())
            .spawn(move || {
                let _ = sender.send(read_state(backend.as_ref()));
            }) {
            Ok(_) => {
                self.readonly_job.replace(Some(ReadonlyJob {
                    started: Instant::now(),
                    receiver,
                }));
            }
            Err(error) => {
                self.readonly_checking.set(false);
                self.readonly_result.set(Some(ProxyInspection::Unreadable(
                    crate::io_copy::thread_spawn("系统代理只读核对", &error),
                )));
            }
        }
    }

    fn inspect_observation(
        &self,
        observed: &ObservedState,
        baseline: Option<&ProxySnapshot>,
    ) -> ProxyInspection {
        if !observed.conflicts.is_empty() {
            return ProxyInspection::Conflicted(observed.conflicts.clone());
        }
        if self
            .applied
            .get()
            .is_some_and(|applied| applied == observed.snapshot)
        {
            return ProxyInspection::Owned;
        }
        if baseline == Some(&observed.snapshot)
            || self
                .snapshot
                .get()
                .is_some_and(|snapshot| snapshot == observed.snapshot)
        {
            return ProxyInspection::Original;
        }
        if observed.snapshot.enabled() {
            ProxyInspection::Changed
        } else {
            ProxyInspection::Disabled
        }
    }

    fn inspect_readback_with(
        &self,
        readback: Result<ObservedState, String>,
        baseline: Option<&ProxySnapshot>,
    ) -> ProxyInspection {
        match readback {
            Ok(observed) => self.inspect_observation(&observed, baseline),
            Err(error) => ProxyInspection::Unreadable(error),
        }
    }

    fn inspect_readback(&self, readback: Result<ObservedState, String>) -> ProxyInspection {
        self.inspect_readback_with(readback, None)
    }

    fn record_readback_with(
        &self,
        readback: Result<ObservedState, String>,
        baseline: Option<&ProxySnapshot>,
    ) -> ProxyInspection {
        let inspection = self.inspect_readback_with(readback, baseline);
        match &inspection {
            ProxyInspection::Conflicted(conflicts) => self.conflicts.set(conflicts.clone()),
            ProxyInspection::Unreadable(_) => {}
            _ => self.conflicts.set(Vec::new()),
        }
        self.last_readback.set(Some(inspection.clone()));
        inspection
    }

    fn record_readback(&self, readback: Result<ObservedState, String>) -> ProxyInspection {
        self.record_readback_with(readback, None)
    }

    pub(crate) fn status_detail(&self, session: &KernelSession) -> String {
        let mut parts = Vec::new();
        let aggregate = self.aggregate_hint();
        if let Some(hint) = &aggregate {
            parts.push(hint.clone());
        } else if let Some(hint) = self.port_hint() {
            parts.push(hint.to_owned());
        } else if let Some(op) = self.pending() {
            if self.timed_out() {
                parts.push(
                    "系统代理操作结果未知，仍在等待系统响应；请在系统设置中核对。".to_owned(),
                );
            } else {
                parts.push(op.hint().to_owned());
            }
        } else if self.exit_restore.get() {
            parts.push("正在核对并还原系统代理，结果尚未确认。".to_owned());
        } else if self.unreadable() {
            parts.push("系统代理状态未知；可只读核对，读取失败不会修改系统设置。".to_owned());
        } else if self.leftover_changed() {
            parts.push("当前代理与上次写入不一致，请在系统设置中核对。".to_owned());
        } else if self.needs_leftover_recheck() {
            parts.push(
                "遗留标记待处理；请在控制台重新检查，确认已关闭后只清除本机标记。".to_owned(),
            );
        } else if self.leftover() {
            parts.push(
                "检测到遗留系统代理；关闭前会重新核对，配置变化或读取失败时不会写入。".to_owned(),
            );
        } else if self.active() {
            if self.needs_recovery() {
                parts.push(
                    "系统代理写入或回滚未完成，尚未确认由本应用接管；重试还原时归属不明不会覆盖系统设置。"
                        .to_owned(),
                );
            } else if self.missing_snapshot() {
                parts.push("没有原快照 · 关闭将直接停用当前系统代理，无法还原。".to_owned());
            } else if session.phase() != Phase::Running {
                parts.push("系统代理由本应用接管；关闭开关会尝试还原原设置。".to_owned());
            } else {
                parts.push("系统代理由本应用接管；不会覆盖 PAC 或自动发现设置。".to_owned());
            }
        } else if self.marker_failed() {
            parts.push("本机状态标记尚未保存；重试只更新标记。".to_owned());
        } else if self.checking_capability() {
            parts.push(if self.slow_capability() {
                "系统代理可用性核对较慢，仍在等待。".to_owned()
            } else {
                "正在核对系统代理可用性…".to_owned()
            });
        } else if !matches!(self.readonly_result(), Some(ProxyInspection::Disabled)) {
            parts.push("本次未接管系统代理。".to_owned());
        }
        if aggregate.is_none()
            && let Some(result) = self.readonly_result()
        {
            parts.push(format!("只读核对：{}", result.label()));
        }
        if let Some(readback) = self.last_readback() {
            parts.push(format!("最近回读：{}", readback.label()));
        }
        parts.join(" · ")
    }

    pub(crate) fn missing_snapshot(&self) -> bool {
        self.active() && self.snapshot.get().is_none()
    }

    pub(crate) fn needs_recovery(&self) -> bool {
        self.recovery.get()
    }

    pub(crate) fn unreadable(&self) -> bool {
        self.leftover
            .with(|state| matches!(state, Leftover::Unreadable))
    }

    pub(crate) fn marker_failed(&self) -> bool {
        self.marker_failure.with(Option::is_some)
    }

    pub(crate) fn pending_restore_marker(&self) -> Option<RestoreOutcome> {
        match self.marker_failure.get() {
            Some(MarkerFailure::Restore(outcome)) => Some(outcome),
            _ => None,
        }
    }

    fn record_local_marker(&self, result: Result<(), String>) {
        self.marker_failure
            .set(result.err().map(|_| MarkerFailure::Local));
    }

    fn mark_active(&self, data: &DataStore) -> Result<(), String> {
        self.active.set(true);
        let fingerprint = self
            .applied
            .with(|snapshot| snapshot.as_ref().map(ProxySnapshot::fingerprint));
        let result = data.save_proxy_marker(true, fingerprint);
        self.marker_failure
            .set(result.as_ref().err().map(|_| MarkerFailure::Local));
        result
    }

    pub(crate) fn blocked(&self) -> bool {
        (self.capability_checking.get() && !self.active()) || self.state_blocked()
    }

    pub(crate) fn state_blocked(&self) -> bool {
        self.leftover()
            || self.unreadable()
            || (self.marker_failed() && !self.active())
            || self.exit_restore.get()
    }

    pub(crate) fn can_toggle(&self, session: &KernelSession, switching: bool) -> bool {
        !self.blocked()
            && self.port_hint().is_none()
            && toggle_allowed(
                self.active(),
                &session.phase(),
                self.pending().is_some(),
                switching,
                session.is_exiting(),
            )
    }

    pub(crate) fn recheck(&self, data: &DataStore, toasts: &Toasts) {
        if self.pending().is_some() || self.exit_restore.get() {
            return;
        }
        if self.marker_failed() {
            if let Err(error) = self.retry_marker(data) {
                toasts.failure("状态标记保存失败", error);
            }
            return;
        }
        if self.active() {
            return;
        }
        self.start_check();
    }

    pub fn turn_on(&self, session: &KernelSession, data: &DataStore, toasts: &Toasts) {
        if session.is_exiting() || self.blocked() || self.port_hint().is_some() {
            return;
        }
        if !accepts_toggle(self.active.get(), self.pending.get(), true) {
            return;
        }
        if session.phase() != Phase::Running {
            toasts.info("请先启动内核，再开启系统代理");
            return;
        }
        let (Some(socks_port), Some(http_port)) = (session.socks_port(), session.http_port())
        else {
            toasts.info("内核尚未就绪（本地端口未知），稍后再试");
            return;
        };
        let config = proxy_config(&data.settings().sysproxy, socks_port, http_port);
        if let Err(message) = data.set_sysproxy_pending(true) {
            toasts.failure(
                "未保存恢复标记，系统代理未开启。请检查数据目录写入权限和磁盘空间后重试",
                message,
            );
            return;
        }
        self.pending.set(Some(ProxyOp::TurningOn));
        let receiver = match self.spawn_write_job("sysproxy-apply", move |backend, sender| {
            let observed = match read_state(backend.as_ref()) {
                Ok(observed) => observed,
                Err(error) => {
                    sender
                        .send(JobOutcome::OnFailedBeforeApply {
                            error,
                            readback: read_state(backend.as_ref()),
                        })
                        .ok();
                    return;
                }
            };
            if let Some(reason) = conflict_reason(&observed.conflicts) {
                sender
                    .send(JobOutcome::OnFailedBeforeApply {
                        error: reason,
                        readback: Ok(observed),
                    })
                    .ok();
                return;
            }
            let snapshot = observed.snapshot;
            let outcome = turn_on_outcome(backend.as_ref(), snapshot, config);
            sender.send(outcome).ok();
        }) {
            Err(error) => {
                self.settle_outcome(
                    JobOutcome::OnFailedBeforeApply {
                        error: Self::spawn_failure_message(&error),
                        readback: read_state(self.backend.as_ref()),
                    },
                    data,
                    toasts,
                );
                self.pending.set(None);
                return;
            }
            Ok(receiver) => receiver,
        };
        self.register_job(ProxyOp::TurningOn, receiver);
    }

    pub(crate) fn can_update_prefs(&self, session: &KernelSession) -> bool {
        self.pending().is_none()
            && !session.is_exiting()
            && !self.state_blocked()
            && !self.needs_recovery()
            && (!self.active() || session.phase() == Phase::Running)
    }

    pub fn update_prefs(
        &self,
        session: &KernelSession,
        data: &DataStore,
        toasts: &Toasts,
        next: SysProxyPrefs,
    ) {
        if self.pending.get().is_some() {
            toasts.info("系统代理正在切换，请稍后再试");
            return;
        }
        if !self.can_update_prefs(session) {
            toasts.info("请先处理系统代理状态，再更新设置");
            return;
        }
        let previous = data.settings().sysproxy;
        if next == previous {
            return;
        }
        if let Err(message) = data.set_sysproxy_prefs(&next) {
            toasts.failure("系统代理设置保存失败", message);
            return;
        }
        if !self.active.get() || session.phase() != Phase::Running {
            return;
        }
        let (Some(socks_port), Some(http_port)) = (session.socks_port(), session.http_port())
        else {
            toasts.info("内核尚未就绪（本地端口未知），改动将在下次开启系统代理时生效");
            return;
        };
        let next_config = proxy_config(&next, socks_port, http_port);
        let expected = self.applied.get();
        let rollback_prefs = previous.clone();
        let receiver = match self.spawn_write_job("sysproxy-prefs", move |backend, sender| {
            if let Err(detail) = verify_preference_owner(backend.as_ref(), expected.as_ref()) {
                sender
                    .send(JobOutcome::PrefsFailed {
                        reason: PreferenceFailure::OwnershipCheck,
                        detail,
                        previous,
                        readback: read_state(backend.as_ref()),
                    })
                    .ok();
                return;
            }
            let outcome =
                update_prefs_outcome(backend.as_ref(), expected.as_ref(), previous, next_config);
            sender.send(outcome).ok();
        }) {
            Err(error) => {
                self.settle_outcome(
                    JobOutcome::PrefsFailed {
                        reason: PreferenceFailure::Unchanged,
                        detail: Self::spawn_failure_message(&error),
                        previous: rollback_prefs,
                        readback: read_state(self.backend.as_ref()),
                    },
                    data,
                    toasts,
                );
                return;
            }
            Ok(receiver) => receiver,
        };
        self.pending.set(Some(ProxyOp::UpdatingPrefs));
        self.register_job(ProxyOp::UpdatingPrefs, receiver);
    }

    pub fn turn_off(&self, session: &KernelSession, data: &DataStore, toasts: &Toasts) {
        if session.is_exiting() || self.blocked() {
            return;
        }
        if !accepts_toggle(self.active.get(), self.pending.get(), false) {
            return;
        }
        let Some(snapshot) = self.snapshot.get() else {
            if self.takeover_unconfirmed() {
                toasts.info("无法确认代理归属，未关闭系统代理。请在系统设置中核对");
                return;
            }
            self.clear_without_snapshot(toasts);
            return;
        };
        if let Err(message) = data.set_sysproxy_pending(true) {
            toasts.failure("未能记录还原操作，系统代理结果待确认", message);
        }
        self.start_restore(snapshot, false, data, toasts);
    }

    fn start_restore(
        &self,
        snapshot: ProxySnapshot,
        auto: bool,
        data: &DataStore,
        toasts: &Toasts,
    ) {
        let (op, name) = if auto {
            (ProxyOp::RestoringAuto, "sysproxy-auto-restore")
        } else {
            (ProxyOp::TurningOff, "sysproxy-restore")
        };
        let applied = self.applied.get();
        self.pending.set(Some(op));
        match self.spawn_write_job(name, move |backend, sender| {
            let receipt = restore_and_read_back(backend.as_ref(), &snapshot, applied.as_ref());
            sender.send(JobOutcome::Restored { auto, receipt }).ok();
        }) {
            Ok(receiver) => self.register_job(op, receiver),
            Err(error) => {
                self.pending.set(None);
                self.settle_outcome(
                    JobOutcome::Restored {
                        auto,
                        receipt: RestoreReceipt {
                            result: Err(Self::spawn_failure_message(&error)),
                            readback: read_state(self.backend.as_ref()),
                        },
                    },
                    data,
                    toasts,
                );
            }
        }
    }

    pub fn poll(&self, data: &DataStore, toasts: &Toasts) {
        let capability = self
            .capability_job
            .with(|slot| slot.as_ref().map(poll_capability));
        match capability {
            Some(CapabilityPoll::Done(value)) => {
                self.capability_job.replace(None);
                self.capability.set(value);
                self.capability_checking.set(false);
                self.capability_slow.set(false);
            }
            Some(CapabilityPoll::Disconnected) => {
                self.capability_job.replace(None);
                self.capability
                    .set(xrz_sysproxy::ProxyCapability::Unavailable);
                self.capability_checking.set(false);
                self.capability_slow.set(false);
            }
            Some(CapabilityPoll::Waiting { slow: true })
                if !self.capability_slow.get_untracked() =>
            {
                self.capability_slow.set(true);
            }
            Some(CapabilityPoll::Waiting { .. }) | None => {}
        }
        let readonly = self
            .readonly_job
            .with(|slot| slot.as_ref().map(poll_readonly));
        if let Some(ReadonlyPoll::Done(result)) = readonly {
            self.readonly_job.replace(None);
            self.readonly_checking.set(false);
            self.network_changed.set(false);
            if let Leftover::Confirmed {
                snapshot: expected, ..
            } = self.leftover.get()
                && !matches!(&result, Ok(state) if state.conflicts.is_empty() && state.snapshot == expected)
            {
                self.leftover.set(Leftover::Recheck);
            }
            let inspection = self.inspect_readback(result);
            match &inspection {
                ProxyInspection::Conflicted(conflicts) => self.conflicts.set(conflicts.clone()),
                ProxyInspection::Unreadable(_) => {}
                _ => self.conflicts.set(Vec::new()),
            }
            self.readonly_result.set(Some(inspection));
        }
        let polled = self
            .job
            .with(|slot| slot.as_ref().map(poll_state).unwrap_or(JobPoll::None));
        match polled {
            JobPoll::None | JobPoll::Waiting => {}
            JobPoll::TimedOut(op) => {
                self.timeout_visible.set(true);
                toasts.failure(
                    op.timeout_title(),
                    "结果未知，仍在等待系统响应。请核对系统代理设置。",
                );
            }
            JobPoll::Disconnected(op) => {
                self.timeout_visible.set(false);
                self.job.replace(None);
                self.pending.set(None);
                if self.active() {
                    self.recovery.set(true);
                } else {
                    self.leftover.set(Leftover::Unreadable);
                }
                toasts.failure(
                    op.disconnected_title(),
                    "未收到系统写入结果，请核对系统代理设置",
                );
            }
            JobPoll::Done(outcome) => {
                self.timeout_visible.set(false);
                self.job.replace(None);
                self.pending.set(None);
                self.settle_outcome(*outcome, data, toasts);
            }
        }
    }

    fn settle_outcome(&self, outcome: JobOutcome, data: &DataStore, toasts: &Toasts) {
        match outcome {
            JobOutcome::Checked(result) => match result {
                Ok(observed) => self.settle_checked(data, observed, Some(toasts)),
                Err(error) => {
                    self.leftover.set(Leftover::Unreadable);
                    toasts.failure("无法读取系统代理，请检查系统设置", error);
                }
            },
            JobOutcome::OnApplied {
                snapshot,
                applied,
                config,
            } => {
                self.snapshot.replace(Some(snapshot));
                self.record_applied(applied);
                if let Err(message) = self.mark_active(data) {
                    toasts.failure("系统代理已开启，但状态标记保存失败", message);
                }
                toasts.success(describe_config(&config));
            }
            JobOutcome::OnFailedBeforeApply { error, readback } => {
                let inspection = self.record_readback(readback);
                self.record_local_marker(data.set_sysproxy_pending(false));
                toasts.failure(
                    "系统代理开启失败",
                    format!("{error}{}", inspection.failure_suffix()),
                );
            }
            JobOutcome::OnFailedRolledBack {
                error,
                snapshot,
                readback,
            } => {
                let inspection = self.record_readback_with(readback, Some(&snapshot));
                self.record_local_marker(data.set_sysproxy_pending(false));
                toasts.failure(
                    "系统代理开启失败（已还原原设置）",
                    format!("{error}{}", inspection.failure_suffix()),
                );
            }
            JobOutcome::OnFailedDirty {
                error,
                snapshot,
                rollback_error,
                readback,
            } => {
                let unchanged = matches!(
                    &readback,
                    Ok(observed) if observed.snapshot == snapshot
                );
                let inspection = self.record_readback_with(readback, Some(&snapshot));
                if unchanged {
                    self.record_local_marker(data.set_sysproxy_pending(false));
                    toasts.failure(
                        "系统代理开启失败",
                        format!("{error}{}", inspection.failure_suffix()),
                    );
                    return;
                }
                self.snapshot.replace(Some(snapshot));
                self.recovery.set(true);
                let message = match self.mark_active(data) {
                    Ok(()) => format!("开启：{error}；回滚：{rollback_error}"),
                    Err(marker) => {
                        format!("开启：{error}；回滚：{rollback_error}；标记：{marker}")
                    }
                };
                toasts.failure(
                    "系统代理开启失败且回滚失败（请在控制台重试还原）",
                    format!("{message}{}", inspection.failure_suffix()),
                );
            }
            JobOutcome::Restored { auto, receipt } => {
                let outcome = self.finish_restore(data, receipt);
                report_restore(
                    &outcome,
                    toasts,
                    if auto {
                        "系统代理已自动还原"
                    } else {
                        "系统代理已还原"
                    },
                );
                self.completed_restore.replace(Some(outcome));
            }
            JobOutcome::PrefsApplied { applied } => {
                self.record_applied(applied);
                if let Err(message) = self.mark_active(data) {
                    toasts.failure("系统代理已更新，但状态标记保存失败", message);
                }
            }
            JobOutcome::PrefsFailed {
                reason,
                detail,
                previous,
                readback,
            } => {
                let inspection = self.record_readback(readback);
                if matches!(reason, PreferenceFailure::RollbackFailed) {
                    self.applied.replace(None);
                }
                self.recovery
                    .set(!matches!(reason, PreferenceFailure::Unchanged));
                let detail = match data.set_sysproxy_prefs(&previous) {
                    Ok(()) => detail,
                    Err(error) => format!("{detail}；本地配置未能回退：{error}"),
                };
                toasts.failure(
                    "系统代理设置更新失败",
                    format!("{detail}{}", inspection.failure_suffix()),
                );
            }
            JobOutcome::LeftoverCleared { result, readback } => {
                let inspection = self.record_readback(readback);
                let outcome =
                    settle_clear_result(result, |enabled| data.set_sysproxy_enabled(enabled));
                match outcome {
                    ClearOutcome::Cleared => {
                        self.leftover.set(Leftover::None);
                        toasts.success("已关闭当前系统代理");
                    }
                    ClearOutcome::MarkerFailed(message) => {
                        self.leftover.set(Leftover::None);
                        self.marker_failure.set(Some(MarkerFailure::Local));
                        toasts.failure("系统代理已关闭，但状态标记保存失败", message);
                    }
                    ClearOutcome::Failed(message) => {
                        self.leftover.set(Leftover::Recheck);
                        toasts.failure(
                            "未能关闭当前系统代理，请重新检查",
                            format!("{message}{}", inspection.failure_suffix()),
                        );
                    }
                }
            }
            JobOutcome::OffCleared { result, readback } => {
                let inspection = self.record_readback(readback);
                let outcome =
                    settle_clear_result(result, |enabled| data.set_sysproxy_enabled(enabled));
                match outcome {
                    ClearOutcome::Cleared => {
                        self.settle_clear_state(data);
                        toasts.success("系统代理已关闭（原始状态快照缺失，无法还原原设置）");
                    }
                    ClearOutcome::MarkerFailed(message) => {
                        self.settle_clear_state(data);
                        self.marker_failure.set(Some(MarkerFailure::Local));
                        toasts.failure("系统代理已关闭，但状态标记保存失败", message);
                    }
                    ClearOutcome::Failed(message) => {
                        toasts.failure(
                            "关闭系统代理失败（可重试）",
                            format!("{message}{}", inspection.failure_suffix()),
                        );
                    }
                }
            }
        }
    }

    pub fn auto_restore(&self, data: &DataStore, toasts: &Toasts) {
        if self.blocked() || self.needs_recovery() || self.pending.get().is_some() {
            return;
        }
        let active = self.active.get();
        let prefs = data.settings().sysproxy;
        if !active && !prefs.enabled && !prefs.pending && !self.unreadable() && !self.leftover() {
            return;
        }
        let Some(snapshot) = self.snapshot.get() else {
            let outcome = RestoreOutcome::NoSnapshot;
            self.settle_restore(&outcome);
            report_restore(&outcome, toasts, "系统代理已自动还原");
            return;
        };
        self.start_restore(snapshot, true, data, toasts);
    }

    #[doc(hidden)]
    pub fn seed_state_for_test(
        &self,
        snapshot: Option<ProxySnapshot>,
        applied: Option<ProxySnapshot>,
        active: bool,
    ) {
        self.snapshot.replace(snapshot);
        self.applied.replace(applied);
        self.active.set(active);
        if active {
            self.leftover.set(Leftover::None);
        }
        self.pending.set(None);
        self.job.replace(None);
    }

    #[doc(hidden)]
    pub fn seed_pending_for_test(&self, op: Option<ProxyOp>) {
        self.pending.set(op);
    }

    #[doc(hidden)]
    pub fn status_detail_for_test(&self, session: &KernelSession) -> String {
        self.status_detail(session)
    }

    #[doc(hidden)]
    pub fn conflicts_for_test(&self) -> Vec<ProxyConflict> {
        self.conflict_list()
    }

    #[doc(hidden)]
    pub fn readonly_result_for_test(&self) -> Option<ProxyInspection> {
        self.readonly_result()
    }

    #[doc(hidden)]
    pub fn last_readback_for_test(&self) -> Option<ProxyInspection> {
        self.last_readback()
    }

    #[doc(hidden)]
    pub fn network_changed_for_test(&self) -> bool {
        self.network_changed()
    }

    #[doc(hidden)]
    pub fn settle_prefs_applied_for_test(&self, applied: Option<ProxySnapshot>) {
        self.record_applied(applied);
    }

    fn record_applied(&self, applied: Option<ProxySnapshot>) {
        self.last_readback.set(None);
        if let Some(snapshot) = &applied {
            self.conflicts.set(snapshot.conflicts());
        }
        self.applied.replace(applied);
    }

    pub fn start_exit_restore(&self, data: &DataStore) -> RestoreStart {
        if self.marker_failed() && !self.active() {
            return RestoreStart::MarkerOnly;
        }
        let active = self.active.get();
        let prefs = data.settings().sysproxy;
        if !active && !prefs.enabled && !prefs.pending && !self.unreadable() && !self.leftover() {
            return RestoreStart::NotNeeded;
        }
        let Some(snapshot) = self.snapshot.get() else {
            return RestoreStart::NoSnapshot;
        };
        let backend = Arc::clone(&self.backend);
        let applied = self.applied.get();
        let (sender, receiver) = channel();
        let worker_sender = sender.clone();
        let started = Instant::now();
        if let Err(error) = thread::Builder::new()
            .name("sysproxy-restore".into())
            .spawn(move || {
                let receipt = restore_and_read_back(backend.as_ref(), &snapshot, applied.as_ref());
                sender.send(receipt).ok();
            })
        {
            worker_sender
                .send(RestoreReceipt {
                    result: Err(Self::spawn_failure_message(&error)),
                    readback: Err("恢复线程未启动，未执行回读".into()),
                })
                .ok();
        }
        self.invalidate_readonly_check();
        self.exit_restore.set(true);
        RestoreStart::Running(RestoreJob { receiver, started })
    }

    pub fn finish_restore(&self, data: &DataStore, receipt: RestoreReceipt) -> RestoreOutcome {
        let inspection = self.record_readback(receipt.readback);
        let backend_result = receipt
            .result
            .map_err(|message| format!("{message}{}", inspection.failure_suffix()));
        let outcome =
            settle_backend_result(backend_result, |enabled| data.set_sysproxy_enabled(enabled));
        self.settle_restore(&outcome);
        outcome
    }

    pub fn retry_marker(&self, data: &DataStore) -> Result<(), String> {
        if !self.marker_failed() {
            return Err("没有待重试的标记保存操作".into());
        }
        let result = if self.active() {
            self.mark_active(data)
        } else {
            retry_marker_with(data)
        };
        if result.is_ok() {
            self.marker_failure.set(None);
        }
        result
    }

    pub fn restore_leftover(&self, toasts: &Toasts) {
        if self.active() || self.exit_restore.get() {
            return;
        }
        if self.pending.get().is_some() {
            toasts.info("系统代理正在切换，请稍后再试");
            return;
        }
        let Leftover::Confirmed {
            snapshot: expected, ..
        } = self.leftover.get()
        else {
            return;
        };
        let receiver = match self.spawn_write_job("sysproxy-leftover", move |backend, sender| {
            let (result, readback) = match clear_if_unchanged(backend.as_ref(), &expected) {
                Ok(observed) => (Ok(()), Ok(observed)),
                Err(error) => (Err(error), read_state(backend.as_ref())),
            };
            sender
                .send(JobOutcome::LeftoverCleared { result, readback })
                .ok();
        }) {
            Err(error) => {
                toasts.failure(
                    "关闭当前系统代理失败（可重试）",
                    Self::spawn_failure_message(&error),
                );
                return;
            }
            Ok(receiver) => receiver,
        };
        self.pending.set(Some(ProxyOp::ClearingLeftover));
        self.register_job(ProxyOp::ClearingLeftover, receiver);
    }

    fn clear_without_snapshot(&self, toasts: &Toasts) {
        let receiver = match self.spawn_write_job("sysproxy-clear", move |backend, sender| {
            let result = backend.clear().map_err(|error| error.to_string());
            let readback = read_state(backend.as_ref());
            sender
                .send(JobOutcome::OffCleared { result, readback })
                .ok();
        }) {
            Err(error) => {
                toasts.failure(
                    "关闭系统代理失败（可重试）",
                    Self::spawn_failure_message(&error),
                );
                return;
            }
            Ok(receiver) => receiver,
        };
        self.pending.set(Some(ProxyOp::ClearingWithoutSnapshot));
        self.register_job(ProxyOp::ClearingWithoutSnapshot, receiver);
    }

    fn settle_clear_state(&self, data: &DataStore) {
        let _ = data.set_sysproxy_pending(false);
        self.active.set(false);
        self.recovery.set(false);
        self.snapshot.replace(None);
        self.applied.replace(None);
        self.leftover.set(Leftover::None);
    }

    fn settle_restore(&self, outcome: &RestoreOutcome) {
        self.exit_restore.set(false);
        let marker_failure = match outcome {
            RestoreOutcome::Failed(_) => {
                self.recovery.set(true);
                return;
            }
            RestoreOutcome::NotNeeded | RestoreOutcome::NoSnapshot => return,
            RestoreOutcome::MarkerFailed(_)
            | RestoreOutcome::Unchanged {
                marker_error: Some(_),
            }
            | RestoreOutcome::Superseded {
                marker_error: Some(_),
            } => Some(MarkerFailure::Restore(outcome.clone())),
            RestoreOutcome::Restored
            | RestoreOutcome::Unchanged { marker_error: None }
            | RestoreOutcome::Superseded { marker_error: None } => None,
        };
        self.marker_failure.set(marker_failure);
        self.recovery.set(false);
        self.active.set(false);
        self.snapshot.replace(None);
        self.applied.replace(None);
        self.leftover.set(Leftover::None);
    }

    fn spawn_write_job(
        &self,
        name: &'static str,
        body: impl FnOnce(Arc<dyn SysProxy + Send + Sync>, Sender<JobOutcome>) + Send + 'static,
    ) -> std::io::Result<Receiver<JobOutcome>> {
        let backend = Arc::clone(&self.backend);
        let (sender, receiver) = channel();
        thread::Builder::new()
            .name(name.into())
            .spawn(move || body(backend, sender))
            .map(|_| receiver)
    }

    fn register_job(&self, op: ProxyOp, receiver: Receiver<JobOutcome>) {
        self.completed_restore.replace(None);
        self.invalidate_readonly_check();
        self.network_changed.set(false);
        self.timeout_visible.set(false);
        self.job.replace(Some(ProxyJob {
            op,
            started: Instant::now(),
            timeout: TOGGLE_TIMEOUT,
            timed_out: std::cell::Cell::new(false),
            receiver,
        }));
    }

    fn spawn_failure_message(error: &std::io::Error) -> String {
        crate::io_copy::thread_spawn("系统代理写入", error)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    NotNeeded,
    Unchanged { marker_error: Option<String> },
    Restored,
    MarkerFailed(String),
    Superseded { marker_error: Option<String> },
    NoSnapshot,
    Failed(String),
}

#[derive(Debug)]
pub enum RestoreStart {
    MarkerOnly,
    NotNeeded,
    NoSnapshot,
    Running(RestoreJob),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestorePoll {
    Pending,
    Done(RestoreReceipt),
}

#[derive(Debug)]
pub struct RestoreJob {
    receiver: Receiver<RestoreReceipt>,
    pub(crate) started: Instant,
}

impl RestoreJob {
    pub fn poll(&self) -> RestorePoll {
        match self.receiver.try_recv() {
            Ok(receipt) => RestorePoll::Done(receipt),
            Err(TryRecvError::Empty) => RestorePoll::Pending,
            Err(TryRecvError::Disconnected) => RestorePoll::Done(RestoreReceipt {
                result: Err("代理恢复线程异常结束，未收到结果".into()),
                readback: Err("未收到回读结果".into()),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClearOutcome {
    Cleared,
    MarkerFailed(String),
    Failed(String),
}
fn verify_preference_owner(
    backend: &dyn SysProxy,
    expected: Option<&ProxySnapshot>,
) -> Result<(), String> {
    let observed =
        read_state(backend).map_err(|error| format!("无法读取系统代理，未应用更改：{error}"))?;
    if let Some(reason) = conflict_reason(&observed.conflicts) {
        return Err(format!("{reason}（未应用更改）"));
    }
    if Some(&observed.snapshot) != expected {
        return Err("无法确认当前代理仍由本应用接管，未应用更改。请回控制台核对。".to_owned());
    }
    Ok(())
}

fn clear_if_unchanged(
    backend: &dyn SysProxy,
    expected: &ProxySnapshot,
) -> Result<ObservedState, String> {
    let current = read_without_conflicts(backend)?;
    if !current.snapshot.enabled() {
        return Ok(current);
    }
    if current.snapshot != *expected {
        return Err("系统代理已变化，未执行关闭。请核对是否有其他程序接管。".to_owned());
    }
    backend.clear().map_err(|error| error.to_string())?;
    match read_without_conflicts(backend) {
        Ok(after) if !after.snapshot.enabled() => Ok(after),
        Ok(_) => Err("系统仍报告代理已开启，请重新检查当前设置。".into()),
        Err(error) => Err(format!(
            "无法确认系统代理已关闭，请重新检查当前设置：{error}"
        )),
    }
}

fn read_without_conflicts(backend: &dyn SysProxy) -> Result<ObservedState, String> {
    let observed = read_state(backend)?;
    if let Some(reason) = conflict_reason(&observed.conflicts) {
        return Err(reason);
    }
    Ok(observed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReceipt {
    result: Result<RestoreWrite, String>,
    readback: Result<ObservedState, String>,
}

fn restore_and_read_back(
    backend: &dyn SysProxy,
    snapshot: &ProxySnapshot,
    applied: Option<&ProxySnapshot>,
) -> RestoreReceipt {
    use xrz_sysproxy::{RestorePlan, restore_plan};
    let mut readback = read_state(backend);
    let result = (|| {
        let prior = readback.as_ref().map_err(|error| {
            format!("无法核对当前系统代理，未写回原设置。请检查系统设置后重试：{error}")
        })?;
        if let Some(reason) = conflict_reason(&prior.conflicts) {
            return Err(reason);
        }
        let target = match restore_plan(&prior.snapshot, snapshot, applied) {
            RestorePlan::Unverified => return Err("无法确认当前代理归属，未写回原设置。请在系统设置核对；若仍为本应用代理，手动关闭后再重试。".to_owned()),
            RestorePlan::Unchanged => return Ok(RestoreWrite::Unchanged),
            RestorePlan::Superseded => return Ok(RestoreWrite::Superseded),
            RestorePlan::Write(target) => target,
        };
        let write = backend.restore(&target);
        let after = read_state(backend);
        let confirmed = after.as_ref().is_ok_and(|state| {
            state.conflicts == target.conflicts()
                && state
                    .snapshot
                    .matches_restore_target(&prior.snapshot, &target)
        });
        readback = after;
        write.map_err(|error| error.to_string())?;
        if !confirmed {
            return Err("还原后仍无法确认系统代理已恢复，请核对后重试".into());
        }
        Ok(RestoreWrite::Done)
    })();
    RestoreReceipt { result, readback }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreWrite {
    Done,
    Unchanged,
    Superseded,
}

fn settle_clear_result(
    backend_result: Result<(), String>,
    write_marker: impl FnOnce(bool) -> Result<(), String>,
) -> ClearOutcome {
    if let Err(error) = backend_result {
        return ClearOutcome::Failed(error);
    }
    match write_marker(false) {
        Ok(()) => ClearOutcome::Cleared,
        Err(error) => ClearOutcome::MarkerFailed(error),
    }
}

fn settle_backend_result(
    backend_result: Result<RestoreWrite, String>,
    write_marker: impl FnOnce(bool) -> Result<(), String>,
) -> RestoreOutcome {
    match backend_result {
        Err(error) => RestoreOutcome::Failed(error),
        Ok(RestoreWrite::Unchanged) => RestoreOutcome::Unchanged {
            marker_error: write_marker(false).err(),
        },
        Ok(RestoreWrite::Done) => match write_marker(false) {
            Ok(()) => RestoreOutcome::Restored,
            Err(error) => RestoreOutcome::MarkerFailed(error),
        },
        Ok(RestoreWrite::Superseded) => RestoreOutcome::Superseded {
            marker_error: write_marker(false).err(),
        },
    }
}

pub(crate) fn retry_marker_with(marker: &impl MarkerWriter) -> Result<(), String> {
    marker.set_enabled(false)
}

pub trait MarkerWriter {
    fn set_enabled(&self, enabled: bool) -> Result<(), String>;
}

impl MarkerWriter for DataStore {
    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        DataStore::set_sysproxy_enabled(self, enabled)
    }
}

fn report_restore(outcome: &RestoreOutcome, toasts: &Toasts, ok_message: &'static str) {
    match outcome {
        RestoreOutcome::NotNeeded => {}
        RestoreOutcome::Unchanged { marker_error } => match marker_error {
            Some(error) => toasts.failure("无需修改系统代理，但状态标记保存失败", error),
            None => toasts.info("系统代理已是原设置，无需修改"),
        },
        RestoreOutcome::Restored => toasts.success(ok_message),
        RestoreOutcome::MarkerFailed(message) => {
            toasts.failure("系统代理已还原，但状态标记保存失败", message);
        }
        RestoreOutcome::Superseded { marker_error } => match marker_error {
            Some(marker) => toasts.failure("系统代理已变化，本应用已让位，但标记保存失败", marker),
            None => toasts.info("系统代理已变化，本应用已让位，未写回原设置"),
        },
        RestoreOutcome::NoSnapshot => {
            toasts.failure(
                "系统代理无法自动还原（缺少原始状态快照）",
                "请在控制台检查遗留代理，或到系统设置核对，仅在确认属于本应用时手动关闭。",
            );
        }
        RestoreOutcome::Failed(message) => {
            toasts.failure("系统代理还原失败（可重试）", message);
        }
    }
}

pub fn should_auto_restore(exiting: bool, phase: &Phase, active: bool) -> bool {
    !exiting
        && active
        && matches!(
            phase,
            Phase::Stopped | Phase::Failed(..) | Phase::StopUnconfirmed(_)
        )
}

pub fn proxy_config(prefs: &SysProxyPrefs, socks_port: u16, http_port: u16) -> ProxyConfig {
    let http_entry = format!("127.0.0.1:{http_port}");
    let socks_entry = format!("127.0.0.1:{socks_port}");
    ProxyConfig {
        http: prefs.protocols.http.then(|| http_entry.clone()),
        https: prefs.protocols.https.then(|| http_entry.clone()),
        socks: prefs.protocols.socks.then_some(socks_entry),
        bypass: prefs.bypass.clone(),
    }
}

pub fn describe_config(config: &ProxyConfig) -> String {
    let mut parts = Vec::new();
    if let Some(addr) = &config.http {
        parts.push(format!("HTTP {addr}"));
    }
    if let Some(addr) = &config.https {
        parts.push(format!("HTTPS {addr}"));
    }
    if let Some(addr) = &config.socks {
        parts.push(format!("SOCKS {addr}"));
    }
    format!("系统代理已开启（{}）", parts.join(" / "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::FailureOrigin;

    #[test]
    fn auto_restore_only_when_active_and_terminal() {
        assert!(should_auto_restore(false, &Phase::Stopped, true));
        assert!(should_auto_restore(
            false,
            &Phase::StopUnconfirmed("未退出".into()),
            true
        ));
        assert!(should_auto_restore(
            false,
            &Phase::Failed(FailureOrigin::Start, None),
            true
        ));
        assert!(!should_auto_restore(false, &Phase::Stopped, false));
        assert!(!should_auto_restore(false, &Phase::Running, true));
        assert!(!should_auto_restore(false, &Phase::Starting, true));
        assert!(!should_auto_restore(false, &Phase::Stopping, true));
        for phase in [
            Phase::Stopped,
            Phase::Failed(FailureOrigin::Start, None),
            Phase::Running,
        ] {
            assert!(
                !should_auto_restore(true, &phase, true),
                "退出中不应自动还原（{phase:?}）"
            );
        }
    }

    struct FakeBackend {
        calls: std::cell::RefCell<Vec<&'static str>>,
        restored: std::cell::RefCell<Vec<ProxySnapshot>>,
        fail_restore: bool,
        fail_clear: bool,
        current: Option<ProxySnapshot>,
        fail_snapshot: bool,
    }

    impl Default for FakeBackend {
        fn default() -> Self {
            Self {
                calls: std::cell::RefCell::new(Vec::new()),
                restored: std::cell::RefCell::new(Vec::new()),
                fail_restore: false,
                fail_clear: false,
                current: Some(sample_snapshot()),
                fail_snapshot: false,
            }
        }
    }

    impl FakeBackend {
        fn calls(&self) -> Vec<&'static str> {
            self.calls.borrow().clone()
        }
    }

    impl SysProxy for FakeBackend {
        fn snapshot(&self) -> Result<ProxySnapshot, xrz_sysproxy::SysProxyError> {
            if self.fail_snapshot {
                return Err(xrz_sysproxy::SysProxyError::Backend(
                    "注入 snapshot 失败".into(),
                ));
            }
            self.restored
                .borrow()
                .last()
                .filter(|_| !self.fail_restore)
                .cloned()
                .or_else(|| self.current.clone())
                .ok_or_else(|| xrz_sysproxy::SysProxyError::Backend("注入 snapshot 缺失".into()))
        }

        fn apply(&self, _config: &ProxyConfig) -> Result<(), xrz_sysproxy::SysProxyError> {
            self.calls.borrow_mut().push("apply");
            Ok(())
        }

        fn clear(&self) -> Result<(), xrz_sysproxy::SysProxyError> {
            self.calls.borrow_mut().push("clear");
            if self.fail_clear {
                Err(xrz_sysproxy::SysProxyError::Backend(
                    "注入 clear 失败".to_string(),
                ))
            } else {
                Ok(())
            }
        }

        fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), xrz_sysproxy::SysProxyError> {
            self.calls.borrow_mut().push("restore");
            self.restored.borrow_mut().push(snapshot.clone());
            if self.fail_restore {
                Err(xrz_sysproxy::SysProxyError::Backend(
                    "注入 restore 失败".to_string(),
                ))
            } else {
                Ok(())
            }
        }
    }

    struct ScriptBackend {
        current: std::cell::RefCell<ProxySnapshot>,
        calls: std::cell::RefCell<Vec<&'static str>>,
        apply_error: Option<&'static str>,
        apply_change: Option<ProxySnapshot>,
        applied_error: Option<&'static str>,
    }

    impl ScriptBackend {
        fn new(current: ProxySnapshot) -> Self {
            Self {
                current: std::cell::RefCell::new(current),
                calls: std::cell::RefCell::new(Vec::new()),
                apply_error: None,
                apply_change: None,
                applied_error: None,
            }
        }

        fn calls(&self) -> Vec<&'static str> {
            self.calls.borrow().clone()
        }
    }

    impl SysProxy for ScriptBackend {
        fn snapshot(&self) -> Result<ProxySnapshot, xrz_sysproxy::SysProxyError> {
            Ok(self.current.borrow().clone())
        }

        fn apply(&self, _config: &ProxyConfig) -> Result<(), xrz_sysproxy::SysProxyError> {
            self.calls.borrow_mut().push("apply");
            if let Some(next) = &self.apply_change {
                self.current.replace(next.clone());
            }
            match self.apply_error {
                Some(error) => Err(xrz_sysproxy::SysProxyError::Backend(error.to_owned())),
                None => Ok(()),
            }
        }

        fn clear(&self) -> Result<(), xrz_sysproxy::SysProxyError> {
            self.calls.borrow_mut().push("clear");
            Ok(())
        }

        fn restore(&self, _snapshot: &ProxySnapshot) -> Result<(), xrz_sysproxy::SysProxyError> {
            self.calls.borrow_mut().push("restore");
            Ok(())
        }

        fn applied_snapshot(
            &self,
            _config: &ProxyConfig,
        ) -> Result<ProxySnapshot, xrz_sysproxy::SysProxyError> {
            self.calls.borrow_mut().push("applied_snapshot");
            match self.applied_error {
                Some(error) => Err(xrz_sysproxy::SysProxyError::Backend(error.to_owned())),
                None => Ok(self.current.borrow().clone()),
            }
        }
    }

    fn other_snapshot() -> ProxySnapshot {
        ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t10.0.0.9\t8080\n".to_string(),
        }
    }

    #[derive(Default)]
    struct FakeMarker {
        writes: std::cell::RefCell<Vec<bool>>,
        fail: std::cell::Cell<bool>,
    }

    impl MarkerWriter for FakeMarker {
        fn set_enabled(&self, enabled: bool) -> Result<(), String> {
            self.writes.borrow_mut().push(enabled);
            if self.fail.get() {
                Err("注入标记保存失败".to_string())
            } else {
                Ok(())
            }
        }
    }

    fn sample_snapshot() -> ProxySnapshot {
        ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10809\n".to_string(),
        }
    }

    fn run_restore(
        backend: &FakeBackend,
        snapshot: &ProxySnapshot,
        applied: Option<&ProxySnapshot>,
        marker: &FakeMarker,
    ) -> RestoreOutcome {
        let result = restore_and_read_back(backend, snapshot, applied).result;
        settle_backend_result(result, |enabled| MarkerWriter::set_enabled(marker, enabled))
    }

    fn disabled_snapshot() -> ProxySnapshot {
        ProxySnapshot::MacOs {
            enabled: false,
            state_raw: "Wi-Fi\thttp\t0\t\t0\n".to_string(),
        }
    }

    #[test]
    fn restored_windows_server_keeps_external_bypass_and_counts_as_written() {
        let windows = |enabled, server: &str, bypass: &str| ProxySnapshot::Windows {
            enabled,
            server_raw: Some(server.into()),
            bypass_raw: Some(bypass.into()),
        };
        let applied = windows(true, "http=127.0.0.1:10809", "local");
        for enabled in [true, false] {
            let original = windows(enabled, "http=corp:8080;", "old");
            let backend = FakeBackend {
                current: Some(windows(true, "http=127.0.0.1:10809", "external")),
                ..FakeBackend::default()
            };
            let marker = FakeMarker::default();
            assert_eq!(
                run_restore(&backend, &original, Some(&applied), &marker),
                RestoreOutcome::Restored
            );
            assert_eq!(backend.calls(), ["restore"]);
            assert_eq!(
                backend.snapshot().unwrap(),
                windows(enabled, "http=corp:8080;", "external")
            );
            assert_eq!(&*marker.writes.borrow(), &[false]);
        }
    }

    #[test]
    fn restore_success_clears_marker() {
        let original = disabled_snapshot();
        let applied = sample_snapshot();
        let backend = FakeBackend {
            current: Some(applied.clone()),
            ..FakeBackend::default()
        };
        let marker = FakeMarker::default();
        let outcome = run_restore(&backend, &original, Some(&applied), &marker);
        assert_eq!(outcome, RestoreOutcome::Restored);
        assert_eq!(backend.calls(), vec!["restore"]);
        assert_eq!(&*backend.restored.borrow(), std::slice::from_ref(&original));
        assert_eq!(&*marker.writes.borrow(), &[false]);
    }

    #[test]
    fn restore_failure_is_reported_and_marker_is_untouched() {
        let original = disabled_snapshot();
        let applied = sample_snapshot();
        let backend = FakeBackend {
            fail_restore: true,
            current: Some(applied.clone()),
            ..FakeBackend::default()
        };
        let marker = FakeMarker::default();
        let outcome = run_restore(&backend, &original, Some(&applied), &marker);
        assert!(
            matches!(outcome, RestoreOutcome::Failed(ref reason) if reason.contains("注入 restore 失败")),
            "{outcome:?}"
        );
        assert_eq!(backend.calls(), vec!["restore"]);
        assert!(
            marker.writes.borrow().is_empty(),
            "还原失败不得清标记（否则下次启动无法识别残留）"
        );
    }

    #[test]
    fn marker_failure_is_separate_and_retry_skips_system_write() {
        let original = disabled_snapshot();
        let applied = sample_snapshot();
        let backend = FakeBackend {
            current: Some(applied.clone()),
            ..FakeBackend::default()
        };
        let marker = FakeMarker::default();
        marker.fail.set(true);
        let outcome = run_restore(&backend, &original, Some(&applied), &marker);
        assert!(
            matches!(outcome, RestoreOutcome::MarkerFailed(ref reason) if reason.contains("注入标记保存失败")),
            "{outcome:?}"
        );
        assert_eq!(backend.calls(), vec!["restore"], "系统写入只发生一次");

        marker.fail.set(false);
        retry_marker_with(&marker).expect("标记重试成功");
        assert_eq!(&*marker.writes.borrow(), &[false, false]);
        assert_eq!(backend.calls(), vec!["restore"], "标记重试不得重复系统写入");
    }

    #[test]
    fn unchanged_current_state_skips_the_write() {
        let backend = FakeBackend::default();
        let marker = FakeMarker::default();
        let snapshot = sample_snapshot();
        let outcome = run_restore(&backend, &snapshot, Some(&snapshot), &marker);
        assert_eq!(outcome, RestoreOutcome::Unchanged { marker_error: None });
        assert!(
            backend.calls().is_empty(),
            "现状等于快照时写回是纯冗余，不得碰系统"
        );
        assert_eq!(&*marker.writes.borrow(), &[false]);
    }

    #[test]
    fn normal_applied_state_still_restores() {
        let backend = FakeBackend::default();
        let marker = FakeMarker::default();
        let snapshot = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t192.168.1.1\t3128\n".to_string(),
        };
        let applied = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10809\n".to_string(),
        };
        let outcome = run_restore(&backend, &snapshot, Some(&applied), &marker);
        assert_eq!(outcome, RestoreOutcome::Restored);
        assert_eq!(backend.calls(), vec!["restore"]);
    }

    #[test]
    fn superseded_current_state_never_overwrites_the_takeover() {
        let takeover = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t10.0.0.1\t8080\n".to_string(),
        };
        let backend = FakeBackend {
            current: Some(takeover.clone()),
            ..FakeBackend::default()
        };
        let marker = FakeMarker::default();
        let snapshot = sample_snapshot();
        let applied = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10809\n".to_string(),
        };
        let outcome = run_restore(&backend, &snapshot, Some(&applied), &marker);
        assert_eq!(outcome, RestoreOutcome::Superseded { marker_error: None });
        assert!(
            backend.calls().is_empty(),
            "接管中的配置绝不能被我们的快照覆盖"
        );
        assert_eq!(&*marker.writes.borrow(), &[false], "本应用标记应清除");
    }

    #[test]
    fn restore_refuses_when_pac_conflict_is_active_without_writing() {
        let backend = FakeBackend {
            current: Some(ProxySnapshot::MacOs {
                enabled: true,
                state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10809\nWi-Fi\tAUTOPROXY\t1\n".to_string(),
            }),
            ..FakeBackend::default()
        };
        let marker = FakeMarker::default();
        let snapshot = sample_snapshot();
        let outcome = run_restore(&backend, &snapshot, Some(&snapshot), &marker);
        assert!(
            matches!(outcome, RestoreOutcome::Failed(ref reason) if reason.contains("PAC")),
            "{outcome:?}"
        );
        assert!(backend.calls().is_empty());
        assert!(marker.writes.borrow().is_empty());
    }

    #[test]
    fn missing_applied_fingerprint_preserves_unverified_proxy() {
        let takeover = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t10.0.0.1\t8080\n".to_string(),
        };
        let backend = FakeBackend {
            current: Some(takeover),
            ..FakeBackend::default()
        };
        let marker = FakeMarker::default();
        let snapshot = sample_snapshot();
        let outcome = run_restore(&backend, &snapshot, None, &marker);
        assert!(matches!(outcome, RestoreOutcome::Failed(_)));
        assert!(backend.calls().is_empty());
        assert!(marker.writes.borrow().is_empty());

        let disabled_backend = FakeBackend {
            current: Some(ProxySnapshot::MacOs {
                enabled: false,
                state_raw: "Wi-Fi\thttp\t0\t\t0\n".to_string(),
            }),
            ..FakeBackend::default()
        };
        let disabled_marker = FakeMarker::default();
        let outcome = run_restore(&disabled_backend, &snapshot, None, &disabled_marker);
        assert!(
            matches!(outcome, RestoreOutcome::Failed(_)),
            "第三方刚关闭代理且无写入指纹时不得重新开启原代理：{outcome:?}"
        );
        assert!(disabled_backend.calls().is_empty());
        assert!(disabled_marker.writes.borrow().is_empty());
    }

    #[test]
    fn preference_changes_require_a_verified_owner() {
        let backend = FakeBackend::default();
        assert!(verify_preference_owner(&backend, Some(&sample_snapshot())).is_ok());
        assert!(verify_preference_owner(&backend, None).is_err());
        let changed = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "another owner".into(),
        };
        assert!(verify_preference_owner(&backend, Some(&changed)).is_err());
        let unreadable = FakeBackend {
            fail_snapshot: true,
            ..FakeBackend::default()
        };
        assert!(verify_preference_owner(&unreadable, Some(&sample_snapshot())).is_err());
    }

    #[test]
    fn leftover_clear_cannot_accept_a_disabled_snapshot_with_a_conflict() {
        let backend = FakeBackend {
            current: Some(ProxySnapshot::MacOs {
                enabled: false,
                state_raw: "Wi-Fi\thttp\t0\t127.0.0.1\t10809\nWi-Fi\tAUTOPROXY\t1\n".into(),
            }),
            ..FakeBackend::default()
        };
        assert!(
            clear_if_unchanged(&backend, &sample_snapshot())
                .unwrap_err()
                .contains("PAC")
        );
        assert!(backend.calls().is_empty());
    }

    #[test]
    fn stale_leftover_action_cannot_clear_a_new_owner() {
        let backend = FakeBackend::default();
        let expected = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "previous".into(),
        };
        assert!(clear_if_unchanged(&backend, &expected).is_err());
        assert!(backend.calls().is_empty());
        assert!(
            clear_if_unchanged(&backend, &sample_snapshot())
                .unwrap_err()
                .contains("仍报告")
        );
        assert_eq!(backend.calls(), vec!["clear"]);
    }

    #[test]
    fn missing_service_retains_recovery_marker() {
        let turned_off = ProxySnapshot::MacOs {
            enabled: false,
            state_raw: String::new(),
        };
        let backend = FakeBackend {
            current: Some(turned_off),
            ..FakeBackend::default()
        };
        let marker = FakeMarker::default();
        let snapshot = sample_snapshot();
        let applied = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10809\n".to_string(),
        };
        let outcome = run_restore(&backend, &snapshot, Some(&applied), &marker);
        assert!(matches!(outcome, RestoreOutcome::Failed(_)));
        assert!(backend.calls().is_empty());
        assert!(marker.writes.borrow().is_empty());
    }

    #[test]
    fn unreadable_current_state_keeps_snapshot_and_marker_for_retry() {
        let backend = FakeBackend {
            fail_snapshot: true,
            ..FakeBackend::default()
        };
        let marker = FakeMarker::default();
        let snapshot = sample_snapshot();
        let outcome = run_restore(&backend, &snapshot, None, &marker);
        assert!(matches!(outcome, RestoreOutcome::Failed(_)));
        assert!(backend.calls().is_empty());
        assert!(marker.writes.borrow().is_empty());
    }

    #[test]
    fn backend_failure_maps_to_failed_without_touching_marker() {
        let marker = FakeMarker::default();
        let outcome = settle_backend_result(Err("注入 restore 失败".into()), |enabled| {
            MarkerWriter::set_enabled(&marker, enabled)
        });
        assert!(
            matches!(outcome, RestoreOutcome::Failed(ref reason) if reason.contains("注入 restore 失败")),
            "{outcome:?}"
        );
        assert!(marker.writes.borrow().is_empty(), "系统未还原时不得清标记");
    }

    #[test]
    fn backend_success_with_marker_failure_is_separate() {
        let marker = FakeMarker::default();
        marker.fail.set(true);
        let outcome = settle_backend_result(Ok(RestoreWrite::Done), |enabled| {
            MarkerWriter::set_enabled(&marker, enabled)
        });
        assert!(
            matches!(outcome, RestoreOutcome::MarkerFailed(_)),
            "{outcome:?}"
        );
        assert_eq!(&*marker.writes.borrow(), &[false]);

        marker.fail.set(false);
        retry_marker_with(&marker).expect("标记重试成功");
        assert_eq!(&*marker.writes.borrow(), &[false, false]);
    }

    #[test]
    fn clear_results_are_distinguishable() {
        let marker = FakeMarker::default();
        let outcome = settle_clear_result(Err("注入 clear 失败".to_owned()), |enabled| {
            MarkerWriter::set_enabled(&marker, enabled)
        });
        assert!(
            matches!(outcome, ClearOutcome::Failed(ref reason) if reason.contains("注入 clear 失败")),
            "{outcome:?}"
        );
        assert!(marker.writes.borrow().is_empty(), "系统未关闭时不得清标记");

        let backend = FakeBackend::default();
        marker.fail.set(true);
        let outcome = settle_clear_result(Ok(()), |enabled| {
            MarkerWriter::set_enabled(&marker, enabled)
        });
        assert!(
            matches!(outcome, ClearOutcome::MarkerFailed(_)),
            "{outcome:?}"
        );
        assert_eq!(
            backend.calls(),
            Vec::<&str>::new(),
            "结算层不做任何系统写入"
        );
        assert_eq!(&*marker.writes.borrow(), &[false]);
    }

    #[test]
    fn proxy_config_maps_protocols_to_the_matching_inbound() {
        let prefs = SysProxyPrefs::default();
        let config = proxy_config(&prefs, 10808, 10809);
        assert_eq!(config.http.as_deref(), Some("127.0.0.1:10809"));
        assert_eq!(
            config.https.as_deref(),
            Some("127.0.0.1:10809"),
            "HTTPS 走 HTTP 入站的 CONNECT"
        );
        assert_eq!(config.socks.as_deref(), Some("127.0.0.1:10808"));
        assert_eq!(config.bypass, prefs.bypass);

        let mut socks_only = SysProxyPrefs::default();
        socks_only.protocols.http = false;
        socks_only.protocols.https = false;
        let config = proxy_config(&socks_only, 10808, 10809);
        assert_eq!(config.http, None);
        assert_eq!(config.https, None);
        assert_eq!(config.socks.as_deref(), Some("127.0.0.1:10808"));
    }

    #[test]
    fn describe_config_lists_only_the_protocols_taken_over() {
        let mut prefs = SysProxyPrefs::default();
        prefs.protocols.socks = false;
        let text = describe_config(&proxy_config(&prefs, 10808, 10809));
        assert!(text.contains("HTTP 127.0.0.1:10809"), "{text}");
        assert!(text.contains("HTTPS 127.0.0.1:10809"), "{text}");
        assert!(!text.contains("SOCKS"), "{text}");
    }

    #[test]
    fn turn_on_failure_before_change_skips_restore_and_does_not_mark_active() {
        let original = sample_snapshot();
        let mut backend = ScriptBackend::new(original.clone());
        backend.apply_error = Some("没有权限修改系统代理设置");
        let outcome = turn_on_outcome(&backend, original, ProxyConfig::single("127.0.0.1:10809"));
        assert!(
            matches!(outcome, JobOutcome::OnFailedRolledBack { .. }),
            "{outcome:?}"
        );
        assert_eq!(backend.calls(), vec!["apply"]);
    }

    #[test]
    fn turn_on_failure_with_unknown_change_never_blindly_restores() {
        let original = sample_snapshot();
        let changed = other_snapshot();
        let mut backend = ScriptBackend::new(original.clone());
        backend.apply_error = Some("注入 apply 失败");
        backend.apply_change = Some(changed.clone());
        let outcome = turn_on_outcome(
            &backend,
            original.clone(),
            ProxyConfig::single("127.0.0.1:10809"),
        );
        match outcome {
            JobOutcome::OnFailedDirty {
                snapshot,
                rollback_error,
                readback,
                ..
            } => {
                assert_eq!(snapshot, original);
                assert!(rollback_error.contains("未自动写回"), "{rollback_error}");
                assert_eq!(readback.unwrap().snapshot, changed);
            }
            other => panic!("应保留快照待核对：{other:?}"),
        }
        assert_eq!(backend.calls(), vec!["apply"]);
    }

    #[test]
    fn turn_on_unverified_applied_snapshot_is_not_used_as_fingerprint() {
        let original = sample_snapshot();
        let applied = other_snapshot();
        let mut backend = ScriptBackend::new(original.clone());
        backend.apply_change = Some(applied.clone());
        backend.applied_error = Some("回读不一致");
        let outcome = turn_on_outcome(
            &backend,
            original.clone(),
            ProxyConfig::single("127.0.0.1:10809"),
        );
        match outcome {
            JobOutcome::OnFailedDirty {
                snapshot,
                rollback_error,
                ..
            } => {
                assert_eq!(snapshot, original);
                assert!(rollback_error.contains("未自动写回"), "{rollback_error}");
            }
            other => panic!("未核对回读不得作为写入指纹：{other:?}"),
        }
        assert_eq!(backend.calls(), vec!["apply", "applied_snapshot"]);
    }

    #[test]
    fn turn_on_success_uses_verified_applied_snapshot() {
        let original = sample_snapshot();
        let applied = other_snapshot();
        let mut backend = ScriptBackend::new(original.clone());
        backend.apply_change = Some(applied.clone());
        let outcome = turn_on_outcome(&backend, original, ProxyConfig::single("127.0.0.1:10809"));
        match outcome {
            JobOutcome::OnApplied {
                applied: Some(got), ..
            } => assert_eq!(got, applied),
            other => panic!("应保存已核对快照：{other:?}"),
        }
        assert_eq!(backend.calls(), vec!["apply", "applied_snapshot"]);
    }

    #[test]
    fn preference_failure_with_unknown_change_never_overwrites_previous_state() {
        let expected = sample_snapshot();
        let changed = other_snapshot();
        let mut unchanged = ScriptBackend::new(expected.clone());
        unchanged.apply_error = Some("权限不足");
        let outcome = update_prefs_outcome(
            &unchanged,
            Some(&expected),
            SysProxyPrefs::default(),
            ProxyConfig::single("127.0.0.1:10809"),
        );
        match outcome {
            JobOutcome::PrefsFailed { reason, detail, .. } => {
                assert!(matches!(reason, PreferenceFailure::Unchanged));
                assert!(detail.contains("保持不变"), "{detail}");
            }
            other => panic!("系统未变化应保持原设置：{other:?}"),
        }
        assert_eq!(unchanged.calls(), vec!["apply"]);

        let mut changed_backend = ScriptBackend::new(expected.clone());
        changed_backend.apply_error = Some("注入 apply 失败");
        changed_backend.apply_change = Some(changed.clone());
        let outcome = update_prefs_outcome(
            &changed_backend,
            Some(&expected),
            SysProxyPrefs::default(),
            ProxyConfig::single("127.0.0.1:10809"),
        );
        match outcome {
            JobOutcome::PrefsFailed {
                reason,
                detail,
                readback,
                ..
            } => {
                assert!(matches!(reason, PreferenceFailure::RollbackFailed));
                assert!(detail.contains("未自动写回"), "{detail}");
                assert_eq!(readback.unwrap().snapshot, changed);
            }
            other => panic!("配置已变化不得盲写：{other:?}"),
        }
        assert_eq!(changed_backend.calls(), vec!["apply"]);
    }

    #[test]
    fn preference_unverified_readback_clears_fingerprint_without_rollback() {
        let expected = sample_snapshot();
        let next = other_snapshot();
        let mut backend = ScriptBackend::new(expected.clone());
        backend.apply_change = Some(next);
        backend.applied_error = Some("回读不一致");
        let outcome = update_prefs_outcome(
            &backend,
            Some(&expected),
            SysProxyPrefs::default(),
            ProxyConfig::single("127.0.0.1:10809"),
        );
        match outcome {
            JobOutcome::PrefsFailed { reason, detail, .. } => {
                assert!(matches!(reason, PreferenceFailure::RollbackFailed));
                assert!(detail.contains("回读核对失败"), "{detail}");
                assert!(detail.contains("未自动写回"), "{detail}");
            }
            other => panic!("未核对快照不得作为新指纹：{other:?}"),
        }
        assert_eq!(backend.calls(), vec!["apply", "applied_snapshot"]);
    }

    #[test]
    fn aggregate_hint_blocks_takeover_claims_for_conflicts_readonly_mismatch_and_network_change() {
        assert!(aggregate_hint_for(&[], false, Some(&ProxyInspection::Owned), false).is_none());
        for result in [
            ProxyInspection::Disabled,
            ProxyInspection::Original,
            ProxyInspection::Changed,
            ProxyInspection::Unreadable("读取失败".to_owned()),
            ProxyInspection::Conflicted(vec![ProxyConflict::PacScript]),
        ] {
            let hint = aggregate_hint_for(&[], false, Some(&result), false)
                .expect("非 Owned 只读结果应拦截接管提示");
            assert!(hint.contains(&result.label()), "{result:?} -> {hint}");
            assert!(!hint.contains("系统代理由本应用接管"), "{hint}");
        }
        let conflict = aggregate_hint_for(
            &[ProxyConflict::PacScript, ProxyConflict::AutoDiscovery],
            false,
            Some(&ProxyInspection::Owned),
            false,
        )
        .expect("冲突应优先提示");
        assert!(conflict.contains("PAC 自动配置"), "{conflict}");
        assert!(conflict.contains("自动发现"), "{conflict}");
        let checking = aggregate_hint_for(&[], true, None, true).expect("核对中应拦截接管提示");
        assert!(checking.contains("正在只读核对"), "{checking}");
        let network =
            aggregate_hint_for(&[], false, None, true).expect("网络变化待确认应拦截接管提示");
        assert!(network.contains("网络已变化"), "{network}");
        assert!(!network.contains("系统代理由本应用接管"), "{network}");
        let owned_but_network = aggregate_hint_for(&[], false, Some(&ProxyInspection::Owned), true)
            .expect("网络待确认优先于旧核对结果");
        assert!(
            owned_but_network.contains("网络已变化"),
            "{owned_but_network}"
        );
    }

    #[test]
    fn pending_rejects_repeated_toggle_requests() {
        assert!(accepts_toggle(false, None, true));
        assert!(accepts_toggle(true, None, false));
        for pending in [ProxyOp::Checking, ProxyOp::TurningOn, ProxyOp::TurningOff] {
            assert!(
                !accepts_toggle(false, Some(pending), true),
                "{pending:?} 期间再次请求开启必须被拒"
            );
            assert!(
                !accepts_toggle(true, Some(pending), false),
                "{pending:?} 期间再次请求关闭必须被拒"
            );
        }
        assert!(!accepts_toggle(true, None, true), "已开启时开启是空操作");
        assert!(!accepts_toggle(false, None, false), "未开启时关闭是空操作");
    }

    #[test]
    fn toggle_timeout_is_reported_once_and_late_result_still_settles() {
        let (sender, receiver) = channel();
        let job = ProxyJob {
            op: ProxyOp::TurningOn,
            started: Instant::now(),
            timeout: Duration::ZERO,
            timed_out: std::cell::Cell::new(false),
            receiver,
        };
        assert!(matches!(
            poll_state(&job),
            JobPoll::TimedOut(ProxyOp::TurningOn)
        ));
        assert!(
            matches!(poll_state(&job), JobPoll::Waiting),
            "超时提示只出现一次，作业继续等待迟到结果"
        );
        sender
            .send(JobOutcome::OnFailedBeforeApply {
                error: "迟到".to_owned(),
                readback: Err("回读不可用".to_owned()),
            })
            .ok();
        assert!(
            matches!(
                poll_state(&job),
                JobPoll::Done(boxed) if matches!(*boxed, JobOutcome::OnFailedBeforeApply { ref error, .. } if error == "迟到")
            ),
            "迟到结果必须按真实回执结算"
        );
    }

    #[test]
    fn check_timeout_keeps_waiting_for_late_snapshot() {
        let (sender, receiver) = channel();
        let job = ProxyJob {
            op: ProxyOp::Checking,
            started: Instant::now(),
            timeout: Duration::ZERO,
            timed_out: std::cell::Cell::new(false),
            receiver,
        };
        assert!(matches!(
            poll_state(&job),
            JobPoll::TimedOut(ProxyOp::Checking)
        ));
        assert!(matches!(poll_state(&job), JobPoll::Waiting));
        sender
            .send(JobOutcome::Checked(Ok(ObservedState {
                snapshot: sample_snapshot(),
                conflicts: Vec::new(),
            })))
            .ok();
        assert!(
            matches!(poll_state(&job), JobPoll::Done(result) if matches!(*result, JobOutcome::Checked(Ok(_))))
        );
    }

    #[test]
    fn capability_probe_stays_in_flight_after_slow_threshold_and_accepts_late_result() {
        let (sender, receiver) = channel();
        let mut job = CapabilityJob {
            started: Instant::now(),
            receiver,
        };
        assert!(matches!(
            poll_capability(&job),
            CapabilityPoll::Waiting { slow: false }
        ));
        job.started = Instant::now() - TOGGLE_TIMEOUT;
        for _ in 0..2 {
            assert!(matches!(
                poll_capability(&job),
                CapabilityPoll::Waiting { slow: true }
            ));
        }
        sender
            .send(xrz_sysproxy::ProxyCapability::Available)
            .unwrap();
        assert!(matches!(
            poll_capability(&job),
            CapabilityPoll::Done(xrz_sysproxy::ProxyCapability::Available)
        ));
    }

    #[test]
    fn capability_probe_reports_disconnection_even_after_slow_threshold() {
        let (sender, receiver) = channel();
        let job = CapabilityJob {
            started: Instant::now() - TOGGLE_TIMEOUT,
            receiver,
        };
        drop(sender);
        assert!(matches!(
            poll_capability(&job),
            CapabilityPoll::Disconnected
        ));
    }

    #[test]
    fn dropped_job_sender_is_reported_as_disconnected() {
        let (sender, receiver) = channel();
        drop(sender);
        let job = ProxyJob {
            op: ProxyOp::TurningOff,
            started: Instant::now(),
            timeout: TOGGLE_TIMEOUT,
            timed_out: std::cell::Cell::new(false),
            receiver,
        };
        assert!(matches!(
            poll_state(&job),
            JobPoll::Disconnected(ProxyOp::TurningOff)
        ));
    }
}

#[cfg(test)]
mod restart_tests;
