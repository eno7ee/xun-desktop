mod common;

use std::time::Duration;

use xrz_core::{ExitKind, KernelState};

const READY_TIMEOUT: Duration = Duration::from_secs(15);
const GRACE: Duration = Duration::from_secs(5);

#[test]
fn spawn_ready_stop_is_clean() {
    let kernel = match common::kernel_bin() {
        Some(_) => common::render_config(Some("itest-token")),
        None => {
            eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
            return;
        }
    };

    let mut process = xrz_core::KernelProcess::spawn(kernel.spec.clone()).expect("spawn");
    process.wait_ready(READY_TIMEOUT).expect("wait_ready");

    assert_eq!(process.state(), KernelState::Running);
    assert!(
        !process.logs().snapshot().lines.is_empty(),
        "内核日志应有输出"
    );

    let exit = process.stop(GRACE).expect("stop");
    assert_eq!(exit.kind, ExitKind::Clean, "SIGTERM 优雅关停应退出码 0");
    assert_eq!(process.state(), KernelState::Exited(exit.clone()));
}

#[test]
fn bad_config_fails_ready_fast_with_log_tail() {
    let kernel = match common::kernel_bin() {
        Some(_) => common::render_bad_config(),
        None => {
            eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
            return;
        }
    };

    let mut process = xrz_core::KernelProcess::spawn(kernel.spec.clone()).expect("spawn");
    let err = process
        .wait_ready(READY_TIMEOUT)
        .expect_err("坏配置必须失败");

    match err {
        xrz_core::WaitReadyError::ExitedEarly { exit, log_tail } => {
            assert_eq!(
                exit.kind,
                ExitKind::Error(1),
                "配置非法应报运行错误（退出码 1），实际 {exit:?}"
            );
            assert!(!log_tail.is_empty(), "ExitedEarly 应携带日志尾辅助排障");
        }
        other => panic!("应报 ExitedEarly，实际 {other:?}"),
    }
}

#[test]
fn stop_is_idempotent_on_exited_process() {
    let kernel = match common::kernel_bin() {
        Some(_) => common::render_config(None),
        None => {
            eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
            return;
        }
    };

    let mut process = xrz_core::KernelProcess::spawn(kernel.spec.clone()).expect("spawn");
    process.wait_ready(READY_TIMEOUT).expect("wait_ready");
    let first = process.stop(GRACE).expect("first stop");
    assert_eq!(first.kind, ExitKind::Clean);

    let second = process.stop(GRACE).expect("second stop");
    assert_eq!(second.kind, ExitKind::Clean);
}
