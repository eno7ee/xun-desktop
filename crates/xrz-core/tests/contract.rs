mod common;

use std::process::Command;
use std::time::Duration;

use xrz_core::{
    ControlPlane, ControlPlaneError, ExplainCertainty, ExplainRequest, KernelProcess, Network,
    TempConfig, explain_route,
};

const READY_TIMEOUT: Duration = Duration::from_secs(15);

fn kernel() -> Option<std::path::PathBuf> {
    match common::kernel_bin() {
        Some(path) => Some(path),
        None => {
            eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
            None
        }
    }
}

#[test]
fn gate_kernel_present() {
    if common::kernel_bin().is_none() {
        eprintln!("SKIP: 内核二进制缺失，跳过本 binary 契约面测试");
    }
}

#[test]
fn validate_reports_verdict_text_and_json() {
    let Some(kernel) = kernel() else { return };
    let good = common::render_config(Some("tok"));
    let bad = common::render_bad_config();

    let ok = Command::new(&kernel)
        .arg("-c")
        .arg(&good.config_path)
        .arg("validate")
        .arg("--json")
        .output()
        .expect("run validate");
    assert!(ok.status.success(), "合法配置应退出 0");
    let verdict: serde_json::Value =
        serde_json::from_slice(&ok.stdout).expect("validate --json 输出应为 JSON");
    assert_eq!(verdict["valid"], serde_json::json!(true));
    assert_eq!(verdict["inbounds"], serde_json::json!(1));
    assert_eq!(verdict["outbounds"], serde_json::json!(1));

    let bad_out = Command::new(&kernel)
        .arg("-c")
        .arg(&bad.config_path)
        .arg("validate")
        .output()
        .expect("run validate");
    assert_eq!(
        bad_out.status.code(),
        Some(1),
        "非法配置应退出码 1（文本模式）"
    );
}

#[test]
fn explain_json_has_fixed_key_set() {
    let Some(kernel) = kernel() else { return };
    let cfg = common::render_config(None);

    let out = Command::new(&kernel)
        .arg("-c")
        .arg(&cfg.config_path)
        .arg("explain")
        .arg("--to")
        .arg("127.0.0.1:443")
        .arg("--json")
        .output()
        .expect("run explain");
    assert!(
        out.status.success(),
        "explain 应成功：{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("explain JSON");
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("顶层应为对象")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "certainty",
            "decision",
            "input",
            "notes",
            "premises",
            "rules"
        ],
        "explain 顶层键集固定（契约 K-03）"
    );
    assert_eq!(value["decision"]["outbound"], serde_json::json!("proxy"));
    assert_eq!(value["certainty"], serde_json::json!("definitive"));
}

#[test]
fn explain_route_parses_real_kernel_output() {
    let Some(kernel) = kernel() else { return };
    let cfg = common::render_config(None);
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&cfg.config_path).expect("read config"))
            .expect("config JSON");
    value["outbounds"]
        .as_array_mut()
        .expect("outbounds")
        .push(serde_json::json!({"protocol": "freedom", "tag": "direct", "settings": {}}));
    value["routing"] = serde_json::json!({
        "domainStrategy": "AsIs",
        "rules": [
            {"type": "field", "outboundTag": "direct", "domain": ["domain:example.com"]}
        ]
    });
    let json = serde_json::to_vec_pretty(&value).expect("serialize config");
    let temp = TempConfig::write(&json).expect("temp config");

    let outcome = explain_route(
        &kernel,
        temp.path(),
        ExplainRequest {
            to: "example.com:443",
            network: Network::Tcp,
            resolve: false,
        },
    );
    assert!(outcome.ok, "{}", outcome.failure_note());
    let report = outcome.report.expect("结构化结论");
    assert_eq!(report.decision.outbound, "direct");
    assert_eq!(report.decision.outbound_type.as_deref(), Some("freedom"));
    assert_eq!(report.certainty, ExplainCertainty::Definitive);
    assert_eq!(report.matched_rule().map(|rule| rule.index), Some(0));
    assert_eq!(report.premises.dns.mode, "no-resolve");
    assert!(report.premises.dns.resolved.is_none());
    assert!(!outcome.json.is_empty(), "完整 JSON 供复制");
}

#[test]
fn control_plane_serves_sysstats_stats_and_auth_gates() {
    if kernel().is_none() {
        return;
    }
    let cfg = common::render_config(Some("bearer-tok-1"));

    let mut process = KernelProcess::spawn(cfg.spec.clone()).expect("spawn");
    process.wait_ready(READY_TIMEOUT).expect("wait_ready");

    let authorized = ControlPlane::new(&cfg.spec.api_addr, Some("bearer-tok-1".into()));

    let sysstats = authorized.sysstats().expect("sysstats");
    assert!(sysstats.mem_alloc_bytes > 0);

    assert_eq!(
        authorized
            .stat("inbound>>>ghost>>>traffic>>>uplink", false)
            .expect("stat"),
        None
    );

    let entries = authorized.stats_query(".*", false).expect("stats_query");
    assert!(entries.iter().all(|e| e.value >= 0));

    let anonymous = ControlPlane::new(&cfg.spec.api_addr, None);
    let err = anonymous
        .sysstats()
        .expect_err("配置了 token 时匿名请求必须 401");
    assert!(
        matches!(err, ControlPlaneError::Unauthorized),
        "实际 {err:?}"
    );

    let wrong = ControlPlane::new(&cfg.spec.api_addr, Some("wrong-token".into()));
    assert!(matches!(
        wrong.sysstats(),
        Err(ControlPlaneError::Unauthorized)
    ));

    process.stop(Duration::from_secs(5)).expect("stop clean");
}

#[test]
fn control_plane_without_token_is_open() {
    if kernel().is_none() {
        return;
    }
    let cfg = common::render_config(None);

    let mut process = KernelProcess::spawn(cfg.spec.clone()).expect("spawn");
    process.wait_ready(READY_TIMEOUT).expect("wait_ready");

    let client = ControlPlane::new(&cfg.spec.api_addr, None);
    assert!(client.sysstats().is_ok(), "免 token 内核应放行 sysstats");

    process.stop(Duration::from_secs(5)).expect("stop clean");
}
