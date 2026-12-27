use std::time::{Duration, Instant};

use crate::common::fake_kernel::{Host, spec};
use xrz_app::session::KernelCommand;

#[test]
fn controller_disconnect_stops_running_kernel() {
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    let factory = host.disconnect();

    let deadline = Instant::now() + Duration::from_secs(10);
    while factory.alive() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !factory.alive(),
        "控制端断开后内核仍存活（stop 调用 {} 次）",
        factory.stop_calls()
    );
    assert!(factory.stop_calls() >= 1, "控制端断开后应至少尝试停止一次");
}
