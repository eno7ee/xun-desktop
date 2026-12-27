#![allow(dead_code)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};

use xrz_core::SpawnSpec;

pub const TEST_UUID: &str = "b831381d-6324-4d53-ad4f-8cda48b30811";
pub const TEST_REALITY_PUBLIC_KEY: &str = "ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg";

pub fn kernel_bin() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("XC_KERNEL_BIN") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Some(path);
        }
        eprintln!("XC_KERNEL_BIN={path:?} 不是文件，忽略并回退 bin/ 探测");
    }
    let name = if cfg!(windows) { "xun.exe" } else { "xun" };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../bin")
        .join(name);
    path.is_file().then_some(path)
}

pub fn free_ports(n: usize) -> Vec<u16> {
    (0..n)
        .map(|_| {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
            let port = listener.local_addr().expect("local_addr").port();
            drop(listener);
            port
        })
        .collect()
}

pub struct TestKernel {
    pub spec: SpawnSpec,
    pub socks_port: u16,
    pub api_port: u16,
    pub unreachable_out_port: u16,
    pub config_path: PathBuf,
}

impl Drop for TestKernel {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.config_path);
    }
}

pub fn render_config(token: Option<&str>) -> TestKernel {
    let mut ports = free_ports(3);
    let api_port = ports.pop().expect("port");
    let socks_port = ports.pop().expect("port");
    let unreachable_out_port = ports.pop().expect("port");
    let api_addr = format!("127.0.0.1:{api_port}");

    let mut api = serde_json::json!({ "listen": api_addr });
    if let Some(token) = token {
        api["token"] = serde_json::json!(token);
    }

    let config = serde_json::json!({
        "log": { "loglevel": "info" },
        "inbounds": [
            {
                "listen": "127.0.0.1",
                "port": socks_port,
                "protocol": "socks",
                "tag": "socks-in",
                "settings": {}
            }
        ],
        "outbounds": [
            {
                "protocol": "vless",
                "tag": "proxy",
                "settings": {
                    "vnext": [
                        {
                            "address": "127.0.0.1",
                            "port": unreachable_out_port,
                            "users": [
                                {
                                    "id": TEST_UUID,
                                    "encryption": "none",
                                    "flow": "xtls-rprx-vision"
                                }
                            ]
                        }
                    ]
                },
                "streamSettings": {
                    "network": "tcp",
                    "security": "reality",
                    "realitySettings": {
                        "publicKey": TEST_REALITY_PUBLIC_KEY,
                        "shortId": "01ab",
                        "serverName": "www.example.com",
                        "fingerprint": "chrome"
                    }
                }
            }
        ],
        "api": api,
        "shutdownGracePeriod": 5
    });

    let config_path = std::env::temp_dir().join(format!(
        "xrz-test-{}-{socks_port}-{api_port}.json",
        std::process::id()
    ));
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&config).expect("serialize"),
    )
    .expect("write config");

    let kernel = kernel_bin().expect("render_config 要求内核二进制已就位");
    TestKernel {
        spec: SpawnSpec {
            kernel_path: kernel,
            config_path: config_path.clone(),
            api_addr,
            bearer: token.map(str::to_string),
            log_level: "info".into(),
            pidfile: None,
        },
        socks_port,
        api_port,
        unreachable_out_port,
        config_path,
    }
}

pub fn render_bad_config() -> TestKernel {
    let [socks_port, api_port] = {
        let mut ports = free_ports(3);
        let _unreachable = ports.pop().expect("port");
        let api_port = ports.pop().expect("port");
        let socks_port = ports.pop().expect("port");
        [socks_port, api_port]
    };
    let api_addr = format!("127.0.0.1:{api_port}");
    let config = serde_json::json!({
        "inbounds": [],
        "outbounds": [ { "protocol": "freedom", "tag": "direct" } ]
    });
    let config_path = std::env::temp_dir().join(format!(
        "xrz-test-bad-{}-{socks_port}.json",
        std::process::id()
    ));
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&config).expect("serialize"),
    )
    .expect("write config");

    let kernel = kernel_bin().expect("render_bad_config 要求内核二进制已就位");
    TestKernel {
        spec: SpawnSpec {
            kernel_path: kernel,
            config_path: config_path.clone(),
            api_addr,
            bearer: None,
            log_level: "info".into(),
            pidfile: None,
        },
        socks_port,
        api_port,
        unreachable_out_port: 0,
        config_path,
    }
}
