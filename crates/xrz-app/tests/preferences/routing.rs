use crate::common;

use crate::common::EnvGuard;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::{
    SettingsSection::{Diagnostics, Network, Routing},
    section_root,
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
#[cfg(unix)]
use xrz_model::{DnsPrefs, QueryStrategy};
use xrz_model::{RuleAction, RuleKind, Settings, Store};

fn start_app() -> Headless {
    Headless::start(EngineConfig::new(section_root(Routing))).unwrap()
}

fn pump(app: &mut Headless) {
    app.wait(Duration::from_millis(250)).expect("推进 UI 泵");
}

fn form_bounds(app: &Headless, selector: &str) -> nsh_core::Bounds<nsh_core::Points> {
    let screen = app.screen();
    let bounds = |id: &str| {
        screen
            .layout(id)
            .unwrap()
            .unwrap_or_else(|| panic!("未找到 {id}"))
            .bounds
    };
    let viewport = bounds("id:settings-form-scroll");
    let item = bounds(selector);
    assert!(
        item.is_contained_within(&viewport),
        "{selector} 未完整显示：{item:?}，视区 {viewport:?}"
    );
    item
}

fn wait_port(port: u16, msg: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        assert!(Instant::now() < deadline, "{msg}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_settings(dir: &Path, msg: &str, ok: impl Fn(&Settings) -> bool) -> Settings {
    let store = Store::new(dir);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let settings = store.load_settings();
        if ok(&settings) {
            return settings;
        }
        assert!(
            Instant::now() < deadline,
            "{msg}（超时前最后读到：{settings:?}）"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn geo_dat(names: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for name in names {
        let mut body = vec![0x0a, name.len() as u8];
        body.extend_from_slice(name.as_bytes());
        out.push(0x0a);
        out.push(body.len() as u8);
        out.extend_from_slice(&body);
    }
    out
}

fn full_geo_dat(name: &str) -> &'static [u8] {
    match name {
        "geosite.dat" => include_bytes!("../../../../resources/geo/geosite.dat"),
        "geoip.dat" => b"\x0a\x0e\x0a\x02CN\x12\x08\x0a\x04\xc0\x00\x02\x00\x10\x18",
        _ => panic!("unexpected asset: {name}"),
    }
}

struct GeoDownloaderGuard;

impl Drop for GeoDownloaderGuard {
    fn drop(&mut self) {
        xrz_app::geo_manager::clear_downloader();
    }
}

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn preset(tag: &str, settings: Settings) -> TempDir {
    let dir = common::temp_data_dir(tag);
    let store = Store::new(&dir);
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };
    TempDir(dir)
}

fn starter_settings() -> Settings {
    Settings {
        geo_asset_dir: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/geo")),
        ..Settings::default()
    }
}

fn add_lan(app: &mut Headless) {
    app.press("局域网直连").unwrap();
    app.wait_for_within("加入草稿", Duration::from_secs(5))
        .unwrap();
    app.press("加入草稿").unwrap();
}

#[test]
fn explain_inputs_use_their_visible_labels() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let mut settings = Settings::default();
    settings.routing.mode = xrz_model::RoutingMode::Rules;
    settings.routing.sniffing = true;
    let _dir = preset("routing-explain-labels", settings);
    let mut app = start_app();
    app.wait_for("分流试算")?;
    app.press("分流试算")?;
    app.wait_for("更多条件")?;
    app.press("更多条件")?;
    app.wait_for("id:explain-sniff-domain")?;
    for (id, label, value) in [
        ("id:explain-target", "目标", "192.0.2.5:443"),
        ("id:explain-sniff-domain", "嗅探域名", "example.test"),
    ] {
        app.wait_for(&format!("text:{label}"))?;
        app.type_text(id, value)?;
        assert_eq!(
            app.screen().input_text(&format!("label:{label}"))?,
            Some(value)
        );
    }
    Ok(())
}

fn open_routing_window(app: &mut Headless) -> Result<(), String> {
    app.wait_for("id:console-menu")?;
    app.press("id:console-menu")?;
    app.wait_for("role:menuitem[设置…]")?;
    app.press("role:menuitem[设置…]")?;
    app.wait_for("id:settings-nav-item-routing")?;
    app.press("id:settings-nav-item-routing")
}

fn request_node_rule(app: &mut Headless) -> Result<(), String> {
    app.wait_for("id:row-menu-node-0")?;
    app.press("id:row-menu-node-0")?;
    app.wait_for("id:row-menu-add-rule")?;
    app.press("id:row-menu-add-rule")?;
    app.wait_for_gone("id:row-menu-add-rule", Duration::from_secs(5))
}

#[test]
fn node_prefill_cannot_interrupt_routing_forms_or_replay_after_cancel() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let dir = TempDir(common::preset_data_dir("routing-prefill-modal", &["回环"]).0);
    let store = Store::new(&dir.0);
    let mut settings = store.load_settings();
    settings.console_view = xrz_model::ConsoleView::Advanced;
    store.save_settings(&settings).unwrap();
    let mut app = common::desktop_app();
    let (width, height) = xrz_app::DESKTOP_WINDOW_SIZE;
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(width as f32),
        nsh_core::Points(height as f32),
    ))?;
    app.wait_for("id:row-menu-node-0")?;
    open_routing_window(&mut app)?;
    app.wait_for("label:分流分区：DNS")?;
    app.press("label:分流分区：DNS")?;
    app.wait_for("添加服务器")?;
    app.press("添加服务器")?;
    app.wait_for("id:dns-address")?;
    let address = "udp://192.0.2.1:53";
    app.type_text("id:dns-address", address)?;
    request_node_rule(&mut app)?;
    assert_eq!(app.screen().count("id:settings-form-card")?, 1);
    assert_eq!(app.screen().input_text("id:dns-address")?, Some(address));
    assert_eq!(app.screen().count("id:rule-pattern")?, 0);

    app.press_window_close("settings")?;
    let wait = Duration::from_secs(5);
    app.wait_for_gone("id:settings-nav-item-routing", wait)?;
    app.answer_dialogs_myself();
    app.quit_request()?;
    let dialog = app.pending_dialog().expect("关窗仍有未提交的 DNS 输入");
    let message = dialog.message.as_deref().unwrap_or_default();
    assert!(message.contains("分流规则与 DNS") && !message.contains(address));
    app.answer_dialog(nsh_testing::DialogAnswer::Press("返回编辑".into()))?;
    request_node_rule(&mut app)?;
    app.wait_for("id:routing-pending-form")?;
    assert_eq!(app.screen().count("id:settings-form-card")?, 0);
    app.press("继续编辑")?;
    app.wait_for("id:dns-address")?;
    assert_eq!(app.screen().input_text("id:dns-address")?, Some(address));
    app.press("id:settings-form-actions >> text:取消")?;
    app.wait_for_gone("id:settings-form-card", wait)?;
    app.wait_for("添加服务器")?;
    assert_eq!(app.screen().count("id:rule-pattern")?, 0);
    request_node_rule(&mut app)?;
    app.wait_for("id:rule-fixed-node-follow")?;
    assert_eq!(app.screen().count("id:settings-form-card")?, 1);
    app.press_window_close("settings")?;
    app.wait_for_gone("id:settings-nav-item-routing", wait)?;
    open_routing_window(&mut app)?;
    app.wait_for("从预设添加")?;
    assert_eq!(app.screen().count("id:settings-form-card")?, 0);
    assert_eq!(app.screen().count("id:routing-pending-form")?, 0);
    for (entry, marker) in [
        ("导入规则…", "id:rule-import-input"),
        ("导出规则…", "id:rule-export-json"),
    ] {
        app.press("id:routing-header-actions >> text:更多")?;
        app.wait_for(entry)?;
        app.press(entry)?;
        app.wait_for(marker)?;
        if entry == "导入规则…" {
            app.type_text(marker, "[{")?;
        }
        request_node_rule(&mut app)?;
        assert_eq!(app.screen().count("id:settings-form-card")?, 1);
        assert_eq!(app.screen().count("id:rule-pattern")?, 0);
        assert_eq!(app.screen().count(marker)?, 1);
        if entry == "导入规则…" {
            assert_eq!(app.screen().input_text(marker)?, Some("[{"));
        }
        app.press("id:settings-form-actions >> text:取消")?;
        app.wait_for_gone("id:settings-form-card", wait)?;
    }
    assert_eq!(store.load_settings().dns, settings.dns);
    assert_eq!(store.load_settings().routing, settings.routing);
    Ok(())
}

#[test]
fn unfinished_rule_and_hosts_survive_close_without_applying_or_reopening() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-resume", Settings::default());
    let store = Store::new(&dir.0);
    let saved = store.load_settings();
    let mut app = common::desktop_app();
    let wait = Duration::from_secs(5);
    open_routing_window(&mut app)?;
    app.wait_for("添加规则")?;
    app.press("添加规则")?;
    app.wait_for("id:rule-pattern")?;
    app.type_text("id:rule-pattern", "draft.example.test")?;
    app.press("label:规则动作：拦截")?;
    app.answer_dialogs_myself();
    app.quit_request()?;
    let dialog = app.pending_dialog().expect("未加入草稿的规则也要确认退出");
    assert!(
        dialog
            .message
            .as_deref()
            .unwrap_or_default()
            .contains("分流规则与 DNS")
    );
    app.answer_dialog(nsh_testing::DialogAnswer::Press("返回编辑".into()))?;
    app.press_window_close("settings")?;
    app.wait_for_gone("id:settings-nav-item-routing", wait)?;
    open_routing_window(&mut app)?;
    app.wait_for("id:routing-pending-form")?;
    assert_eq!(app.screen().count("id:settings-form-card")?, 0);
    app.press("继续编辑")?;
    app.wait_for("id:rule-pattern")?;
    assert_eq!(
        app.screen().input_text("id:rule-pattern")?,
        Some("draft.example.test")
    );
    assert_eq!(app.screen().count("id:rule-fixed-node-row")?, 0);
    app.press("加入草稿")?;
    app.wait_for("text:设置未保存")?;
    app.press("label:分流分区：DNS")?;
    app.wait_for("添加映射")?;
    app.press("添加映射")?;
    app.wait_for("id:dns-host-ips")?;
    app.type_text("id:dns-host-ips", "192.0.2.")?;
    app.press_window_close("settings")?;
    app.wait_for_gone("id:settings-nav-item-routing", wait)?;
    open_routing_window(&mut app)?;
    app.wait_for("id:routing-pending-form")?;
    assert_eq!(app.screen().count("id:settings-form-card")?, 0);
    app.wait_for("text:/草稿未保存 · 新增 1/")?;
    app.press("继续编辑")?;
    app.wait_for("id:dns-host-ips")?;
    assert_eq!(
        app.screen().input_text("id:dns-host-ips")?,
        Some("192.0.2.")
    );
    app.press("id:settings-form-actions >> text:取消")?;
    app.wait_for_gone("id:settings-form-card", wait)?;
    app.wait_for("text:设置未保存")?;
    app.press("label:分流分区：规则")?;
    app.wait_for("text:/draft.example.test/")?;
    assert_eq!(store.load_settings().routing, saved.routing);
    assert_eq!(store.load_settings().dns, saved.dns);
    Ok(())
}

#[test]
fn preset_preview_keyboard_cancel_and_submit_in_a_compact_window() {
    let _guard = EnvGuard::acquire();
    let settings = starter_settings();
    let dir = preset("preset-keyboard", settings.clone());
    let mut app = start_app();
    app.set_environment("桌面键盘、放大文字并减少动态效果", |env| {
        env.os = nsh_core::platform::Os::Linux;
        env.font_scale = 1.5;
        env.reduce_motion = true;
    })
    .unwrap();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(450.),
        nsh_core::Points(360.),
    ))
    .unwrap();
    app.wait_for("从预设添加").unwrap();
    app.press("从预设添加").unwrap();
    for (keys, added) in [
        (&["escape"][..], false),
        (&["enter"], false),
        (&["tab", "enter"], true),
    ] {
        app.press("国内域名直连").unwrap();
        app.wait_for("加入草稿").unwrap();
        super::assert_form_actions(&app, &["取消", "加入草稿"]);
        for key in keys {
            app.press_key(key).unwrap();
        }
        app.wait_for_gone("预设预览", Duration::from_secs(5))
            .unwrap_or_else(|error| panic!("{keys:?}: {error}"));
        assert_eq!(app.shows("设置未保存"), added, "{keys:?}");
    }
    assert_eq!(
        Store::new(dir.0.clone()).load_settings().routing,
        settings.routing
    );
}

#[test]
fn preset_conflict_preview_cancel_and_confirm_keep_existing_rule() {
    let _guard = EnvGuard::acquire();
    let mut settings = starter_settings();
    settings.routing.rules[0].action = RuleAction::Block;
    let dir = preset("preset-conflict", settings.clone());
    let mut app = start_app();
    let wait = Duration::from_secs(6);
    app.wait_for_within("从预设添加", wait).unwrap();
    app.press("从预设添加").unwrap();
    app.wait_for_within("局域网直连", wait).unwrap();
    app.wait_for_within("id:routing-presets >> text:冲突", wait)
        .unwrap();
    app.press("局域网直连").unwrap();
    app.wait_for_within("text:/冲突 · 保留原 #1  geoip:private → 拦截/", wait)
        .unwrap();
    app.wait_for_within("text:/#1  geosite:private → 直连/", wait)
        .unwrap();
    super::assert_form_actions(&app, &["取消", "加入草稿"]);
    app.press("id:settings-form-actions >> text:取消").unwrap();
    app.wait_for_gone("预设预览", wait).unwrap();
    assert!(!app.screen().matches("设置未保存").unwrap());
    add_lan(&mut app);
    app.wait_for_within("text:新增 1", wait).unwrap();
    app.wait_for_within("id:routing-rule-row >> nth=1 >> text:拦截", wait)
        .unwrap();
    assert_eq!(
        Store::new(dir.0.clone()).load_settings().routing,
        settings.routing
    );
}

#[test]
fn warnings_leave_rules_visible_and_support_jump_and_filter() {
    let _guard = EnvGuard::acquire();
    for n in [0, 8, 24] {
        let mut settings = Settings::default();
        settings.routing.rules[0].pattern = "192.0.2.0/24".into();
        for i in 1..=n {
            let mut rule = settings.routing.rules[0].clone();
            rule.id = format!("sample-{i}");
            rule.pattern = format!("192.0.2.{i}");
            settings.routing.rules.push(rule);
        }
        assert_eq!(settings.routing.quality_issues().len(), n);
        let _dir = preset("rules-quality", settings);
        let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
        config.environment.os = nsh_core::platform::Os::Windows;
        config.environment.pixel_ratio = 1.5;
        let mut app = Headless::start(config).unwrap();
        let wait = Duration::from_secs(6);
        app.wait_for_within("编辑规则…", wait).unwrap();
        app.press("编辑规则…").unwrap();
        app.wait_for_within("id:routing-rule-row", wait).unwrap();
        let _ = app.settle();
        let layout = app.screen().layout_nodes();
        let list = layout
            .iter()
            .find(|e| e.test_id.as_deref() == Some("routing-rule-list"))
            .unwrap()
            .bounds;
        assert!(list.size.height.0 >= 96.0, "{n} warnings: {list:?}");
        if n == 0 {
            continue;
        }
        app.wait_for_within("text:被 #1 遮蔽", wait).unwrap();
        let outlets = layout
            .iter()
            .filter(|node| {
                node.test_id.as_deref() == Some("routing-outlet-column")
                    && node.bounds.size.height.0 > 0.0
            })
            .map(|node| node.bounds.origin.x.0)
            .collect::<Vec<_>>();
        let rows = layout
            .iter()
            .filter(|node| {
                node.test_id.as_deref() == Some("routing-rule-row")
                    && node.bounds.size.height.0 > 0.0
            })
            .count();
        assert_eq!(outlets.len(), rows);
        assert!(outlets.len() > 1);
        assert!(outlets.iter().all(|x| *x == outlets[0]), "{outlets:?}");
        app.press("查看问题").unwrap();
        let locate = format!("定位 #{}", n + 1);
        app.wait_for_within(&locate, wait).unwrap();
        super::assert_form_actions(&app, &["关闭"]);
        app.press(&locate).unwrap();
        app.wait_for_within(&format!("text:192.0.2.{n}"), wait)
            .unwrap();
        let _ = app.settle();
        let target = format!("label:启用规则 192.0.2.{n}");
        app.press_key("space").unwrap();
        app.wait_for_within(&format!("已启用 {n}/{}", n + 1), wait)
            .unwrap();
        assert_eq!(
            app.screen().accessibility_state(&target).unwrap().checked,
            Some(nsh_core::Checked::False)
        );
        app.press_key("space").unwrap();
        app.wait_for_within(&format!("已启用 {0}/{0}", n + 1), wait)
            .unwrap();
        app.press("筛选").unwrap();
        app.type_text("id:routing-search", "192.0.2.3").unwrap();
        app.wait_for_within("text:#4", wait).unwrap();
        assert!(!app.screen().matches("label:上移规则").unwrap());
        app.press("label:启用规则 192.0.2.3").unwrap();
        app.press("label:筛选规则：停用").unwrap();
        app.wait_for_within("text:#4", wait).unwrap();
        app.press("分流试算").unwrap();
        app.wait_for_within("id:explain-target", wait).unwrap();
        app.press("role:radio[分流分区：规则]").unwrap();
        app.wait_for_within("text:#4", wait).unwrap();
        assert_eq!(
            app.screen().input_text("id:routing-search").unwrap(),
            Some("192.0.2.3")
        );
        assert_eq!(
            app.screen()
                .accessibility_state("label:筛选规则：停用")
                .unwrap()
                .checked,
            Some(nsh_core::Checked::True)
        );
        app.press("退出筛选").unwrap();
        app.wait_for_within("label:上移规则", wait).unwrap();
        app.press("筛选").unwrap();
        assert_eq!(
            app.screen().input_text("id:routing-search").unwrap(),
            Some("")
        );
        app.type_text("id:routing-search", "ZZZZ").unwrap();
        app.wait_for_within("无匹配规则", wait).unwrap();
        app.press("定位首项").unwrap();
        app.wait_for_gone("id:routing-search", wait).unwrap();
        common::assert_button_names(&app, &["上移规则", "下移规则"]);
    }
}

