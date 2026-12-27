use crate::common::fake_kernel::{Host, spec};
use xrz_app::session::{KernelCommand, KernelEvent, Phase, StartStep};

#[test]
fn cancelled_start_with_failed_cleanup_requires_explicit_stop() {
    let host = Host::start();
    host.block_wait_ready();
    host.fail_next_stops(1);
    host.send(KernelCommand::Start(spec()));
    host.wait_until("WaitReady", |event| {
        matches!(event, KernelEvent::StartStep(StartStep::WaitReady))
    });
    host.cancel_start();
    let events = host.wait_stop_unconfirmed();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Stopped)))
    );
    assert!(host.alive());
    host.send(KernelCommand::Stop);
    host.wait_stopped();
    assert!(!host.alive());
    assert_eq!(host.spawns(), 1);
}

#[test]
fn cancelling_a_starting_kernel_reaps_the_process_and_returns_to_stopped() {
    let host = Host::start();
    host.block_wait_ready();
    host.send(KernelCommand::Start(spec()));
    let started = host.wait_until("WaitReady", |event| {
        matches!(event, KernelEvent::StartStep(StartStep::WaitReady))
    });
    assert!(
        started
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Starting))),
        "取消前应已进入 Starting：{started:?}"
    );

    host.cancel_start();
    let events = host.wait_until("Stopped", |event| {
        matches!(event, KernelEvent::StateChanged(Phase::Stopped))
    });
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, KernelEvent::StartFailed(_))),
        "取消启动不是失败，不得转发 StartFailed：{events:?}"
    );
    assert_eq!(host.stop_calls(), 1, "取消后必须停止并回收进程");
    assert!(!host.alive(), "取消后不得留下运行中的内核");
}
