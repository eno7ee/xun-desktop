use crate::common;

use std::time::Duration;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::{DialogAnswer, Headless};

use crate::common::EnvGuard;

fn open_log_actions(app: &mut Headless) {
    common::assert_button_names(app, &["日志操作"]);
    app.press("role:button[日志操作]").unwrap();
    app.wait_for_within("role:dialog[日志操作]", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn diagnostics_section_renders_filters_copies_and_clears() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过诊断段端到端");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };
    let (data_dir, socks_port) = common::preset_data_dir("logs-page", &["香港 01"]);
    {
        let store = xrz_model::Store::new(&data_dir);
        let mut settings = store.load_settings();
        settings.auto_connect = true;
        store.save_settings(&settings).expect("保存设置");
    }

    let mut app = Headless::start(EngineConfig::new(Root::of::<
        xrz_app::settings_window::SectionDiagnosticsHost,
    >()))
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if std::net::TcpStream::connect(("127.0.0.1", socks_port)).is_ok() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "自动连接后 SOCKS 端口应可连"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    app.wait_for_within("id:diagnostic-probe", Duration::from_secs(10))
        .unwrap();
    app.press("label:诊断视图：事件").unwrap();
    app.wait_for_within("text:/内核已启动 · 香港 01/", Duration::from_secs(10))
        .unwrap();
    app.press("label:事件筛选：仅异常").unwrap();
    app.wait_for_within("暂无异常事件", Duration::from_secs(5))
        .unwrap();
    app.press("label:事件筛选：全部").unwrap();
    app.wait_for_within("text:/内核已启动 · 香港 01/", Duration::from_secs(5))
        .unwrap();
    app.press("label:诊断视图：日志").unwrap();
    app.wait_for_within("text:/Proxy server started/", Duration::from_secs(10))
        .unwrap();

    app.type_text("id:log-search", "socks-in").unwrap();
    app.wait_for_within("text:/Inbound/", Duration::from_secs(10))
        .unwrap();
    app.press("label:诊断视图：概览").unwrap();
    app.press("label:诊断视图：日志").unwrap();
    app.wait_for_within("text:/Inbound/", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:log-search").unwrap(),
        Some("socks-in")
    );
    let _ = app.settle();
    assert!(
        !app.screen().matches("text:/Proxy server started/").unwrap(),
        "过滤后不应再显示不匹配的日志行"
    );

    open_log_actions(&mut app);
    app.press("复制保留日志中的筛选结果（可能含敏感信息）")
        .unwrap();
    app.wait_for_within("text:/已发送复制请求/", Duration::from_secs(10))
        .unwrap();
    let filtered = app
        .screen()
        .clipboard()
        .expect("筛选复制应写入剪贴板")
        .to_owned();
    assert!(
        filtered.to_lowercase().contains("socks-in"),
        "筛选复制内容应只含匹配行：{filtered}"
    );
    assert!(
        !filtered.contains("Proxy server started"),
        "筛选复制内容不应含不匹配行：{filtered}"
    );
    app.press("role:button[关闭通知]").unwrap();
    app.wait_for_gone("text:/已发送复制请求/", Duration::from_secs(10))
        .unwrap();
    app.press("id:copy-agent-summary").unwrap();
    app.wait_for_within("text:/已发送复制请求/", Duration::from_secs(5))
        .unwrap();
    let summary = app.screen().clipboard().unwrap().to_owned();
    assert!(summary.contains("与运行节点标识一致"));
    for private in ["香港 01", "socks-in", "Proxy server started", "127.0.0.1"] {
        assert!(!summary.contains(private));
    }
    app.press("role:button[关闭通知]").unwrap();
    app.wait_for_gone("text:/已发送复制请求/", Duration::from_secs(5))
        .unwrap();
    app.clear("id:log-search").unwrap();
    app.wait_for_within("text:/Proxy server started/", Duration::from_secs(10))
        .unwrap();

    open_log_actions(&mut app);
    app.press("复制已保留的日志（可能含敏感信息）").unwrap();
    app.wait_for_within("text:/已发送复制请求/", Duration::from_secs(10))
        .unwrap();
    let all = app
        .screen()
        .clipboard()
        .expect("全部复制应写入剪贴板")
        .to_owned();
    assert!(
        all.contains("Proxy server started") && all.to_lowercase().contains("socks-in"),
        "全部复制内容应包含筛选外日志：{all}"
    );
    assert_ne!(all, filtered, "全部复制应与筛选复制不同");
    app.press("role:button[关闭通知]").unwrap();
    app.wait_for_gone("text:/已发送复制请求/", Duration::from_secs(10))
        .unwrap();

    open_log_actions(&mut app);
    app.press("清空日志").unwrap();
    let _ = app.settle();
    assert!(
        app.screen().matches("text:/Proxy server started/").unwrap(),
        "取消后日志应保留"
    );

    app.on_dialog(|_| DialogAnswer::Press("清空".into()));
    open_log_actions(&mut app);
    app.press("清空日志").unwrap();
    app.wait_for_within("暂无日志", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

fn preview_text(app: &mut Headless) -> String {
    app.wait_for_within("id:diagnostic-preview", Duration::from_secs(5))
        .unwrap();
    let texts = app.screen().match_texts("id:diagnostic-preview").unwrap();
    assert_eq!(texts.len(), 1);
    texts.into_iter().next().unwrap()
}

#[test]
fn overview_runs_only_on_request_and_can_cancel_a_shared_probe() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("overview-probe", &["本地测试"]);
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    let (started, receive) = std::sync::mpsc::channel();
    let (release, hold) = std::sync::mpsc::channel();
    let hold = std::sync::Mutex::new(hold);
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, _events| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        started.send(()).unwrap();
        let _ = hold.lock().unwrap().recv_timeout(Duration::from_secs(10));
    }));
    let _backend = common::BackendGuard;
    let mut app = common::desktop_app();
    app.wait_for("id:console-menu").unwrap();
    app.press("id:console-menu").unwrap();
    app.press("role:menuitem[设置…]").unwrap();
    app.wait_for("id:settings-nav-item-diagnostics").unwrap();
    app.press("id:settings-nav-item-diagnostics").unwrap();
    app.wait_for("role:button[检测所选节点]").unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    app.press("role:button[检测所选节点]").unwrap();
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    app.wait_for("id:diagnostic-probe >> text:检测中").unwrap();
    assert_eq!(app.screen().count("role:button[取消检测]").unwrap(), 2);
    app.press("id:diagnostic-probe-action").unwrap();
    release.send(()).unwrap();
    app.wait_for("id:diagnostic-probe >> text:未检测").unwrap();
    app.wait_for("role:button[检测所选节点]").unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn diagnostic_multiple_rounds_keep_original_mode_and_label_last_result() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use xrz_core::connectivity::{LayerEvent, PingOutcome, ProbeReport, TcpOutcome};
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("diagnostic-rounds", &["private-node"]);
    let store = xrz_model::Store::new(&dir);
    let mut settings = store.load_settings();
    settings.console_view = xrz_model::ConsoleView::Advanced;
    store.save_settings(&settings).unwrap();
    let calls = AtomicUsize::new(0);
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let tcp = match calls.fetch_add(1, Ordering::SeqCst) {
            0 => TcpOutcome::TimedOut,
            4 => TcpOutcome::Connected {
                rtt: Duration::from_millis(23),
            },
            _ => TcpOutcome::Failed("private-host".into()),
        };
        events
            .send(LayerEvent::Done(ProbeReport {
                icmp: PingOutcome::NoResponse,
                tcp,
                tunnel: None,
                tunnel_probes_exit: false,
            }))
            .unwrap();
    }));
    let _backend = common::BackendGuard;
    let mut app = common::desktop_app();
    let wait = Duration::from_secs(10);
    app.wait_for_within("多轮检测", wait).unwrap();
    app.press("多轮检测").unwrap();
    app.wait_for_within("text:/TCP 成功率 20%/", wait).unwrap();
    app.press("id:console-probe-mode").unwrap();
    app.press("快速").unwrap();
    app.wait_for_within("id:probe-mode-changed", wait).unwrap();
    app.press("id:console-menu").unwrap();
    app.press("role:menuitem[设置…]").unwrap();
    app.wait_for_within("id:settings-nav-item-diagnostics", wait)
        .unwrap();
    app.press("id:settings-nav-item-diagnostics").unwrap();
    app.wait_for_within("id:diagnostic-stats >> text:/TCP 成功率 20%/", wait)
        .unwrap();
    app.wait_for_within("id:diagnostic-probe >> text:/完整 · 末轮结果/", wait)
        .unwrap();
    app.wait_for_within("text:/下次检测：快速/", wait).unwrap();
    app.wait_until("快速探测偏好已保存", wait, |_| {
        store.load_settings().probe.mode == xrz_model::settings::ProbeMode::Quick
    })
    .unwrap();
    app.press("role:button[预览报告…]").unwrap();
    let report = preview_text(&mut app);
    for expected in [
        "探测偏好：快速",
        "完整 · 末轮结果",
        "TCP 成功 1/5",
        "TCP 成功率 20%",
        "通过 · 23 ms",
    ] {
        assert!(report.contains(expected), "{report}");
    }
    assert!(!report.contains("private-"));
    app.press("label:报告格式：JSON").unwrap();
    let json = preview_text(&mut app);
    assert!(!json.contains("private-"));
    let payload: serde_json::Value = serde_json::from_str(&json).unwrap();
    let probe = &payload["probe"];
    assert_eq!(probe["mode"], "完整");
    assert_eq!(probe["checks_scope"], "last_round");
    assert_eq!(probe["checks"][1]["status"], "passed");
    assert_eq!(probe["stats"]["completed"], 5);
    assert_eq!(probe["stats"]["success_rate"], 20);
    let tcp = &probe["stats"]["layers"][1];
    assert_eq!(tcp["timeouts"], 1);
    assert_eq!(tcp["failures"], 3);
    assert_eq!(tcp["median_ms"], 23);
    assert_eq!(tcp["failure_reasons"][0]["reason"], "连接失败");
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn diagnostic_refusal_agrees_with_both_report_formats() {
    let _guard = EnvGuard::acquire();
    let _backend = common::stub_refused_probe();
    assert_diagnostic_layers(
        "TCP 端口被拒绝",
        [
            ("ICMP", "无响应", "no_response", None),
            ("TCP", "被拒绝", "refused", None),
            ("隧道", "未验证", "unverified", None),
        ],
    );
}