#[test]
fn trial_from_rule_uses_http_source_sniff_domain_and_invalidates_each_change() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 缺少内核");
        return;
    };
    guard.set_kernel(&kernel);
    let (dir, _) = common::preset_data_dir("trial-inputs", &["回环"]);
    let _dir = TempDir(dir.clone());
    let store = Store::new(&dir);
    let mut settings = store.load_settings();
    settings.routing.mode = xrz_model::RoutingMode::Global;
    settings.routing.rules.clear();
    settings.routing.sniffing = true;
    settings
        .routing
        .add_rule_with_conditions(
            xrz_model::RuleConditions {
                domains: vec!["full:example.test".into()],
                ports: vec!["443".into()],
                source_ports: vec!["52000".into()],
                inbound_tags: vec![xrz_model::HTTP_INBOUND_TAG.into()],
                network: xrz_model::RuleNetwork::Tcp,
                ..Default::default()
            },
            RuleAction::Block,
        )
        .unwrap();
    store.save_settings(&settings).unwrap();
    let mut app = start_app();
    let wait = Duration::from_secs(10);
    app.wait_for_within("label:更多操作", wait).unwrap();
    app.press("label:更多操作").unwrap();
    app.press("试算此规则…").unwrap();
    app.wait_for_within("id:explain-source", wait).unwrap();
    assert_eq!(
        app.screen().input_text("id:explain-target").unwrap(),
        Some("example.test:443")
    );
    assert_eq!(
        app.screen().input_text("id:explain-source").unwrap(),
        Some("52000")
    );
    assert_eq!(app.screen().count("id:explain-evidence"), Ok(0));
    let hit = "text:命中规则 #1 → 拦截";
    app.press("开始试算").unwrap();
    app.wait_for_within(hit, wait).unwrap();
    app.wait_for_within("id:explain-path >> text:复制脱敏摘要", wait)
        .unwrap();
    assert_eq!(app.screen().count("复制 JSON"), Ok(0));
    app.press("label:更多脱敏报告操作").unwrap();
    for item in ["复制给 AI", "复制 JSON", "导出报告…"] {
        app.wait_for_within(item, wait).unwrap();
    }
    app.press_key("escape").unwrap();
    app.wait_for_gone("复制给 AI", wait).unwrap();
    app.press("label:试算入站：SOCKS").unwrap();
    app.wait_for_gone(hit, wait).unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/未命中（入站）/", wait).unwrap();
    app.press("label:试算入站：HTTP").unwrap();
    app.clear("id:explain-source").unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/有规则限制来源端口/", wait)
        .unwrap();
    app.type_text("id:explain-source", "65536").unwrap();
    app.wait_for_gone("复制给 AI", wait).unwrap();
    app.wait_for_gone("复制脱敏摘要", wait).unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/来源端口应为/", wait).unwrap();
    app.clear("id:explain-source").unwrap();
    app.type_text("id:explain-source", "52000").unwrap();
    app.clear("id:explain-target").unwrap();
    app.type_text("id:explain-target", "192.0.2.5:443").unwrap();
    app.type_text("id:explain-sniff-domain", "example.test")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within(hit, wait).unwrap();
    app.clear("id:explain-sniff-domain").unwrap();
    app.wait_for_gone(hit, wait).unwrap();
    assert_eq!(store.load_settings().routing, settings.routing);
}

#[test]
fn dns_server_shortcut_only_selects_scope() {
    let _guard = EnvGuard::acquire();
    let mut initial = Settings::default();
    for address in ["udp://192.0.2.1:53", "udp://192.0.2.2:53"] {
        initial.dns.servers.push(xrz_model::DnsServer {
            address: address.into(),
            domains: Vec::new(),
            skip_fallback: false,
        });
    }
    let dir = preset("server-trial", initial.clone());
    let mut app = start_app();
    let wait = Duration::from_secs(5);
    app.wait_for_within("解析测试", wait).unwrap();
    app.press("解析测试").unwrap();
    app.type_text("id:dns-diag-target", "example.test").unwrap();
    app.press("DNS").unwrap();
    app.press("label:更多操作 >> nth=1").unwrap();
    app.press("测试此服务器…").unwrap();
    app.wait_for_within("text:/下次诊断：仅 #2/", wait).unwrap();
    assert_eq!(
        app.screen().input_text("id:dns-diag-target").unwrap(),
        Some("example.test")
    );
    assert_eq!(app.screen().count("取消诊断"), Ok(0));
    assert_eq!(app.screen().count("id:dns-diag-evidence"), Ok(0));
    app.press("DNS").unwrap();
    app.press("label:上移 DNS 服务器 >> nth=1").unwrap();
    app.press("解析测试").unwrap();
    app.wait_for_within(
        "text:下次诊断：仅 #1 udp://192.0.2.2:53，不回落到其他服务器。",
        wait,
    )
    .unwrap();
    assert_eq!(app.screen().count("id:dns-diag-evidence"), Ok(0));
    assert_eq!(Store::new(&dir.0).load_settings().dns, initial.dns);
}

#[test]
fn simulated_rules_use_draft_numbers_without_changing_mode() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 缺少内核");
        return;
    };
    guard.set_kernel(&kernel);
    let (dir, _) = common::preset_data_dir("explain-index", &["测试节点"]);
    let _dir = TempDir(dir.clone());
    let store = Store::new(&dir);
    let mut settings = store.load_settings();
    settings.routing.mode = xrz_model::RoutingMode::Global;
    let mut second = settings.routing.rules[0].clone();
    second.id = "second".into();
    second.pattern = "192.0.2.5".into();
    settings.routing.rules[0].pattern = "198.51.100.5".into();
    settings.routing.rules[0].enabled = false;
    settings.routing.rules.push(second);
    for i in 1..=6 {
        let mut extra = settings.routing.rules[1].clone();
        extra.id = format!("later-{i}");
        extra.pattern = format!("203.0.113.{i}");
        settings.routing.rules.push(extra);
    }
    store.save_settings(&settings).unwrap();
    let mut app = start_app();
    let wait = Duration::from_secs(10);
    app.wait_for_within("分流试算", wait).unwrap();
    app.press("分流试算").unwrap();
    app.press("label:试算档位：规则档试算").unwrap();
    app.type_text("id:explain-target", "192.0.2.5:443").unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:命中规则 #2 → 直连", wait)
        .unwrap();
    app.wait_for_within("text:#2", wait).unwrap();
    assert_eq!(app.screen().count("id:explain-trace >> text:#8"), Ok(0));
    app.press("完整轨迹").unwrap();
    app.wait_for_within("id:explain-trace >> text:#8", wait)
        .unwrap();
    assert_eq!(app.screen().count("id:explain-trace >> text:未到达"), Ok(6));
    app.press("收起轨迹").unwrap();
    app.wait_for_gone("id:explain-trace >> text:#8", wait)
        .unwrap();
    app.wait_for_within("text:命中规则 #2 → 直连", wait)
        .unwrap();
    app.press("定位规则 #2").unwrap();
    app.wait_for_within("text:192.0.2.5", wait).unwrap();
    app.press("分流试算").unwrap();
    app.press("label:试算档位：当前档").unwrap();
    app.wait_for_gone("text:命中规则 #2 → 直连", wait).unwrap();
    assert_eq!(store.load_settings().routing, settings.routing);
}

#[test]
fn presets_follow_the_rule_instead_of_the_window_bottom() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("routing-layout", Settings::default());
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(5))
        .unwrap();
    let trigger = app
        .screen()
        .layout("role:button[从预设添加]")
        .unwrap()
        .unwrap()
        .bounds;
    let label = app
        .screen()
        .layout("text:从预设添加")
        .unwrap()
        .unwrap()
        .bounds;
    assert!((label.left().0 - trigger.left().0 - 8.).abs() <= 1.);
    for hidden in [
        "id:routing-fallback",
        "id:routing-draft-status",
        "首条命中",
        "局域网直连",
        "text:/嗅探关闭/",
    ] {
        assert_eq!(app.screen().count(hidden), Ok(0), "{hidden}");
    }
    assert_eq!(app.screen().count("text:代理 · 跟随当前节点"), Ok(1));
    app.press("从预设添加").unwrap();
    app.press("专项代理").unwrap();
    for (width, height) in [(900., 760.), (450., 480.), (900., 940.)] {
        app.set_viewport(nsh_core::Size::new(
            nsh_core::Points(width),
            nsh_core::Points(height),
        ))
        .unwrap();
        app.wait_for_within("id:routing-presets", Duration::from_secs(5))
            .unwrap();
        app.wait_for_within(
            "id:routing-presets >> text:部分添加",
            Duration::from_secs(5),
        )
        .unwrap();
        let nodes = app.screen().layout_nodes();
        let bounds = |id: &str| {
            nodes
                .iter()
                .find(|n| n.test_id.as_deref() == Some(id))
                .unwrap()
                .bounds
        };
        let row = bounds("routing-rule-row");
        let presets = bounds("routing-presets");
        let strategy = bounds("routing-strategy");
        let lan = bounds("preset-lan-direct");
        let ad = bounds("preset-ads-block");
        let cn = bounds("preset-cn-direct");
        let more = bounds("preset-specialized");
        for (button, proxy) in [
            (lan, "aigc-proxy"),
            (ad, "telegram-proxy"),
            (cn, "github-proxy"),
            (more, "streaming-proxy"),
        ] {
            let other = bounds(&format!("preset-{proxy}"));
            assert!((button.size.width.0 - lan.size.width.0).abs() <= 1.);
            assert!((button.origin.x.0 - other.origin.x.0).abs() <= 1.);
            assert!((button.size.width.0 - other.size.width.0).abs() <= 1.);
            assert!(
                button.origin.x.0 + button.size.width.0
                    <= presets.origin.x.0 + presets.size.width.0 + 1.
            );
            assert!(other.origin.y.0 >= button.origin.y.0 + button.size.height.0);
        }
        assert_eq!(lan.origin.y, ad.origin.y);
        assert_eq!(cn.origin.y, more.origin.y);
        if width < 500. {
            assert_eq!(lan.origin.x, cn.origin.x);
            assert!(cn.origin.y.0 >= lan.origin.y.0 + lan.size.height.0);
        } else {
            assert_eq!(lan.origin.y, more.origin.y);
        }
        assert!(strategy.origin.y.0 + strategy.size.height.0 <= row.origin.y.0 + 1.);
        {
            let (before, after) = (row, presets);
            let gap = after.origin.y.0 - before.origin.y.0 - before.size.height.0;
            assert!((-1.0..=16.0).contains(&gap), "{before:?} {after:?}");
        }
        assert!((row.origin.x.0 - presets.origin.x.0).abs() <= 1.);
        assert!(presets.origin.x.0 + presets.size.width.0 <= width);
        assert_eq!(app.screen().count("label:上移规则").unwrap(), 0);
        assert_eq!(app.screen().count("全部更新").unwrap(), 0);
    }
    app.press("id:routing-geo-toggle").unwrap();
    app.wait_for_within("全部更新", Duration::from_secs(5))
        .unwrap();
    app.press("label:启用规则 geoip:private").unwrap();
    app.wait_for_within("已启用 0/1", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn preset_notification_aligns_with_header_and_clears_save_in_settings() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("routing-notification", starter_settings());
    let mut app = Headless::start(EngineConfig::new(Root::of::<
        xrz_app::settings_window::SettingsPreview,
    >()))
    .unwrap();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(760.0),
        nsh_core::Points(600.0),
    ))
    .unwrap();
    app.wait_for_within("id:settings-nav-item-routing", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-nav-item-routing").unwrap();
    app.press("从预设添加").unwrap();
    app.wait_for_within("局域网直连", Duration::from_secs(10))
        .unwrap();
    app.set_environment("放大设置文字", |env| env.font_scale = 1.5)
        .unwrap();
    add_lan(&mut app);
    app.wait_for_within("id:notification-toast", Duration::from_secs(10))
        .unwrap();
    let nodes = app.screen().layout_nodes();
    let bounds = |id: &str| {
        nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some(id))
            .unwrap()
            .bounds
    };
    let toast = bounds("notification-toast");
    let list = bounds("routing-rule-list");
    let title = bounds("settings-page-title");
    assert!(
        toast.origin.x.0 >= title.origin.x.0 + title.size.width.0
            && toast.origin.y.0 <= title.origin.y.0 + title.size.height.0,
        "{toast:?} {title:?}"
    );
    let save = bounds("settings-save");
    assert!(
        toast.size.width.0 > 0.0 && toast.origin.x >= list.origin.x,
        "{toast:?} {list:?}"
    );
    assert!(
        toast.origin.y.0 + toast.size.height.0 <= save.origin.y.0,
        "{toast:?} {save:?}"
    );
    assert!(app.screen().enabled("保存").unwrap());
}

#[test]
fn empty_rules_and_long_lists_keep_presets_reachable() {
    let _guard = EnvGuard::acquire();
    let mut settings = starter_settings();
    let seed = settings.routing.rules.pop().unwrap();
    let _dir = preset("routing-empty", settings.clone());
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(5))
        .unwrap();
    app.wait_for_within("局域网直连", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("尚无规则"), Ok(1));
    add_lan(&mut app);
    app.wait_for_within("text:geoip:private", Duration::from_secs(5))
        .unwrap();
    let wait = Duration::from_secs(5);
    app.press("从预设添加").unwrap();
    app.wait_for_gone("局域网直连", wait).unwrap();
    app.wait_for_within("首条命中", wait).unwrap();
    for status in ["已启用 1/1", "尚无规则"] {
        assert_eq!(app.screen().count("局域网直连"), Ok(0));
        app.press("id:routing-rule-row >> nth=0 >> label:更多操作")
            .unwrap();
        app.wait_for_within("删除规则", wait).unwrap();
        app.press("删除规则").unwrap();
        app.wait_for_within(status, wait).unwrap();
        app.wait_for_gone("删除规则", wait).unwrap();
        assert_eq!(app.screen().count("首条命中"), Ok(0));
    }
    app.wait_for_within("局域网直连", wait).unwrap();
    assert_eq!(app.screen().count("id:routing-rule-row"), Ok(0));
    drop(app);
    for index in 0..50 {
        let mut rule = seed.clone();
        rule.id = format!("rule-{index}");
        rule.pattern = format!("192.0.2.{index}");
        settings.routing.rules.push(rule);
    }
    let _long = preset("routing-long", settings);
    let mut app = start_app();
    app.wait_for_within("跳到预设", Duration::from_secs(5))
        .unwrap();
    app.press("跳到预设").unwrap();
    app.wait_for_within("局域网直连", Duration::from_secs(5))
        .unwrap();
    add_lan(&mut app);
    app.wait_for_within("text:geoip:private", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn dns_empty_preferences_survive_disclosure_and_server_changes() {
    let _guard = EnvGuard::acquire();
    let dir = preset("dns-disclosure", Settings::default());
    let mut app = start_app();
    let wait = Duration::from_secs(5);
    app.wait_for_within("DNS", wait).unwrap();
    app.press("DNS").unwrap();
    let advanced = "role:button[高级设置与运行对照]";
    app.press(advanced).unwrap();
    app.press("label:DNS 缓存：禁用").unwrap();
    app.wait_for_within("text:/缓存开关不生效/", wait).unwrap();
    app.press(advanced).unwrap();
    app.wait_for_gone("DNS 缓存", wait).unwrap();
    app.press("阿里 DNS").unwrap();
    app.wait_for_within("不清空当前缓存", wait).unwrap();
    assert_eq!(app.screen().count("查询策略"), Ok(1));
    assert_eq!(app.screen().count("DNS 缓存"), Ok(1));
    app.press(advanced).unwrap();
    app.wait_for_within("text:/双栈查询，IPv4 优先/", wait)
        .unwrap();
    app.press("放弃更改").unwrap();
    app.wait_for_gone("查询策略", wait).unwrap();
    assert_eq!(app.screen().count("DNS 缓存"), Ok(1));
    assert_eq!(app.screen().count("text:/缓存开关不生效/"), Ok(0));
    assert_eq!(Store::new(&dir.0).load_settings(), Settings::default());
}

#[test]
fn nav_opens_rules_and_dns_sections() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("routing-nav", Settings::default());
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:geoip:private", Duration::from_secs(10))
        .unwrap();

    app.press("DNS").unwrap();
    app.wait_for_within("text:使用系统解析", Duration::from_secs(5))
        .unwrap();
    for hidden in [
        "查询策略",
        "DNS 缓存",
        "路由匹配",
        "直连拨号",
        "id:dns-draft-fact",
        "域名映射到 IP",
    ] {
        assert_eq!(app.screen().count(hidden), Ok(0), "{hidden}");
    }
    let advanced_y = |app: &Headless| {
        app.screen()
            .layout_nodes()
            .iter()
            .find(|n| n.test_id.as_deref() == Some("dns-advanced"))
            .unwrap()
            .bounds
            .origin
            .y
    };
    let anchor = advanced_y(&app);
    app.press("高级设置与运行对照").unwrap();
    app.wait_for_within("text:路由匹配", Duration::from_secs(10))
        .unwrap();
    assert_eq!(advanced_y(&app), anchor);
    app.wait_for_within("text:直连拨号", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:系统 DNS · 不改变系统设置", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("text:/先在本机解析域名/"), Ok(0));
    app.wait_for_within("text:/随内核重启生效/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("添加服务器", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:dns-draft-fact", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/当前草稿 DNS：使用系统解析/", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("text:/使用系统解析/").unwrap(), 1);
    assert!(!app.screen().matches("text:设置已保存").unwrap());
    app.press("规则").unwrap();
    app.press("高级策略").unwrap();
    app.press("label:域名策略：按需解析").unwrap();
    app.press("DNS").unwrap();
    app.wait_for_within("text:/先在本机解析域名/", Duration::from_secs(10))
        .unwrap();

    app.press("规则").unwrap();
    app.wait_for_within("text:geoip:private", Duration::from_secs(10))
        .unwrap();
}

#[test]
fn rule_groups_align_and_keep_the_preview_visible_at_desktop_scales() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("routing-group-spacing", Settings::default());
    for scale in [1., 1.25, 1.5] {
        let mut config = EngineConfig::new(section_root(Routing));
        config.viewport = nsh_core::Size::new(nsh_core::Points(960.), nsh_core::Points(720.));
        config.environment.font_scale = scale;
        config.environment.pixel_ratio = 1.5;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("添加规则").unwrap();
        app.press("添加规则").unwrap();
        app.wait_for("id:rule-domain-mode").unwrap();
        app.press("id:rule-domain-mode").unwrap();
        app.press("role:option[原始表达式]").unwrap();
        app.type_text("id:rule-pattern", "geosite:openai").unwrap();
        app.wait_for("id:rule-condition-preview").unwrap();
        pump(&mut app);
        let rect = |id| form_bounds(&app, id);
        let action = rect("label:规则动作：直连");
        let outlet = rect("id:rule-fixed-node");
        let advanced = rect("id:rule-advanced-toggle");
        let preview = rect("id:rule-condition-preview");
        for item in [rect("label:匹配目标：域名"), outlet, preview] {
            assert!((item.left().0 - action.left().0).abs() <= 1.);
        }
        for id in [
            "text:规则动作",
            "label:规则动作：代理",
            "label:规则动作：拦截",
        ] {
            assert!((rect(id).center().y.0 - action.center().y.0).abs() <= 1.);
        }
        let hint = rect("id:rule-match-example");
        assert!((rect("id:rule-pattern").left().0 - hint.left().0).abs() <= 1.);
        assert!(action.top().0 - hint.bottom().0 >= 15.);
        assert!(outlet.top().0 - action.bottom().0 >= 11.);
        assert!(advanced.top().0 - outlet.bottom().0 >= 15.);
        assert!(preview.top().0 - advanced.bottom().0 >= 15.);
        super::assert_form_actions(&app, &["取消", "加入草稿"]);
    }
}

#[test]
fn edit_rule_dialog_centers_and_keeps_actions_visible() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("routing-edit-layout", Settings::default());
    let mut app = start_app();
    app.wait_for_within("label:更多操作", Duration::from_secs(5))
        .unwrap();
    app.press("label:更多操作").unwrap();
    app.press("编辑规则…").unwrap();
    app.wait_for_within("id:rule-pattern", Duration::from_secs(5))
        .unwrap();
    for (width, height) in [(900., 760.), (450., 360.)] {
        app.set_viewport(nsh_core::Size::new(
            nsh_core::Points(width),
            nsh_core::Points(height),
        ))
        .unwrap();
        let nodes = app.screen().layout_nodes();
        let bounds = |id: &str| {
            nodes
                .iter()
                .find(|n| n.test_id.as_deref() == Some(id))
                .unwrap()
                .bounds
        };
        let card = bounds("settings-form-card");
        let body = bounds("settings-form-scroll");
        let actions = bounds("settings-form-actions");
        super::assert_form_actions(&app, &["取消", "更新草稿"]);
        assert!((card.origin.x.0 * 2. + card.size.width.0 - width).abs() <= 2.);
        assert!((card.origin.y.0 * 2. + card.size.height.0 - height).abs() <= 2.);
        assert!(card.origin.x.0 >= 15. && card.origin.y.0 >= 15.);
        assert!(
            body.size.height.0 > 0. && body.origin.y.0 + body.size.height.0 <= actions.origin.y.0
        );
        assert!(
            actions.size.height.0 > 0.
                && actions.origin.y.0 + actions.size.height.0
                    <= card.origin.y.0 + card.size.height.0
        );
    }
    app.press("取消").unwrap();
    pump(&mut app);
    assert!(!app.screen().matches("id:settings-form-card").unwrap());
}

