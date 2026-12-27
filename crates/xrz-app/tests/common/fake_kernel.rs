#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use xrz_app::install::{InstallEvent, InstallOutcome};
use xrz_app::session::{
    KernelCommand, KernelEvent, KernelFactory, KernelHandle, Phase, StopOutcome,
    run_host_loop_with_policy_and_cancel,
};
use xrz_core::{
    ExitInfo, ExitKind, KernelState, LogRing, SpawnError, SpawnSpec, StopError, WaitReadyError,
};

pub const TIMEOUT: Duration = Duration::from_secs(10);

pub struct FakeShared {
    pub spawns: usize,
    pub stop_calls: usize,
    pub stop_fail_times: usize,
    pub wait_ready_fails: bool,
    pub wait_ready_blocks: bool,
    pub alive: bool,
}

#[derive(Clone)]
pub struct FakeFactory(Arc<Mutex<FakeShared>>);

impl FakeFactory {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(FakeShared {
            spawns: 0,
            stop_calls: 0,
            stop_fail_times: 0,
            wait_ready_fails: false,
            wait_ready_blocks: false,
            alive: false,
        })))
    }

    fn shared(&self) -> MutexGuard<'_, FakeShared> {
        self.0.lock().expect("替身状态锁中毒")
    }

    pub fn stop_calls(&self) -> usize {
        self.shared().stop_calls
    }

    pub fn alive(&self) -> bool {
        self.shared().alive
    }
}

impl KernelFactory for FakeFactory {
    type Kernel = FakeKernel;

    fn spawn(&self, _spec: SpawnSpec) -> Result<FakeKernel, SpawnError> {
        let mut shared = self.shared();
        shared.spawns += 1;
        shared.alive = true;
        Ok(FakeKernel {
            shared: Arc::clone(&self.0),
            logs: Arc::new(LogRing::default()),
        })
    }
}

pub struct FakeKernel {
    shared: Arc<Mutex<FakeShared>>,
    logs: Arc<LogRing>,
}

impl FakeKernel {
    fn shared(&self) -> MutexGuard<'_, FakeShared> {
        self.shared.lock().expect("替身状态锁中毒")
    }
}

impl KernelHandle for FakeKernel {
    fn state(&mut self) -> KernelState {
        if self.shared().alive {
            KernelState::Running
        } else {
            KernelState::Exited(ExitInfo {
                kind: ExitKind::Clean,
            })
        }
    }

    fn wait_ready(&mut self, _timeout: Duration) -> Result<(), WaitReadyError> {
        if self.shared().wait_ready_fails {
            Err(WaitReadyError::Timeout { log_tail: vec![] })
        } else {
            Ok(())
        }
    }

