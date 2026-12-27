use crate::common;

use std::time::Duration;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::{DialogAnswer, Headless};

use crate::common::EnvGuard;

fn press_logs_menu(app: &mut Headless) {
    let mut last = String::new();
    for _ in 0..100 {
        match app.press("id:logs-menu") {
            Ok(()) => return,
            Err(error) => last = error,
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("日志菜单触发器始终不可按：{last}");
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

    app.wait_for_within("text:/Proxy server started/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/已启动/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/内核已启动 · 香港 01/", Duration::from_secs(10))
        .unwrap();

    app.type_text("id:log-search", "socks-in").unwrap();
    app.wait_for_within("text:/Inbound/", Duration::from_secs(10))
        .unwrap();
    let _ = app.settle();
    assert!(
        !app.screen().matches("text:/Proxy server started/").unwrap(),
        "过滤后不应再显示不匹配的日志行"
    );

    press_logs_menu(&mut app);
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
    app.clear("id:log-search").unwrap();
    app.wait_for_within("text:/Proxy server started/", Duration::from_secs(10))
        .unwrap();

    press_logs_menu(&mut app);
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

    press_logs_menu(&mut app);
    app.press("清空日志").unwrap();
    let _ = app.settle();
    assert!(
        app.screen().matches("text:/Proxy server started/").unwrap(),
        "取消后日志应保留"
    );

    app.on_dialog(|_| DialogAnswer::Press("清空".into()));
    press_logs_menu(&mut app);
    app.press("清空日志").unwrap();
    app.wait_for_within("暂无日志", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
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
    let path = dir.join("report.txt");
    app.on_save_dialog(Some(path.clone())).unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    app.on_dialog(move |dialog| {
        send.send(dialog.message.clone().unwrap()).unwrap();
        DialogAnswer::Press("导出报告…".into())
    });
    press_logs_menu(&mut app);
    app.press("脱敏诊断报告…").unwrap();
    app.wait_for_within("已导出脱敏诊断报告", Duration::from_secs(5))
        .unwrap();
    let report = std::fs::read_to_string(path).unwrap();
    assert_eq!(report, receive.try_recv().unwrap());
    assert!(report.contains("节点：1 个"));
    assert!(!report.contains("private-") && !report.contains("vless://"));
    assert!(!report.contains(&dir.to_string_lossy().to_string()));
    app.on_dialog(|_| DialogAnswer::Press("复制报告".into()));
    press_logs_menu(&mut app);
    app.press("脱敏诊断报告…").unwrap();
    app.wait_for_within("已复制脱敏诊断报告", Duration::from_secs(5))
        .unwrap();
    use nsh_core::clipboard::ClipboardBackend as _;
    assert_eq!(clipboard.text().as_deref(), Some(report.as_str()));
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}
