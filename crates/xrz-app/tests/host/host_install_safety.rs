use crate::common;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;

use crate::common::fake_kernel::{Host, install_outcome, spec};
use xrz_app::install::{InstallOutcome, InstallPlan, RollbackPlan, backup_path};
use xrz_app::session::KernelCommand;

const OLD: &[u8] = b"old-kernel-binary";
const NEW: &[u8] = b"new-kernel-binary";

fn install_plan(dir: &Path, socks_port: u16) -> InstallPlan {
    let target = dir.join("xun");
    let staged = dir.join("xun.download");
    fs::write(&target, OLD).expect("write target");
    fs::write(&staged, NEW).expect("write staged");
    InstallPlan {
        staged,
        target,
        spec: spec(),
        socks_port,
    }
}

fn assert_files(plan: &InstallPlan, target_bytes: &[u8], backup: bool) {
    assert_eq!(
        fs::read(&plan.target).expect("read target"),
        target_bytes,
        "目标二进制内容不符"
    );
    assert_eq!(
        backup_path(&plan.target).is_file(),
        backup,
        "备份存在性与预期不符：{:?}",
        backup_path(&plan.target)
    );
}

fn unused_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

fn spawn_socks_inbound() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind socks");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut greeting = [0u8; 3];
            if stream.read_exact(&mut greeting).is_err() {
                continue;
            }
            let _ = stream.write_all(&[5, 0]);
        }
    });
    port
}

