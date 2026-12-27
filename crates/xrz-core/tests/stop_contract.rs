#![cfg(unix)]

use std::time::Duration;

use xrz_core::{ExitKind, KernelProcess, KernelState, SpawnSpec, WaitReadyError};

const READY_TIMEOUT: Duration = Duration::from_millis(400);
const TINY_GRACE: Duration = Duration::from_millis(200);
const LONG_SLEEP: &str = "sleep 30";

fn sh_spec(script: &str) -> SpawnSpec {
    SpawnSpec {
        kernel_path: "sh".into(),
        config_path: script.into(),
        api_addr: "127.0.0.1:1".into(),
        bearer: None,
        log_level: "info".into(),
        pidfile: None,
    }
}

#[test]
fn wait_ready_timeout_keeps_process_manageable() {
    let mut process = KernelProcess::spawn(sh_spec(LONG_SLEEP)).expect("spawn");
    let error = process
        .wait_ready(READY_TIMEOUT)
        .expect_err("控制面不可达必超时");
    assert!(
        matches!(error, WaitReadyError::Timeout { .. }),
        "应报 Timeout，实际 {error:?}"
    );
    assert_eq!(
        process.state(),
        KernelState::Starting,
        "超时后进程应仍在启动态（未退出）"
    );
    let exit = process.stop(TINY_GRACE).expect("超时后停止应确认退出");
    assert!(
        !matches!(exit.kind, ExitKind::Error(_)),
        "助手进程被信号终止，不应归类为错误退出：{exit:?}"
    );
}

#[test]
fn wait_ready_reports_early_exit_with_exit_code() {
    let mut process = KernelProcess::spawn(sh_spec(
        "echo starting; (sleep 0.15; echo 'bind: address already in use' >&2) & exit 3",
    ))
    .expect("spawn");
    let error = process
        .wait_ready(Duration::from_secs(5))
        .expect_err("立即退出的进程必报提前退出");
    match error {
        WaitReadyError::ExitedEarly { exit, log_tail } => {
            assert!(log_tail.iter().any(|line| line.contains("starting")));
            assert!(
                log_tail
                    .iter()
                    .any(|line| line.contains("bind: address already in use")),
                "{log_tail:?}"
            );
            assert_eq!(exit.kind, ExitKind::Error(3), "退出码应原样归类");
        }
        other => panic!("应报 ExitedEarly，实际 {other:?}"),
    }
}

#[test]
fn stop_escalates_to_sigkill_when_sigterm_is_ignored() {
    let mut process =
        KernelProcess::spawn(sh_spec("trap \"\" TERM; sleep 5 & wait")).expect("spawn");
    std::thread::sleep(Duration::from_millis(100));
    let exit = process.stop(TINY_GRACE).expect("升级强杀后应确认退出");
    assert_eq!(
        exit.kind,
        ExitKind::Signaled(9),
        "SIGTERM 被忽略时应由 SIGKILL（9）收场：{exit:?}"
    );
}

#[test]
fn stop_is_idempotent_on_already_exited_process() {
    let mut process = KernelProcess::spawn(sh_spec("exit 0")).expect("spawn");
    let mut reaped = false;
    for _ in 0..100 {
        if matches!(process.state(), KernelState::Exited(_)) {
            reaped = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(reaped, "助手进程应在有界时间内退出并被收尸");

    let first = process.stop(TINY_GRACE).expect("对已退出进程 stop 应幂等");
    assert_eq!(first.kind, ExitKind::Clean);
    let second = process.stop(TINY_GRACE).expect("重复 stop 仍幂等");
    assert_eq!(second.kind, ExitKind::Clean);
}
