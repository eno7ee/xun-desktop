use crate::common;

use crate::common::BackendGuard;
use crate::common::EnvGuard;
use std::time::Duration;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_core::probe_socks5;

#[test]
fn single_node_identity_opens_editor() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("single-node-edit", &["香港 01"]);
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("id:console-node-edit", timeout)
        .unwrap();
    app.press("id:console-node-edit").unwrap();
    app.wait_for_within("text:编辑节点", timeout).unwrap();
    assert_eq!(app.screen().count("id:quick-switch").unwrap(), 0);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejected_restart_keeps_the_live_kernel_and_allows_retry() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核，跳过重启拒绝与重试验证");
        return;
    };
    let (dir, port) = common::preset_data_dir("rejected-restart", &["A"]);
    let store = xrz_model::Store::new(&dir);
    let mut settings = store.load_settings();
    settings.auto_connect = true;
    settings.routing.mode = xrz_model::RoutingMode::Global;
    store.save_settings(&settings).unwrap();
    guard.set_kernel(&kernel);
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    let timeout = Duration::from_secs(15);
    app.wait_for_within("运行中", timeout).unwrap();
    guard.set_kernel(&dir.join("missing-kernel"));
    app.press("label:分流：直连").unwrap();
    app.wait_for_within("text:/分流切换失败/", timeout).unwrap();
    assert!(app.screen().matches("运行中").unwrap());
    assert_eq!(store.load_settings().routing.mode, settings.routing.mode);
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    guard.set_kernel(&kernel);
    app.press("label:分流：直连").unwrap();
    app.wait_for_within("text:/分流已切换 · 直连/", timeout)
        .unwrap();
    assert_eq!(
        store.load_settings().routing.mode,
        xrz_model::RoutingMode::Direct
    );
    assert!(app.screen().matches("运行中").unwrap());
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn routing_segments_select_exactly_one_mode_without_starting_kernel() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("routing-segments", &["香港 01"]);
    let mut app = common::manual_ui(Root::of::<xrz_app::App>());
    app.wait_for_within("id:console-routing-segments", Duration::from_secs(5))
        .unwrap();
    use xrz_model::RoutingMode;
    let modes = [RoutingMode::Global, RoutingMode::Direct, RoutingMode::Rules];
    for mode in modes {
        let target = format!("label:分流：{}", mode.label());
        assert!(app.screen().enabled(&target).unwrap(), "{target}");
        assert_eq!(
            app.screen().accessibility_state(&target).unwrap().checked,
            Some(nsh_core::Checked::False),
            "{target}"
        );
        app.press(&target).unwrap();
        let caption = match mode {
            RoutingMode::Rules => "text:/条规则/",
            other => other.detail(),
        };
        app.wait_for_within(caption, Duration::from_secs(5))
            .unwrap();
        assert_eq!(
            xrz_model::Store::new(&dir).load_settings().routing.mode,
            mode
        );
        for item in modes {
            let state = app
                .screen()
                .accessibility_state(&format!("label:分流：{}", item.label()))
                .unwrap();
            assert_eq!(
                state.checked,
                Some(if item == mode {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                })
            );
        }
        assert!(app.screen().matches("已停止").unwrap());
    }
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stage_distinguishes_full_success_from_skipped_icmp() {
    use xrz_core::connectivity as c;

    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("stage-icmp", &["东京"]);
    let skipped = std::sync::atomic::AtomicBool::new(false);
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let icmp = if skipped.swap(true, std::sync::atomic::Ordering::SeqCst) {
            c::PingOutcome::Skipped
        } else {
            c::PingOutcome::Reachable { avg: None }
        };
        let rtt = Duration::from_millis(45);
        let _ = events.send(c::LayerEvent::Done(c::ProbeReport {
            icmp,
            tcp: c::TcpOutcome::Connected { rtt },
            tunnel: Some(c::TunnelOutcome::Connected { rtt }),
            tunnel_probes_exit: false,
        }));
    }));
    let _backend = BackendGuard;
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    let wait = Duration::from_secs(10);
    app.wait_for_within("已停止", wait).unwrap();
    for (action, title) in [
        ("运行检测", "全链路可用"),
        ("重新检测", "链路可用 · 未检测 ICMP"),
    ] {
        app.press(action).unwrap();
        app.wait_for_within(&format!("text:{title}"), wait).unwrap();
    }
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stage_connects_current_node_with_real_kernel() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过概览端到端");
        return;
    };
    _guard.set_kernel(&kernel);

    let (data_dir, socks_port) = common::preset_data_dir("connect", &["香港 01"]);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("运行检测", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("id:console-probe-mode").unwrap(),
        0,
        "默认视图不渲染探测档位菜单"
    );

    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let report = xrz_core::connectivity::ProbeReport {
            tunnel_probes_exit: false,
            icmp: xrz_core::connectivity::PingOutcome::Reachable {
                avg: Some(Duration::from_millis(32)),
            },
            tcp: xrz_core::connectivity::TcpOutcome::Connected {
                rtt: Duration::from_millis(35),
            },
            tunnel: Some(xrz_core::connectivity::TunnelOutcome::Connected {
                rtt: Duration::from_millis(210),
            }),
        };
        let _ = events.send(xrz_core::connectivity::LayerEvent::Icmp(
            report.icmp.clone(),
        ));
        let _ = events.send(xrz_core::connectivity::LayerEvent::Tcp(report.tcp.clone()));
        let _ = events.send(xrz_core::connectivity::LayerEvent::Tunnel(
            report.tunnel.clone().expect("桩隧道层必有值"),
        ));
        let _ = events.send(xrz_core::connectivity::LayerEvent::Done(report));
    }));
    let _backend = BackendGuard;

    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", Duration::from_secs(20))
        .unwrap();
    app.wait_for_within("text:/B\\/s/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:2 个监听中", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-section-stats-head").unwrap();
    app.wait_for_within("id:console-usage-day", Duration::from_secs(10))
        .unwrap();
    app.press("更多操作").unwrap();
    app.press("高级视图").unwrap();
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    common::wait_for_saved_view(&mut app, &data_dir, xrz_model::ConsoleView::Advanced);
    app.wait_for_within("id:console-kernel-uptime", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/已运行 \\d+s/", Duration::from_secs(10))
        .unwrap();
    app.settle();
    app.press("运行检测").unwrap();
    app.wait_for_within(
        "id:console-probe-receipt >> text:35 ms",
        Duration::from_secs(10),
    )
    .unwrap_or_else(|err| {
        panic!(
            "探测后端调用 {} 次：{err}",
            calls.load(std::sync::atomic::Ordering::SeqCst)
        )
    });
    app.wait_for_within(
        "id:console-probe-receipt >> text:刚刚",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:全链路可用", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:210 ms", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/接收/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        &format!("role:button[复制 SOCKS 地址 127.0.0.1:{socks_port}，监听中]"),
        Duration::from_secs(10),
    )
    .unwrap();

    let proxy = format!("127.0.0.1:{socks_port}");
    let outcome = probe_socks5(&proxy, "www.example.com", 443, Duration::from_secs(5));
    assert!(
        outcome.handshake_ok(),
        "SOCKS 探针应握手通过，实际 {outcome}"
    );

    let http_port = xrz_model::Store::new(&data_dir).load_settings().http_port;
    if xrz_sysproxy::platform_capability() != xrz_sysproxy::ProxyCapability::Available {
        app.press("id:local-port-options").unwrap();
        app.press(&format!("role:button[复制 SOCKS5 地址 {proxy}，监听中]"))
            .unwrap();
        assert_eq!(app.screen().clipboard(), Some(proxy.as_str()));
        app.press_key("escape").unwrap();
        app.wait_for_gone("id:open-local-ports", Duration::from_secs(5))
            .unwrap();
    }
    app.wait_for_within(
        &format!("role:button[复制 HTTP 地址 127.0.0.1:{http_port}，监听中]"),
        Duration::from_secs(10),
    )
    .unwrap();
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", http_port)).is_ok(),
        "HTTP 入站 127.0.0.1:{http_port} 应可连接"
    );

    for expected in ["已停止", "运行中"] {
        app.press("role:switch[本地内核]").unwrap();
        app.wait_for_within(expected, Duration::from_secs(20))
            .unwrap();
        app.wait_for_within("隧道未检测", Duration::from_secs(10))
            .unwrap();
        assert_eq!(app.screen().count("text:/链路可用|210 ms/").unwrap(), 0);
        for reading in ["32 ms", "35 ms", "刚刚"] {
            let selector = format!("id:console-probe-receipt >> text:{reading}");
            assert_eq!(
                app.screen().count(&selector).unwrap(),
                1,
                "{expected}：{reading}"
            );
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", Duration::from_secs(15))
        .unwrap();

    drop(app);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn stage_without_node_guides_import_and_stays_stopped() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("empty");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
    config.environment.os = nsh_core::platform::Os::Windows;
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:console-empty-guidance", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:导入节点…", Duration::from_secs(10))
        .unwrap();
    let redundant_hint = "text:粘贴 vless:// 链接或手动添加节点";
    assert!(!app.screen().matches(redundant_hint).unwrap());
    assert_eq!(
        app.screen().count("id:console-add-node").unwrap(),
        0,
        "空库不显示纯加号添加入口"
    );
    let error = app
        .press("role:switch[本地内核]")
        .expect_err("无节点时大开关应禁用");
    assert!(
        error.contains("disabled"),
        "按下禁用的大开关应报 disabled，实际 {error}"
    );
    assert_eq!(
        app.screen().count("label:切换节点").unwrap(),
        0,
        "无节点时不应渲染切换触发器"
    );
    app.press("id:console-empty-guidance >> text:导入节点…")
        .unwrap();
    app.wait_for_within("id:paste-input", Duration::from_secs(10))
        .unwrap();

    app.press_key("escape").unwrap();
    app.wait_for_gone("id:paste-input", Duration::from_secs(10))
        .unwrap();
    app.press_key("mod+k").unwrap();
    app.wait_for_within("id:paste-input", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("id:quick-switch").unwrap(), 0);
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:paste-input", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-empty-guidance >> text:导入节点…")
        .unwrap();
    app.wait_for_within("id:paste-input", Duration::from_secs(10))
        .unwrap();
    app.press_key("escape").unwrap();
    app.press("更多操作").unwrap();
    app.press("高级视图").unwrap();
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:console-panel-import", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("id:console-empty-guidance").unwrap(), 0);
    assert!(!app.screen().matches(redundant_hint).unwrap());
    common::wait_for_saved_view(&mut app, &dir, xrz_model::ConsoleView::Advanced);
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(640.0),
        nsh_core::Points(480.0),
    ))
    .unwrap();
    app.wait_for_within("管理节点", Duration::from_secs(10))
        .unwrap();
    app.press("管理节点").unwrap();
    app.wait_for_within("id:console-panel-import", Duration::from_secs(10))
        .unwrap();
    let nodes = app.screen().layout_nodes();
    let bounds = |id: &str| {
        &nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap()
            .bounds
    };
    let panel = bounds("console-panel");
    let import = bounds("console-panel-import");
    assert!(import.origin.y.0 >= panel.origin.y.0);
    assert!(import.origin.y.0 + import.size.height.0 <= panel.origin.y.0 + panel.size.height.0);
    app.press("id:console-panel-import >> text:导入节点…")
        .unwrap();
    app.wait_for_within("id:paste-input", Duration::from_secs(10))
        .unwrap();
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage_with_unselected_node_disables_switch_and_guides_selection() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("unselected");
    let store = xrz_model::Store::new(&dir);
    let node = common::unreachable_reality_node("香港 01", "unselected");
    store.save_nodes(&[node]).expect("save nodes");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:console-unselected-guidance", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:启动前请选择节点", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:选择节点…", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("启动失败").unwrap(),
        0,
        "未选择不应呈现为内核启动失败"
    );
    let error = app
        .press("role:switch[本地内核]")
        .expect_err("未选择时大开关应禁用");
    assert!(
        error.contains("disabled"),
        "按下禁用的大开关应报 disabled，实际 {error}"
    );
    app.wait_for_within("运行检测", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:未检测 · 先选择节点", Duration::from_secs(10))
        .unwrap();
    let error = app
        .press("运行检测")
        .expect_err("未选择节点时检测连通应禁用");
    assert!(
        error.contains("disabled"),
        "按下禁用的检测连通应报 disabled，实际 {error}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn connect_with_invalid_kernel_override_disables_the_switch() {
    let guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("connect-no-kernel", &["香港 01"]);
    let fake = data_dir.join("no-such-kernel");
    guard.set_kernel(&fake);
    let store = xrz_model::Store::new(&data_dir);
    let mut settings = store.load_settings();
    settings.auto_connect = true;
    store.save_settings(&settings).unwrap();

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("text:/XC_KERNEL_BIN/", Duration::from_secs(10))
        .unwrap();
    assert!(
        app.shows("已停止"),
        "内核不可用时自动启动也不应发起失败请求"
    );
    assert_eq!(
        app.screen().count("id:console-kernel-missing").unwrap(),
        0,
        "失效的 XC_KERNEL_BIN 不应呈现为缺少内核"
    );
    assert_eq!(
        app.screen().count("text:/前往安装/").unwrap(),
        0,
        "失效的 XC_KERNEL_BIN 不应引导下载安装内核"
    );
    let error = app
        .press("role:switch[本地内核]")
        .expect_err("内核不可用时大开关应禁用");
    assert!(
        error.contains("disabled"),
        "按下禁用的大开关应报 disabled，实际 {error}"
    );
    app.press("查看内核问题…").unwrap();
    app.wait_for_within("id:settings-kernel-version", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:geo-dir", Duration::from_secs(10))
        .unwrap();
}

struct CurrentDirGuard(std::path::PathBuf);

impl Drop for CurrentDirGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.0);
    }
}