#[test]
#[cfg(target_os = "linux")]
fn newly_read_only_directory_refuses_install_and_rollback_before_stop() {
    use std::os::unix::fs::PermissionsExt;
    use xrz_app::install::InstallEvent;
    use xrz_app::session::KernelEvent;

    let dir = common::temp_data_dir("readonly-before-stop");
    let plan = install_plan(&dir, unused_port());
    let backup = backup_path(&plan.target);
    fs::write(&backup, b"retained-backup").unwrap();
    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    for command in [
        KernelCommand::Install(Box::new(plan.clone())),
        KernelCommand::Rollback(Box::new(RollbackPlan {
            target: plan.target.clone(),
            spec: spec(),
            socks_port: plan.socks_port,
        })),
    ] {
        host.send(command);
        let events = host.wait_install_done();
        assert!(matches!(
            install_outcome(&events),
            InstallOutcome::Failed(reason) if reason.contains("不可写")
        ));
        assert!(!events.iter().any(|event| matches!(
            event,
            KernelEvent::StateChanged(_) | KernelEvent::Install(InstallEvent::Stage(_))
        )));
        assert_eq!(host.stop_calls(), 0);
        assert_eq!(host.spawns(), 1);
        assert!(host.alive());
        assert_files(&plan, OLD, true);
        assert_eq!(fs::read(&backup).unwrap(), b"retained-backup");
        assert_eq!(fs::read(&plan.staged).unwrap(), NEW);
    }
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn install_aborts_without_touching_files_when_stop_unconfirmed() {
    let dir = common::temp_data_dir("install-stop-fail");
    let plan = install_plan(&dir, unused_port());

    let host = Host::start();
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    host.fail_all_stops();
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::Failed(_)),
        "起手停止未确认应取消安装：{events:?}"
    );
    assert_files(&plan, OLD, false);
    assert_eq!(
        fs::read(&plan.staged).expect("read staged"),
        NEW,
        "暂存文件不应被消耗"
    );
    assert!(host.alive(), "未确认停止的进程仍应由宿主管理");

    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::Failed(_)),
        "停止未确认时再次安装必须被拒绝：{events:?}"
    );
    assert_files(&plan, OLD, false);
    assert_eq!(host.spawns(), 1, "取消的安装不得启动内核");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn install_rolls_back_when_new_kernel_fails_to_start() {
    let dir = common::temp_data_dir("install-rollback");
    let plan = install_plan(&dir, unused_port());

    let host = Host::start();
    host.fail_wait_ready(true);
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::RolledBack(_)),
        "新内核起不来应回滚：{events:?}"
    );
    assert_files(&plan, OLD, false);
    assert!(!host.alive());
    assert_eq!(host.spawns(), 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_backup_during_failed_probe_is_not_reported_as_restored() {
    let dir = common::temp_data_dir("install-missing-backup");
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let plan = install_plan(&dir, listener.local_addr().unwrap().port());
    let backup = backup_path(&plan.target);
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.read_exact(&mut [0; 3]).unwrap();
        fs::remove_file(backup).unwrap();
    });
    let host = Host::start();
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    peer.join().unwrap();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::RestoreFailed(reason) if reason.contains("还原备份失败"))
    );
    assert!(!host.alive());
    assert_files(&plan, NEW, false);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deferred_restore_reports_missing_backup_after_stop() {
    let dir = common::temp_data_dir("deferred-missing-backup");
    let plan = install_plan(&dir, unused_port());
    let host = Host::start();
    host.fail_wait_ready(true);
    host.fail_next_stops(1);
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    assert!(matches!(
        install_outcome(&host.wait_install_done()),
        InstallOutcome::Unresolved(_)
    ));
    fs::remove_file(backup_path(&plan.target)).unwrap();
    host.send(KernelCommand::Stop);
    assert!(matches!(
        install_outcome(&host.wait_install_done()),
        InstallOutcome::RestoreFailed(_)
    ));
    assert!(!host.alive());
    assert_eq!(host.spawns(), 1);
    assert_files(&plan, NEW, false);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unresolved_install_keeps_backup_and_settles_after_stop() {
    let dir = common::temp_data_dir("install-unresolved");
    let plan = install_plan(&dir, unused_port());

    let host = Host::start();
    host.fail_wait_ready(true);
    host.fail_next_stops(1);
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::Unresolved(_)),
        "回收未确认应报未回滚结局：{events:?}"
    );
    assert_files(&plan, NEW, true);
    assert!(host.alive(), "未确认退出的进程仍应由宿主管理");

    host.fail_all_stops();
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::Failed(_)),
        "事务未结算时再次安装必须被拒绝：{events:?}"
    );
    assert_files(&plan, NEW, true);

    host.send(KernelCommand::Start(spec()));
    host.wait_stop_unconfirmed();
    assert_eq!(host.spawns(), 1);

    host.fail_wait_ready(false);
    host.fail_next_stops(0);
    host.send(KernelCommand::Stop);
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::RolledBack(_)),
        "确认停止后应结算为已回滚：{events:?}"
    );
    assert_files(&plan, OLD, false);
    assert!(!host.alive());

    host.send(KernelCommand::Start(spec()));
    host.wait_running();
    assert_eq!(host.spawns(), 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rollback_stop_failure_keeps_backup_and_settles() {
    let dir = common::temp_data_dir("install-probe");
    let plan = install_plan(&dir, unused_port());

    let host = Host::start();
    host.fail_next_stops(1);
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::Unresolved(_)),
        "回滚被停止失败阻断应报未回滚结局：{events:?}"
    );
    assert_files(&plan, NEW, true);
    assert!(host.alive());

    host.send(KernelCommand::Stop);
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::RolledBack(_)),
        "确认停止后应结算为已回滚：{events:?}"
    );
    assert_files(&plan, OLD, false);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn install_commits_when_probe_handshake_succeeds() {
    let socks_port = spawn_socks_inbound();
    let dir = common::temp_data_dir("install-commit");
    let plan = install_plan(&dir, socks_port);

    let host = Host::start();
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::Installed),
        "自检通过应安装成功：{events:?}"
    );
    assert_files(&plan, NEW, true);
    assert_eq!(
        fs::read(backup_path(&plan.target)).expect("read backup"),
        OLD,
        "更新成功应保留旧内核备份"
    );
    assert!(!host.alive(), "原本未运行：自检后应停掉");
    assert_eq!(host.spawns(), 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn install_reports_warning_when_final_stop_unconfirmed() {
    let socks_port = spawn_socks_inbound();
    let dir = common::temp_data_dir("install-stop-warning");
    let plan = install_plan(&dir, socks_port);

    let host = Host::start();
    host.fail_next_stops(1);
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(
            install_outcome(&events),
            InstallOutcome::InstalledWithWarning(_)
        ),
        "收尾停止未确认应报已更新但有警告：{events:?}"
    );
    assert_files(&plan, NEW, true);
    assert!(host.alive(), "未确认退出的自检进程仍应由宿主管理");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn manual_rollback_restores_the_backup_and_removes_it_on_success() {
    let socks_port = spawn_socks_inbound();
    let dir = common::temp_data_dir("install-manual-rollback");
    let plan = install_plan(&dir, socks_port);

    let host = Host::start();
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::Installed),
        "准备阶段应安装成功：{events:?}"
    );
    assert_files(&plan, NEW, true);

    host.send(KernelCommand::Rollback(Box::new(RollbackPlan {
        target: plan.target.clone(),
        spec: spec(),
        socks_port,
    })));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::Installed),
        "手动回退成功应结算为已安装：{events:?}"
    );
    assert_files(&plan, OLD, false);
    assert_eq!(host.spawns(), 2, "回退应启动旧内核做自检");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn manual_rollback_failure_restores_the_newer_kernel() {
    let socks_port = spawn_socks_inbound();
    let dir = common::temp_data_dir("install-manual-rollback-fail");
    let plan = install_plan(&dir, socks_port);

    let host = Host::start();
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    let events = host.wait_install_done();
    assert!(matches!(
        install_outcome(&events),
        InstallOutcome::Installed
    ));

    host.fail_wait_ready(true);
    host.send(KernelCommand::Rollback(Box::new(RollbackPlan {
        target: plan.target.clone(),
        spec: spec(),
        socks_port,
    })));
    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::RolledBack(_)),
        "旧内核启动失败应还原较新的内核：{events:?}"
    );
    assert_files(&plan, NEW, false);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn queued_install_finishes_before_later_exit_stop() {
    let dir = common::temp_data_dir("install-then-exit-stop");
    let plan = install_plan(&dir, unused_port());

    let host = Host::start();
    host.fail_wait_ready(true);
    host.send(KernelCommand::Install(Box::new(plan.clone())));
    host.send(KernelCommand::StopTracked(7));

    let events = host.wait_install_done();
    assert!(
        matches!(install_outcome(&events), InstallOutcome::RolledBack(_)),
        "已排队的安装应走到安全结局：{events:?}"
    );
    assert_files(&plan, OLD, false);
    assert_eq!(host.spawns(), 1, "退出相关命令不得触发第二个内核");

    let stop = common::fake_kernel::wait_stop_result(&host, 7);
    assert_eq!(stop, Some(xrz_app::session::StopOutcome::Confirmed));

    let _ = fs::remove_dir_all(&dir);
}