#[test]
fn diagnostic_zero_ms_is_a_measurement_and_does_not_verify_the_tunnel() {
    use xrz_core::connectivity::{LayerEvent, PingOutcome, ProbeReport, TcpOutcome};

    let _guard = EnvGuard::acquire();
    xrz_app::probes::set_backend(std::sync::Arc::new(|_, _, _, _, events| {
        let _ = events.send(LayerEvent::Done(ProbeReport {
            icmp: PingOutcome::Skipped,
            tcp: TcpOutcome::Connected {
                rtt: Duration::ZERO,
            },
            tunnel: None,
            tunnel_probes_exit: false,
        }));
    }));
    let _backend = common::BackendGuard;
    assert_diagnostic_layers(
        "隧道未检测",
        [
            ("ICMP", "已跳过", "skipped", None),
            ("TCP", "通过 · 0 ms", "passed", Some(0)),
            ("隧道", "未验证", "unverified", None),
        ],
    );
}

fn assert_diagnostic_layers(summary: &str, expected: [(&str, &str, &str, Option<u64>); 3]) {
    let (dir, _) = common::preset_data_dir("diagnostic-layers", &["测试节点"]);
    let mut app = common::desktop_app();
    let wait = Duration::from_secs(10);
    app.wait_for_within("运行检测", wait).unwrap();
    app.press("运行检测").unwrap();
    app.wait_for_within(&format!("text:{summary}"), wait)
        .unwrap();
    app.press("id:console-menu").unwrap();
    app.wait_for_within("role:menuitem[设置…]", wait).unwrap();
    app.press("role:menuitem[设置…]").unwrap();
    app.wait_for_within("id:settings-nav-item-diagnostics", wait)
        .unwrap();
    app.press("id:settings-nav-item-diagnostics").unwrap();
    app.wait_for_within("id:diagnostic-probe >> text:未验证", wait)
        .unwrap();
    let panel = app
        .screen()
        .accessibility(Some("id:diagnostic-probe"))
        .unwrap()
        .unwrap();
    let readings = expected
        .map(|(layer, label, ..)| format!("{layer} {label}"))
        .join(" ");
    assert!(
        panel.name.contains(summary) && panel.name.ends_with(&readings),
        "{}",
        panel.name
    );
    app.press("role:button[预览报告…]").unwrap();
    let markdown = preview_text(&mut app);
    app.press("label:报告格式：JSON").unwrap();
    let json: serde_json::Value = serde_json::from_str(&preview_text(&mut app)).unwrap();
    let checks = json["probe"]["checks"].as_array().unwrap();
    assert_eq!(json["probe"]["summary"], summary);
    assert_eq!(checks.len(), expected.len());
    for (check, (layer, label, status, duration_ms)) in checks.iter().zip(expected) {
        assert!(markdown.contains(&format!("| {layer} | {label} |")));
        assert_eq!(
            check,
            &serde_json::json!({"layer": layer, "status": status, "duration_ms": duration_ms})
        );
    }
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn report_actions_wrap_inside_the_dialog_without_losing_the_submit_button() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("report-actions", &[]);
    let mut app = Headless::start(EngineConfig::new(Root::of::<
        xrz_app::settings_window::SectionDiagnosticsHost,
    >()))
    .unwrap();
    app.wait_for("id:diagnostic-probe-action").unwrap();
    assert!(!app.screen().enabled("id:diagnostic-probe-action").unwrap());
    app.wait_for("role:button[预览报告…]").unwrap();
    assert!(
        app.screen()
            .layout("role:button[预览报告…]")
            .unwrap()
            .unwrap()
            .bounds
            .size
            .height
            .0
            >= 32.
    );
    app.press("role:button[预览报告…]").unwrap();
    app.wait_for("id:diagnostic-preview").unwrap();
    for (width, scale) in [(960., 1.), (450., 1.), (400., 1.5)] {
        app.set_viewport(nsh_core::Size::new(
            nsh_core::Points(width),
            nsh_core::Points(480.),
        ))
        .unwrap();
        app.set_environment("报告字号", move |env| env.font_scale = scale)
            .unwrap();
        super::assert_form_actions(&app, &["取消", "导出报告…", "复制报告"]);
    }
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:settings-form-card", Duration::from_secs(5))
        .unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

fn export_preview(app: &mut Headless, path: &std::path::Path) -> String {
    let preview = preview_text(app);
    app.press("role:button[导出报告…]").unwrap();
    app.wait_until(
        "报告已提交且显示成功提示",
        Duration::from_secs(30),
        |screen| path.is_file() && screen.matches("已导出脱敏诊断报告") == Ok(true),
    )
    .unwrap();
    let report = std::fs::read_to_string(path).unwrap();
    assert_eq!(report, preview);
    assert!(
        std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .all(|entry| {
                entry
                    .unwrap()
                    .path()
                    .extension()
                    .is_none_or(|ext| ext != "tmp")
            })
    );
    report
}

#[test]
fn diagnostic_export_equals_preview_and_excludes_private_fields() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("report", &["private-node"]);
    let store = xrz_model::Store::new(&dir);
    let mut settings = store.load_settings();
    settings.kernel_token = Some(xrz_model::settings::KernelToken::new("private-token"));
    settings.sysproxy.bypass.push("private-host".into());
    settings.routing.rules[0].pattern = "vless://private-link".into();
    store.save_settings(&settings).unwrap();
    let clipboard = std::sync::Arc::new(nsh_core::clipboard::MemoryClipboard::new(None));
    let backend: std::sync::Arc<dyn nsh_core::clipboard::ClipboardBackend> = clipboard.clone();
    let mut config =
        EngineConfig::new(Root::of::<xrz_app::settings_window::SectionDiagnosticsHost>());
    config.clipboard = Some(backend);
    let mut app = Headless::start(config).unwrap();
    use nsh_core::clipboard::ClipboardBackend as _;
    app.wait_for_within("id:copy-agent-summary", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().count("id:diagnostic-probe >> text:未检测"),
        Ok(1)
    );
    app.press("role:button[复制给 AI]").unwrap();
    app.wait_for_within("已复制脱敏摘要", Duration::from_secs(5))
        .unwrap();
    let summary = clipboard.text().unwrap();
    assert!(summary.contains("## 已保存配置") && summary.contains("## 所选节点上次检测"));
    assert!(!summary.contains("private-") && !summary.contains("vless://"));
    app.press("role:button[关闭通知]").unwrap();
    app.press("label:诊断视图：日志").unwrap();
    let path = dir.join("report.txt");
    app.on_save_dialog(Some(path.clone())).unwrap();
    open_log_actions(&mut app);
    app.press("脱敏诊断报告…").unwrap();
    let report = export_preview(&mut app, &path);
    assert!(report.contains("节点：1 个"));
    assert!(!report.contains("private-") && !report.contains("vless://"));
    assert!(!report.contains(&dir.to_string_lossy().to_string()));
    app.press("role:button[关闭通知]").unwrap();
    app.wait_for_gone("已导出脱敏诊断报告", Duration::from_secs(5))
        .unwrap();
    open_log_actions(&mut app);
    app.press("脱敏诊断报告…").unwrap();
    assert_eq!(preview_text(&mut app), report);
    app.press("role:button[复制报告]").unwrap();
    app.wait_for_within("已复制脱敏诊断报告", Duration::from_secs(5))
        .unwrap();
    assert_eq!(clipboard.text().as_deref(), Some(report.as_str()));
    app.press("role:button[关闭通知]").unwrap();
    let json_path = dir.join("agent.json");
    app.on_save_dialog(Some(json_path.clone())).unwrap();
    app.press("role:button[预览报告…]").unwrap();
    assert_eq!(preview_text(&mut app), report);
    app.press("label:报告格式：JSON").unwrap();
    let json = export_preview(&mut app, &json_path);
    let payload: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(payload["schema_version"], "1.0");
    assert_eq!(payload["saved"]["nodes"], 1);
    assert_eq!(
        payload["session"]["selected_is_running_node"],
        serde_json::Value::Null
    );
    assert_eq!(payload["session"]["error_logs"], 0);
    assert_eq!(payload["session"]["warning_logs"], 0);
    assert_eq!(payload["privacy"], "allowlist_only");
    assert_eq!(payload["probe"]["state"], "not_tested");
    assert_eq!(payload["probe"]["summary"], "未检测");
    assert_eq!(payload["probe"]["checks"], serde_json::json!([]));
    assert!(!json.contains("private-") && !json.contains("vless://"));
    assert!(!json.contains(&dir.to_string_lossy().to_string()));
    app.press("role:button[关闭通知]").unwrap();
    app.press("role:button[预览报告…]").unwrap();
    app.press("label:报告格式：JSON").unwrap();
    assert_eq!(preview_text(&mut app), json);
    app.press("label:报告格式：Markdown").unwrap();
    assert_eq!(preview_text(&mut app), report);
    app.press("label:报告格式：JSON").unwrap();
    app.press("role:button[复制报告]").unwrap();
    app.wait_for_within("已复制脱敏诊断报告", Duration::from_secs(5))
        .unwrap();
    assert_eq!(clipboard.text().as_deref(), Some(json.as_str()));
    app.press("role:button[关闭通知]").unwrap();
    app.press("role:button[预览报告…]").unwrap();
    assert_eq!(preview_text(&mut app), report);
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:diagnostic-preview", Duration::from_secs(5))
        .unwrap();
    assert_eq!(clipboard.text().as_deref(), Some(json.as_str()));
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}
