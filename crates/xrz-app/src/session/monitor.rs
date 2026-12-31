use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, channel, sync_channel};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use xrz_core::{ControlPlane, LogRing, Readiness};

use super::{
    HostEvents, HostPolicy, KernelEvent, LOCAL_INBOUND_PATTERN, PUMP_INTERVAL, TrafficTime,
    TrafficTotals, UPTIME_EVERY_TICKS,
};

enum Sample {
    Traffic(Option<TrafficTotals>, TrafficTime, Option<Readiness>),
    Uptime(Option<u64>),
}

#[derive(Default)]
pub(super) struct Monitor {
    worker: Option<Worker>,
    retry_after: Option<Instant>,
}

struct Worker {
    tick: SyncSender<()>,
    samples: Receiver<Sample>,
}

impl Monitor {
    pub(super) fn poll(
        &mut self,
        control: &ControlPlane,
        policy: HostPolicy,
        events: &HostEvents,
        logs: &LogRing,
    ) -> Option<Readiness> {
        if self.retry_after.is_some_and(|at| Instant::now() < at) {
            return None;
        }
        if let Some(worker) = &self.worker {
            let _ = worker.tick.try_send(());
        } else {
            self.worker = Worker::start(control.clone(), policy, events.background.clone()).ok();
        }
        while let Some(worker) = &self.worker {
            match worker.samples.try_recv() {
                Ok(sample) => {
                    self.retry_after = None;
                    if let Some(readiness) = sample.publish(events) {
                        return Some(readiness);
                    }
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => self.worker = None,
            }
        }
        if self.retry_after.is_none() {
            logs.push("WARN 内核监测线程不可用，暂时无法检查健康状态和采集流量，将重试");
            events
                .send(KernelEvent::Traffic(None, TrafficTime::now()))
                .ok();
            events.send(KernelEvent::Uptime(None)).ok();
        }
        self.retry_after = Some(Instant::now() + Duration::from_secs(5));
        None
    }

    pub(super) fn finish(&mut self, events: &HostEvents) {
        if let Some(worker) = self.worker.take() {
            drop(worker.tick);
            for sample in worker.samples.try_iter() {
                sample.publish(events);
            }
        }
    }
}

fn sample_due(background: bool, elapsed: Option<Duration>, health_due: bool) -> bool {
    !background || health_due || elapsed.is_none_or(|age| age >= Duration::from_secs(1))
}

impl Worker {
    fn start(
        control: ControlPlane,
        policy: HostPolicy,
        background: Arc<AtomicBool>,
    ) -> std::io::Result<Self> {
        let (tick, ticks) = sync_channel(0);
        let (tx, samples) = channel();
        std::thread::Builder::new()
            .name("xun-monitor".into())
            .spawn(move || {
                let metrics = control.clone().with_timeout(PUMP_INTERVAL);
                let health_period = policy
                    .health_check_ticks
                    .map(|n| PUMP_INTERVAL.saturating_mul(n));
                let mut last_health = Instant::now() - PUMP_INTERVAL;
                let mut last_uptime = last_health;
                let mut last_sample: Option<Instant> = None;
                loop {
                    let started = Instant::now();
                    let readiness = health_period
                        .filter(|period| last_health.elapsed() >= *period)
                        .map(|_| {
                            last_health = started;
                            control.ready()
                        });
                    if ticks.try_recv() == Err(TryRecvError::Disconnected) {
                        break;
                    }
                    if !sample_due(
                        background.load(Ordering::Relaxed),
                        last_sample.map(|at| started.duration_since(at)),
                        readiness.is_some(),
                    ) {
                        if ticks.recv().is_err() {
                            break;
                        }
                        continue;
                    }
                    last_sample = Some(started);
                    let traffic = metrics
                        .stats_query(&LOCAL_INBOUND_PATTERN, false)
                        .ok()
                        .map(|entries| TrafficTotals::from_entries(&entries));
                    let sampled_at = TrafficTime::now();
                    if tx
                        .send(Sample::Traffic(traffic, sampled_at, readiness))
                        .is_err()
                        || ticks.try_recv() == Err(TryRecvError::Disconnected)
                    {
                        break;
                    }
                    if last_uptime.elapsed() >= PUMP_INTERVAL * UPTIME_EVERY_TICKS {
                        last_uptime = Instant::now();
                        let uptime = metrics.sysstats().ok().map(|stats| stats.uptime_secs);
                        if tx.send(Sample::Uptime(uptime)).is_err() {
                            break;
                        }
                    }
                    if ticks.recv().is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { tick, samples })
    }
}

impl Sample {
    fn publish(self, events: &HostEvents) -> Option<Readiness> {
        match self {
            Self::Traffic(totals, sampled_at, readiness) => {
                events.send(KernelEvent::Traffic(totals, sampled_at)).ok();
                readiness
            }
            Self::Uptime(uptime) => {
                events.send(KernelEvent::Uptime(uptime)).ok();
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{
        ExitInfo, ExitKind, HeldProcess, HostState, KernelHandle, KernelState, StopError,
        WaitReadyError, tick,
    };

    #[test]
    fn hidden_sampling_keeps_first_health_and_foreground_ticks() {
        let due = |tick| sample_due(true, Some(PUMP_INTERVAL * tick), false);
        assert!(sample_due(true, None, false));
        assert!((1..5).all(|tick| !due(tick)));
        assert!(due(5));
        assert!(sample_due(true, Some(PUMP_INTERVAL), true));
        assert!(sample_due(false, Some(PUMP_INTERVAL), false));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn only_invisible_windows_request_background_sampling() -> Result<(), String> {
        use nsh_core::platform::Lifecycle;
        use nsh_core::prelude::*;
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        #[component]
        fn Fixture() -> impl IntoElement {
            let session = crate::session::KernelSession::start();
            session.observe_events();
            let hidden = signal(false);
            view()
                .flex_col()
                .child(crate::ui::default_button(
                    "检查采样",
                    || true,
                    move || {
                        hidden.set(session.background.load(Ordering::Relaxed));
                    },
                ))
                .child(text(move || {
                    if hidden.get() {
                        "后台频率"
                    } else {
                        "前台频率"
                    }
                }))
        }

        let mut app = Headless::start(EngineConfig::new(Root::of::<Fixture>())).unwrap();
        for (state, expected) in [
            (Lifecycle::Background, "后台频率"),
            (Lifecycle::Inactive, "前台频率"),
            (Lifecycle::Background, "后台频率"),
            (Lifecycle::Active, "前台频率"),
        ] {
            app.set_environment("改变可见性", |env| env.lifecycle = state)?;
            app.press("检查采样")?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    struct Exited;

    impl KernelHandle for Exited {
        fn state(&mut self) -> KernelState {
            KernelState::Exited(ExitInfo {
                kind: ExitKind::Clean,
            })
        }
        fn wait_ready(&mut self, _: Duration) -> Result<(), WaitReadyError> {
            unreachable!()
        }
        fn stop(&mut self, _: Duration) -> Result<ExitInfo, StopError> {
            unreachable!()
        }
        fn logs(&self) -> Arc<LogRing> {
            unreachable!()
        }
    }

    #[test]
    fn pending_sample_precedes_exit_on_tick_and_failed_restart_admission() {
        for restart in [false, true] {
            let (tx, rx) = channel();
            let events = HostEvents::from(tx);
            let mut held = HeldProcess::adopt(Exited, ControlPlane::new("127.0.0.1:1", None), 0);
            let (tick_tx, _ticks) = sync_channel(0);
            let (sender, samples) = channel();
            held.monitor.worker = Some(Worker {
                tick: tick_tx,
                samples,
            });
            let totals = TrafficTotals {
                up_bytes: 27,
                down_bytes: 42,
            };
            sender
                .send(Sample::Traffic(None, TrafficTime::now(), None))
                .unwrap();
            sender.send(Sample::Uptime(Some(9))).unwrap();
            sender
                .send(Sample::Traffic(
                    Some(totals),
                    TrafficTime::now(),
                    Some(Readiness::Unreachable),
                ))
                .unwrap();
            let mut state = HostState::Running(held);
            if restart {
                assert!(!state.admit_restart(&events, "已退出"));
            } else {
                state = tick(state, &events, HostPolicy::production());
            }
            assert!(matches!(state, HostState::Idle));
            assert!(matches!(rx.try_recv(), Ok(KernelEvent::Traffic(None, _))));
            assert!(matches!(rx.try_recv(), Ok(KernelEvent::Uptime(Some(9)))));
            assert!(matches!(rx.try_recv(), Ok(KernelEvent::Traffic(Some(v), _)) if v == totals));
            assert!(matches!(rx.try_recv(), Ok(KernelEvent::Exited(_))));
        }
    }

    #[test]
    fn lost_worker_marks_gap_and_backs_off_without_reporting_kernel_failure() {
        let (tx, rx) = channel();
        let events = HostEvents::from(tx);
        let (tick, _) = sync_channel(0);
        let (_, samples) = channel();
        let mut monitor = Monitor {
            worker: Some(Worker { tick, samples }),
            retry_after: None,
        };
        let logs = LogRing::default();
        let control = ControlPlane::new("127.0.0.1:1", None);
        for _ in 0..2 {
            assert_eq!(
                monitor.poll(&control, HostPolicy::production(), &events, &logs),
                None
            );
            assert!(monitor.worker.is_none());
        }
        assert_eq!(logs.snapshot().lines.len(), 1);
        assert!(matches!(rx.try_recv(), Ok(KernelEvent::Traffic(None, _))));
        assert!(matches!(rx.try_recv(), Ok(KernelEvent::Uptime(None))));
        assert!(rx.try_recv().is_err());
    }
}
