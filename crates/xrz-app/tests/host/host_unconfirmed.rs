use crate::common::fake_kernel::{Host, assert_no_exited, spec};
use xrz_app::session::{KernelCommand, KernelEvent, Phase};

#[test]
fn stop_failure_keeps_process_and_refuses_replacement_start() {
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();
    assert_eq!(host.spawns(), 1);

    host.fail_next_stops(1);
    host.send(KernelCommand::Stop);
    let events = host.wait_stop_unconfirmed();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Stopping))),
        "停止失败前应先经 Stopping：{events:?}"
    );
    assert_no_exited(&events);
    assert!(host.alive(), "未确认停止时进程必须仍在宿主管理下");

    host.send(KernelCommand::Start(spec()));
    let events = host.wait_stop_unconfirmed();
    assert_eq!(host.stop_calls(), 1, "启动请求不能隐式重试停止");
    assert_eq!(host.spawns(), 1, "未确认退出时不得启动替代进程：{events:?}");
    assert!(host.alive());

    host.send(KernelCommand::Stop);
    let events = host.wait_stopped();
    assert_no_exited(&events);
    assert!(!host.alive(), "重试停止成功后进程应已退出");
    assert_eq!(host.spawns(), 1, "重试停止不应触发新的 spawn");
    assert_eq!(host.stop_calls(), 2);
}

#[test]
fn late_exit_after_failed_stop_settles_to_stopped() {
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    host.fail_next_stops(1);
    host.send(KernelCommand::Stop);
    host.wait_stop_unconfirmed();

    host.simulate_late_exit();
    let events = host.wait_stopped();
    assert_no_exited(&events);
    assert_eq!(host.spawns(), 1);

    host.send(KernelCommand::Start(spec()));
    host.wait_running();
    assert_eq!(host.spawns(), 2);
}

#[test]
fn cleanup_failure_keeps_process_and_blocks_start() {
    let host = Host::start();
    host.fail_wait_ready(true);
    host.fail_all_stops();
    host.send(KernelCommand::Start(spec()));
    let events = host.wait_stop_unconfirmed();
    assert_eq!(host.spawns(), 1);
    assert!(host.alive(), "回收未确认时进程必须留在宿主手里");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::StopUnconfirmed(reason)) if reason.contains("注入的停止失败"))),
        "必须保留回收失败原因：{events:?}"
    );

    host.send(KernelCommand::Start(spec()));
    host.wait_stop_unconfirmed();
    assert_eq!(host.spawns(), 1, "残留进程未确认退出时不得启动替代进程");

    host.fail_wait_ready(false);
    host.fail_next_stops(0);
    host.send(KernelCommand::Stop);
    host.wait_stopped();
    host.send(KernelCommand::Start(spec()));
    let events = host.wait_running();
    assert_no_exited(&events);
    assert_eq!(host.spawns(), 2);
    assert!(host.alive());
}

#[test]
fn restart_refuses_when_stop_unconfirmed() {
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    host.fail_next_stops(1);
    host.send(KernelCommand::Restart(spec()));
    let events = host.wait_stop_unconfirmed();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Stopping))),
        "重启应先尝试停止：{events:?}"
    );
    assert_eq!(
        host.spawns(),
        1,
        "旧进程未确认退出时不得启动新配置：{events:?}"
    );
    assert!(host.alive());
}

#[test]
fn normal_stop_still_settles_to_stopped() {
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    host.send(KernelCommand::Stop);
    let events = host.wait_stopped();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Stopping))),
        "断开应先经历 Stopping：{events:?}"
    );
    assert_no_exited(&events);
    assert!(!host.alive());

    host.send(KernelCommand::Start(spec()));
    host.wait_running();
    assert_eq!(host.spawns(), 2, "正常停止后应能重新启动");
}
