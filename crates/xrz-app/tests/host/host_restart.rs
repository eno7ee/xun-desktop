use crate::common;

use crate::common::host::{
    handshake_ok, spawn_host_thread, spec_for, wait_stopped, wait_until_running,
};

use xrz_app::session::{KernelCommand, KernelEvent, Phase};

#[test]
fn a_restart_after_the_previous_process_exited_never_becomes_a_start() {
    check_exited_restart(true);
}

#[test]
fn restart_checks_for_exit_before_the_next_host_tick() {
    check_exited_restart(false);
}

fn check_exited_restart(wait_for_tick: bool) {
    use common::fake_kernel::{Host, spec};
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();
    if wait_for_tick {
        host.simulate_late_exit();
        host.wait_until("进程退出", |event| {
            matches!(event, KernelEvent::Exited(_))
        });
        host.send(KernelCommand::Restart(spec()));
    } else {
        host.with_state(|state| {
            state.alive = false;
            host.send(KernelCommand::Restart(spec()));
        });
    }
    let events = host.wait_until("拒绝重启", |event| {
        matches!(
            event,
            KernelEvent::StartFailed(_) | KernelEvent::StateChanged(Phase::Starting)
        )
    });
    assert!(
        matches!(events.last(), Some(KernelEvent::StartFailed(reason)) if reason.contains("原内核已退出"))
    );
    if !wait_for_tick {
        assert!(events.iter().any(|e| matches!(e, KernelEvent::Exited(_))));
    }
    assert_eq!(host.stop_calls(), 0);
    assert_eq!(host.spawns(), 1);
    host.send(KernelCommand::Start(spec()));
    host.wait_running();
    assert_eq!(host.spawns(), 2);
}

#[test]
fn restart_switches_kernel_process() {
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };
    let ports = common::free_ports(4);
    let (socks1, api1, socks2, api2) = (ports[0], ports[1], ports[2], ports[3]);
    let (spec1, dir1) = spec_for(&kernel, "restart-one", "one", socks1, api1);
    let (spec2, dir2) = spec_for(&kernel, "restart-two", "two", socks2, api2);

    let (command_tx, event_rx) = spawn_host_thread();

    command_tx
        .send(KernelCommand::Start(spec1))
        .expect("send start");
    let first_events = wait_until_running(&event_rx);
    assert!(
        !first_events
            .iter()
            .any(|e| matches!(e, KernelEvent::StateChanged(Phase::Stopping))),
        "首次 Start 不应经历 Stopping：{first_events:?}"
    );
    assert!(handshake_ok(socks1), "节点一的 SOCKS 入站应可握手");

    command_tx
        .send(KernelCommand::Restart(spec2))
        .expect("send restart");
    let restart_events = wait_until_running(&event_rx);
    let saw_stopping = restart_events
        .iter()
        .any(|e| matches!(e, KernelEvent::StateChanged(Phase::Stopping)));
    let saw_starting = restart_events
        .iter()
        .any(|e| matches!(e, KernelEvent::StateChanged(Phase::Starting)));
    assert!(
        saw_stopping,
        "Restart 应先经历 Stopping：{restart_events:?}"
    );
    assert!(
        saw_starting,
        "Restart 应再经历 Starting：{restart_events:?}"
    );

    assert!(
        !handshake_ok(socks1),
        "旧 SOCKS 端口 {socks1} 仍可握手——旧内核进程未终止"
    );
    assert!(handshake_ok(socks2), "新 SOCKS 端口 {socks2} 应可握手");

    command_tx
        .send(KernelCommand::Shutdown)
        .expect("send shutdown");
    let shutdown_events = wait_stopped(&event_rx);
    assert!(
        !shutdown_events
            .iter()
            .any(|e| matches!(e, KernelEvent::Exited(_))),
        "主动关停不应转发 Exited 事件：{shutdown_events:?}"
    );

    let _ = std::fs::remove_dir_all(&dir1);
    let _ = std::fs::remove_dir_all(&dir2);
}