    fn wait_ready_cancellable(
        &mut self,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), WaitReadyError> {
        if !self.shared().wait_ready_blocks {
            return self.wait_ready(timeout);
        }
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if cancel.load(Ordering::SeqCst) {
                return Err(WaitReadyError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(WaitReadyError::Timeout { log_tail: vec![] })
    }

    fn stop(&mut self, _grace: Duration) -> Result<ExitInfo, StopError> {
        let mut shared = self.shared();
        shared.stop_calls += 1;
        if shared.stop_fail_times > 0 {
            shared.stop_fail_times -= 1;
            return Err(StopError::Unconfirmed {
                reason: "注入的停止失败".into(),
            });
        }
        shared.alive = false;
        Ok(ExitInfo {
            kind: ExitKind::Clean,
        })
    }

    fn logs(&self) -> Arc<LogRing> {
        Arc::clone(&self.logs)
    }
}

pub struct Host {
    commands: Sender<KernelCommand>,
    events: Receiver<KernelEvent>,
    factory: FakeFactory,
    start_cancel: Arc<AtomicBool>,
}

impl Host {
    pub fn start() -> Self {
        Self::start_with_policy(xrz_app::session::HostPolicy::production())
    }

    pub fn start_with_policy(policy: xrz_app::session::HostPolicy) -> Self {
        let factory = FakeFactory::new();
        let (command_tx, command_rx) = channel();
        let (event_tx, event_rx) = channel();
        let start_cancel = Arc::new(AtomicBool::new(false));
        let host_factory = factory.clone();
        let host_cancel = Arc::clone(&start_cancel);
        std::thread::Builder::new()
            .name("fake-host".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_host_loop_with_policy_and_cancel(
                        host_factory,
                        command_rx,
                        event_tx,
                        policy,
                        host_cancel,
                    )
                }));
                if let Err(payload) = result {
                    let message = payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()));
                    eprintln!("宿主线程 panic: {message:?}");
                }
            })
            .expect("spawn fake host");
        Self {
            commands: command_tx,
            events: event_rx,
            factory,
            start_cancel,
        }
    }

    pub fn block_wait_ready(&self) {
        self.factory.shared().wait_ready_blocks = true;
    }

    pub fn cancel_start(&self) {
        self.start_cancel.store(true, Ordering::SeqCst);
    }

    pub fn send(&self, command: KernelCommand) {
        self.commands.send(command).expect("宿主线程已退出");
    }

    pub fn events_drain(&self) -> Vec<KernelEvent> {
        self.events.try_iter().collect()
    }

    pub fn disconnect(self) -> FakeFactory {
        drop(self.commands);
        self.factory
    }

    pub fn wait_until(
        &self,
        what: &str,
        mut done: impl FnMut(&KernelEvent) -> bool,
    ) -> Vec<KernelEvent> {
        let deadline = Instant::now() + TIMEOUT;
        let mut collected = Vec::new();
        while Instant::now() < deadline {
            match self.events.recv_timeout(Duration::from_millis(50)) {
                Ok(event) => {
                    let hit = done(&event);
                    collected.push(event);
                    if hit {
                        return collected;
                    }
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("宿主线程提前退出（等待 {what}，已收集 {collected:?}）")
                }
            }
        }
        panic!("等待 {what} 超时（已收集 {collected:?}）");
    }

    pub fn wait_running(&self) -> Vec<KernelEvent> {
        self.wait_until("Running", |event| {
            matches!(event, KernelEvent::StateChanged(Phase::Running))
        })
    }

    pub fn wait_stop_unconfirmed(&self) -> Vec<KernelEvent> {
        self.wait_until("StopUnconfirmed", |event| {
            matches!(event, KernelEvent::StateChanged(Phase::StopUnconfirmed(_)))
        })
    }

    pub fn wait_stopped(&self) -> Vec<KernelEvent> {
        self.wait_until("Stopped", |event| {
            matches!(event, KernelEvent::StateChanged(Phase::Stopped))
        })
    }

    pub fn wait_install_done(&self) -> Vec<KernelEvent> {
        self.wait_until("Install(Done)", |event| {
            matches!(event, KernelEvent::Install(InstallEvent::Done(_)))
        })
    }

    pub fn with_state<R>(&self, update: impl FnOnce(&mut FakeShared) -> R) -> R {
        update(&mut self.factory.shared())
    }

    pub fn fail_next_stops(&self, times: usize) {
        self.with_state(|state| state.stop_fail_times = times);
    }

    pub fn fail_all_stops(&self) {
        self.with_state(|state| state.stop_fail_times = usize::MAX);
    }

    pub fn fail_wait_ready(&self, fail: bool) {
        self.with_state(|state| state.wait_ready_fails = fail);
    }

    pub fn simulate_late_exit(&self) {
        self.with_state(|state| state.alive = false);
    }

    pub fn spawns(&self) -> usize {
        self.with_state(|state| state.spawns)
    }

    pub fn stop_calls(&self) -> usize {
        self.with_state(|state| state.stop_calls)
    }

    pub fn alive(&self) -> bool {
        self.with_state(|state| state.alive)
    }
}

pub fn spec() -> SpawnSpec {
    SpawnSpec {
        kernel_path: "fake-kernel".into(),
        config_path: "fake-config.json".into(),
        api_addr: "127.0.0.1:1".into(),
        bearer: None,
        log_level: "info".into(),
        pidfile: None,
    }
}

pub fn assert_no_exited(events: &[KernelEvent]) {
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, KernelEvent::Exited(_))),
        "主动停止路径不得转发 Exited（会误报内核异常退出）：{events:?}"
    );
}

pub fn wait_stop_result(host: &Host, request: u64) -> Option<StopOutcome> {
    let events = host.wait_until(
        "StopResult",
        |event| matches!(event, KernelEvent::StopResult { request: id, .. } if *id == request),
    );
    stop_results(&events).remove(&request)
}

pub fn stop_results(events: &[KernelEvent]) -> std::collections::BTreeMap<u64, StopOutcome> {
    events
        .iter()
        .filter_map(|event| match event {
            KernelEvent::StopResult { request, outcome } => Some((*request, outcome.clone())),
            _ => None,
        })
        .collect()
}

pub fn install_outcome(events: &[KernelEvent]) -> InstallOutcome {
    events
        .iter()
        .rev()
        .find_map(|event| match event {
            KernelEvent::Install(InstallEvent::Done(outcome)) => Some(outcome.clone()),
            _ => None,
        })
        .expect("事件流里应有 Install(Done)")
}
