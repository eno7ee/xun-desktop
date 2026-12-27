use crate::common;

use crate::common::host::{
    handshake_ok, spawn_host_thread, spec_for, wait_stopped, wait_until_running,
};

use xrz_app::session::{KernelCommand, KernelEvent, Phase};

#[test]
fn stop_emits_stopped_and_never_exited() {
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };
    let ports = common::free_ports(3);
    let (socks, api, _spare) = (ports[0], ports[1], ports[2]);
    let (spec, dir) = spec_for(&kernel, "stop-disconnect", "disconnect", socks, api);

    let (command_tx, event_rx) = spawn_host_thread();

    command_tx
        .send(KernelCommand::Start(spec))
        .expect("send start");
    wait_until_running(&event_rx);
    assert!(handshake_ok(socks), "SOCKS 入站应可握手");

    command_tx.send(KernelCommand::Stop).expect("send stop");
    let stop_events = wait_stopped(&event_rx);
    assert!(
        stop_events
            .iter()
            .any(|e| matches!(e, KernelEvent::StateChanged(Phase::Stopping))),
        "断开应先经历 Stopping：{stop_events:?}"
    );
    assert!(
        !stop_events
            .iter()
            .any(|e| matches!(e, KernelEvent::Exited(_))),
        "主动断开不得转发 Exited 事件（退出码参与异常分类即真机误报复现）：{stop_events:?}"
    );

    assert!(
        !handshake_ok(socks),
        "SOCKS 端口 {socks} 仍可握手——内核进程未终止"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