#[test]
fn domain_editor_defaults_to_suffix_and_keeps_legacy_and_copy_semantics() {
    let _guard = EnvGuard::acquire();
    let mut initial = Settings::default();
    initial.routing.rules.clear();
    initial
        .routing
        .add_rule_with_conditions(
            xrz_model::RuleConditions {
                domains: vec![
                    "old.test".into(),
                    "keyword:a,b".into(),
                    "regexp:^x{1,2}$".into(),
                ],
                ports: vec!["443".into()],
                ..Default::default()
            },
            RuleAction::Direct,
        )
        .unwrap();
    let dir = preset("legacy-domain", initial.clone());
    let mut app = start_app();
    let wait = Duration::from_secs(5);
    app.wait_for_within("label:更多操作", wait).unwrap();
    app.press("label:更多操作").unwrap();
    app.press("编辑规则…").unwrap();
    app.wait_for_within("id:rule-domain-mode >> text:原始表达式", wait)
        .unwrap();
    app.press("label:规则动作：拦截").unwrap();
    app.press("更新草稿").unwrap();
    app.press("label:更多操作").unwrap();
    app.press("复制为新规则…").unwrap();
    app.wait_for_within("id:rule-domain-mode >> text:原始表达式", wait)
        .unwrap();
    app.press("id:rule-advanced-toggle").unwrap();
    app.clear("id:rule-ports").unwrap();
    app.type_text("id:rule-ports", "80").unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_gone("id:settings-form-card", wait).unwrap();
    app.press("添加规则").unwrap();
    app.wait_for_within("id:rule-domain-mode >> text:域名及子域名", wait)
        .unwrap();
    app.type_text("id:rule-pattern", "full:new.test").unwrap();
    app.wait_for_within("text:仅 new.test", wait).unwrap();
    assert_eq!(
        app.screen()
            .accessibility(Some("id:rule-match-example"))
            .unwrap()
            .unwrap()
            .name,
        "仅 new.test"
    );
    assert_eq!(app.screen().count("text:new.test · *.new.test"), Ok(0));
    app.clear("id:rule-pattern").unwrap();
    app.type_text("id:rule-pattern", "new.test").unwrap();
    app.wait_for_within("text:new.test · *.new.test", wait)
        .unwrap();
    let picker = bounds_of(&mut app, "rule-domain-mode");
    let input = bounds_of(&mut app, "rule-pattern");
    assert!((picker.1 + picker.3 / 2.0 - input.1 - input.3 / 2.0).abs() <= 1.0);
    assert!(picker.0 + picker.2 <= input.0);
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:domain:new.test", wait).unwrap();
    assert_eq!(Store::new(&dir.0).load_settings().routing, initial.routing);
    app.press("保存").unwrap();
    let saved = wait_settings(&dir.0, "保存新旧规则", |s| s.routing.rules.len() == 3);
    let rules = &saved.routing.rules;
    assert_eq!(rules[0].action, RuleAction::Block);
    assert_eq!(
        rules[0].resolved_conditions(),
        initial.routing.rules[0].resolved_conditions()
    );
    let mut copy = rules[0].resolved_conditions();
    copy.ports = vec!["80".into()];
    assert_eq!(rules[1].resolved_conditions(), copy);
    assert_eq!(rules[2].resolved_conditions().domains, ["domain:new.test"]);
}

#[test]
fn adding_rule_then_saving_persists_it() {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-add", Settings::default());
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();

    app.press("添加规则").unwrap();
    app.wait_for_within("匹配目标", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:rule-pattern", "geosite:cn").unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:geosite:cn", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("设置未保存", Duration::from_secs(10))
        .unwrap();

    common::wait_enabled(&mut app, "保存", true, "改动后保存应可点");
    app.press("保存").unwrap();
    app.wait_for_within("text:分流规则已保存", Duration::from_secs(5))
        .unwrap();

    let settings = wait_settings(&dir.0, "规则应落盘", |settings| {
        settings
            .routing
            .rules
            .iter()
            .any(|rule| rule.pattern == "geosite:cn")
    });
    assert_eq!(settings.routing.rules.len(), 2);
    assert_eq!(settings.routing.rules[0].pattern, "geoip:private");
    assert_eq!(settings.routing.rules[1].pattern, "geosite:cn");
    app.wait_for_within("text:/已保存 · 尚未校验/", Duration::from_secs(5))
        .unwrap();
    app.wait_for_gone("设置未保存", Duration::from_secs(10))
        .unwrap();
    app.press("label:启用规则 geoip:private").unwrap();
    app.wait_for_within("设置未保存", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().matches("text:分流规则已保存").unwrap());
    app.press("放弃更改").unwrap();
    app.wait_for_gone("设置未保存", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().matches("text:分流规则已保存").unwrap());
}

#[test]
fn rule_conditions_and_sniffing_consent_stay_in_draft_until_settings_save() {
    let _guard = EnvGuard::acquire();
    let mut original = Settings::default();
    original.routing.mode = xrz_model::RoutingMode::Global;
    let dir = preset("routing-edit-sniffing", original.clone());
    let mut app = start_app();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("label:更多操作", timeout).unwrap();
    app.press("label:更多操作").unwrap();
    app.press("编辑规则…").unwrap();
    app.wait_for_within("id:rule-advanced-toggle", timeout)
        .unwrap();
    let footer = bounds_of(&mut app, "settings-form-actions");
    let submit = "id:settings-form-actions >> role:button[更新草稿]";
    let submit_bounds = app.screen().layout(submit).unwrap().unwrap().bounds;
    app.clear("id:rule-pattern").unwrap();
    app.type_text("id:rule-pattern", "geoip:private;192.0.2.0/24")
        .unwrap();
    app.press("id:rule-advanced-toggle").unwrap();
    assert_eq!(app.screen().count("id:rule-domains"), Ok(0));
    for field in ["目标域名", "目标端口", "来源端口", "入站标签", "连接协议"] {
        app.press(field).unwrap();
    }
    app.wait_for_within("id:rule-domains", timeout).unwrap();
    pump(&mut app);
    let body = bounds_of(&mut app, "settings-form-scroll");
    let header = bounds_of(&mut app, "rule-advanced-toggle");
    let input = bounds_of(&mut app, "rule-domains");
    assert!((body.1 - header.1).abs() <= 1.0, "{body:?} {header:?}");
    assert!(
        input.1 >= body.1 && input.1 + input.3 <= body.1 + body.3,
        "{input:?} {body:?}"
    );
    assert_frame_stable(
        footer,
        bounds_of(&mut app, "settings-form-actions"),
        "展开高级条件",
    );
    for label in [
        "text:目标域名",
        "text:目标端口",
        "text:来源端口",
        "text:入站标签",
    ] {
        app.wait_for_within(label, timeout).unwrap();
    }
    let format_hint = "text:/关键词中的逗号会保留/";
    assert_eq!(app.screen().count(format_hint), Ok(0));
    app.press("role:button[格式说明]").unwrap();
    app.wait_for_within("text:/条件之间「且」/", timeout)
        .unwrap();
    app.wait_for_within("text:/同一字段内「或」/", timeout)
        .unwrap();
    app.wait_for_within(format_hint, timeout).unwrap();
    app.press("role:button[收起格式说明]").unwrap();
    app.wait_for_gone(format_hint, timeout).unwrap();
    assert_eq!(app.screen().count("id:rule-ips"), Ok(0));
    app.type_text("id:rule-ports", "80,8080,443").unwrap();
    let preview = |app: &Headless| {
        app.screen()
            .accessibility(Some("id:rule-condition-preview"))
            .unwrap()
            .unwrap()
            .name
    };
    assert_eq!(
        preview(&app),
        "IP geoip:private 或 192.0.2.0/24 且 端口 80 或 8080 或 443 动作 直连"
    );
    app.press("label:移除目标端口第 2 项：8080").unwrap();
    assert_eq!(
        app.screen().input_text("id:rule-ports").unwrap(),
        Some("80; 443")
    );
    app.press("role:button[目标端口]").unwrap();
    app.wait_for_gone("id:rule-ports", timeout).unwrap();
    assert!(preview(&app).contains("端口 80 或 443"));
    app.press("role:button[目标端口]").unwrap();
    app.wait_for_within("id:rule-ports", timeout).unwrap();
    assert_eq!(
        app.screen().input_text("id:rule-ports").unwrap(),
        Some("80; 443")
    );
    app.type_text("id:rule-domains", "keyword:x,y;full:test.example")
        .unwrap();
    app.press("label:移除目标域名第 2 项：full:test.example")
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:rule-domains").unwrap(),
        Some("keyword:x,y")
    );
    app.clear("id:rule-domains").unwrap();
    app.press("label:协议条件：TLS").unwrap();
    app.wait_for_within("id:rule-condition-preview >> text:TLS", timeout)
        .unwrap();
    assert_eq!(
        preview(&app),
        "IP geoip:private 或 192.0.2.0/24 且 端口 80 或 443 且 协议 TLS 动作 直连"
    );
    app.press("label:规则动作：拦截").unwrap();
    assert_eq!(
        preview(&app),
        "IP geoip:private 或 192.0.2.0/24 且 端口 80 或 443 且 协议 TLS 动作 拦截"
    );
    app.wait_for_within("text:保存后 · 切回规则档生效", timeout)
        .unwrap();
    app.press("role:button[查看嗅探详情]").unwrap();
    let detail = "text:/内核只读取连接开始时的 HTTP 或 TLS 元数据/";
    app.wait_for_within(detail, timeout).unwrap();
    assert_frame_stable(
        footer,
        bounds_of(&mut app, "settings-form-actions"),
        "展开嗅探详情",
    );
    let expanded = app.screen().layout(submit).unwrap().unwrap();
    assert!(!expanded.hidden && !expanded.clipped);
    assert_eq!(
        expanded.bounds, submit_bounds,
        "展开详情不应移动更新草稿按钮"
    );
    app.press("role:button[收起嗅探详情]").unwrap();
    app.wait_for_gone(detail, timeout).unwrap();
    assert_eq!(
        app.screen().layout(submit).unwrap().unwrap().bounds,
        submit_bounds
    );
    app.press("保存规则时一并开启嗅探").unwrap();
    app.wait_for_within("id:rule-sniffing-consent", timeout)
        .unwrap();
    app.wait_for_within("text:/仅写入草稿/", timeout).unwrap();
    app.press(submit).unwrap();
    app.wait_for_gone("id:settings-form-card", timeout).unwrap();
    common::wait_enabled(&mut app, "保存", true, "组合规则应可保存");
    assert_eq!(Store::new(&dir.0).load_settings().routing, original.routing);
    app.press("保存").unwrap();
    let saved = wait_settings(&dir.0, "保存分流设置后应一并启用嗅探", |s| {
        s.routing.sniffing
    });
    assert_eq!(saved.routing.rules[0].action, RuleAction::Block);
    let conditions = saved.routing.rules[0].resolved_conditions();
    assert_eq!(conditions.ips, ["geoip:private", "192.0.2.0/24"]);
    assert_eq!(conditions.ports, ["80", "443"]);
    assert_eq!(conditions.protocol, Some(xrz_model::RuleProtocol::Tls));
}

#[test]
fn rule_switch_pending_label_tracks_draft_state() {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-pending", Settings::default());
    let mut app = start_app();
    app.wait_for_within("text:geoip:private", Duration::from_secs(10))
        .unwrap();

    assert_eq!(app.screen().count("尚未生效").unwrap(), 0);

    app.press("label:启用规则 geoip:private").unwrap();
    app.wait_for_within("text:尚未生效", Duration::from_secs(10))
        .unwrap();

    app.press("label:启用规则 geoip:private").unwrap();
    app.wait_for_gone("尚未生效", Duration::from_secs(10))
        .unwrap();

    app.press("label:启用规则 geoip:private").unwrap();
    app.wait_for_within("text:尚未生效", Duration::from_secs(10))
        .unwrap();
    common::wait_enabled(&mut app, "保存", true, "改动后保存应可点");
    app.press("保存").unwrap();
    let settings = wait_settings(&dir.0, "启停应落盘", |settings| {
        settings.routing.rules.iter().all(|rule| !rule.enabled)
    });
    assert_eq!(settings.routing.rules[0].pattern, "geoip:private");
    app.wait_for_gone("尚未生效", Duration::from_secs(10))
        .unwrap();
}

#[test]
fn invalid_port_rule_stays_in_dialog_and_saves_nothing() {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-invalid", Settings::default());
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();

    app.press("添加规则").unwrap();
    app.wait_for_within("匹配目标", Duration::from_secs(10))
        .unwrap();
    app.press("端口").unwrap();
    app.type_text("id:rule-pattern", "9000-8000").unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:/起点大于终点/", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("匹配目标").unwrap(), 1);

    let saved = Store::new(&dir.0).load_settings();
    assert_eq!(saved.routing, Settings::default().routing);

    app.press("取消").unwrap();
    app.wait_for_gone("匹配目标", Duration::from_secs(10))
        .unwrap();
}

#[test]
fn dns_feedback_stays_visible_until_the_invalid_field_is_corrected() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("dns-feedback", Settings::default());
    let mut app = start_app();
    app.wait_for("从预设添加").unwrap();
    app.press("DNS").unwrap();
    app.wait_for("添加服务器").unwrap();
    for (entry, field, valid, other, value, error) in [
        (
            "添加服务器",
            "id:dns-address",
            "udp://127.0.0.1:53",
            "id:dns-domains",
            "example.test",
            "text:地址不能为空",
        ),
        (
            "添加映射",
            "id:dns-host-domain",
            "example.test",
            "id:dns-host-ips",
            "192.0.2.1",
            "text:hosts 域名不能为空",
        ),
    ] {
        app.press(entry).unwrap();
        app.wait_for(field).unwrap();
        pump(&mut app);
        let actions = bounds_of(&mut app, "settings-form-actions");
        app.press("加入草稿").unwrap();
        app.wait_for(error).unwrap();
        pump(&mut app);
        form_bounds(&app, error);
        app.type_text(other, value).unwrap();
        assert!(app.screen().matches(error).unwrap());
        assert_frame_stable(actions, bounds_of(&mut app, "settings-form-actions"), entry);
        app.type_text(field, valid).unwrap();
        app.wait_for_gone(error, Duration::from_secs(5)).unwrap();
        app.press("取消").unwrap();
        app.wait_for_gone(field, Duration::from_secs(5)).unwrap();
    }
}