#[test]
fn connect_with_missing_kernel_shows_install_guidance_and_disables_the_switch() {
    let guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("connect-missing-kernel", &["香港 01"]);
    guard.set_kernel(std::path::Path::new(""));
    let store = xrz_model::Store::new(&data_dir);
    let mut settings = store.load_settings();
    settings.auto_connect = true;
    store.save_settings(&settings).unwrap();
    let previous_dir = std::env::current_dir().unwrap();
    std::env::set_current_dir(&data_dir).unwrap();
    let cwd = CurrentDirGuard(previous_dir);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("id:console-kernel-missing", Duration::from_secs(10))
        .unwrap();
    assert!(app.shows("已停止"), "缺内核时自动启动也不应发起失败请求");
    assert_eq!(
        app.screen().count("text:/前往安装/").unwrap(),
        1,
        "缺少内核时保留安装入口"
    );
    assert_eq!(
        app.screen().count("text:/XC_KERNEL_BIN/").unwrap(),
        0,
        "缺少内核不应误报环境变量问题"
    );
    let error = app
        .press("role:switch[本地内核]")
        .expect_err("缺内核时大开关应禁用");
    assert!(
        error.contains("disabled"),
        "按下禁用的大开关应报 disabled，实际 {error}"
    );
    app.press("前往安装…").unwrap();
    app.wait_for_within("id:settings-kernel-version", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:geo-dir", Duration::from_secs(10))
        .unwrap();
    drop(app);
    drop(cwd);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn stage_import_dialog_previews_before_importing() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("quick-preview");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-empty-guidance >> text:导入节点…")
        .unwrap();
    app.wait_for_within("id:paste-input", Duration::from_secs(10))
        .unwrap();

    let link = "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:443\
                ?type=tcp&security=reality&sni=www.microsoft.com&spx=%2F#预览节点";
    app.type_text("id:paste-input", link).unwrap();
    app.wait_for_within("text:预览节点", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:127.0.0.1:443", Duration::from_secs(10))
        .unwrap();

    app.clear("id:paste-input").unwrap();
    app.type_text("id:paste-input", "vless://not-a-url")
        .unwrap();
    let _ = app.settle();
    assert_eq!(app.screen().count("text:预览节点").unwrap(), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn previous_running_node_can_be_selected_again_without_reordering_the_library() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核，跳过快速切回");
        return;
    };
    guard.set_kernel(&kernel);
    let (dir, _) = common::preset_data_dir("switch-back", &["东京", "香港", "大阪"]);
    let store = xrz_model::Store::new(&dir);
    let library = store.load_nodes();
    let timeout = Duration::from_secs(20);
    let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
    config.environment.os = nsh_core::platform::Os::Windows;
    config.environment.pixel_ratio = 1.5;
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("已停止", timeout).unwrap();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", timeout).unwrap();
    app.press("id:console-node-switch").unwrap();
    app.wait_for_within("id:quick-switch", timeout).unwrap();
    app.wait_for_within("text:内核重启，代理短暂中断", timeout)
        .unwrap();
    app.wait_for_within("label:Enter 切换", timeout).unwrap();
    let hints = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("quick-switch-hints"))
        .unwrap()
        .bounds;
    assert!(
        hints.size.height.0 > 0.0 && hints.size.height.0 <= 24.0,
        "标准字号下按键与切换影响应在一行内：{hints:?}"
    );
    app.press("text:大阪").unwrap();
    app.wait_for_within("text:已切换到 大阪", timeout).unwrap();
    app.press_key("mod+k").unwrap();
    app.wait_for_within("text:切回 · 东京", timeout).unwrap();
    app.press("text:香港").unwrap();
    app.wait_for_within("text:已切换到 香港", timeout).unwrap();
    app.press("id:console-node-switch").unwrap();
    app.wait_for_within("text:切回 · 大阪", timeout).unwrap();
    app.press_key("enter").unwrap();
    app.wait_for_gone("id:quick-switch", timeout).unwrap();
    app.wait_for_gone("text:切换中…", timeout).unwrap();
    app.wait_for_within("role:button[切换节点，当前 大阪]", timeout)
        .unwrap();
    app.wait_for_within("运行中", timeout).unwrap();
    app.press_key("mod+k").unwrap();
    app.wait_for_within("text:切回 · 香港", timeout).unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:quick-switch", timeout).unwrap();
    assert_eq!(
        store.load_settings().current_node.as_deref(),
        Some("node-2")
    );
    assert_eq!(store.load_nodes(), library);
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", timeout).unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stage_identity_opens_quick_switch_dialog() {
    let _guard = EnvGuard::acquire();
    let names: Vec<String> = (1..=21).map(|n| format!("节点 {n:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (data_dir, _socks_port) = common::preset_data_dir("menu-cap", &refs);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-node-switch").unwrap();
    app.wait_for_within("text:名称、地址或端口", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:quick-switch", "无此节点").unwrap();
    app.press("role:button[清空搜索]").unwrap();
    app.type_text("id:quick-switch", "节点 21").unwrap();
    app.wait_for_within("text:节点 21", Duration::from_secs(10))
        .unwrap();
    app.press_key("escape").unwrap();
    app.type_text("id:quick-switch", "节点 1").unwrap();
    app.wait_for_gone("text:节点 02", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:节点 19", Duration::from_secs(10))
        .unwrap();
    app.press_key("enter").unwrap();
    app.wait_for_gone("text:名称、地址或端口", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:节点 10", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn quick_filters_keep_the_button_and_footer_in_place() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let names = (1..=12).map(|i| format!("节点 {i}")).collect::<Vec<_>>();
    let refs = names.iter().map(String::as_str).collect::<Vec<_>>();
    let (dir, _) = common::preset_data_dir("quick-filter-layout", &refs);
    for (width, height, scale) in [(560., 720., 1.), (640., 480., 1.5)] {
        let mut config = common::desktop_config(Root::of::<xrz_app::App>());
        config.environment.font_scale = scale;
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("已停止")?;
        app.set_viewport(nsh_core::Size::new(
            nsh_core::Points(width),
            nsh_core::Points(height),
        ))?;
        for shortcut in [true, false] {
            if shortcut {
                app.press_key("mod+k")?;
            } else {
                app.press("id:console-node-switch")?;
            }
            let button = "id:quick-favorites";
            app.wait_for(button)?;
            app.settle();
            let bounds =
                |app: &Headless, selector| app.screen().layout(selector).unwrap().unwrap().bounds;
            let initial = bounds(&app, button);
            let footer = bounds(&app, "id:quick-switch-hints");
            assert!(
                footer.bottom().0 <= height && footer.size.height.0 > 0.,
                "{footer:?}"
            );
            for action in ["收藏", "全部", "搜索", "收藏"] {
                if action == "搜索" {
                    app.type_text("id:quick-switch", "无匹配")?;
                    app.wait_for("没有匹配的节点")?;
                } else {
                    app.press(button)?;
                    app.wait_for(if action == "收藏" {
                        "还没有收藏的节点"
                    } else {
                        "text:节点 2"
                    })?;
                }
                app.settle();
                assert_eq!(bounds(&app, button), initial);
                assert_eq!(
                    bounds(&app, "id:quick-switch-hints").bottom(),
                    footer.bottom()
                );
            }
            app.press_key("escape")?;
            app.press_key("escape")?;
            app.wait_for_gone(button, Duration::from_secs(3))?;
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
    Ok(())
}

#[test]
fn quick_switch_distinguishes_empty_favorites_from_search_misses() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("empty-favorites", &["香港 01", "日本 02"]);
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("已停止", timeout).unwrap();
    app.press("id:console-node-switch").unwrap();
    app.wait_for_within("id:quick-favorites", timeout).unwrap();
    app.press("id:quick-favorites").unwrap();
    app.wait_for_within("text:还没有收藏的节点", timeout)
        .unwrap();
    app.wait_for_within("label:Esc 关闭", timeout).unwrap();
    assert!(!app.screen().matches("label:Enter 切换").unwrap());
    assert_eq!(app.screen().count("text:没有匹配的节点").unwrap(), 0);
    app.press("id:quick-favorites").unwrap();
    app.wait_for_within("text:日本 02", timeout).unwrap();
    app.type_text("id:quick-switch", "无此节点").unwrap();
    app.wait_for_within("text:没有匹配的节点", timeout).unwrap();
    app.wait_for_within("label:Esc 清空搜索", timeout).unwrap();
    assert!(!app.screen().matches("label:Enter 切换").unwrap());
    app.press("id:quick-favorites").unwrap();
    app.wait_for_within("text:还没有收藏的节点", timeout)
        .unwrap();
    app.wait_for_within("label:Esc 清空搜索", timeout).unwrap();
    assert_eq!(
        app.screen().input_text("id:quick-switch").unwrap(),
        Some("无此节点")
    );
    app.press_key("escape").unwrap();
    app.wait_for_within("label:Esc 关闭", timeout).unwrap();
    assert_eq!(
        app.screen().input_text("id:quick-switch").unwrap(),
        Some("")
    );
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:quick-switch", timeout).unwrap();
    app.wait_for_within("text:香港 01", timeout).unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn quick_switch_shortcut_opens_search_without_changing_selection() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) =
        common::preset_data_dir("shortcut-switch", &["香港 01", "日本 02"]);
    for os in [
        nsh_core::platform::Os::Windows,
        nsh_core::platform::Os::MacOs,
    ] {
        let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
        config.environment.os = os;
        let mut app = Headless::start(config).unwrap();
        app.wait_for_within("已停止", Duration::from_secs(10))
            .unwrap();
        app.press_key("mod+k").unwrap();
        app.wait_for_within("id:quick-switch", Duration::from_secs(10))
            .unwrap();
        app.wait_for("label:上下键选择节点").unwrap();
        app.wait_for("label:Enter 切换").unwrap();
        app.wait_for("label:Esc 关闭").unwrap();
        assert!(!app.screen().matches("text:内核重启，代理短暂中断").unwrap());
        app.type_text("id:quick-switch", "日本").unwrap();
        app.wait_for("label:Esc 清空搜索").unwrap();
        app.wait_for("label:Enter 切换").unwrap();
        app.press_key("escape").unwrap();
        assert_eq!(
            app.screen().input_text("id:quick-switch").unwrap(),
            Some("")
        );
        app.type_text("id:quick-switch", "127.0.0.1:1").unwrap();
        app.wait_for_within("text:日本 02", Duration::from_secs(10))
            .unwrap();
        app.press_key("escape").unwrap();
        assert_eq!(
            app.screen().input_text("id:quick-switch").unwrap(),
            Some("")
        );
        app.press_key("escape").unwrap();
        app.wait_for_gone("id:quick-switch", Duration::from_secs(10))
            .unwrap();
        app.wait_for_within("text:香港 01", Duration::from_secs(10))
            .unwrap();
    }
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn stage_probe_failure_verdict_carries_reason() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("probe-fail", &["香港 01"]);

    xrz_app::probes::set_backend(std::sync::Arc::new(|_, _, _, _, _| {}));
    let _backend = BackendGuard;

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("运行检测", Duration::from_secs(10))
        .unwrap();
    app.press("运行检测").unwrap();
    app.wait_for_within("text:检测失败：检测线程异常退出", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("id:console-rtt-bar").unwrap(), 0);
    assert_eq!(app.screen().count("text:/检测线程异常退出/").unwrap(), 1);

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn stopped_probe_shows_tcp_failure_before_unmeasured_tunnel() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _) = common::preset_data_dir("probe-refused-stopped", &["香港 01"]);
    let _backend = common::stub_refused_probe();

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.press("运行检测").unwrap();
    app.wait_for_within("text:TCP 端口被拒绝", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:未运行", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("label:检测详情").unwrap(), 0);
    assert_eq!(
        app.screen()
            .accessibility_description("id:probe-tunnel")
            .unwrap()
            .as_deref(),
        Some("隧道：不适用（内核未运行）")
    );
    assert!(
        app.screen()
            .accessibility_description("id:probe-tcp")
            .unwrap()
            .unwrap()
            .contains("连接被拒绝")
    );
    app.press("重新检测").unwrap();
    app.wait_for_within("text:TCP 端口被拒绝", Duration::from_secs(10))
        .unwrap();
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn console_menu_error_records_entry_follows_available_records() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("error-records-entry");
    let store = xrz_model::Store::new(&dir);
    std::fs::write(store.settings_path(), b"{ not json").expect("写坏设置文件");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();

    app.press("role:button[错误记录…]").unwrap();
    app.wait_for("label:/设置配置损坏，已回退默认值 · 未查看 · 1 次/")
        .unwrap();
    app.press("role:button[关闭]").unwrap();
    app.wait_for_gone("id:error-record-card", Duration::from_secs(5))
        .unwrap();
    app.press("更多操作").unwrap();
    app.press("role:menuitem[错误记录…]").unwrap();
    app.wait_for_within("text:/记录仅在本次运行期间保留/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "label:/设置配置损坏，已回退默认值 · 未查看 · 1 次/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.press("role:button[关闭]").unwrap();
    app.wait_for_gone("text:/记录仅在本次运行期间保留/", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn console_menu_has_no_error_records_entry_before_any_failure() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("error-records-absent");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();

    assert_eq!(app.screen().count("role:button[错误记录…]").unwrap(), 0);
    app.press("更多操作").unwrap();
    app.wait_for_within("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("role:menuitem[错误记录…]").unwrap(),
        0,
        "无错误记录时菜单不应出现错误记录入口"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
