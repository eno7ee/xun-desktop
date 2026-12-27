mod common;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use xrz_core::{ControlPlane, ExitKind, KernelProcess, KernelState, SpawnSpec};

const READY_TIMEOUT: Duration = Duration::from_secs(15);
const GRACE: Duration = Duration::from_secs(5);
const RELAY_SETTLE: Duration = Duration::from_secs(6);
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

struct TempConfig(PathBuf);

impl TempConfig {
    fn write(value: &Value) -> Self {
        let path = std::env::temp_dir().join(format!(
            "xrz-e2e-{}-{}.json",
            std::process::id(),
            value["inbounds"][0]["port"].as_u64().unwrap_or(0)
        ));
        std::fs::write(
            &path,
            serde_json::to_string_pretty(value).expect("serialize"),
        )
        .expect("write");
        Self(path)
    }
}

impl Drop for TempConfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn spawn_loop_listener(echo: bool) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { break };
            if !echo {
                thread::spawn(move || {
                    thread::sleep(Duration::from_secs(5));
                    drop(conn);
                });
                continue;
            }
            thread::spawn(move || {
                let mut conn = conn;
                let _ = conn.set_read_timeout(Some(Duration::from_secs(3)));
                let mut buf = [0u8; 4096];
                loop {
                    match conn.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if conn.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    port
}

fn prepare_config(mut config: Value, api_addr: &str, token: &str, is_server: bool) -> Value {
    config["api"] = json!({ "listen": api_addr, "token": token });
    config["shutdownGracePeriod"] = json!(5);
    if is_server {
        for outbound in config["outbounds"]
            .as_array_mut()
            .expect("server outbounds")
        {
            if outbound["protocol"] == "freedom" {
                outbound["settings"]["finalRules"] = json!([{ "action": "allow" }]);
            }
        }
    }
    config
}

#[test]
fn reserved_ports_are_distinct_and_held_together() {
    let (ports, listeners) = common::reserve_ports::<4>();
    for (i, port) in ports.iter().enumerate() {
        assert!(!ports[..i].contains(port));
        assert_eq!(listeners[i].local_addr().expect("addr").port(), *port);
    }
}

#[test]
fn reality_full_loop_relay_and_counters() {
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };

    let fallback_port = spawn_loop_listener(false);
    let echo_port = spawn_loop_listener(true);
    let ([socks_port, client_api_port], client_ports) = common::reserve_ports();
    let ([server_listen_port, server_api_port], server_ports) = common::reserve_ports();
    let client_api_addr = format!("127.0.0.1:{client_api_port}");
    let server_api_addr = format!("127.0.0.1:{server_api_port}");

    let server_path =
        std::env::temp_dir().join(format!("xrz-e2e-server-{}.json", std::process::id()));
    let gen_output = Command::new(&kernel)
        .args([
            "genconfig",
            "--port",
            &server_listen_port.to_string(),
            "--listen",
            "127.0.0.1",
            "--uuid",
            common::TEST_UUID,
            "--dest",
            &format!("127.0.0.1:{fallback_port}"),
            "--server-names",
            "127.0.0.1",
            "--server-addr",
            "127.0.0.1",
            "-o",
        ])
        .arg(&server_path)
        .output()
        .expect("run genconfig");
    assert!(
        gen_output.status.success(),
        "genconfig 失败: {}",
        String::from_utf8_lossy(&gen_output.stderr)
    );
    let share_link = String::from_utf8_lossy(&gen_output.stdout)
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("vless://"))
        .expect("genconfig stdout 应含分享链接")
        .to_string();

    let client_path =
        std::env::temp_dir().join(format!("xrz-e2e-client-{}.json", std::process::id()));
    let imported = Command::new(&kernel)
        .args(["import", "-o"])
        .arg(&client_path)
        .args(["--socks-port", &socks_port.to_string()])
        .arg(&share_link)
        .output()
        .expect("run import");
    assert!(
        imported.status.success(),
        "import 失败: {}",
        String::from_utf8_lossy(&imported.stderr)
    );

    let server_raw: Value =
        serde_json::from_str(&std::fs::read_to_string(&server_path).expect("read server config"))
            .expect("parse server config");
    let server_config = prepare_config(server_raw, &server_api_addr, "s-tok", true);
    let client_raw: Value =
        serde_json::from_str(&std::fs::read_to_string(&client_path).expect("read client config"))
            .expect("parse client config");
    let client_config = prepare_config(client_raw, &client_api_addr, "c-tok", false);
    let _server_cfg = TempConfig::write(&server_config);
    let _client_cfg = TempConfig::write(&client_config);

    let kernel_path = kernel.clone();
    drop(server_ports);
    let mut server_proc = KernelProcess::spawn(SpawnSpec {
        kernel_path: kernel_path.clone(),
        config_path: _server_cfg.0.clone(),
        api_addr: server_api_addr.clone(),
        bearer: Some("s-tok".into()),
        log_level: "info".into(),
        pidfile: None,
    })
    .expect("spawn server");
    drop(client_ports);
    let mut client_proc = KernelProcess::spawn(SpawnSpec {
        kernel_path,
        config_path: _client_cfg.0.clone(),
        api_addr: client_api_addr.clone(),
        bearer: Some("c-tok".into()),
        log_level: "info".into(),
        pidfile: None,
    })
    .expect("spawn client");
    server_proc.wait_ready(READY_TIMEOUT).expect("server ready");
    client_proc.wait_ready(READY_TIMEOUT).expect("client ready");
    assert_eq!(client_proc.state(), KernelState::Running);

    let mut sock = TcpStream::connect(("127.0.0.1", socks_port)).expect("connect socks");
    sock.set_read_timeout(Some(PROBE_TIMEOUT)).expect("timeout");
    sock.set_write_timeout(Some(PROBE_TIMEOUT))
        .expect("timeout");
    sock.write_all(&[5, 1, 0]).expect("greeting");
    let mut method = [0u8; 2];
    sock.read_exact(&mut method).expect("method reply");
    assert_eq!(method, [5, 0], "应接受 no-auth");
    let mut connect = vec![5, 1, 0, 1, 127, 0, 0, 1];
    connect.extend_from_slice(&echo_port.to_be_bytes());
    sock.write_all(&connect).expect("connect request");
    let mut reply = [0u8; 4];
    sock.read_exact(&mut reply).expect("connect reply head");
    assert_eq!(
        reply[1], 0,
        "REALITY 链路 CONNECT 应成功（REP=00），实际 {}",
        reply[1]
    );
    sock.read_exact(&mut [0u8; 6]).expect("connect reply addr");
    sock.write_all(b"hello-xun-v1").expect("write payload");
    let mut echoed = [0u8; 12];
    sock.read_exact(&mut echoed).expect("read echo");
    assert_eq!(&echoed, b"hello-xun-v1", "数据应经 REALITY 链路原样往返");
    drop(sock);

    thread::sleep(RELAY_SETTLE);
    let client_api = ControlPlane::new(&client_api_addr, Some("c-tok".into()));
    let server_api = ControlPlane::new(&server_api_addr, Some("s-tok".into()));
    for (label, api, pattern) in [
        (
            "client inbound",
            &client_api,
            "inbound>>>socks-in>>>traffic>>>.*",
        ),
        (
            "client outbound",
            &client_api,
            "outbound>>>.*>>>traffic>>>.*",
        ),
        (
            "server inbound",
            &server_api,
            "inbound>>>vless-reality-in>>>traffic>>>.*",
        ),
        (
            "server outbound",
            &server_api,
            "outbound>>>direct>>>traffic>>>.*",
        ),
    ] {
        let entries = api.stats_query(pattern, false).expect("stats_query");
        assert!(
            entries.iter().any(|e| e.value > 0),
            "{label} 计数器应非零：{entries:?}"
        );
    }

    let server_exit = server_proc.stop(GRACE).expect("stop server");
    assert_eq!(server_exit.kind, ExitKind::Clean);
    let client_exit = client_proc.stop(GRACE).expect("stop client");
    assert_eq!(client_exit.kind, ExitKind::Clean);
    assert_eq!(server_proc.state(), KernelState::Exited(server_exit));
    assert_eq!(client_proc.state(), KernelState::Exited(client_exit));
}