#[test]
fn dns_server_add_duplicate_and_save() {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-dns", Settings::default());
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("DNS").unwrap();
    app.wait_for_within("text:使用系统解析", Duration::from_secs(10))
        .unwrap();

    app.press("添加服务器").unwrap();
    app.wait_for_within("id:dns-address", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:dns-address", "https://dns.example/dns-query")
        .unwrap();
    app.type_text("id:dns-domains", "example.com;example.com")
        .unwrap();
    assert_eq!(app.screen().count("text:/仍会使用列表中的第一台/"), Ok(0));
    app.press("label:允许回落").unwrap();
    app.wait_for_within("text:/仍会使用列表中的第一台/", Duration::from_secs(10))
        .unwrap();
    form_bounds(&app, "text:/仍会使用列表中的第一台/");
    app.press("加入草稿").unwrap();
    app.wait_for_within(
        "text:https://dns.example/dns-query",
        Duration::from_secs(10),
    )
    .unwrap();

    app.wait_for_within("text:不回落", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("label:上移 DNS 服务器").unwrap(), 0);
    assert_eq!(app.screen().count("label:下移 DNS 服务器").unwrap(), 0);
    app.press("添加服务器").unwrap();
    app.type_text("id:dns-address", "https://dns.example/dns-query")
        .unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:/DNS 服务器已存在/", Duration::from_secs(10))
        .unwrap();
    app.press("取消").unwrap();

    common::wait_enabled(&mut app, "保存", true, "DNS 改动后保存应可点");
    app.press("保存").unwrap();
    app.wait_for_within("text:DNS已保存", Duration::from_secs(5))
        .unwrap();

    let settings = wait_settings(&dir.0, "DNS 服务器应落盘", |settings| {
        !settings.dns.servers.is_empty()
    });
    assert_eq!(settings.dns.servers.len(), 1);
    assert!(settings.dns.servers[0].skip_fallback);
    assert_eq!(
        settings.dns.servers[0].address,
        "https://dns.example/dns-query"
    );
    assert_eq!(
        settings.dns.servers[0].domains,
        vec!["example.com".to_owned()]
    );
}

#[test]
fn starter_geo_domain_preset_and_category_search_share_the_local_index() {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-starter", Settings::default());
    let wait = Duration::from_secs(5);
    let mut app = start_app();
    app.wait_for_within("从预设添加", wait).unwrap();
    app.press("从预设添加").unwrap();
    app.wait_for_within("id:routing-geo-toggle", wait).unwrap();
    assert_eq!(app.screen().enabled("国内直连"), Ok(false));
    app.press("id:routing-geo-toggle").unwrap();
    app.press("使用内置域名库").unwrap();
    app.wait_for_within("国内域名直连", wait).unwrap();
    assert_eq!(app.screen().count("国内直连"), Ok(0));
    assert_eq!(app.screen().enabled("下载 IP 库"), Ok(true));
    app.press("国内域名直连").unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:geosite:cn", wait).unwrap();
    assert_eq!(app.screen().count("text:geoip:cn"), Ok(0));
    app.press("添加规则").unwrap();
    app.wait_for_within("id:rule-domain-mode", wait).unwrap();
    app.press("id:rule-domain-mode").unwrap();
    app.press("域名分类").unwrap();
    app.wait_for_within("选择域名分类", wait).unwrap();
    app.press("选择域名分类").unwrap();
    app.type_text("id:geo-search", "git").unwrap();
    app.wait_for_within("text:geosite:github", wait).unwrap();
    app.press_key("down").unwrap();
    app.press_key("enter").unwrap();
    pump(&mut app);
    assert_eq!(
        app.screen().input_text("id:rule-pattern").unwrap(),
        Some("geosite:github")
    );
    app.press("加入草稿").unwrap();
    app.wait_for_gone("id:rule-pattern", wait).unwrap();
    app.wait_for_within("text:geosite:github", wait).unwrap();
    app.press("DNS").unwrap();
    app.press("添加服务器").unwrap();
    app.wait_for_within("id:dns-domains", wait).unwrap();
    app.type_text("id:dns-domains", "domain:example.test")
        .unwrap();
    app.press("选择域名分类").unwrap();
    app.type_text("id:geo-search", "广告").unwrap();
    app.press("text:geosite:category-ads-all").unwrap();
    pump(&mut app);
    assert_eq!(
        app.screen().input_text("id:dns-domains").unwrap(),
        Some("domain:example.test;geosite:category-ads-all")
    );
    app.press("取消").unwrap();
    app.wait_for_gone("id:dns-domains", wait).unwrap();
    app.press("添加映射").unwrap();
    app.press("选择域名分类").unwrap();
    app.type_text("id:geo-search", "国内").unwrap();
    app.press("text:geosite:cn").unwrap();
    pump(&mut app);
    assert_eq!(
        app.screen().input_text("id:dns-host-domain").unwrap(),
        Some("geosite:cn")
    );
    let saved = Store::new(&dir.0).load_settings();
    assert_eq!(saved.routing, Settings::default().routing);
    assert_eq!(saved.dns, Settings::default().dns);
}

#[test]
fn unreadable_geosite_blocks_presets_even_with_an_ip_library() {
    let _guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("geo-unreadable"));
    std::fs::create_dir_all(&dir.0).unwrap();
    std::fs::write(dir.0.join("geosite.dat"), b"broken").unwrap();
    std::fs::write(dir.0.join("geoip.dat"), full_geo_dat("geoip.dat")).unwrap();
    let _app_data = preset(
        "broken-site",
        Settings {
            geo_asset_dir: Some(dir.0.clone()),
            ..Settings::default()
        },
    );
    let mut app = start_app();
    let wait = Duration::from_secs(5);
    app.wait_for_within("从预设添加", wait).unwrap();
    app.press("从预设添加").unwrap();
    app.wait_for_within("text:/域名库读取失败/", wait).unwrap();
    assert_eq!(app.screen().enabled("国内直连"), Ok(false));
    assert_eq!(app.screen().enabled("局域网直连"), Ok(false));
    app.press("id:routing-geo-toggle").unwrap();
    assert_eq!(app.screen().count("使用内置域名库"), Ok(0));
}

#[test]
fn preset_buttons_follow_geo_asset_sections() {
    let _guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-geo"));
    let geo_dir = dir.0.join("geo");
    std::fs::create_dir_all(&geo_dir).expect("mkdir geo");
    std::fs::write(geo_dir.join("geosite.dat"), geo_dat(&["cn", "private"]))
        .expect("write geosite");
    std::fs::write(geo_dir.join("geoip.dat"), geo_dat(&["cn", "private"])).expect("write geoip");

    let settings = Settings {
        geo_asset_dir: Some(geo_dir),
        ..Settings::default()
    };
    let store = Store::new(&dir.0);
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("从预设添加").unwrap();
    app.press("id:routing-geo-toggle").unwrap();
    app.wait_for_within("text:/缺少 geosite:openai/", Duration::from_secs(10))
        .unwrap();
    app.press("id:routing-geo-toggle").unwrap();
    assert_eq!(app.screen().count("AIGC"), Ok(0));
    app.press("专项代理").unwrap();
    assert_eq!(app.screen().enabled("AIGC"), Ok(false));
    assert_eq!(app.screen().enabled("国内直连"), Ok(true));

    add_lan(&mut app);
    app.wait_for_within("text:geosite:private", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/已添加 局域网直连 1 条规则/", Duration::from_secs(10))
        .unwrap();

    app.press("局域网直连").unwrap();
    app.wait_for_within("text:/局域网直连 已在列表中/", Duration::from_secs(10))
        .unwrap();
}

#[test]
fn geo_download_success_refreshes_presets_without_rereading_on_progress_and_keeps_draft() {
    let _guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-geo-refresh"));
    let geo_dir = dir.0.join("geo");
    std::fs::create_dir_all(&geo_dir).expect("mkdir geo");
    std::fs::write(geo_dir.join("geosite.dat"), geo_dat(&["cn", "private"])).expect("seed site");
    std::fs::write(geo_dir.join("geoip.dat"), geo_dat(&["cn", "private"])).expect("seed ip");
    let store = Store::new(&dir.0);
    store
        .save_settings(&Settings {
            geo_asset_dir: Some(geo_dir),
            ..Settings::default()
        })
        .expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered_tx = Arc::new(Mutex::new(entered_tx));
    let release_rx = Arc::new(Mutex::new(release_rx));
    let downloader: xrz_app::geo_manager::Downloader =
        Arc::new(move |_, _, _, asset, dest, progress| {
            if asset == "geosite.dat" {
                std::fs::create_dir_all(dest).map_err(|error| error.to_string())?;
                for name in ["geosite.dat", "geoip.dat"] {
                    std::fs::write(dest.join(name), full_geo_dat(name))
                        .map_err(|error| error.to_string())?;
                    std::fs::write(dest.join(format!("{name}.part")), full_geo_dat(name))
                        .map_err(|error| error.to_string())?;
                }
                let _ = progress(xrz_app::update::Progress {
                    received: 12,
                    total: Some(12),
                });
                let _ = entered_tx.lock().expect("entered lock").send(());
                let _ = release_rx
                    .lock()
                    .expect("release lock")
                    .recv_timeout(Duration::from_secs(10));
            } else {
                let _ = progress(xrz_app::update::Progress {
                    received: 12,
                    total: Some(12),
                });
            }
            Ok(())
        });
    xrz_app::geo_manager::set_downloader(downloader);
    let _downloader = GeoDownloaderGuard;

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("从预设添加").unwrap();
    app.press("专项代理").unwrap();
    assert_eq!(app.screen().enabled("AIGC"), Ok(false));

    app.press("label:启用规则 geoip:private").unwrap();
    app.wait_for_within("尚未生效", Duration::from_secs(10))
        .unwrap();
    app.press("id:routing-geo-toggle").unwrap();
    app.wait_for_within("全部更新", Duration::from_secs(10))
        .unwrap();
    app.press("全部更新").unwrap();
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("下载应进入进度等待");
    pump(&mut app);
    pump(&mut app);
    assert_eq!(
        app.screen().count("id:routing-presets >> text:取消下载"),
        Ok(1)
    );
    assert_eq!(app.screen().enabled("AIGC"), Ok(false));
    assert!(app.screen().matches("text:/缺少 geosite:openai/").unwrap());

    release_tx.send(()).expect("放行下载");
    common::wait_enabled(&mut app, "AIGC", true, "下载完成后预设应可用");
    assert!(!app.screen().matches("text:/缺少 geosite:openai/").unwrap());
    assert!(app.screen().matches("text:尚未生效").unwrap());
    assert!(app.screen().matches("text:设置未保存").unwrap());
}

#[test]
fn geo_partial_promotion_refreshes_preset_availability_in_place() {
    let _guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-geo-partial"));
    let geo_dir = dir.0.join("geo");
    std::fs::create_dir_all(&geo_dir).expect("mkdir geo");
    std::fs::write(geo_dir.join("geosite.dat"), geo_dat(&["cn", "private"])).expect("seed site");
    std::fs::create_dir_all(geo_dir.join("geoip.dat")).expect("seed geoip dir");
    let store = Store::new(&dir.0);
    store
        .save_settings(&Settings {
            geo_asset_dir: Some(geo_dir),
            ..Settings::default()
        })
        .expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let downloader: xrz_app::geo_manager::Downloader = Arc::new(move |_, _, _, asset, dest, _| {
        std::fs::create_dir_all(dest).map_err(|error| error.to_string())?;
        std::fs::write(dest.join(format!("{asset}.part")), full_geo_dat(asset))
            .map_err(|error| error.to_string())?;
        Ok(())
    });
    xrz_app::geo_manager::set_downloader(downloader);
    let _downloader = GeoDownloaderGuard;

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("从预设添加").unwrap();
    app.press("专项代理").unwrap();
    assert_eq!(app.screen().enabled("AIGC"), Ok(false));

    app.press("id:routing-geo-toggle").unwrap();
    app.wait_for_within("全部更新", Duration::from_secs(10))
        .unwrap();
    app.press("全部更新").unwrap();
    common::wait_enabled(&mut app, "AIGC", true, "部分换入 geosite 后预设应可用");
    assert!(!app.screen().matches("text:/缺少 geosite:openai/").unwrap());
}

#[cfg(unix)]
const FAKE_EXPLAIN_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "example.com:443", "network": "tcp"},
  "premises": {
    "domain_strategy": "AsIs",
    "dns": {"mode": "no-resolve", "error": null},
    "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
  },
  "rules": [
    {"index": 0, "summary": "ip: geoip:private", "target": "direct", "matched": false,
     "evaluated": true, "first_miss_dimension": "ip", "dimensions": ["ip"]},
    {"index": 1, "summary": "domain: domain:example.com", "target": "proxy", "matched": true,
     "evaluated": true, "dimensions": ["domain"]}
  ],
  "decision": {"outbound": "proxy", "outbound_type": "vless"},
  "certainty": "assumption",
  "notes": ["sniffing 未启用：域名按目标本身评估"]
}"#;

#[cfg(unix)]
fn write_fake_kernel(dir: &Path, args_log: &Path, json: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let script = dir.join("fake-kernel.sh");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\ncat <<'JSON'\n{}\nJSON\n",
        args_log.display(),
        json
    );
    std::fs::write(&script, body).expect("写替身内核");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

#[cfg(unix)]
fn write_fake_kernel_split(
    dir: &Path,
    version_log: &Path,
    args_log: &Path,
    json: &str,
) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let script = dir.join("fake-kernel-split.sh");
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' \"$@\" > \"{}\"\n  echo 'xun 0.4.0'\n  exit 0\nfi\nprintf '%s\\n' \"$@\" > \"{}\"\ncat <<'JSON'\n{}\nJSON\n",
        version_log.display(),
        args_log.display(),
        json
    );
    std::fs::write(&script, body).expect("写替身内核");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

#[cfg(unix)]
fn block_explain(kernel: &Path) -> std::path::PathBuf {
    let pid = kernel.with_extension("pid");
    let original = std::fs::read_to_string(kernel).unwrap();
    let block = format!(
        "if [ \"$3\" = explain ]; then echo $$ > \"{}\"; exec sleep 12; fi\ncat <<",
        pid.display()
    );
    std::fs::write(kernel, original.replace("cat <<", &block)).unwrap();
    pid
}

#[cfg(unix)]
fn cancel_running_kernel(app: &mut Headless, pid_file: &Path, button: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let pid = loop {
        if let Ok(contents) = std::fs::read_to_string(pid_file)
            && let Ok(pid) = contents.trim().parse::<u32>()
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "替身内核未启动");
        pump(app);
    };
    let alive = || {
        std::process::Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(alive());
    app.press(button).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while alive() {
        assert!(Instant::now() < deadline, "{button}后替身内核仍在运行");
        pump(app);
    }
    pump(app);
}

#[cfg(unix)]
fn write_fake_kernel_capture(
    dir: &Path,
    version_log: &Path,
    args_log: &Path,
    config_log: &Path,
    json: &str,
) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let script = dir.join("fake-kernel-capture.sh");
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' \"$@\" > \"{}\"\n  echo 'xun 0.4.0'\n  exit 0\nfi\nprintf '%s\\n' \"$@\" >> \"{}\"\ncp \"$2\" \"{}\"\ncat <<'JSON'\n{}\nJSON\n",
        version_log.display(),
        args_log.display(),
        config_log.display(),
        json
    );
    std::fs::write(&script, body).expect("写替身内核");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

#[cfg(unix)]
fn write_fake_kernel_fail_then_succeed(
    dir: &Path,
    version_log: &Path,
    args_log: &Path,
    marker: &Path,
    json: &str,
) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let script = dir.join("fake-kernel-flaky.sh");
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' \"$@\" > \"{}\"\n  echo 'xun 0.4.0'\n  exit 0\nfi\nprintf '%s\\n' \"$@\" >> \"{}\"\nif [ ! -f \"{}\" ]; then\n  : > \"{}\"\n  echo 'simulated failure' >&2\n  exit 1\nfi\ncat <<'JSON'\n{}\nJSON\n",
        version_log.display(),
        args_log.display(),
        marker.display(),
        marker.display(),
        json
    );
    std::fs::write(&script, body).expect("写替身内核");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

#[test]
#[cfg(unix)]
fn editing_during_explain_invalidates_the_old_request_across_tabs() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-edit"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-edit");
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    store
        .save_settings(&Settings {
            current_node: Some(node.id),
            ..Default::default()
        })
        .unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let args = dir.0.join("args");
    let kernel = write_fake_kernel(&dir.0, &args, FAKE_EXPLAIN_JSON);
    let original = std::fs::read_to_string(&kernel).unwrap();
    std::fs::write(
        &kernel,
        original.replace(
            "cat <<",
            "if [ \"$3\" = explain ]; then sleep 2; fi\ncat <<",
        ),
    )
    .unwrap();
    guard.set_kernel(&kernel);
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("取消试算", Duration::from_secs(5))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !std::fs::read_to_string(&args).is_ok_and(|log| log.lines().any(|arg| arg == "explain")) {
        assert!(Instant::now() < deadline, "替身内核未收到首次解释请求");
        pump(&mut app);
    }
    app.press("执行 DNS 解析").unwrap();
    app.wait_for_gone("取消试算", Duration::from_millis(500))
        .unwrap();
    app.press("执行 DNS 解析").unwrap();
    app.press("规则").unwrap();
    app.press("分流试算").unwrap();
    assert_eq!(
        app.screen().input_text("id:explain-target").unwrap(),
        Some("example.com:443")
    );
    let until = Instant::now() + Duration::from_millis(2200);
    while Instant::now() < until {
        pump(&mut app);
    }
    assert!(!app.screen().matches("text:/命中规则 #2/").unwrap());
    assert!(
        !std::fs::read_to_string(&args)
            .unwrap()
            .contains("--resolve")
    );

    app.press("开始试算").unwrap();
    app.wait_for_within("取消试算", Duration::from_secs(5))
        .unwrap();
    app.press("规则").unwrap();
    app.press("label:启用规则 geoip:private").unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_gone("取消试算", Duration::from_millis(500))
        .unwrap();
    app.wait_for_within("设置未保存", Duration::from_secs(5))
        .unwrap();
    let until = Instant::now() + Duration::from_millis(2200);
    while Instant::now() < until {
        pump(&mut app);
    }
    assert!(!app.screen().matches("text:/命中规则 #2/").unwrap());
}

#[cfg(unix)]
fn fake_report_rules() -> xrz_model::RoutingPrefs {
    let mut prefs = xrz_model::RoutingPrefs::default();
    prefs
        .add_rule(
            xrz_model::RuleKind::Domain,
            "domain:example.com",
            RuleAction::Proxy,
        )
        .unwrap();
    prefs
}

#[test]
#[cfg(unix)]
fn explain_renders_assumption_and_passes_resolve_flag() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain");
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    let settings = Settings {
        current_node: Some(node.id.clone()),
        routing: fake_report_rules(),
        ..Settings::default()
    };
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel(&dir.0, &args_log, FAKE_EXPLAIN_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();

    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();

    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/含假设前提，结论仅供参考/", Duration::from_secs(10))
        .unwrap();
    app.press("匹配依据与运行对照").unwrap();
    app.wait_for_within("text:/未解析/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/未命中（IP）/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:explain-evidence", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:草稿模拟 · 非实际流量", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/允许真实 DNS 查询：否（no-resolve）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:/实际查询：否/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/取得地址：未查询/", Duration::from_secs(10))
        .unwrap();

    assert_eq!(
        Store::new(&dir.0).load_settings(),
        settings,
        "解释不应写回设置"
    );

    let logged = std::fs::read_to_string(&args_log).expect("替身内核应记录参数");
    assert!(logged.contains("explain"), "{logged}");
    assert!(logged.contains("example.com:443"), "{logged}");
    assert!(logged.contains("--network\ntcp"), "{logged}");
    assert!(logged.contains("--json"), "{logged}");
    assert!(!logged.contains("--resolve"), "{logged}");

    app.press("执行 DNS 解析").unwrap();
    app.press("开始试算").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if std::fs::read_to_string(&args_log).is_ok_and(|text| text.contains("--resolve")) {
            break;
        }
        assert!(Instant::now() < deadline, "重跑后应传 --resolve");
        pump(&mut app);
    }
}

#[cfg(unix)]
const FAKE_EMPTY_RULES_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "example.com:443", "network": "tcp"},
  "premises": {
    "domain_strategy": "AsIs",
    "dns": {"mode": "no-resolve", "error": null},
    "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
  },
  "rules": [],
  "decision": {"outbound": "proxy", "outbound_type": "vless"},
  "certainty": "definitive",
  "notes": []
}"#;

