#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use xrz_core::SpawnSpec;
use xrz_model::{Node, Settings, assemble};
use xrz_share::parse;

use xrz_app::session::{KernelCommand, KernelEvent, Phase, run_host_loop};

const TIMEOUT: Duration = Duration::from_secs(20);

pub fn wait_until_running(rx: &Receiver<KernelEvent>) -> Vec<KernelEvent> {
    let deadline = Instant::now() + TIMEOUT;
    let mut collected = Vec::new();
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(event) => {
                let running = matches!(event, KernelEvent::StateChanged(Phase::Running));
                collected.push(event);
                if running {
                    return collected;
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => panic!("宿主线程提前退出"),
        }
    }
    panic!("等待 Running 超时（已收集 {collected:?}）");
}

pub fn wait_stopped(rx: &Receiver<KernelEvent>) -> Vec<KernelEvent> {
    let deadline = Instant::now() + TIMEOUT;
    let mut collected = Vec::new();
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(event) => {
                let stopped = matches!(event, KernelEvent::StateChanged(Phase::Stopped));
                collected.push(event);
                if stopped {
                    return collected;
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => panic!("宿主线程在 Stopped 前提前退出"),
        }
    }
    panic!("等待 Stopped 超时（已收集 {collected:?}）");
}

pub fn spec_for(
    kernel: &Path,
    dir_tag: &str,
    tag: &str,
    socks_port: u16,
    api_port: u16,
) -> (SpawnSpec, PathBuf) {
    let node = Node::from(
        parse(&format!(
            "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:1\
             ?type=tcp&security=reality&pbk={}\
             &sid=6ba85179&sni=www.microsoft.com&fp=chrome#{tag}",
            super::TEST_REALITY_PUBLIC_KEY
        ))
        .expect("parse"),
    );
    let settings = Settings {
        socks_port,
        http_port: super::free_ports(1)[0],
        api_port,
        ..Settings::default()
    };
    let cfg = assemble(Some(&node), &settings).expect("assemble");
    let dir = super::temp_data_dir(dir_tag);
    let config_path = dir.join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&cfg.json).expect("serialize"),
    )
    .expect("write config");
    (
        SpawnSpec {
            kernel_path: kernel.to_path_buf(),
            config_path: config_path.clone(),
            api_addr: cfg.api_addr,
            bearer: Some(cfg.token),
            log_level: cfg.log_level.as_cli_str().to_owned(),
            pidfile: None,
        },
        dir,
    )
}

pub fn handshake_ok(port: u16) -> bool {
    xrz_core::probe_socks5(
        &format!("127.0.0.1:{port}"),
        "www.example.com",
        443,
        Duration::from_secs(3),
    )
    .handshake_ok()
}

pub fn spawn_host_thread() -> (Sender<KernelCommand>, Receiver<KernelEvent>) {
    let (event_tx, event_rx) = channel();
    let (command_tx, command_rx) = channel();
    std::thread::Builder::new()
        .name("host-under-test".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_host_loop(event_tx, command_rx)
            }));
            if let Err(payload) = result {
                let message = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()));
                eprintln!("宿主线程 panic: {:?}", message);
            }
        })
        .expect("spawn host");
    (command_tx, event_rx)
}
