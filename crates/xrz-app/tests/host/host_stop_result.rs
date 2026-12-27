use crate::common::fake_kernel::{Host, spec, stop_results, wait_stop_result};
use xrz_app::session::{KernelCommand, KernelEvent, Phase, StopOutcome};

#[test]
fn stop_request_on_idle_confirms_without_kernel() {
    let host = Host::start();
    host.send(KernelCommand::StopTracked(1));
    assert_eq!(wait_stop_result(&host, 1), Some(StopOutcome::Confirmed));
    assert_eq!(host.spawns(), 0);
}

#[test]
fn stop_request_on_running_confirms_after_stopped() {
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    host.send(KernelCommand::StopTracked(41));
    let events = host.wait_until("StopResult", |event| {
        matches!(event, KernelEvent::StopResult { request: 41, .. })
    });
    let results = stop_results(&events);
    assert_eq!(results.get(&41), Some(&StopOutcome::Confirmed));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Stopping))),
        "应先进入 Stopping：{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, KernelEvent::Exited(_))),
        "主动停止不得转发 Exited：{events:?}"
    );
    assert!(!host.alive());
}

#[test]
fn failed_request_reports_failure_and_retry_confirms() {
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    host.fail_next_stops(1);
    host.send(KernelCommand::StopTracked(1));
    match wait_stop_result(&host, 1) {
        Some(StopOutcome::Failed(_)) => {}
        other => panic!("应回填 Failed，实际 {other:?}"),
    }
    assert!(host.alive(), "失败后宿主仍持有进程");

    host.send(KernelCommand::StopTracked(2));
    assert_eq!(wait_stop_result(&host, 2), Some(StopOutcome::Confirmed));
    assert!(!host.alive());
    assert_eq!(host.spawns(), 1);
}

#[test]
fn concurrent_requests_each_get_their_own_result() {
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    host.send(KernelCommand::StopTracked(1));
    host.send(KernelCommand::StopTracked(2));
    let mut seen = 0;
    let events = host.wait_until("两个 StopResult", move |event| {
        if matches!(event, KernelEvent::StopResult { .. }) {
            seen += 1;
        }
        seen == 2
    });
    let results = stop_results(&events);
    assert_eq!(results.len(), 2, "每个请求都应有一条结果：{results:?}");
    assert_eq!(results.get(&1), Some(&StopOutcome::Confirmed));
    assert_eq!(results.get(&2), Some(&StopOutcome::Confirmed));
    assert_eq!(host.spawns(), 1, "并发停止不得触发新的 spawn");
}