#[test]
#[cfg(unix)]
fn explain_shows_default_route_when_no_rule_matches() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-empty"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-empty");
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    store
        .save_settings(&Settings {
            current_node: Some(node.id.clone()),
            ..Settings::default()
        })
        .expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel(&dir.0, &args_log, FAKE_EMPTY_RULES_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();

    app.wait_for_within("text:/走缺省出站（代理）/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/当前草稿没有启用的规则/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:explain-certainty", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("含假设前提"),
        Ok(0),
        "definitive 不应出现假设黄字"
    );
}

#[test]
#[cfg(unix)]
fn keyboard_submission_tabs_through_results_and_returns_from_report_menu() {
    let guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("routing-keyboard", &["回环"]);
    let dir = TempDir(dir);
    let kernel = write_fake_kernel(&dir.0, &dir.0.join("args"), FAKE_EMPTY_RULES_JSON);
    guard.set_kernel(&kernel);
    let mut app = common::desktop_app();
    let wait = Duration::from_secs(5);
    app.wait_for_within("编辑规则…", wait).unwrap();
    app.press("编辑规则…").unwrap();
    app.wait_for_within("分流试算", wait).unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", wait).unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press_key("enter").unwrap();
    app.wait_for_within("id:explain-path", wait).unwrap();
    pump(&mut app);
    let result_style = |app: &Headless| {
        app.screen()
            .view_style("id:routing-result")
            .unwrap()
            .unwrap()
    };
    let focused = result_style(&app);
    assert_eq!(focused.border_widths, [nsh_core::Points(0.0); 4]);
    assert!(focused.background_color.is_some());
    for key in ["tab", "tab", "tab", "enter"] {
        app.press_key(key).unwrap();
    }
    app.wait_for_within("复制 JSON", wait).unwrap();
    assert_ne!(
        focused.background_color,
        result_style(&app).background_color
    );
    app.press_key("escape").unwrap();
    app.wait_for_gone("复制 JSON", wait).unwrap();
    app.press_key("down").unwrap();
    app.wait_for_within("复制 JSON", wait).unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("复制 JSON", wait).unwrap();
    assert_eq!(app.screen().count("id:explain-path"), Ok(1));
}

#[test]
fn local_target_errors_describe_the_field_until_edited() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let mut settings = Settings::default();
    settings
        .dns
        .add_server("udp://127.0.0.1:53", Vec::new(), false)?;
    let _dir = preset("routing-local-target-errors", settings);
    let mut app = start_app();
    let wait = Duration::from_secs(5);
    app.wait_for_within("从预设添加", wait)?;
    for (tab, field, start, empty, invalid, valid) in [
        (
            "分流试算",
            "id:explain-target",
            "开始试算",
            "请输入目标",
            "目标格式无效",
            "example.com:443",
        ),
        (
            "解析测试",
            "id:dns-diag-target",
            "开始测试",
            "请输入域名后再诊断",
            "请输入域名（不带协议",
            "example.com",
        ),
    ] {
        app.press(tab)?;
        app.wait_for_within(field, wait)?;
        if tab == "分流试算" {
            app.press("更多条件")?;
        }
        for (value, message) in [("", empty), ("bad/", invalid)] {
            if value.is_empty() {
                app.press(start)?;
            } else {
                app.press_key("enter")?;
            }
            let selector = format!("text:/{message}/");
            app.wait_for_within(&selector, wait)?;
            let screen = app.screen();
            assert_eq!(screen.input_text(field)?, Some(value));
            assert!(screen.accessibility_state(field)?.invalid);
            assert!(screen.accessibility_described_by(field)?.is_some());
            assert!(
                screen
                    .accessibility_description(field)?
                    .is_some_and(|text| text.starts_with(message))
            );
            assert_eq!(screen.count(&selector)?, 1);
            assert_eq!(screen.count("重试")?, 1);
            assert_eq!(screen.count("查看日志")?, 1);
            let input = screen.layout(field)?.unwrap().bounds;
            let error = screen.layout(&selector)?.unwrap().bounds;
            assert!(error.top() >= input.bottom() && error.top().0 - input.bottom().0 < 16.0);
            if value.is_empty() {
                app.type_text(field, "bad/")?;
            } else {
                app.clear(field)?;
                app.type_text(field, valid)?;
                assert_eq!(app.screen().input_text(field)?, Some(valid));
            }
            app.wait_for_gone(&selector, wait)?;
            assert!(!app.screen().accessibility_state(field)?.invalid);
            assert!(app.screen().accessibility_described_by(field)?.is_none());
            assert!(app.screen().accessibility_description(field)?.is_none());
        }
    }
    Ok(())
}

#[test]
fn explain_without_node_offers_node_page() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("routing-explain-no-node", Settings::default());
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();

    app.press("开始试算").unwrap();
    app.wait_for_within("text:/请输入目标/", Duration::from_secs(10))
        .unwrap();

    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/尚未选择节点/", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("去控制台选节点"), Ok(1));
}

#[test]
#[cfg(unix)]
fn explain_invalid_target_does_not_spawn_kernel() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-invalid"));
    Store::new(&dir.0)
        .save_settings(&Settings::default())
        .unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("explain-version.txt");
    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel_split(&dir.0, &version_log, &args_log, FAKE_EXPLAIN_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:explain-target", "example.com").unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/目标格式无效/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/查看日志/", Duration::from_secs(10))
        .unwrap();
    pump(&mut app);
    pump(&mut app);
    assert!(!args_log.exists(), "非法目标不得启动内核子进程");
}

#[test]
#[cfg(unix)]
fn explain_cancel_reports_cancelled_and_keeps_retry_paths() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-cancel"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-cancel");
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    store
        .save_settings(&Settings {
            current_node: Some(node.id),
            ..Default::default()
        })
        .unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("explain-version.txt");
    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel_split(&dir.0, &version_log, &args_log, FAKE_EXPLAIN_JSON);
    let pid = block_explain(&kernel);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("取消试算", Duration::from_secs(5))
        .unwrap();
    cancel_running_kernel(&mut app, &pid, "取消试算");
    app.wait_for_within("text:/已取消本次解释/", Duration::from_secs(5))
        .unwrap();
    app.wait_for_gone("取消试算", Duration::from_millis(500))
        .unwrap();
    app.wait_for_within("text:/已发出的 DNS 查询无法撤回/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("重试"), Ok(1));
    assert_eq!(app.screen().count("查看日志"), Ok(1));
}

#[test]
#[cfg(unix)]
fn explain_failure_retries_and_keeps_logs_entry() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-retry"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-retry");
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    store
        .save_settings(&Settings {
            current_node: Some(node.id),
            routing: fake_report_rules(),
            ..Default::default()
        })
        .unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("explain-version.txt");
    let args_log = dir.0.join("explain-args.txt");
    let marker = dir.0.join("explain-failed-once");
    let kernel = write_fake_kernel_fail_then_succeed(
        &dir.0,
        &version_log,
        &args_log,
        &marker,
        FAKE_EXPLAIN_JSON,
    );
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/simulated failure/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("重试", Duration::from_secs(5)).unwrap();
    app.wait_for_within("查看日志", Duration::from_secs(5))
        .unwrap();
    app.press("重试").unwrap();
    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:explain-evidence", Duration::from_secs(10))
        .unwrap();
}

#[cfg(unix)]
const FAKE_EXPLAIN_DIRECT_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "example.com:443", "network": "tcp"},
  "premises": {
    "domain_strategy": "IPOnDemand",
    "dns": {"mode": "resolve", "resolved": ["192.0.2.10"], "error": null},
    "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
  },
  "rules": [],
  "decision": {"outbound": "direct", "outbound_type": "freedom"},
  "certainty": "definitive",
  "notes": []
}"#;

#[test]
#[cfg(unix)]
fn explain_uses_actual_default_outbound_domain_strategy_and_snapshot_facts() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-facts"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-facts");
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    let mut dns = DnsPrefs {
        disable_cache: true,
        ..Default::default()
    };
    dns.add_host("local.test", vec!["192.0.2.10".to_owned()])
        .unwrap();
    let mut settings = Settings {
        current_node: Some(node.id),
        dns,
        ..Default::default()
    };
    settings.routing.domain_strategy = xrz_model::DomainStrategy::IpOnDemand;
    settings.routing.default_outbound = xrz_model::DefaultOutbound::Direct;
    store.save_settings(&settings).unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("explain-version.txt");
    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel_split(&dir.0, &version_log, &args_log, FAKE_EXPLAIN_DIRECT_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/走缺省出站（直连）/", Duration::from_secs(10))
        .unwrap();
    let tag = "text:出站 tag direct · 类型 freedom";
    assert_eq!(app.screen().count(tag), Ok(0));
    assert_eq!(app.screen().count("id:explain-snapshot"), Ok(0));
    app.press("匹配依据与运行对照").unwrap();
    app.wait_for_within(tag, Duration::from_secs(5)).unwrap();
    app.wait_for_within(
        "text:/当前草稿没有启用的规则：全部流量走缺省出站（直连）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "text:/需要匹配 IP 规则时立即解析域名/",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        app.screen()
            .count("text:/domainStrategy 固定 AsIs/")
            .unwrap(),
        0
    );
    app.wait_for_within("id:explain-snapshot", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/按需解析（IPOnDemand）/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/缺省直连/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/Hosts 1 条 · 缓存已禁用/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/无运行事实可对照/", Duration::from_secs(10))
        .unwrap();
}

#[cfg(unix)]
const FAKE_EXPLAIN_GLOBAL_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "example.com:443", "network": "tcp"},
  "premises": {
    "domain_strategy": "AsIs",
    "dns": {"mode": "no-resolve", "error": null},
    "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
  },
  "rules": [],
  "decision": {"outbound": "proxy", "outbound_type": "vless"},
  "certainty": "definitive",
  "notes": []
}"#;

#[cfg(unix)]
const FAKE_EXPLAIN_DIRECT_MODE_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "example.com:443", "network": "tcp"},
  "premises": {
    "domain_strategy": "AsIs",
    "dns": {"mode": "no-resolve", "error": null},
    "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
  },
  "rules": [
    {"index": 0, "summary": "port: 1-65535", "target": "direct", "matched": true,
     "evaluated": true, "dimensions": ["port"]}
  ],
  "decision": {"outbound": "direct", "outbound_type": "freedom"},
  "certainty": "definitive",
  "notes": []
}"#;

#[test]
#[cfg(unix)]
fn explain_global_mode_uses_actual_strategy_and_does_not_claim_rules_disabled() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-global"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-global");
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    let mut settings = Settings {
        current_node: Some(node.id),
        ..Default::default()
    };
    settings.routing.mode = xrz_model::RoutingMode::Global;
    settings.routing.domain_strategy = xrz_model::DomainStrategy::IpOnDemand;
    settings.routing.default_outbound = xrz_model::DefaultOutbound::Direct;
    store.save_settings(&settings).unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("explain-version.txt");
    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel_split(&dir.0, &version_log, &args_log, FAKE_EXPLAIN_GLOBAL_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within(
        "text:/全局代理档位：走缺省出站（代理）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.press("匹配依据与运行对照").unwrap();
    app.wait_for_within(
        "text:/全局代理档位不采用规则表：全部流量走缺省出站（代理）。/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "text:/全局代理（不采用规则档规则） · AsIs（不解析域名） · 缺省代理/",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        app.screen().count("text:/当前草稿没有启用的规则/").unwrap(),
        0
    );
}

#[test]
#[cfg(unix)]
fn explain_direct_mode_marks_builtin_rule_without_user_number() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-direct-mode"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-direct-mode");
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    let mut settings = Settings {
        current_node: Some(node.id),
        ..Default::default()
    };
    settings.routing.mode = xrz_model::RoutingMode::Direct;
    settings.routing.domain_strategy = xrz_model::DomainStrategy::IpOnDemand;
    settings.routing.default_outbound = xrz_model::DefaultOutbound::Proxy;
    store.save_settings(&settings).unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("explain-version.txt");
    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel_split(
        &dir.0,
        &version_log,
        &args_log,
        FAKE_EXPLAIN_DIRECT_MODE_JSON,
    );
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/直连档位内置规则 → 直连/", Duration::from_secs(10))
        .unwrap();
    app.press("匹配依据与运行对照").unwrap();
    app.wait_for_within(
        "text:/直连档位使用内置全端口直连规则/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "text:/直连（内置全部流量直连，不采用规则档规则） · AsIs（不解析域名） · 缺省直连/",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(app.screen().count("text:/命中规则 #1/").unwrap(), 0);
}

#[test]
#[cfg(unix)]
fn explain_failure_view_logs_opens_diagnostics_section() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-logs"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-logs");
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    store
        .save_settings(&Settings {
            current_node: Some(node.id),
            ..Default::default()
        })
        .unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("explain-version.txt");
    let args_log = dir.0.join("explain-args.txt");
    let marker = dir.0.join("explain-logs-failed-once");
    let kernel = write_fake_kernel_fail_then_succeed(
        &dir.0,
        &version_log,
        &args_log,
        &marker,
        FAKE_EXPLAIN_JSON,
    );
    guard.set_kernel(&kernel);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("id:console-menu", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-menu").unwrap();
    app.wait_for_within("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    app.press("role:menuitem[设置…]").unwrap();
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:settings-nav-item-routing", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-nav-item-routing").unwrap();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/simulated failure/", Duration::from_secs(10))
        .unwrap();
    app.press("查看日志").unwrap();
    app.wait_for_within("id:log-search", Duration::from_secs(10))
        .unwrap();
}

#[cfg(unix)]
const FAKE_EXPLAIN_SNIFF_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "example.com:443", "network": "tcp", "protocol": "tls"},
  "premises": {
    "domain_strategy": "AsIs",
    "dns": {"mode": "no-resolve", "error": null},
    "sniffing": {
      "enabled": true,
      "dest_override": ["http", "tls"],
      "route_only": true,
      "assumed_protocol": "tls",
      "assumed_no_hit": false
    }
  },
  "rules": [
    {"index": 0, "summary": "ip: geoip:private", "target": "direct", "matched": false,
     "evaluated": true, "first_miss_dimension": "ip", "dimensions": ["ip"]},
    {"index": 1, "summary": "protocol: tls", "target": "proxy", "matched": true,
     "evaluated": true, "dimensions": ["protocol"]}
  ],
  "decision": {"outbound": "proxy", "outbound_type": "vless"},
  "certainty": "assumption",
  "notes": []
}"#;

#[cfg(unix)]
const FAKE_EXPLAIN_FIXED_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "example.com:443", "network": "tcp"},
  "premises": {
    "domain_strategy": "AsIs",
    "dns": {"mode": "no-resolve", "error": null},
    "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
  },
  "rules": [
    {"index": 0, "summary": "ip: geoip:private", "target": "direct", "matched": false,
     "evaluated": true, "first_miss_dimension": "ip", "dimensions": ["ip"]},
    {"index": 1, "summary": "domain: domain:example.com", "target": "fixed-1", "matched": true,
     "evaluated": true, "dimensions": ["domain"]}
  ],
  "decision": {"outbound": "fixed-1", "outbound_type": "vless"},
  "certainty": "definitive",
  "notes": []
}"#;

#[cfg(unix)]
fn press_row_menu_settled(app: &mut Headless, target: &str) {
    let mut last = None;
    let mut stable = 0;
    for _ in 0..40 {
        let id = app.screen().press_target(target).ok().flatten();
        if id.is_some() && id == last {
            stable += 1;
            if stable >= 3 {
                break;
            }
        } else {
            stable = 0;
        }
        last = id;
        let _ = app.wait(Duration::from_millis(8));
    }
    let mut last_error = String::new();
    for _ in 0..50 {
        match app.press(target) {
            Ok(()) => return,
            Err(error) => last_error = error,
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("菜单触发器始终不可按（{target}）：{last_error}");
}

#[test]
#[cfg(unix)]
fn explain_protocol_replay_only_under_rules_sniffing_tcp_and_passes_protocol() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-protocol"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-protocol");
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    let mut settings = Settings {
        current_node: Some(node.id.clone()),
        ..Settings::default()
    };
    settings.routing = fake_report_rules();
    settings.routing.sniffing = true;
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel(&dir.0, &args_log, FAKE_EXPLAIN_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("label:嗅探协议：不假设", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/协议假设 · 不是实测/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/不记录载荷、不改写拨号目标/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/不是实测/", Duration::from_secs(10))
        .unwrap();

    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(10))
        .unwrap();
    let logged = std::fs::read_to_string(&args_log).expect("读取解释参数");
    assert!(logged.contains("--network\ntcp"), "{logged}");
    assert!(
        !logged.contains("--protocol"),
        "不假设时不应传 --protocol：{logged}"
    );

    app.press("label:嗅探协议：HTTP").unwrap();
    app.wait_for_gone("text:/命中规则 #2/", Duration::from_millis(500))
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(10))
        .unwrap();
    let logged = std::fs::read_to_string(&args_log).expect("读取解释参数");
    assert!(logged.contains("--protocol\nhttp"), "{logged}");

    app.press("label:嗅探协议：TLS").unwrap();
    app.wait_for_gone("text:/命中规则 #2/", Duration::from_millis(500))
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(10))
        .unwrap();
    let logged = std::fs::read_to_string(&args_log).expect("读取解释参数");
    assert!(logged.contains("--protocol\ntls"), "{logged}");

    app.press("label:模拟网络：UDP").unwrap();
    app.wait_for_gone("label:嗅探协议：TLS", Duration::from_millis(500))
        .unwrap();
    app.wait_for_gone("text:/命中规则 #2/", Duration::from_millis(500))
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(10))
        .unwrap();
    let logged = std::fs::read_to_string(&args_log).expect("读取解释参数");
    assert!(logged.contains("--network\nudp"), "{logged}");
    assert!(
        !logged.contains("--protocol"),
        "UDP 不得传 --protocol：{logged}"
    );
}

#[test]
#[cfg(unix)]
fn explain_hides_protocol_replay_when_sniffing_is_off() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-no-sniff"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-no-sniff");
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    store
        .save_settings(&Settings {
            current_node: Some(node.id.clone()),
            ..Settings::default()
        })
        .expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel(&dir.0, &args_log, FAKE_EXPLAIN_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("label:嗅探协议：不假设").unwrap(),
        0,
        "嗅探关闭时不应显示嗅探协议假设"
    );
    assert!(!app.screen().matches("text:/协议假设 · 不是实测/").unwrap());
}

