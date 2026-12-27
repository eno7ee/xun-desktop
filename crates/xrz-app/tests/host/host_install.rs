use crate::common;

use std::fs;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use xrz_app::install::{
    InstallEvent, InstallOutcome, InstallPlan, InstallStage, RollbackPlan, backup_path, stage_path,
};
use xrz_app::session::{KernelCommand, KernelEvent, Phase, run_host_loop};
use xrz_core::SpawnSpec;
use xrz_model::{Node, Settings, assemble};
use xrz_share::parse;

const TIMEOUT: Duration = Duration::from_secs(30);

struct Collected {
    stages: Vec<InstallStage>,
    phases: Vec<Phase>,
    outcome: Option<InstallOutcome>,
    restoring_at: Option<usize>,
}

fn collect_install(rx: &Receiver<KernelEvent>) -> Collected {
    let deadline = Instant::now() + TIMEOUT;
    let mut collected = Collected {
        stages: Vec::new(),
        phases: Vec::new(),
        outcome: None,
        restoring_at: None,
    };
    while Instant::now() < deadline {
        let event = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match event {
            KernelEvent::Install(InstallEvent::Stage(stage)) => {
                if stage == InstallStage::Restoring {
                    collected.restoring_at = Some(collected.phases.len());
                }
                collected.stages.push(stage);
            }
            KernelEvent::Install(InstallEvent::Done(outcome)) => {
                collected.outcome = Some(outcome);
                return collected;
            }
            KernelEvent::StateChanged(phase) => collected.phases.push(phase),
            _ => {}
        }
    }
    collected
}

fn wait_running(rx: &Receiver<KernelEvent>) {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(KernelEvent::StateChanged(Phase::Running)) => return,
            Ok(KernelEvent::StateChanged(Phase::Failed(_, reason))) => {
                panic!("启动失败：{reason:?}")
            }
            Ok(_) => continue,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => panic!("宿主线程提前退出"),
        }
    }
    panic!("等待 Running 超时");
}

fn spec_for(target: &Path, tag: &str, socks_port: u16, http_port: u16, api_port: u16) -> SpawnSpec {
    let node = Node::from(
        parse(&format!(
            "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:1\
             ?type=tcp&security=reality&pbk={}\
             &sid=6ba85179&sni=www.microsoft.com&fp=chrome#{tag}",
            common::TEST_REALITY_PUBLIC_KEY
        ))
        .expect("parse"),
    );
    let settings = Settings {
        socks_port,
        http_port,
        api_port,
        ..Settings::default()
    };
    let cfg = assemble(Some(&node), &settings).expect("assemble");
    let dir = common::temp_data_dir(&format!("install-{tag}"));
    let config_path = dir.join("config.json");
    fs::write(
        &config_path,
        serde_json::to_string_pretty(&cfg.json).expect("serialize"),
    )
    .expect("write config");
    SpawnSpec {
        kernel_path: target.to_path_buf(),
        config_path,
        api_addr: cfg.api_addr,
        bearer: Some(cfg.token),
        log_level: cfg.log_level.as_cli_str().to_owned(),
        pidfile: None,
    }
}

fn copy_with_marker(from: &Path, to: &Path, marker: &[u8]) {
    use std::io::Write;
    copy_file(from, to);
    fs::OpenOptions::new()
        .append(true)
        .open(to)
        .unwrap()
        .write_all(marker)
        .unwrap();
}

fn copy_file(from: &Path, to: &Path) {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    fs::copy(from, to).expect("copy");
}

fn spawn_host() -> (
    Sender<KernelCommand>,
    Receiver<KernelEvent>,
    thread::JoinHandle<()>,
) {
    let (event_tx, event_rx) = channel();
    let (command_tx, command_rx) = channel();
    let handle = thread::Builder::new()
        .name("host-under-test".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_host_loop(event_tx, command_rx);
            }));
            assert!(result.is_ok(), "宿主线程 panic");
        })
        .expect("spawn host");
    (command_tx, event_rx, handle)
}

fn inbound_ok(port: u16) -> bool {
    xrz_core::probe_socks5_inbound(&format!("127.0.0.1:{port}"), Duration::from_secs(3))
        .handshake_ok()
}

fn install_plan(staged: &Path, target: &Path, spec: SpawnSpec, socks_port: u16) -> KernelCommand {
    KernelCommand::Install(Box::new(InstallPlan {
        staged: staged.to_path_buf(),
        target: target.to_path_buf(),
        spec,
        socks_port,
    }))
}