#[test]
fn socks_probe_reports_outbound_failure_without_counters() {
    let cfg = match common::kernel_bin() {
        Some(_) => common::render_config(Some("e2e-token")),
        None => {
            eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
            return;
        }
    };

    let mut kernel = xrz_core::KernelProcess::spawn(cfg.spec.clone()).expect("spawn");
    kernel.wait_ready(READY_TIMEOUT).expect("wait_ready");
    assert_eq!(kernel.state(), KernelState::Running);

    let proxy = format!("127.0.0.1:{}", cfg.socks_port);
    let outcome =
        xrz_core::probe_socks5(&proxy, "127.0.0.1", cfg.unreachable_out_port, PROBE_TIMEOUT);
    assert!(
        matches!(
            outcome,
            xrz_core::Socks5ProbeOutcome::HandshakeOkConnectFailed { .. }
        ),
        "入站握手应成功、出站不可达应返回失败回复；实际 {outcome}"
    );

    let api = ControlPlane::new(&cfg.spec.api_addr, Some("e2e-token".into()));
    let entries = api
        .stats_query(r"inbound>>>socks-in>>>traffic>>>.*", false)
        .expect("stats_query");
    assert!(
        entries.iter().all(|e| e.value == 0),
        "失败 relay 不应产生流量计数：{entries:?}"
    );

    let exit = kernel.stop(GRACE).expect("stop");
    assert_eq!(exit.kind, ExitKind::Clean);
    assert_eq!(kernel.state(), KernelState::Exited(exit));
}