#[test]
#[cfg(unix)]
fn explain_renders_sniffing_assumption_boundary_not_measured() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-sniff"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "explain-sniff");
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    let mut settings = Settings {
        current_node: Some(node.id.clone()),
        ..Settings::default()
    };
    settings.routing = fake_report_rules();
    settings.routing.sniffing = true;
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel(&dir.0, &args_log, FAKE_EXPLAIN_SNIFF_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();

    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(10))
        .unwrap();
    app.press("匹配依据与运行对照").unwrap();
    app.wait_for_within(
        "text:/destOverride: http, tls；routeOnly: true/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "text:/假设协议：tls（模拟嗅探结果，不是实测）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "text:/嗅探仅读取连接初始协议元数据，不记录载荷、不改写拨号目标/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:/不是实测结果/", Duration::from_secs(10))
        .unwrap();
}

#[test]
#[cfg(unix)]
fn explain_renders_fixed_outbound_node_name_without_leaking_secrets() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-fixed"));
    let store = Store::new(&dir.0);
    let current = common::unreachable_reality_node("东京", "fixed-current");
    let mut fixed = common::unreachable_reality_node("柏林", "fixed-target");
    fixed.address = "198.51.100.42".to_owned();
    fixed.uuid = "11111111-2222-3333-4444-555555555555".to_owned();
    store
        .save_nodes(&[current.clone(), fixed.clone()])
        .expect("保存节点");
    let mut settings = Settings {
        current_node: Some(current.id.clone()),
        ..Settings::default()
    };
    let rule_id = settings
        .routing
        .add_rule(
            xrz_model::RuleKind::Domain,
            "domain:example.com",
            RuleAction::Proxy,
        )
        .expect("添加规则");
    settings
        .routing
        .rules
        .iter_mut()
        .find(|rule| rule.id == rule_id)
        .expect("找到规则")
        .fixed_node_id = Some(fixed.id.clone());
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel(&dir.0, &args_log, FAKE_EXPLAIN_FIXED_JSON);
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();

    app.wait_for_within("text:/命中规则 #2 → 柏林/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/固定出口：柏林 · 出站 tag fixed-1 · 类型 vless/",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        app.screen().count("text:/命中规则 #2 → 东京/").unwrap(),
        0,
        "固定出口不应显示当前节点名称"
    );
    assert_eq!(
        app.screen().count("text:/198\\.51\\.100\\.42/").unwrap(),
        0,
        "固定出口名称不得泄露地址"
    );
    assert_eq!(
        app.screen()
            .count("text:/11111111-2222-3333-4444-555555555555/")
            .unwrap(),
        0,
        "固定出口名称不得泄露 UUID"
    );
}

#[test]
#[cfg(unix)]
fn explain_result_invalidates_when_node_library_changes() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-explain-node-change"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "0");
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    store
        .save_settings(&Settings {
            current_node: Some(node.id.clone()),
            console_view: xrz_model::ConsoleView::Advanced,
            routing: fake_report_rules(),
            ..Settings::default()
        })
        .expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("explain-version.txt");
    let args_log = dir.0.join("explain-args.txt");
    let kernel = write_fake_kernel_split(&dir.0, &version_log, &args_log, FAKE_EXPLAIN_JSON);
    guard.set_kernel(&kernel);

    let mut app = common::desktop_app();
    app.wait_for_within("id:console-menu", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-menu").unwrap();
    app.wait_for_within("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    app.press("role:menuitem[设置…]").unwrap();
    app.wait_for_within("id:settings-nav-item-routing", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-nav-item-routing").unwrap();
    app.wait_for_within("分流试算", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(10))
        .unwrap();

    app.press_window_close("settings").expect("关闭设置窗口");
    app.wait_for_gone("id:settings-nav-item-routing", Duration::from_secs(5))
        .unwrap();
    app.wait_for_within("id:row-menu-node-0", Duration::from_secs(10))
        .unwrap();
    press_row_menu_settled(&mut app, "id:row-menu-node-0");
    app.wait_for_within("text:编辑…", Duration::from_secs(5))
        .unwrap();
    app.press("编辑…").unwrap();
    app.wait_for_within("text:编辑节点", Duration::from_secs(10))
        .unwrap();
    app.clear("id:m-name").unwrap();
    app.type_text("id:m-name", "东京改").unwrap();
    app.press("text:保存").unwrap();
    app.wait_for_within("text:/已保存 东京改/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_gone("text:编辑节点", Duration::from_secs(10))
        .unwrap();

    app.press("id:console-menu").unwrap();
    app.wait_for_within("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    app.press("role:menuitem[设置…]").unwrap();
    app.wait_for_within("id:settings-nav-item-routing", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-nav-item-routing").unwrap();
    app.wait_for_within("分流试算", Duration::from_secs(10))
        .unwrap();
    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("role:button[开始试算]", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:explain-target").unwrap(),
        Some("example.com:443"),
        "草稿目标应保留"
    );
    assert!(
        !app.screen().matches("text:/命中规则 #2/").unwrap(),
        "节点库变化后旧解释结果应失效"
    );
}

#[test]
fn rule_save_restart_then_explain_matches() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };
    guard.set_kernel(&kernel);

    let dir = TempDir(common::temp_data_dir("routing-e2e"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "e2e");
    let ports = common::free_ports(3);
    let settings = Settings {
        socks_port: ports[0],
        http_port: ports[1],
        api_port: ports[2],
        current_node: Some(node.id.clone()),
        auto_connect: true,
        ..Settings::default()
    };
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    wait_port(ports[0], "自动连接后 SOCKS 端口应可连");

    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("添加规则").unwrap();
    app.wait_for_within("匹配目标", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:rule-pattern", "domain:example.com")
        .unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:domain:example.com", Duration::from_secs(10))
        .unwrap();
    app.press("保存并重启内核").unwrap();
    app.wait_for_within(
        "text:/内核设置已生效.*分流规则 2 条/",
        Duration::from_secs(20),
    )
    .unwrap();
    app.wait_for_within("text:分流规则已保存", Duration::from_secs(5))
        .unwrap();
    app.press("label:查看运行对照").unwrap();
    app.wait_for_within("id:routing-running-fact", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/当前内核规则：2 条/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/已生效 · 启动配置一致/", Duration::from_secs(10))
        .unwrap();
    app.press("DNS").unwrap();
    app.press("高级设置与运行对照").unwrap();
    app.wait_for_within("id:dns-kernel-fact", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/当前内核 DNS 配置：使用系统解析/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:/当前草稿 DNS：使用系统解析/", Duration::from_secs(10))
        .unwrap();

    app.press("分流试算").unwrap();
    app.wait_for_within("id:explain-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:explain-target", "example.com:443")
        .unwrap();
    app.press("开始试算").unwrap();
    app.wait_for_within("text:/命中规则 #2 → 代理/", Duration::from_secs(20))
        .unwrap();
    app.wait_for_within("text:/确定/", Duration::from_secs(10))
        .unwrap();
}

#[test]
fn running_snapshot_facts_show_hosts_cache_default_outbound_and_domain_strategy() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };
    guard.set_kernel(&kernel);

    let dir = TempDir(common::temp_data_dir("routing-snapshot"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "snapshot");
    let ports = common::free_ports(3);
    let mut dns = xrz_model::DnsPrefs {
        disable_cache: true,
        ..Default::default()
    };
    dns.add_server("udp://1.1.1.1:53", Vec::new(), false)
        .expect("server");
    dns.add_host("local.test", vec!["192.0.2.10".to_owned()])
        .expect("host");
    let mut settings = Settings {
        socks_port: ports[0],
        http_port: ports[1],
        api_port: ports[2],
        current_node: Some(node.id.clone()),
        auto_connect: true,
        dns,
        ..Default::default()
    };
    settings.routing.domain_strategy = xrz_model::DomainStrategy::IpOnDemand;
    settings.routing.default_outbound = xrz_model::DefaultOutbound::Direct;
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let mut app = start_app();
    wait_port(ports[0], "自动连接后 SOCKS 端口应可连");
    app.press("label:查看运行对照").unwrap();
    app.wait_for_within(
        "text:/当前内核规则：1 条 · 缺省走直连/",
        Duration::from_secs(20),
    )
    .unwrap();
    app.press("DNS").unwrap();
    let difference = "草稿与运行中的 DNS 配置不同";
    assert_eq!(app.screen().count(difference), Ok(0));
    app.press("label:DNS 缓存：内核默认").unwrap();
    app.wait_for_within(difference, Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("id:dns-kernel-fact"), Ok(0));
    app.press("放弃更改").unwrap();
    app.wait_for_gone(difference, Duration::from_secs(5))
        .unwrap();
    app.press("高级设置与运行对照").unwrap();
    app.wait_for_within("id:dns-kernel-fact", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/当前内核 DNS 配置：1 台 · 默认 · Hosts 1 条 · 缓存已禁用/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.press("解析测试").unwrap();
    assert_eq!(app.screen().count("暂无运行快照"), Ok(0));
    assert_eq!(app.screen().count("id:dns-diag-running-fact"), Ok(0));
    app.press("role:button[查看配置对照]").unwrap();
    app.wait_for_within("id:dns-diag-running-fact", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "id:dns-diag-running-fact >> text:/启动快照：当前内核 DNS 配置：1 台 · 默认 · Hosts 1 条 · 缓存已禁用/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "id:dns-diag-running-fact >> text:/当前内核规则与策略：1 条规则 · IPOnDemand（按需解析） · 缺省走直连/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.press("role:button[收起配置对照]").unwrap();
    app.wait_for_gone("id:dns-diag-running-fact", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn rejected_rule_keeps_draft_and_reports_reason() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };
    guard.set_kernel(&kernel);

    let dir = TempDir(common::temp_data_dir("routing-reject"));
    let store = Store::new(&dir.0);
    let node = common::unreachable_reality_node("东京", "reject");
    let ports = common::free_ports(3);
    let settings = Settings {
        socks_port: ports[0],
        http_port: ports[1],
        api_port: ports[2],
        current_node: Some(node.id.clone()),
        auto_connect: true,
        ..Settings::default()
    };
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("保存节点");
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    wait_port(ports[0], "自动连接后 SOCKS 端口应可连");
    app.wait_for_within("保存并重启内核", Duration::from_secs(10))
        .unwrap();
    let pidfile = dir.0.join(xrz_core::PIDFILE_NAME);
    let before = std::fs::read(&pidfile).unwrap();
    let live_config = std::fs::read(dir.0.join("config.json")).unwrap();

    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("添加规则").unwrap();
    app.wait_for_within("匹配目标", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:rule-pattern", "geosite:definitely-not-a-tag")
        .unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:geosite:definitely-not-a-tag", Duration::from_secs(10))
        .unwrap();
    app.press("保存并重启内核").unwrap();

    app.wait_for_within("text:/内核设置未生效/", Duration::from_secs(20))
        .unwrap();
    app.wait_for_within("text:/definitely-not-a-tag/", Duration::from_secs(20))
        .unwrap();
    assert!(!app.screen().matches("text:分流规则已保存").unwrap());
    app.wait_for_within("text:geosite:definitely-not-a-tag", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("设置未保存", Duration::from_secs(10))
        .unwrap();
    assert_eq!(std::fs::read(pidfile).unwrap(), before);
    assert_eq!(
        std::fs::read(dir.0.join("config.json")).unwrap(),
        live_config
    );
    std::net::TcpStream::connect(("127.0.0.1", ports[0])).expect("校验拒绝后旧内核仍监听");
    let saved = Store::new(&dir.0).load_settings();
    assert!(
        !saved
            .routing
            .rules
            .iter()
            .any(|rule| rule.pattern.contains("definitely-not-a-tag")),
        "失败后落盘不应保留被拒绝的规则：{saved:?}"
    );
}

#[cfg(unix)]
const FAKE_DNS_DIAG_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "example.com:53", "network": "udp"},
  "premises": {
    "domain_strategy": "IPOnDemand",
    "dns": {"mode": "resolve", "resolved": ["192.0.2.10", "2001:db8::10"], "error": null},
    "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
  },
  "rules": [],
  "decision": {"outbound": "direct", "outbound_type": "freedom"},
  "certainty": "definitive",
  "notes": []
}"#;

#[cfg(unix)]
const FAKE_DNS_HOSTS_JSON: &str = r#"{
  "input": {"inbound": "socks-in", "to": "local.test:53", "network": "udp"},
  "premises": {
    "domain_strategy": "IPOnDemand",
    "dns": {"mode": "resolve", "resolved": ["192.0.2.10"], "error": null},
    "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
  },
  "rules": [],
  "decision": {"outbound": "direct", "outbound_type": "freedom"},
  "certainty": "definitive",
  "notes": []
}"#;

#[test]
fn dns_plan_shows_priority_separately_from_server_number() {
    let _guard = EnvGuard::acquire();
    let mut settings = Settings::default();
    settings
        .dns
        .add_server("udp://192.0.2.1:53", vec![], false)
        .unwrap();
    settings
        .dns
        .add_server(
            "udp://192.0.2.2:53",
            vec!["full:example.test".into()],
            false,
        )
        .unwrap();
    let _dir = preset("dns-plan-order", settings);
    let mut app = start_app();
    let wait = Duration::from_secs(10);
    app.wait_for_within("解析测试", wait).unwrap();
    app.press("解析测试").unwrap();
    for (domain, first, second, reason) in [
        ("example.test", 2, 1, "域名匹配"),
        ("other.test", 1, 2, "回落"),
    ] {
        app.clear("id:dns-diag-target").unwrap();
        app.type_text("id:dns-diag-target", domain).unwrap();
        if first == 2 {
            assert_eq!(app.screen().count("id:dns-plan-row"), Ok(0));
            app.press("预计解析顺序").unwrap();
        }
        app.wait_for_within(&format!("完整草稿预计解析顺序 · {domain}"), wait)
            .unwrap();
        assert_eq!(app.screen().count("id:dns-plan-row"), Ok(2), "{domain}");
        for (position, (index, why)) in [(first, reason), (second, "回落")].into_iter().enumerate()
        {
            let row = app
                .screen()
                .accessibility(Some(&format!("id:dns-plan-row >> nth={position}")))
                .unwrap()
                .unwrap()
                .name;
            let prefix = format!("{:02} #{index} udp://192.0.2.{index}:53 ", position + 1);
            assert!(
                row.starts_with(&prefix) && row.ends_with(why),
                "{domain}: {row}"
            );
        }
    }
}

#[test]
#[cfg(unix)]
fn dns_diagnostic_plans_draft_and_queries_only_when_explicit() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-dns-diag"));
    let geo_dir = dir.0.join("geo");
    std::fs::create_dir_all(&geo_dir).unwrap();
    let mut dns = DnsPrefs {
        query_strategy: QueryStrategy::UseIpv4,
        disable_cache: true,
        ..Default::default()
    };
    dns.add_server("udp://1.1.1.1:53", vec!["example.com".to_owned()], false)
        .expect("server 1");
    dns.add_server("tcp://[2001:db8::1]:53", Vec::new(), false)
        .expect("server 2");
    dns.add_host("local.test", vec!["192.0.2.10".to_owned()])
        .expect("host");
    let settings = Settings {
        dns,
        geo_asset_dir: Some(geo_dir.clone()),
        ..Default::default()
    };
    Store::new(&dir.0)
        .save_settings(&settings)
        .expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };

    let version_log = dir.0.join("dns-diag-version.txt");
    let args_log = dir.0.join("dns-diag-args.txt");
    let config_log = dir.0.join("dns-diag-config.json");
    let kernel = write_fake_kernel_capture(
        &dir.0,
        &version_log,
        &args_log,
        &config_log,
        FAKE_DNS_DIAG_JSON,
    );
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("解析测试").unwrap();
    app.wait_for_within("id:dns-diag-target", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:dns-diag-server", Duration::from_secs(10))
        .unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("label:目标域名", timeout).unwrap();
    app.wait_for_within("label:下次测试范围", timeout).unwrap();
    app.wait_for_within("text:真实 DNS 查询 · 回车也会执行", timeout)
        .unwrap();
    assert_eq!(app.screen().count("暂无运行快照"), Ok(0));
    assert_eq!(app.screen().count("id:dns-diag-running-fact"), Ok(0));
    assert_eq!(app.screen().count("text:/完整草稿预计解析顺序/"), Ok(0));
    app.press("role:button[查看配置对照]").unwrap();
    app.wait_for_within("text:/Hosts 1 条/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/缓存已禁用/", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:dns-diag-target", "example.com").unwrap();
    app.press("role:button[收起配置对照]").unwrap();
    app.press("预计解析顺序").unwrap();
    app.wait_for_within("完整草稿预计解析顺序 · example.com", timeout)
        .unwrap();
    app.wait_for_within("本地预览 · 不查询 · 与所选范围无关", timeout)
        .unwrap();
    app.wait_for_within("Hosts 优先，命中不代表访问了上游服务器。", timeout)
        .unwrap();
    app.wait_for_within(
        "id:dns-diag-server >> text:全部服务器（2 台）",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(app.screen().count("id:dns-diag-scope-preview"), Ok(0));
    app.wait_for_within("text:/域名匹配/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/回落/", Duration::from_secs(10))
        .unwrap();
    app.press("role:button[查看配置对照]").unwrap();
    app.wait_for_within(
        "id:dns-diag-running-fact >> text:/当前草稿 DNS：2 台 · 仅 IPv4 · Hosts 1 条 · 缓存已禁用/",
        timeout,
    )
    .unwrap();
    app.wait_for_within("无运行快照可对照", timeout).unwrap();
    app.wait_for_within(
        "text:/诊断不使用节点或用户分流规则，运行快照仅供对照/",
        timeout,
    )
    .unwrap();
    app.press("role:button[收起配置对照]").unwrap();
    app.wait_for_gone("id:dns-diag-running-fact", timeout)
        .unwrap();
    assert_eq!(app.screen().count("暂无运行快照"), Ok(0));
    let version_deadline = Instant::now() + Duration::from_secs(5);
    while !version_log.exists() {
        assert!(
            Instant::now() < version_deadline,
            "启动应探查内核 --version"
        );
        pump(&mut app);
    }
    let version = std::fs::read_to_string(&version_log).expect("读取启动版本探测日志");
    assert!(version.contains("--version"), "{version}");
    assert!(
        !args_log.exists(),
        "输入目标、预览和切换配置对照不得运行 route explain"
    );
    assert!(!config_log.exists(), "主动诊断前不得写入诊断配置");

    app.press("开始测试").unwrap();
    app.wait_for_within("id:dns-diag-evidence", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("独立内核报告，不代表实际流量分流。", timeout)
        .unwrap();
    app.wait_for_within("id:dns-diag-evidence >> text:复制脱敏摘要", timeout)
        .unwrap();
    app.press("label:更多脱敏报告操作").unwrap();
    app.wait_for_within("复制给 AI", timeout).unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("复制给 AI", timeout).unwrap();
    app.wait_for_within("上次诊断：example.com", timeout)
        .unwrap();
    app.wait_for_within("配置范围：全部服务器（2 台）", timeout)
        .unwrap();
    app.wait_for_within("text:/Hosts 匹配：否/", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("id:dns-diag-report-details"), Ok(0));
    app.wait_for_within("text:/实际查询：是/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/取得地址：2 个（IPv4 1 · IPv6 1）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:/不符合策略的 IPv6/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/可用性：已返回地址（连通性未验证）/",
        Duration::from_secs(10),
    )
    .unwrap();

    let captured: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config_log).expect("诊断临时配置应被捕获"))
            .expect("诊断配置应为 JSON");
    assert_eq!(captured["inbounds"][0]["tag"], "socks-in");
    assert_eq!(captured["inbounds"][0]["protocol"], "socks");
    assert_eq!(captured["inbounds"][0]["listen"], "127.0.0.1");
    assert_eq!(captured["outbounds"].as_array().map(Vec::len), Some(2));
    assert_eq!(captured["outbounds"][0]["tag"], "direct");
    assert_eq!(captured["outbounds"][0]["protocol"], "freedom");
    assert_eq!(captured["outbounds"][1]["tag"], "block");
    assert_eq!(captured["routing"]["domainStrategy"], "IPOnDemand");
    assert_eq!(
        captured["routing"]["geoAssetDir"],
        serde_json::json!(geo_dir.to_string_lossy().into_owned())
    );
    let rules = captured["routing"]["rules"].as_array().expect("诊断规则");
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["outboundTag"], "direct");
    assert_eq!(rules[0]["ip"], serde_json::json!(["0.0.0.0/0", "::/0"]));
    assert_eq!(captured["dns"]["servers"].as_array().map(Vec::len), Some(2));
    assert_eq!(captured["dns"]["queryStrategy"], "UseIPv4");
    assert_eq!(captured["dns"]["hosts"]["local.test"], "192.0.2.10");
    assert_eq!(captured["dns"]["disableCache"], true);
    let config_text = serde_json::to_string(&captured).unwrap();
    assert!(!config_text.contains("proxy"), "{config_text}");
    assert!(!config_text.contains("vless"), "{config_text}");
    assert!(!config_text.contains("geoip:private"), "{config_text}");

    let logged = std::fs::read_to_string(&args_log).expect("替身内核应记录参数");
    assert!(logged.contains("explain"), "{logged}");
    assert!(logged.contains("example.com:53"), "{logged}");
    assert!(logged.contains("--resolve"), "{logged}");
    assert_eq!(
        Store::new(&dir.0).load_settings(),
        settings,
        "DNS 诊断不应写回设置"
    );

    app.press("role:button[查看报告详情]").unwrap();
    app.wait_for_within(
        "id:dns-diag-report-details >> text:/UDP:53 · 仅 IPv4 · Hosts 1 条 · 缓存已禁用/",
        timeout,
    )
    .unwrap();
    app.wait_for_within(
        "id:dns-diag-report-details >> text:/允许真实 DNS 查询：是（resolve）/",
        timeout,
    )
    .unwrap();
    app.wait_for_within("地址：192.0.2.10, 2001:db8::10", timeout)
        .unwrap();
    app.press("role:button[收起报告详情]").unwrap();
    app.wait_for_gone("id:dns-diag-report-details", timeout)
        .unwrap();
    app.wait_for_within("text:/不符合策略的 IPv6/", timeout)
        .unwrap();
    app.press("id:dns-diag-server").unwrap();
    app.wait_for_within("role:option[/#2/]", Duration::from_secs(10))
        .unwrap();
    app.press("role:option[/#2/]").unwrap();
    app.wait_for_gone("role:option[/#2/]", Duration::from_secs(2))
        .unwrap();
    app.wait_for_within(
        "下次诊断：仅 #2 tcp://[2001:db8::1]:53，不回落到其他服务器。",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "text:/完整草稿预计解析顺序 · example.com/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:/域名匹配/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/配置范围：全部服务器（2 台）/",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&args_log).unwrap(),
        logged,
        "切换报告详情和诊断范围不得重新运行内核"
    );
    app.press("开始测试").unwrap();
    app.wait_for_within("id:dns-diag-compare", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/配置范围：仅 #2/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "id:dns-diag-compare >> text:/全部服务器（2 台）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "id:dns-diag-compare >> text:/仅 #2/",
        Duration::from_secs(10),
    )
    .unwrap();
    let single: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&config_log).expect("单台诊断临时配置应被捕获"),
    )
    .expect("单台诊断配置应为 JSON");
    let servers = single["dns"]["servers"].as_array().expect("单台服务器");
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0]["address"], "tcp://[2001:db8::1]:53");
    assert_eq!(single["dns"]["hosts"]["local.test"], "192.0.2.10");
    assert_eq!(single["dns"]["disableCache"], true);
    assert_eq!(single["routing"]["domainStrategy"], "IPOnDemand");
    assert_eq!(
        Store::new(&dir.0).load_settings(),
        settings,
        "单台诊断不应写回设置"
    );

    let success = std::fs::read_to_string(&kernel).unwrap();
    std::fs::write(&kernel, success.replace("cat <<", "exit 1\ncat <<")).unwrap();
    app.press("开始测试").unwrap();
    app.wait_for_within("重试", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "id:dns-diag-compare >> text:/全部服务器（2 台）（历史报告）/",
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(
        app.screen().count("id:dns-diag-compare >> text:/仅 #2/"),
        Ok(0)
    );
    assert_eq!(
        app.screen().count("id:dns-diag-compare >> text:/本次报告/"),
        Ok(0)
    );
    std::fs::write(&kernel, success).unwrap();
    app.press("id:dns-diag-server").unwrap();
    app.wait_for_within("role:option[/#1/]", Duration::from_secs(10))
        .unwrap();
    app.press("role:option[/#1/]").unwrap();
    app.wait_for_gone("role:option[/#1/]", Duration::from_secs(2))
        .unwrap();
    app.press("开始测试").unwrap();
    app.wait_for_within(
        "id:dns-diag-compare >> text:/仅 #1 .*（本次报告）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "id:dns-diag-compare >> text:/全部服务器（2 台）（历史报告）/",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        app.screen().count("id:dns-diag-compare >> text:/仅 #2/"),
        Ok(0)
    );
}

#[test]
#[cfg(unix)]
fn dns_diagnostic_does_not_run_kernel_for_system_resolution() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-dns-system"));
    Store::new(&dir.0)
        .save_settings(&Settings::default())
        .unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("dns-diag-version.txt");
    let args_log = dir.0.join("dns-diag-args.txt");
    let config_log = dir.0.join("dns-diag-config.json");
    let kernel = write_fake_kernel_capture(
        &dir.0,
        &version_log,
        &args_log,
        &config_log,
        FAKE_DNS_DIAG_JSON,
    );
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("解析测试").unwrap();
    app.wait_for_within("id:dns-diag-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:dns-diag-target", "example.com").unwrap();
    app.wait_for_within(
        "text:/使用系统解析，测试不代查系统解析器/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:/不代查系统解析器/", Duration::from_secs(10))
        .unwrap();
    app.press_key("enter").unwrap();
    assert_eq!(app.screen().count("role:button[开始测试]"), Ok(0));
    app.press("role:button[配置 DNS]").unwrap();
    app.wait_for_within("添加服务器", Duration::from_secs(5))
        .unwrap();
    app.press("解析测试").unwrap();
    assert_eq!(
        app.screen().input_text("id:dns-diag-target").unwrap(),
        Some("example.com")
    );
    pump(&mut app);
    pump(&mut app);
    assert_eq!(app.screen().count("id:dns-diag-evidence"), Ok(0));
    assert!(!args_log.exists(), "系统解析边界不得启动内核 explain");
    assert!(!config_log.exists(), "系统解析边界不得写诊断配置");
}

#[test]
#[cfg(unix)]
fn dns_diagnostic_hosts_only_does_not_claim_upstream_query() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-dns-hosts"));
    let mut dns = DnsPrefs::default();
    dns.add_host("local.test", vec!["192.0.2.10".to_owned()])
        .expect("host");
    let settings = Settings {
        dns,
        ..Default::default()
    };
    Store::new(&dir.0).save_settings(&settings).unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("dns-hosts-version.txt");
    let args_log = dir.0.join("dns-hosts-args.txt");
    let config_log = dir.0.join("dns-hosts-config.json");
    let kernel = write_fake_kernel_capture(
        &dir.0,
        &version_log,
        &args_log,
        &config_log,
        FAKE_DNS_HOSTS_JSON,
    );
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("DNS").unwrap();
    app.wait_for_within(
        "id:dns-hosts >> text:仅静态映射 · 无上游",
        Duration::from_secs(5),
    )
    .unwrap();
    assert!(!app.screen().matches("text:/其他域名仍按上游/").unwrap());
    assert_eq!(app.screen().count("查询策略"), Ok(0));
    assert_eq!(app.screen().count("DNS 缓存"), Ok(1));
    app.press("解析测试").unwrap();
    app.wait_for_within("id:dns-diag-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:dns-diag-target", "local.test").unwrap();
    app.wait_for_within(
        "text:/仅 Hosts 映射可返回地址，无上游服务器/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.press("开始测试").unwrap();
    app.wait_for_within("id:dns-diag-evidence", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/Hosts 匹配：是/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/不代表访问了上游 DNS 服务器/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "text:/取得地址：1 个（IPv4 1 · IPv6 0）/",
        Duration::from_secs(10),
    )
    .unwrap();
    let captured: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&config_log).expect("Hosts 诊断配置应被捕获"),
    )
    .unwrap();
    assert_eq!(captured["dns"]["servers"].as_array().map(Vec::len), Some(0));
    assert_eq!(captured["dns"]["hosts"]["local.test"], "192.0.2.10");
    assert_eq!(
        Store::new(&dir.0).load_settings(),
        settings,
        "Hosts 诊断不应写回设置"
    );
}