#[test]
fn install_swaps_the_binary_and_keeps_the_kernel_running() {
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };
    let ports = common::free_ports(3);
    let (socks, http, api) = (ports[0], ports[1], ports[2]);
    let dir = common::temp_data_dir("install-ok");
    let name = kernel.file_name().expect("kernel file name");
    let target = dir.join("bin").join(name);
    let staged = dir.join("download").join(name);
    copy_file(&kernel, &target);
    copy_with_marker(&kernel, &staged, b"\n# installed\n");
    let old_bytes = fs::read(&target).expect("read old");

    let spec = spec_for(&target, "ok", socks, http, api);
    let (commands, events, host) = spawn_host();
    commands
        .send(KernelCommand::Start(spec.clone()))
        .expect("start");
    wait_running(&events);

    commands
        .send(install_plan(&staged, &target, spec, socks))
        .expect("install");

    let collected = collect_install(&events);
    assert_eq!(
        collected.outcome,
        Some(InstallOutcome::Installed),
        "阶段：{:?}，相位：{:?}",
        collected.stages,
        collected.phases
    );
    assert_eq!(
        collected.stages,
        vec![
            InstallStage::Stopping,
            InstallStage::BackingUp,
            InstallStage::Swapping,
            InstallStage::Starting,
            InstallStage::Probing,
        ]
    );

    let new_bytes = fs::read(&target).expect("read target");
    assert_eq!(
        new_bytes,
        fs::read(&staged).expect("read staged"),
        "目标应为新二进制"
    );
    assert_ne!(new_bytes, old_bytes, "目标应已被替换");
    assert_eq!(
        fs::read(backup_path(&target)).expect("read backup"),
        old_bytes,
        ".bak 应保留旧内核用于手动回退"
    );
    assert!(!stage_path(&target).exists(), "暂存名应已被 rename 消耗");
    assert!(inbound_ok(socks), "新内核的 SOCKS 入站应可用");

    commands.send(KernelCommand::Shutdown).expect("shutdown");
    host.join().expect("host thread");
}

#[test]
fn install_rolls_back_when_the_new_binary_cannot_start() {
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };
    let ports = common::free_ports(3);
    let (socks, http, api) = (ports[0], ports[1], ports[2]);
    let dir = common::temp_data_dir("install-rollback");
    let name = kernel.file_name().expect("kernel file name");
    let target = dir.join("bin").join(name);
    let staged = dir.join("download").join(name);
    copy_file(&kernel, &target);
    fs::create_dir_all(staged.parent().expect("parent")).expect("mkdir");
    fs::write(&staged, b"this is not a kernel binary\n").expect("write bad kernel");
    let old_bytes = fs::read(&target).expect("read old");

    let spec = spec_for(&target, "rollback", socks, http, api);
    let (commands, events, host) = spawn_host();
    commands
        .send(KernelCommand::Start(spec.clone()))
        .expect("start");
    wait_running(&events);

    commands
        .send(install_plan(&staged, &target, spec, socks))
        .expect("install");

    let collected = collect_install(&events);
    assert!(
        matches!(collected.outcome, Some(InstallOutcome::RolledBack(_))),
        "阶段：{:?}，结局：{:?}，相位：{:?}",
        collected.stages,
        collected.outcome,
        collected.phases
    );
    assert_eq!(
        collected.stages,
        vec![
            InstallStage::Stopping,
            InstallStage::BackingUp,
            InstallStage::Swapping,
            InstallStage::Starting,
            InstallStage::Restoring,
        ]
    );
    let restoring_at = collected.restoring_at.expect("应进入恢复阶段");
    assert_eq!(
        &collected.phases[restoring_at..],
        &[Phase::Starting, Phase::Running],
        "回滚完成前旧内核应重新启动并就绪"
    );

    assert_eq!(
        fs::read(&target).expect("read target"),
        old_bytes,
        "应还原旧二进制"
    );
    assert!(!backup_path(&target).exists(), "备份已顶回原位");
    assert!(!stage_path(&target).exists(), "暂存名应已被 rename 消耗");
    assert!(inbound_ok(socks), "旧内核应重新可用");

    commands.send(KernelCommand::Shutdown).expect("shutdown");
    host.join().expect("host thread");
}

#[test]
fn manual_rollback_swaps_back_the_backup_and_keeps_the_kernel_running() {
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };
    let ports = common::free_ports(3);
    let (socks, http, api) = (ports[0], ports[1], ports[2]);
    let dir = common::temp_data_dir("install-manual-rollback");
    let name = kernel.file_name().expect("kernel file name");
    let target = dir.join("bin").join(name);
    copy_with_marker(&kernel, &target, b"\n# current\n");
    let backup = backup_path(&target);
    copy_with_marker(&kernel, &backup, b"\n# previous\n");
    let backup_bytes = fs::read(&backup).expect("read backup");

    let spec = spec_for(&target, "manual-rollback", socks, http, api);
    let (commands, events, host) = spawn_host();
    commands
        .send(KernelCommand::Start(spec.clone()))
        .expect("start");
    wait_running(&events);

    commands
        .send(KernelCommand::Rollback(Box::new(RollbackPlan {
            target: target.clone(),
            spec,
            socks_port: socks,
        })))
        .expect("rollback");

    let collected = collect_install(&events);
    assert_eq!(
        collected.outcome,
        Some(InstallOutcome::Installed),
        "阶段：{:?}，相位：{:?}",
        collected.stages,
        collected.phases
    );
    assert_eq!(
        collected.stages,
        vec![
            InstallStage::Stopping,
            InstallStage::Swapping,
            InstallStage::Starting,
            InstallStage::Probing,
        ]
    );
    assert_eq!(
        fs::read(&target).expect("read target"),
        backup_bytes,
        "目标应换成旧内核"
    );
    assert!(!backup.exists(), "回退成功后 .bak 应移除");
    assert!(inbound_ok(socks), "回退后的内核应继续可用");

    commands.send(KernelCommand::Shutdown).expect("shutdown");
    host.join().expect("host thread");
}