#[test]
#[cfg(unix)]
fn dns_diagnostic_failure_retries_and_keeps_logs_entry() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-dns-retry"));
    let mut dns = DnsPrefs {
        query_strategy: QueryStrategy::UseIpv4,
        ..Default::default()
    };
    dns.add_server("udp://1.1.1.1:53", Vec::new(), false)
        .expect("server");
    let settings = Settings {
        dns,
        ..Default::default()
    };
    Store::new(&dir.0).save_settings(&settings).unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("dns-retry-version.txt");
    let args_log = dir.0.join("dns-retry-args.txt");
    let marker = dir.0.join("dns-retry-failed-once");
    let kernel = write_fake_kernel_fail_then_succeed(
        &dir.0,
        &version_log,
        &args_log,
        &marker,
        FAKE_DNS_DIAG_JSON,
    );
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("解析测试").unwrap();
    app.wait_for_within("id:dns-diag-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:dns-diag-target", "example.com").unwrap();
    app.press("开始测试").unwrap();
    app.wait_for_within("text:/simulated failure/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("重试", Duration::from_secs(5)).unwrap();
    app.wait_for_within("查看日志", Duration::from_secs(5))
        .unwrap();
    app.press("重试").unwrap();
    app.wait_for_within("id:dns-diag-evidence", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/取得地址：2 个（IPv4 1 · IPv6 1）/",
        Duration::from_secs(10),
    )
    .unwrap();
}

#[test]
#[cfg(unix)]
fn dns_diagnostic_cancel_reports_cancelled_and_keeps_retry_paths() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-dns-cancel"));
    let mut dns = DnsPrefs {
        query_strategy: QueryStrategy::UseIpv4,
        ..Default::default()
    };
    dns.add_server("udp://1.1.1.1:53", Vec::new(), false)
        .expect("server");
    let settings = Settings {
        dns,
        ..Default::default()
    };
    Store::new(&dir.0).save_settings(&settings).unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("dns-cancel-version.txt");
    let args_log = dir.0.join("dns-cancel-args.txt");
    let kernel = write_fake_kernel_split(&dir.0, &version_log, &args_log, FAKE_DNS_DIAG_JSON);
    let original = std::fs::read_to_string(&kernel).unwrap();
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("解析测试").unwrap();
    app.wait_for_within("id:dns-diag-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:dns-diag-target", "example.com").unwrap();
    app.press("开始测试").unwrap();
    app.wait_for_within("id:dns-diag-evidence", Duration::from_secs(10))
        .unwrap();
    app.press("id:dns-diag-server").unwrap();
    app.wait_for_within("role:option[/#1/]", Duration::from_secs(10))
        .unwrap();
    app.press("role:option[/#1/]").unwrap();
    app.wait_for_gone("role:option[/#1/]", Duration::from_secs(2))
        .unwrap();
    app.press("开始测试").unwrap();
    app.wait_for_within(
        "id:dns-diag-compare >> text:/仅 #1 .*（本次报告）/",
        Duration::from_secs(10),
    )
    .unwrap();
    let pid = block_explain(&kernel);
    app.press("开始测试").unwrap();
    app.wait_for_within("取消诊断", Duration::from_secs(5))
        .unwrap();
    cancel_running_kernel(&mut app, &pid, "取消诊断");
    app.wait_for_within("text:/已取消本次诊断/", Duration::from_secs(5))
        .unwrap();
    app.wait_for_gone("取消诊断", Duration::from_millis(500))
        .unwrap();
    app.wait_for_within(
        "text:/重试使用当前选择的范围，可能发起真实 DNS 查询/",
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(app.screen().count("重试"), Ok(1));
    assert_eq!(app.screen().count("查看日志"), Ok(1));
    assert_eq!(app.screen().count("id:dns-diag-evidence"), Ok(0));
    assert_eq!(
        app.screen()
            .count("id:dns-diag-compare >> text:/仅 #1 .*（历史报告）/"),
        Ok(1)
    );
    assert_eq!(
        app.screen()
            .count("id:dns-diag-compare >> text:/全部服务器（1 台）（历史报告）/"),
        Ok(1)
    );
    assert_eq!(
        app.screen().count("id:dns-diag-compare >> text:/本次报告/"),
        Ok(0)
    );
    std::fs::write(&kernel, original).unwrap();
    app.press("重试").unwrap();
    app.wait_for_within(
        "id:dns-diag-compare >> text:/仅 #1 .*（本次报告）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within(
        "id:dns-diag-compare >> text:/全部服务器（1 台）（历史报告）/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.clear("id:dns-diag-target").unwrap();
    app.wait_for_gone("id:dns-diag-compare", Duration::from_secs(5))
        .unwrap();
}

#[test]
#[cfg(unix)]
fn dns_diagnostic_receipts_clear_when_dns_draft_changes() {
    let guard = EnvGuard::acquire();
    let dir = TempDir(common::temp_data_dir("routing-dns-invalidate"));
    let mut dns = DnsPrefs {
        query_strategy: QueryStrategy::UseIpv4,
        ..Default::default()
    };
    dns.add_server("udp://1.1.1.1:53", Vec::new(), false)
        .expect("server");
    let settings = Settings {
        dns,
        ..Default::default()
    };
    Store::new(&dir.0).save_settings(&settings).unwrap();
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir.0) };
    let version_log = dir.0.join("dns-invalidate-version.txt");
    let args_log = dir.0.join("dns-invalidate-args.txt");
    let config_log = dir.0.join("dns-invalidate-config.json");
    let kernel = write_fake_kernel_capture(
        &dir.0,
        &version_log,
        &args_log,
        &config_log,
        FAKE_DNS_DIAG_JSON,
    );
    guard.set_kernel(&kernel);

    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.press("解析测试").unwrap();
    app.wait_for_within("id:dns-diag-target", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:dns-diag-target", "example.com").unwrap();
    app.press("开始测试").unwrap();
    app.wait_for_within("id:dns-diag-evidence", Duration::from_secs(10))
        .unwrap();
    let last_run = std::fs::read(&args_log).unwrap();
    app.press("DNS").unwrap();
    app.press("解析测试").unwrap();
    app.wait_for_within("id:dns-diag-evidence", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:dns-diag-target").unwrap(),
        Some("example.com")
    );
    app.press("DNS").unwrap();
    app.press("label:DNS 缓存：禁用").unwrap();
    app.press("解析测试").unwrap();
    app.press("role:button[查看配置对照]").unwrap();
    app.wait_for_within("text:/缓存已禁用/", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().matches("id:dns-diag-evidence").unwrap());
    assert_eq!(std::fs::read(&args_log).unwrap(), last_run);
    assert_eq!(Store::new(&dir.0).load_settings(), settings);
    app.press("开始测试").unwrap();
    app.wait_for_within("id:dns-diag-evidence", Duration::from_secs(10))
        .unwrap();
    app.clear("id:dns-diag-target").unwrap();
    app.type_text("id:dns-diag-target", "example.org").unwrap();
    app.wait_for_gone("id:dns-diag-evidence", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn fixed_outlet_export_offers_no_copy_or_file_action() {
    let _guard = EnvGuard::acquire();
    let mut settings = Settings::default();
    let fixed = common::unreachable_reality_node("柏林", "export-target");
    settings.routing.rules[0].action = RuleAction::Proxy;
    settings.routing.rules[0].fixed_node_id = Some(fixed.id.clone());
    let dir = preset("routing-export-rejected", settings);
    Store::new(&dir.0).save_nodes(&[fixed]).unwrap();
    let mut app = start_app();
    let timeout = Duration::from_secs(5);
    app.wait_for_within("更多", timeout).unwrap();
    app.press("更多").unwrap();
    app.wait_for_within("导出规则…", timeout).unwrap();
    app.press("导出规则…").unwrap();
    app.wait_for_within("id:rule-export-error", timeout)
        .unwrap();
    for selector in ["id:rule-export-json", "复制 JSON", "保存到文件…"] {
        assert_eq!(app.screen().count(selector).unwrap(), 0, "{selector}");
    }
    app.press("关闭").unwrap();
    app.wait_for_gone("id:rule-export-error", timeout).unwrap();
}

#[test]
fn rule_import_preview_applies_to_draft_and_export_shows_versions() {
    let _guard = EnvGuard::acquire();
    let default = Settings::default();
    let original_id = default.routing.rules[0].id.clone();
    let dir = preset("routing-import-export", default.clone());
    let mut app = start_app();
    app.wait_for_within("从预设添加", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("更多", Duration::from_secs(10))
        .unwrap();
    app.press("更多").unwrap();
    app.wait_for_within("导入规则…", Duration::from_secs(10))
        .unwrap();
    app.press("导入规则…").unwrap();
    app.wait_for_within("id:rule-import-input", Duration::from_secs(10))
        .unwrap();

    let import = r#"{
      "format": "xun-routing-rules",
      "version": 1,
      "rules": [
        {"kind": "domain", "pattern": "geosite:cn", "action": "direct", "enabled": true},
        {"kind": "ip", "pattern": "geoip:private", "action": "proxy", "enabled": false},
        {"kind": "domain", "pattern": "example.com", "action": "block", "enabled": true},
        {"kind": "domain", "pattern": "example.com", "action": "direct", "enabled": true},
        {"kind": "ip", "pattern": "not-an-ip", "action": "proxy", "enabled": true}
      ]
    }"#;
    app.type_text("id:rule-import-input", import).unwrap();
    app.wait_for_within("id:rule-import-preview", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/将新增 2 条 · 更新 1 条 · 跳过重复 1 条 · 无效 1 条/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:/文件内重复，仅采用第一条/", Duration::from_secs(10))
        .unwrap();
    app.press("应用到草稿").unwrap();
    app.wait_for_gone("id:settings-form-card", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:/已导入规则：新增 2 条，更新 1 条，跳过 2 条/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("已启用 2/3", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("设置未保存", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        Store::new(&dir.0).load_settings(),
        default,
        "导入只改草稿，保存前不应落盘"
    );

    common::wait_enabled(&mut app, "保存", true, "导入后保存应可点");
    app.press("保存").unwrap();
    let saved = wait_settings(&dir.0, "导入的规则应落盘", |settings| {
        settings.routing.rules.len() == 3
    });
    assert_eq!(saved.routing.rules[0].id, original_id);
    assert_eq!(saved.routing.rules[0].pattern, "geoip:private");
    assert_eq!(saved.routing.rules[0].action, RuleAction::Proxy);
    assert!(!saved.routing.rules[0].enabled);
    assert_eq!(saved.routing.rules[1].pattern, "geosite:cn");
    assert_eq!(saved.routing.rules[1].action, RuleAction::Direct);
    assert_eq!(saved.routing.rules[2].pattern, "example.com");
    assert_eq!(saved.routing.rules[2].action, RuleAction::Block);

    app.wait_for_gone("设置未保存", Duration::from_secs(10))
        .unwrap();
    app.press("更多").unwrap();
    app.wait_for_within("导出规则…", Duration::from_secs(10))
        .unwrap();
    app.press("导出规则…").unwrap();
    app.wait_for_within("id:rule-export-json", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/xun-routing-rules/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        r#"text:/"pattern": "example.com"/"#,
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(app.screen().count("复制 JSON").unwrap(), 1);
    assert!(app.screen().enabled("保存到文件…").unwrap());
    super::assert_form_actions(&app, &["取消", "复制 JSON", "保存到文件…"]);
    assert!(
        !app.screen().matches("text:/existing-a/").unwrap_or(false),
        "导出不应包含内部规则 ID"
    );
}

#[test]
fn rule_import_preview_paginates_errors_resets_and_applies_all_pages() {
    let _guard = EnvGuard::acquire();
    let default = Settings::default();
    let original_id = default.routing.rules[0].id.clone();
    let dir = preset("routing-import-paged-manual", default.clone());
    let mut app = start_app();
    app.wait_for_within("更多", Duration::from_secs(10))
        .unwrap();
    app.press("更多").unwrap();
    app.wait_for_within("导入规则…", Duration::from_secs(10))
        .unwrap();
    app.press("导入规则…").unwrap();
    app.wait_for_within("id:rule-import-input", Duration::from_secs(10))
        .unwrap();

    let mut rules = vec![
        r#"{"kind":"domain","pattern":"geosite:cn","action":"direct","enabled":true}"#.to_owned(),
    ];
    for port in 1..=95_u16 {
        rules.push(format!(
            r#"{{"kind":"port","pattern":"{port}","action":"direct","enabled":true}}"#
        ));
    }
    rules.push(r#"{"kind":"port","pattern":"9000-8000","action":"direct"}"#.into());
    assert_eq!(rules.len(), 97);
    let import = format!(
        r#"{{"format":"xun-routing-rules","version":1,"rules":[{}]}}"#,
        rules.join(",")
    );
    app.paste(
        "id:rule-import-input",
        &nsh_core::PasteEvent::new(import.as_str()),
    )
    .unwrap();
    app.wait_for_within(
        "text:/将新增 96 条 · 更新 0 条 · 跳过重复 0 条 · 无效 1 条/",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        app.screen()
            .count("text:第 1 / 2 页 · 第 1–50 项，共 97 项"),
        Ok(1)
    );
    assert_eq!(app.screen().count("id:rule-import-row"), Ok(50));
    let previous = "id:rule-import-pager >> role:button[上一页]";
    let next = "id:rule-import-pager >> role:button[下一页]";
    assert!(!app.screen().enabled(previous).unwrap());
    assert!(app.screen().enabled(next).unwrap());
    app.press(next).unwrap();
    app.wait_for_within(
        "id:rule-import-preview >> text:/第 2 \\/ 2 页 · 第 51–97 项，共 97 项/",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(app.screen().count("id:rule-import-row"), Ok(47));
    assert_eq!(
        app.screen().count("id:rule-import-scroll >> text:#50"),
        Ok(0)
    );
    assert!(app.screen().enabled(previous).unwrap());
    assert!(!app.screen().enabled(next).unwrap());
    for expected in [
        "id:rule-import-scroll >> text:#81",
        "id:rule-import-scroll >> text:端口 80",
        "id:rule-import-scroll >> text:#97",
        "id:rule-import-scroll >> text:/无效/",
        "id:rule-import-scroll >> text:/区间 9000-8000 的起点大于终点/",
    ] {
        assert!(
            app.screen().matches(expected).unwrap(),
            "第二页明细缺少 {expected}"
        );
    }
    let replacement = r#"{"format":"xun-routing-rules","version":1,"rules":{"bad":true}}"#;
    app.clear("id:rule-import-input").unwrap();
    app.paste(
        "id:rule-import-input",
        &nsh_core::PasteEvent::new(replacement),
    )
    .unwrap();
    app.wait_for_within("id:rule-import-error", Duration::from_secs(10))
        .unwrap();
    app.wait_for_gone("id:rule-import-preview", Duration::from_secs(10))
        .unwrap();
    app.clear("id:rule-import-input").unwrap();
    app.paste(
        "id:rule-import-input",
        &nsh_core::PasteEvent::new(import.as_str()),
    )
    .unwrap();
    app.wait_for_within(
        "text:第 1 / 2 页 · 第 1–50 项，共 97 项",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("id:rule-import-scroll >> text:#1", Duration::from_secs(10))
        .unwrap();
    assert!(!app.screen().enabled(previous).unwrap());
    app.press("应用到草稿").unwrap();
    app.wait_for_gone("id:settings-form-card", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("已启用 97/97", Duration::from_secs(10))
        .unwrap();
    assert!(
        app.screen()
            .matches("text:/9000-8000/")
            .is_ok_and(|found| !found),
        "无效的尾部规则不应应用到草稿"
    );
    app.wait_for_within("设置未保存", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        Store::new(&dir.0).load_settings(),
        default,
        "应用整份预览只改草稿，保存前不应落盘"
    );

    common::wait_enabled(&mut app, "保存", true, "应用预览后保存应可点");
    app.press("保存").unwrap();
    let saved = wait_settings(&dir.0, "整份分页预览应落盘", |settings| {
        settings.routing.rules.len() == 97
    });
    assert_eq!(saved.routing.rules[0].id, original_id);
    assert_eq!(saved.routing.rules[1].pattern, "geosite:cn");
    assert_eq!(saved.routing.rules[81].kind, RuleKind::Port);
    assert_eq!(saved.routing.rules[81].pattern, "80");
    assert_eq!(saved.routing.rules[96].pattern, "95");
}

fn bounds_of(app: &mut Headless, id: &str) -> (f32, f32, f32, f32) {
    let nodes = app.screen().layout_nodes();
    let bounds = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .expect("布局节点应存在")
        .bounds;
    (
        bounds.origin.x.0,
        bounds.origin.y.0,
        bounds.size.width.0,
        bounds.size.height.0,
    )
}

fn assert_frame_stable(before: (f32, f32, f32, f32), after: (f32, f32, f32, f32), label: &str) {
    let old_frame: [f32; 4] = before.into();
    let new_frame: [f32; 4] = after.into();
    for (index, (old, new)) in old_frame.into_iter().zip(new_frame).enumerate() {
        assert!(
            (old - new).abs() <= 1.0,
            "{label} 第 {index} 项应保持稳定：{before:?} -> {after:?}"
        );
    }
}

fn assert_primary_action_anchor_stable(
    before: (f32, f32, f32, f32),
    after: (f32, f32, f32, f32),
    label: &str,
) {
    assert!(
        (before.0 + before.2 - after.0 - after.2).abs() <= 1.0,
        "{label} 主操作右缘应保持稳定：{before:?} -> {after:?}"
    );
    assert!(
        (before.1 - after.1).abs() <= 1.0,
        "{label} 主操作顶部应保持稳定：{before:?} -> {after:?}"
    );
    assert!(
        (before.3 - after.3).abs() <= 1.0,
        "{label} 主操作高度应保持稳定：{before:?} -> {after:?}"
    );
}

#[test]
fn form_dialog_keeps_frame_and_actions_stable_across_validation_and_import_preview() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("routing-form-stability", Settings::default());
    let mut app = common::manual_ui(section_root(Routing));
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(900.0),
        nsh_core::Points(760.0),
    ))
    .unwrap();
    app.wait_for_within("label:更多操作", Duration::from_secs(5))
        .unwrap();
    app.press("label:更多操作").unwrap();
    app.press("编辑规则…").unwrap();
    app.wait_for_within("id:rule-pattern", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    let card = bounds_of(&mut app, "settings-form-card");
    let body = bounds_of(&mut app, "settings-form-scroll");
    let actions = bounds_of(&mut app, "settings-form-actions");
    assert!(card.3 < 500.0, "短表单不应出现巨大永久空白：{card:?}");

    app.press("端口").unwrap();
    app.clear("id:rule-pattern").unwrap();
    app.type_text("id:rule-pattern", "9000-8000").unwrap();
    app.press("id:settings-form-actions >> text:更新草稿")
        .unwrap();
    app.wait_for_within("text:/起点大于终点/", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    assert_frame_stable(card, bounds_of(&mut app, "settings-form-card"), "规则校验");
    assert_frame_stable(
        body,
        bounds_of(&mut app, "settings-form-scroll"),
        "规则校验",
    );
    assert_frame_stable(
        actions,
        bounds_of(&mut app, "settings-form-actions"),
        "规则校验",
    );
    app.press("取消").unwrap();
    app.wait_for_gone("id:settings-form-card", Duration::from_secs(5))
        .unwrap();

    app.press("更多").unwrap();
    app.wait_for_within("导入规则…", Duration::from_secs(5))
        .unwrap();
    app.press("导入规则…").unwrap();
    app.wait_for_within("id:rule-import-input", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    let card = bounds_of(&mut app, "settings-form-card");
    let body = bounds_of(&mut app, "settings-form-scroll");
    let actions = bounds_of(&mut app, "settings-form-actions");
    assert!(card.3 < 500.0, "导入表单初始不应出现巨大永久空白：{card:?}");
    super::assert_form_actions(&app, &["取消", "应用到草稿"]);

    let import = r#"{
      "format": "xun-routing-rules",
      "version": 1,
      "rules": [
        {"kind": "domain", "pattern": "geosite:cn", "action": "direct", "enabled": true},
        {"kind": "ip", "pattern": "geoip:private", "action": "proxy", "enabled": false},
        {"kind": "domain", "pattern": "example.com", "action": "block", "enabled": true},
        {"kind": "domain", "pattern": "example.com", "action": "direct", "enabled": true},
        {"kind": "ip", "pattern": "not-an-ip", "action": "proxy", "enabled": true}
      ]
    }"#;
    app.type_text("id:rule-import-input", import).unwrap();
    app.wait_for_within("id:rule-import-preview", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    form_bounds(&app, "id:rule-import-preview >> text:#1");
    assert_frame_stable(card, bounds_of(&mut app, "settings-form-card"), "导入预览");
    assert_frame_stable(
        body,
        bounds_of(&mut app, "settings-form-scroll"),
        "导入预览",
    );
    assert_frame_stable(
        actions,
        bounds_of(&mut app, "settings-form-actions"),
        "导入预览",
    );

    app.clear("id:rule-import-input").unwrap();
    app.type_text("id:rule-import-input", "{").unwrap();
    app.wait_for_within("id:rule-import-error", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    form_bounds(&app, "id:rule-import-error");
    assert_frame_stable(card, bounds_of(&mut app, "settings-form-card"), "导入校验");
    assert_frame_stable(
        body,
        bounds_of(&mut app, "settings-form-scroll"),
        "导入校验",
    );
    assert_frame_stable(
        actions,
        bounds_of(&mut app, "settings-form-actions"),
        "导入校验",
    );

    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(450.0),
        nsh_core::Points(360.0),
    ))
    .unwrap();
    pump(&mut app);
    let card = bounds_of(&mut app, "settings-form-card");
    let body = bounds_of(&mut app, "settings-form-scroll");
    let actions = bounds_of(&mut app, "settings-form-actions");
    assert!(
        (card.0 + card.2 / 2.0 - 225.0).abs() <= 2.0
            && (card.1 + card.3 / 2.0 - 180.0).abs() <= 2.0,
        "小窗口应居中：{card:?}"
    );
    assert!(card.0 >= 15.0 && card.1 >= 15.0, "{card:?}");
    assert!(
        body.3 > 0.0 && body.1 + body.3 <= actions.1 + 1.0,
        "表单正文应保留可滚动视口：{body:?} {actions:?}"
    );
    assert!(
        actions.1 + actions.3 <= 360.0,
        "小窗口主操作应保持可见：{actions:?}"
    );
    app.press("取消").unwrap();
    app.wait_for_gone("id:settings-form-card", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn save_bar_keeps_primary_action_anchor_and_discard_behavior() {
    let _guard = EnvGuard::acquire();
    let _dir = preset("network-save-stability", Settings::default());
    let mut app = common::manual_ui(section_root(Network));
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(900.0),
        nsh_core::Points(760.0),
    ))
    .unwrap();
    app.wait_for_within("id:http-port", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    let confirm = bounds_of(&mut app, "settings-save-confirm");
    let bar = bounds_of(&mut app, "settings-save");
    let reset = app.screen().count("放弃更改").unwrap();
    assert_eq!(reset, 0, "干净态不显示放弃更改");

    let replacement = common::free_ports(1)[0];
    app.clear("id:http-port").unwrap();
    app.type_text("id:http-port", &replacement.to_string())
        .unwrap();
    app.wait_for_within("text:端口未保存", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    assert_primary_action_anchor_stable(
        confirm,
        bounds_of(&mut app, "settings-save-confirm"),
        "端口脏态",
    );
    assert_frame_stable(bar, bounds_of(&mut app, "settings-save"), "端口脏态");
    assert_eq!(app.screen().count("放弃更改").unwrap(), 1);

    app.clear("id:http-port").unwrap();
    app.type_text("id:http-port", "99999").unwrap();
    pump(&mut app);
    app.press("保存端口").unwrap();
    app.wait_for_within(
        "text:/HTTP 端口需为 1–65535 的整数/",
        Duration::from_secs(5),
    )
    .unwrap();
    pump(&mut app);
    assert_primary_action_anchor_stable(
        confirm,
        bounds_of(&mut app, "settings-save-confirm"),
        "端口错误态",
    );
    assert!(
        app.screen()
            .matches("text:/HTTP 端口需为 1–65535 的整数/")
            .unwrap()
    );

    app.press("放弃更改").unwrap();
    app.wait_for_gone("text:端口未保存", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    assert_primary_action_anchor_stable(
        confirm,
        bounds_of(&mut app, "settings-save-confirm"),
        "放弃后",
    );
    assert_frame_stable(bar, bounds_of(&mut app, "settings-save"), "放弃后");
    assert!(
        !app.screen()
            .matches("text:/HTTP 端口需为 1–65535 的整数/")
            .unwrap()
    );
    assert!(!app.screen().enabled("保存端口").unwrap());
}

#[test]
fn diagnostics_save_bar_keeps_primary_action_stable_across_draft_states() {
    let _data = common::DataDirGuard::acquire("settings-diagnostics-layout");
    let mut app = common::manual_ui(section_root(Diagnostics));
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(900.0),
        nsh_core::Points(760.0),
    ))
    .unwrap();
    app.wait_for_within("id:diagnostic-probe", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("id:settings-save"), Ok(0));
    app.press("label:诊断视图：日志").unwrap();
    app.wait_for_within("id:diagnostics-log-body", Duration::from_secs(5))
        .unwrap();
    pump(&mut app);
    let log_height = bounds_of(&mut app, "diagnostics-log-body").3;
    assert!(log_height > 380.0, "日志应充分利用视口：{log_height}");
    app.press("label:诊断视图：偏好").unwrap();
    app.wait_for_within("记录级别", Duration::from_secs(10))
        .unwrap();
    pump(&mut app);
    let confirm = bounds_of(&mut app, "settings-save-confirm");
    let bar = bounds_of(&mut app, "settings-save");
    assert_eq!(app.screen().count("放弃更改").unwrap(), 0);
    assert!(!app.screen().matches("text:记录级别已保存").unwrap());

    app.press("label:记录级别：调试").unwrap();
    app.wait_for_within("调试日志可能含域名", Duration::from_secs(5))
        .unwrap();
    app.press("label:记录级别：警告").unwrap();
    app.wait_for_gone("调试日志可能含域名", Duration::from_secs(5))
        .unwrap();
    app.wait_for_within("text:记录级别未保存", Duration::from_secs(10))
        .unwrap();
    pump(&mut app);
    assert_primary_action_anchor_stable(
        confirm,
        bounds_of(&mut app, "settings-save-confirm"),
        "诊断脏态",
    );
    let dirty_bar = bounds_of(&mut app, "settings-save");
    assert!(
        (bar.3 - dirty_bar.3).abs() <= 1.0,
        "保存栏高度不应因未保存提示变化：{bar:?} -> {dirty_bar:?}"
    );
    assert_eq!(app.screen().count("放弃更改").unwrap(), 1);

    app.press("label:诊断视图：概览").unwrap();
    app.wait_for_within("text:记录级别未保存", Duration::from_secs(5))
        .unwrap();
    app.press("label:诊断视图：偏好").unwrap();
    app.press("放弃更改").unwrap();
    app.wait_for_gone("text:记录级别未保存", Duration::from_secs(10))
        .unwrap();
    pump(&mut app);
    assert_primary_action_anchor_stable(
        confirm,
        bounds_of(&mut app, "settings-save-confirm"),
        "诊断放弃后",
    );
    assert!(!app.screen().matches("text:记录级别已保存").unwrap());
    assert_eq!(app.screen().count("放弃更改").unwrap(), 0);
    assert!(!app.screen().enabled("保存").unwrap());
}
