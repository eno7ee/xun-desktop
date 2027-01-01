use crate::common;

use std::path::Path;
use std::time::{Duration, Instant};

use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use crate::common::EnvGuard;

fn start_app() -> Headless {
    common::desktop_app()
}

macro_rules! start_section {
    ($host:ty) => {
        Headless::start(EngineConfig::new(Root::of::<$host>())).unwrap()
    };
}

fn pump(app: &mut Headless) {
    app.wait(Duration::from_millis(250)).expect("推进 UI 泵");
}

fn wait_settings(
    app: &mut Headless,
    dir: &Path,
    msg: &str,
    ok: impl Fn(&xrz_model::Settings) -> bool,
) -> xrz_model::Settings {
    let store = xrz_model::Store::new(dir);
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
        app.wait(Duration::from_millis(50)).expect("推进偏好保存");
    }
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

fn set_auto_connect(dir: &Path, enabled: bool) {
    let store = xrz_model::Store::new(dir);
    let mut settings = store.load_settings();
    settings.auto_connect = enabled;
    store.save_settings(&settings).expect("保存设置");
}

#[test]
fn network_ports_save_without_kernel_applies_on_next_connect() {
    let _guard = EnvGuard::acquire();
    let (data_dir, socks_port) = common::preset_data_dir("settings-ports", &["香港 01"]);
    let saved_http = xrz_model::Store::new(&data_dir).load_settings().http_port;
    let mut http_port = common::free_ports(1)[0];
    for _ in 0..8 {
        if http_port != socks_port && http_port != saved_http {
            break;
        }
        http_port = common::free_ports(1)[0];
    }
    assert!(
        http_port != socks_port && http_port != saved_http,
        "应能分配到一个不同于已保存端口的新端口"
    );

    let mut app = start_section!(xrz_app::settings_window::SectionNetworkHost);
    app.wait_for_within("SOCKS5 端口", Duration::from_secs(10))
        .unwrap();
    let shown_socks = app
        .screen()
        .input_text("id:socks-port")
        .expect("查 SOCKS 输入框")
        .map(str::to_owned);
    let shown_http = app
        .screen()
        .input_text("id:http-port")
        .expect("查 HTTP 输入框")
        .map(str::to_owned);
    assert_eq!(shown_socks, Some(socks_port.to_string()));
    assert_eq!(shown_http, Some(saved_http.to_string()));

    app.clear("id:http-port").unwrap();
    app.type_text("id:http-port", &http_port.to_string())
        .unwrap();
    app.press("保存端口").unwrap();
    app.wait_for_within("text:HTTP 端口已保存", Duration::from_secs(10))
        .expect("未运行时保存应在端口组内反馈");
    app.wait_for_within(
        "id:settings-save >> text:下次连接生效",
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(app.screen().count("id:notification-toast"), Ok(0));

    let settings = xrz_model::Store::new(&data_dir).load_settings();
    assert_eq!(settings.http_port, http_port, "新端口应落盘");
    assert_eq!(settings.socks_port, socks_port, "SOCKS 端口不应被动");

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn network_port_change_while_running_restarts_kernel() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过设置段重启验证");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };

    let (data_dir, socks_port) = common::preset_data_dir("settings-restart", &["香港 01"]);
    let saved_http = xrz_model::Store::new(&data_dir).load_settings().http_port;
    let mut http_port = common::free_ports(1)[0];
    for _ in 0..8 {
        if http_port != socks_port && http_port != saved_http {
            break;
        }
        http_port = common::free_ports(1)[0];
    }
    set_auto_connect(&data_dir, true);

    let mut app = start_section!(xrz_app::settings_window::SectionNetworkHost);
    app.wait_for_within("SOCKS5 端口", Duration::from_secs(10))
        .unwrap();
    wait_port(saved_http, "改端口前旧 HTTP 入站应在监听");

    app.clear("id:http-port").unwrap();
    app.type_text("id:http-port", &http_port.to_string())
        .unwrap();
    common::wait_enabled(&mut app, "保存端口并重启内核", true, "端口脏后保存应启用");
    let (progress, observed) = std::sync::mpsc::channel();
    app.observe(move |_, batch| {
        for item in &batch.items {
            if let nsh_core::MountItem::Text { text, .. } = item
                && text.visible_text() == "内核重启中…"
            {
                let _ = progress.send(());
            }
        }
    });
    app.press("保存端口并重启内核").unwrap();
    app.wait_for_within("text:/内核设置已生效/", Duration::from_secs(20))
        .expect("重启成功应有结算提示（而非静默生效）");
    observed
        .try_recv()
        .expect("重启期间应有行内进行中态，而不是只把按钮变灰");

    let settings = xrz_model::Store::new(&data_dir).load_settings();
    assert_eq!(settings.http_port, http_port);
    assert_eq!(settings.socks_port, socks_port, "SOCKS 端口不应被动");
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", http_port)).is_ok(),
        "重启后的内核应监听新 HTTP 端口 {http_port}"
    );
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", saved_http)).is_err(),
        "旧 HTTP 端口 {saved_http} 不应再监听"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn network_rejects_ports_that_collide_and_saves_nothing() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-conflict");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = start_section!(xrz_app::settings_window::SectionNetworkHost);
    app.wait_for_within("HTTP 端口", Duration::from_secs(10))
        .unwrap();

    app.clear("id:http-port").unwrap();
    app.type_text("id:http-port", "10808").unwrap();
    let _ = app.settle();
    assert!(
        !app.screen().matches("text:/不能共用端口/").unwrap(),
        "编辑中不应有行内错误（校验在保存时）"
    );
    common::wait_enabled(
        &mut app,
        "保存端口",
        true,
        "非法输入也启用保存（判定在保存时）",
    );
    app.press("保存端口").unwrap();
    app.wait_for_within("text:/不能共用端口/", Duration::from_secs(10))
        .expect("保存冲突端口应行内报错");
    let settings = xrz_model::Store::new(&dir).load_settings();
    assert_eq!(settings.http_port, 10809, "非法组合不应写入设置");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sysproxy_protocol_toggles_persist_and_keep_one_on() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-sysproxy-protocols");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = start_section!(xrz_app::settings_window::SectionNetworkHost);
    app.wait_for_within("接管协议", Duration::from_secs(10))
        .unwrap();

    let store = xrz_model::Store::new(&dir);
    assert_eq!(
        store.load_settings().sysproxy.protocols,
        xrz_model::SysProxyProtocols::default(),
        "默认三个协议都接管"
    );

    app.press("HTTP").unwrap();
    let protocols = wait_settings(&mut app, &dir, "关掉 HTTP 后应即时落盘", |s| {
        !s.sysproxy.protocols.http
    })
    .sysproxy
    .protocols;
    assert!(protocols.https && protocols.socks, "其他协议不应被动");

    app.press("HTTPS").unwrap();
    let protocols = wait_settings(&mut app, &dir, "两个协议都应处于关闭态", |s| {
        !s.sysproxy.protocols.http && !s.sysproxy.protocols.https
    })
    .sysproxy
    .protocols;
    assert!(protocols.socks, "SOCKS 仍接管");

    common::wait_enabled(&mut app, "SOCKS", false, "只剩 SOCKS 时应显示为不可关闭");
    assert!(app.press("SOCKS").is_err(), "最后一个接管的协议应不可关闭");
    assert!(
        store.load_settings().sysproxy.protocols.socks,
        "点按被拒后 SOCKS 应保持接管"
    );

    app.press("HTTP").unwrap();
    wait_settings(&mut app, &dir, "重新点按应恢复接管", |s| {
        s.sysproxy.protocols.http
    });
    common::wait_enabled(&mut app, "SOCKS", true, "重开 HTTP 后 SOCKS 应可关闭");
    app.press("SOCKS").unwrap();
    wait_settings(
        &mut app,
        &dir,
        "有两个协议接管时 SOCKS 可关闭",
        |s| !s.sysproxy.protocols.socks,
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bypass_disclosure_keeps_network_controls_anchored() {
    let _dir = common::DataDirGuard::acquire("settings-bypass-layout");
    let mut app = start_section!(xrz_app::settings_window::SectionNetworkHost);
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(960.),
        nsh_core::Points(720.),
    ))
    .unwrap();
    app.wait_for("id:bypass-items").unwrap();
    let positions = |app: &Headless| {
        [
            "id:bypass-items",
            "id:sysproxy-bypass",
            "id:sysproxy-readonly-check",
            "role:button[应用绕过列表]",
        ]
        .map(|id| app.screen().layout(id).unwrap().unwrap().bounds)
    };
    let initial = positions(&app);
    assert!((initial[1].right().0 - initial[2].right().0).abs() <= 1.);
    for _ in 0..2 {
        app.press("id:bypass-items").unwrap();
        pump(&mut app);
        assert_eq!(positions(&app), initial);
    }
}

#[test]
fn sysproxy_bypass_saves_and_resets_to_default() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-sysproxy-bypass");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = start_section!(xrz_app::settings_window::SectionNetworkHost);
    app.wait_for_within("绕过列表", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("用分号或换行分隔", Duration::from_secs(5))
        .unwrap();

    let store = xrz_model::Store::new(&dir);
    let default = xrz_model::default_bypass();
    assert_eq!(
        store.load_settings().sysproxy.bypass,
        default,
        "默认绕过本机地址"
    );
    assert_eq!(
        app.screen()
            .input_text("id:sysproxy-bypass")
            .expect("查绕过列表输入框")
            .map(str::to_owned),
        Some(default.join(";"))
    );

    app.clear("id:sysproxy-bypass").unwrap();
    let empty_hint = "text:留空不绕过任何地址。";
    app.wait_for_within(empty_hint, Duration::from_secs(5))
        .unwrap();
    app.type_text("id:sysproxy-bypass", " ; ; ").unwrap();
    pump(&mut app);
    app.wait_for_within(empty_hint, Duration::from_secs(5))
        .unwrap();
    assert_eq!(store.load_settings().sysproxy.bypass, default);
    app.press("应用绕过列表").unwrap();
    wait_settings(
        &mut app,
        &dir,
        "空草稿应用后应清空绕过列表",
        |s| s.sysproxy.bypass.is_empty(),
    );
    pump(&mut app);
    app.wait_for_within(empty_hint, Duration::from_secs(5))
        .unwrap();
    app.clear("id:sysproxy-bypass").unwrap();
    app.type_text("id:sysproxy-bypass", "localhost; 10.* ;localhost")
        .unwrap();
    app.wait_for_gone(empty_hint, Duration::from_secs(5))
        .unwrap();
    app.press("label:查看绕过条目：2 项").unwrap();
    common::assert_button_names(&app, &["移除绕过条目 localhost", "移除绕过条目 10.*"]);
    app.press("label:移除绕过条目 10.*").unwrap();
    assert_eq!(
        app.screen().input_text("id:sysproxy-bypass").unwrap(),
        Some("localhost")
    );
    assert!(store.load_settings().sysproxy.bypass.is_empty());
    app.press("label:收起绕过条目").unwrap();
    app.clear("id:sysproxy-bypass").unwrap();
    app.type_text("id:sysproxy-bypass", "localhost; 10.* ;localhost")
        .unwrap();
    app.press("应用绕过列表").unwrap();
    let expected = vec!["localhost".to_owned(), "10.*".to_owned()];
    wait_settings(&mut app, &dir, "应保存清理后的列表", |s| {
        s.sysproxy.bypass == expected
    });
    pump(&mut app);
    assert_eq!(
        app.screen()
            .input_text("id:sysproxy-bypass")
            .expect("查绕过列表输入框")
            .map(str::to_owned),
        Some("localhost;10.*".to_owned())
    );

    app.press("恢复默认").unwrap();
    pump(&mut app);
    assert_eq!(
        xrz_model::Store::new(&dir).load_settings().sysproxy.bypass,
        expected,
        "恢复默认未点应用前不得写盘"
    );
    assert_eq!(
        app.screen()
            .input_text("id:sysproxy-bypass")
            .expect("查绕过列表输入框")
            .map(str::to_owned),
        Some(default.join(";")),
        "草稿应显示默认列表"
    );

    app.press("应用绕过列表").unwrap();
    wait_settings(&mut app, &dir, "应用后写回默认列表", |s| {
        s.sysproxy.bypass == default
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn network_save_bar_shows_unsaved_and_brief_save_receipt() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-save-bar");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };
    let enter = |app: &mut Headless, port: &str| {
        app.clear("id:http-port").unwrap();
        app.type_text("id:http-port", port).unwrap();
    };
    let save = |app: &mut Headless, port: &str| {
        enter(app, port);
        app.wait_for_within("text:端口未保存", Duration::from_secs(5))
            .unwrap();
        app.press("保存端口").unwrap();
        app.wait_for_within("text:HTTP 端口已保存", Duration::from_secs(5))
            .unwrap();
    };

    let mut app = common::manual_ui(Root::of::<xrz_app::settings_window::SectionNetworkHost>());
    app.wait_for_within("SOCKS5 端口", Duration::from_secs(10))
        .unwrap();
    let _ = app.settle();
    assert!(!app.screen().matches("text:/端口已保存/").unwrap());
    assert!(!app.screen().matches("text:端口未保存").unwrap());
    assert!(!app.screen().enabled("保存端口").unwrap());

    enter(&mut app, "18080");
    app.wait_for_within("text:端口未保存", Duration::from_secs(5))
        .unwrap();
    assert!(app.screen().matches("text:退出应用后不保留").unwrap());
    app.press("放弃更改").unwrap();
    app.wait_for_gone("text:端口未保存", Duration::from_secs(5))
        .unwrap();
    let _ = app.settle();
    assert!(!app.screen().matches("text:/端口已保存/").unwrap());
    assert!(!app.screen().matches("text:退出应用后不保留").unwrap());

    save(&mut app, "18080");
    assert!(!app.screen().enabled("保存端口").unwrap());
    app.wait_for_gone("text:HTTP 端口已保存", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().matches("text:/端口已保存/").unwrap());

    save(&mut app, "18081");
    enter(&mut app, "18080");
    app.wait_for_within("text:端口未保存", Duration::from_secs(5))
        .unwrap();
    app.press("放弃更改").unwrap();
    app.wait_for_gone("text:端口未保存", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().matches("text:/端口已保存/").unwrap());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kernel_section_saves_geo_dir() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-geo");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = start_section!(xrz_app::settings_window::SectionKernelHost);
    app.wait_for_within("资产目录", Duration::from_secs(10))
        .unwrap();

    let geo_dir = dir.join("geo");
    app.type_text("id:geo-dir", &geo_dir.display().to_string())
        .unwrap();
    app.press("保存").unwrap();
    let missing = "text:/geo 资产目录不存在/";
    app.wait_for_within(
        "id:settings-save >> text:/geo 资产目录不存在/",
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(app.screen().count(missing), Ok(1));
    assert_eq!(
        xrz_model::Store::new(&dir).load_settings().geo_asset_dir,
        None
    );
    std::fs::create_dir_all(&geo_dir).expect("建 geo 目录");
    app.clear("id:geo-dir").unwrap();
    app.wait_for_gone(missing, Duration::from_secs(5)).unwrap();
    app.type_text("id:geo-dir", &geo_dir.display().to_string())
        .unwrap();
    app.press("保存").unwrap();
    app.wait_for_within("text:资产目录已保存", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("id:notification-toast"), Ok(0));
    assert_eq!(
        xrz_model::Store::new(&dir)
            .load_settings()
            .geo_asset_dir
            .as_deref(),
        Some(geo_dir.as_path()),
        "geo 目录应落盘"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn maintenance_is_unique_to_kernel_and_about_keeps_app_updates_and_license() {
    let _data = common::DataDirGuard::acquire("settings-about");
    unsafe { std::env::remove_var("XC_KERNEL_BIN") };
    let mut app = start_section!(xrz_app::settings_window::SettingsPreview);
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(960.0),
        nsh_core::Points(720.0),
    ))
    .unwrap();
    app.wait_for_within("id:settings-nav-item-about", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-nav-item-about").unwrap();
    app.wait_for_within("id:about-app-version", Duration::from_secs(10))
        .unwrap();
    let maintenance = [
        "id:about-update-card",
        "id:settings-kernel-version",
        "id:about-kernel-inspection-card",
        "role:button[从文件安装…]",
        "role:button[检查内核]",
    ];
    for selector in maintenance {
        assert_eq!(app.screen().count(selector).unwrap(), 0, "{selector}");
    }
    assert_eq!(
        app.screen().count("id:about-client-update-card").unwrap(),
        1
    );
    assert!(app.screen().enabled("role:button[检查应用更新]").unwrap());
    let store = xrz_model::Store::new(xrz_app::data::data_dir());
    use xrz_model::settings::UpdateChannel;
    assert_eq!(store.load_settings().update_channel, UpdateChannel::Stable);
    app.press("label:更新渠道：预览版").unwrap();
    wait_settings(
        &mut app,
        &xrz_app::data::data_dir(),
        "预览版渠道保存",
        |s| s.update_channel == UpdateChannel::Preview,
    );
    assert!(
        !app.screen()
            .matches("id:about-client-update-status")
            .unwrap()
    );
    app.press("label:更新渠道：稳定版").unwrap();
    wait_settings(
        &mut app,
        &xrz_app::data::data_dir(),
        "稳定版渠道保存",
        |s| s.update_channel == UpdateChannel::Stable,
    );
    app.press("role:button[复制版本信息]").unwrap();
    app.wait_for_within("text:/已发送复制请求/", Duration::from_secs(5))
        .unwrap();
    let version_info = app.screen().clipboard().unwrap().to_owned();
    assert!(version_info.starts_with("XUN Desktop v"));
    assert!(version_info.ends_with(&format!(
        "{} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    )));
    app.press("role:button[关闭通知]").unwrap();
    app.wait_for_gone("text:/已发送复制请求/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("在线安装校验"), Ok(0));
    app.press("软件信息与字体许可").unwrap();
    app.wait_for_within("在线安装校验", Duration::from_secs(5))
        .unwrap();
    app.press("role:button[查看字体许可…]").unwrap();
    app.wait_for_within("text:字体许可", Duration::from_secs(5))
        .unwrap();
    app.press("role:button[关闭]").unwrap();
    app.wait_for_gone("text:字体许可", Duration::from_secs(5))
        .unwrap();
    app.press("role:link[项目主页]").unwrap();
    assert_eq!(
        app.screen().opened_urls().last().unwrap(),
        "https://github.com/eno7ee/xun-desktop"
    );
    app.fail_open_urls("https://github.com/eno7ee/xun-desktop/issues")
        .unwrap();
    app.press("role:link[问题反馈]").unwrap();
    app.wait_for("text:/打开链接失败/").unwrap();

    app.press("id:settings-nav-item-kernel").unwrap();
    app.wait_for_within("id:about-update-card", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("id:about-client-update-card").unwrap(),
        0
    );
    for selector in maintenance {
        assert_eq!(app.screen().count(selector).unwrap(), 1, "{selector}");
    }
    let nodes = app.screen().layout_nodes();
    let bounds = |id: &str| {
        nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some(id))
            .unwrap()
            .bounds
    };
    let update = bounds("about-update-card");
    let version = bounds("settings-kernel-version");
    let inspection = bounds("about-kernel-inspection-card");
    assert!(version.origin.y.0 >= update.origin.y.0);
    assert!(inspection.origin.y.0 >= update.origin.y.0 + update.size.height.0);
    assert!(bounds("geo-dir").origin.y.0 >= inspection.origin.y.0 + inspection.size.height.0);
    assert!(app.screen().enabled("role:button[从文件安装…]").unwrap());
    assert!(app.screen().enabled("role:button[检查可安装版本]").unwrap());
}

#[test]
fn first_file_install_confirms_and_rechecks_without_applying_geo_draft() {
    let _data = common::DataDirGuard::acquire("settings-first-file");
    unsafe { std::env::remove_var("XC_KERNEL_BIN") };
    let dir = xrz_app::data::data_dir();
    let picked = dir.join("picked-xun");
    std::fs::write(&picked, b"test file").unwrap();
    let mut app = start_section!(xrz_app::settings_window::SectionKernelHost);
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(760.0),
        nsh_core::Points(600.0),
    ))
    .unwrap();
    app.wait_for_within("role:button[检查可安装版本]", Duration::from_secs(10))
        .unwrap();
    let saved_geo = xrz_model::Store::new(&dir).load_settings().geo_asset_dir;
    app.clear("id:geo-dir").unwrap();
    app.type_text("id:geo-dir", "/tmp/unapplied-geo").unwrap();
    app.answer_dialogs_myself();
    app.on_open_dialog(vec![picked.clone()]).unwrap();
    for (button, answer) in [
        ("从文件安装…", "取消"),
        ("从文件安装…", "信任并安装"),
        ("重新选择内核文件…", "取消"),
    ] {
        app.press(&format!("role:button[{button}]")).unwrap();
        pump(&mut app);
        let message = app
            .pending_dialog()
            .expect("首次安装必须先确认")
            .message
            .as_deref()
            .unwrap();
        assert!(
            message.contains("picked-xun") && message.contains("运行") && message.contains("可信"),
            "{message}"
        );
        if answer == "信任并安装" {
            std::fs::write(&picked, b"file changed during confirmation").unwrap();
        }
        app.answer_dialog(nsh_testing::DialogAnswer::Press(answer.into()))
            .unwrap();
        if answer == "信任并安装" {
            app.wait_for_within("text:/所选文件已变化/", Duration::from_secs(5))
                .unwrap();
        }
        assert_eq!(
            app.screen().input_text("id:geo-dir").unwrap(),
            Some("/tmp/unapplied-geo")
        );
        assert_eq!(
            xrz_model::Store::new(&dir).load_settings().geo_asset_dir,
            saved_geo
        );
        assert!(!xrz_app::install::place_target(&dir).exists());
    }
    assert_eq!(app.screen().file_requests().len(), 3);
}

#[cfg(unix)]
#[test]
fn rollback_without_a_node_keeps_the_rollback_action_and_backup() {
    use std::os::unix::fs::PermissionsExt;

    let _data = common::DataDirGuard::acquire("settings-rollback");
    let dir = xrz_app::data::data_dir();
    let target = dir.join("current-xun");
    let backup = xrz_app::install::backup_path(&target);
    for (path, version) in [(&target, "0.6.0"), (&backup, "0.5.0")] {
        std::fs::write(path, format!("#!/bin/sh\necho 'xun {version}'\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    unsafe { std::env::set_var("XC_KERNEL_BIN", &target) };
    let mut app = start_section!(xrz_app::settings_window::SectionKernelHost);
    app.wait_for_within("role:button[回退到旧内核]", Duration::from_secs(10))
        .unwrap();
    app.press("role:button[回退到旧内核]").unwrap();
    app.wait_for_within("role:button[重试回退]", Duration::from_secs(5))
        .unwrap();
    app.press("role:button[重试回退]").unwrap();
    app.wait_for_within("text:/回退失败：还没有可用节点/", Duration::from_secs(5))
        .unwrap();
    assert!(app.screen().enabled("role:button[重试回退]").unwrap());
    assert_eq!(app.screen().count("role:button[检查更新]").unwrap(), 1);
    assert!(backup.exists());
    assert!(!dir.join("config.json").exists());
    std::fs::write(&backup, b"changed backup").unwrap();
    app.press("role:button[重试回退]").unwrap();
    app.wait_for_within("text:/旧内核备份已消失或变化/", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().enabled("role:button[重试回退]").unwrap());
    assert_eq!(app.screen().count("text:/已保留旧内核/").unwrap(), 0);
    assert_eq!(std::fs::read(&backup).unwrap(), b"changed backup");
    assert!(!dir.join("config.json").exists());
}

#[test]
fn settings_controls_preserve_scoped_drafts_across_window_remount() {
    let _data = common::DataDirGuard::acquire("settings-controls");
    let mut app = Headless::start(EngineConfig::new(Root::of::<
        xrz_app::settings_window::SettingsPreview,
    >()))
    .unwrap();
    app.wait_for_within("id:http-port", Duration::from_secs(10))
        .unwrap();
    assert!(!app.screen().enabled("保存端口").unwrap());
    app.clear("id:http-port").unwrap();
    app.type_text("id:http-port", "99999").unwrap();
    app.press("id:settings-nav-item-kernel").unwrap();
    app.type_text("id:geo-dir", "/tmp/editing").unwrap();
    app.press("收起设置").unwrap();
    app.wait_for_gone("id:geo-dir", Duration::from_secs(5))
        .unwrap();
    app.press("重开设置").unwrap();
    app.wait_for_within("id:geo-dir", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:geo-dir").unwrap(),
        Some("/tmp/editing")
    );
    app.press("放弃更改").unwrap();
    app.press("id:settings-nav-item-network").unwrap();
    assert_eq!(
        app.screen().input_text("id:http-port").unwrap(),
        Some("99999")
    );
    app.press("放弃更改").unwrap();
    assert!(!app.screen().enabled("保存端口").unwrap());
}

#[test]
fn switching_sections_preserves_geo_until_explicit_discard() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-draft-lifetime");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = Headless::start(EngineConfig::new(Root::of::<
        xrz_app::settings_window::DraftResetHost,
    >()))
    .unwrap();
    app.wait_for_within("id:geo-dir", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:geo-dir", "/tmp/xrz-draft-geo").unwrap();

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/先保存 geo 资产目录/", Duration::from_secs(10))
        .expect("目录草案未保存时不得把资产下载到旧目录");

    app.press("id:draft-to-general").unwrap();
    app.wait_for_within("text:/打开应用时启动内核/", Duration::from_secs(10))
        .unwrap();
    app.press("id:draft-to-kernel").unwrap();
    app.wait_for_within("id:geo-dir", Duration::from_secs(10))
        .unwrap();

    assert_eq!(
        app.screen().input_text("id:geo-dir").unwrap(),
        Some("/tmp/xrz-draft-geo")
    );
    app.press("id:draft-backfill").unwrap();
    app.wait_for_within("text:/目录已在后台更新/", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:geo-dir").unwrap(),
        Some("/tmp/xrz-draft-geo")
    );
    app.wait_for_gone("text:/先保存 geo 资产目录/", Duration::from_secs(10))
        .unwrap();
    app.press("放弃更改").unwrap();
    let _ = app.settle();
    assert_eq!(
        app.screen().input_text("id:geo-dir").unwrap(),
        Some("/tmp/xrz-backfilled-geo")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn geo_download_backfill_reaches_an_untouched_draft() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-geo-backfill");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = Headless::start(EngineConfig::new(Root::of::<
        xrz_app::settings_window::DraftResetHost,
    >()))
    .unwrap();
    app.wait_for_within("id:geo-dir", Duration::from_secs(10))
        .unwrap();
    app.press("id:draft-backfill").unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if app.screen().input_text("id:geo-dir").unwrap() == Some("/tmp/xrz-backfilled-geo") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "geo 下载回填后，未编辑过的草案应跟随已保存目录"
        );
        pump(&mut app);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kernel_section_rejects_missing_geo_dir() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-geo-invalid");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = start_section!(xrz_app::settings_window::SectionKernelHost);
    app.wait_for_within("资产目录", Duration::from_secs(10))
        .unwrap();

    app.type_text("id:geo-dir", "/definitely/not/a/real/dir")
        .unwrap();
    let _ = app.settle();
    assert!(
        !app.screen().matches("text:/geo 资产目录不存在/").unwrap(),
        "编辑中不应有行内错误（校验在保存时）"
    );
    common::wait_enabled(
        &mut app,
        "保存",
        true,
        "值有变化时保存应启用（判定交给保存时）",
    );
    app.press("保存").unwrap();
    app.wait_for_within("text:/geo 资产目录不存在/", Duration::from_secs(10))
        .expect("保存非法 geo 目录应行内报错");

    let settings = xrz_model::Store::new(&dir).load_settings();
    assert!(settings.geo_asset_dir.is_none(), "非法目录不应写入设置");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kernel_section_centers_idle_version_and_pads_disclosures() -> Result<(), String> {
    let _data = common::DataDirGuard::acquire("kernel-layout");
    let mut app = start_section!(xrz_app::settings_window::SectionKernelHost);
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(960.),
        nsh_core::Points(720.),
    ))?;
    app.wait_for("id:settings-kernel-version")?;
    for scale in [1., 1.5] {
        app.set_environment("内核设置字号", |env| env.font_scale = scale)?;
        app.settle();
        let bounds = |id: &str| app.screen().layout(id).unwrap().unwrap().bounds;
        let version = bounds("id:settings-kernel-version");
        let install = bounds("role:button[从文件安装…]");
        assert_eq!(app.screen().count("id:about-update-progress")?, 0);
        assert!(
            (version.center().y.0 - install.center().y.0).abs() <= 1.,
            "{version:?} {install:?}"
        );
        for name in ["内核更新凭据", "存储位置与恢复"] {
            let button = bounds(&format!("role:button[{name}]"));
            let label = bounds(&format!("text:{name}"));
            assert!(
                label.left().0 - button.left().0 >= 8.,
                "{name} {label:?} {button:?}"
            );
            assert!((label.center().y.0 - button.center().y.0).abs() <= 1.);
        }
    }
    Ok(())
}

#[test]
fn kernel_token_dialog_saves_to_settings() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("kernel-token");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = start_section!(xrz_app::settings_window::SectionKernelHost);
    app.wait_for_within("内核更新凭据", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("label:GitHub token"), Ok(0));
    app.press("内核更新凭据").unwrap();
    app.wait_for_within("GitHub token", Duration::from_secs(10))
        .unwrap();
    app.press("label:GitHub token").unwrap();
    app.wait_for_within("text:GitHub 只读 token", Duration::from_secs(10))
        .unwrap();
    super::assert_form_actions(&app, &["取消", "保存 token"]);
    app.type_text("id:kernel-token", "ghp_test_token").unwrap();
    pump(&mut app);
    app.press("保存 token").unwrap();
    pump(&mut app);
    app.wait_for_gone("text:GitHub 只读 token", Duration::from_secs(10))
        .unwrap();

    let saved = xrz_model::Store::new(&dir)
        .load_settings()
        .kernel_token
        .expect("保存后 settings.json 应有 token");
    assert_eq!(saved.as_str(), "ghp_test_token");

    app.press("label:GitHub token").unwrap();
    app.wait_for_within("text:已保存（…oken）", Duration::from_secs(10))
        .unwrap();
    app.press("取消").unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn diagnostics_section_saves_log_level() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-log-level");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = start_section!(xrz_app::settings_window::SectionDiagnosticsHost);
    app.wait_for_within("label:诊断视图：偏好", Duration::from_secs(10))
        .unwrap();
    app.press("label:诊断视图：偏好").unwrap();
    app.wait_for_within("记录级别", Duration::from_secs(10))
        .unwrap();

    app.press("label:记录级别：警告")
        .expect("日志级别应有分段按钮");
    app.press("保存").unwrap();
    app.wait_for_within("text:记录级别已保存", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("id:notification-toast"), Ok(0));
    assert_eq!(
        xrz_model::Store::new(&dir).load_settings().log_level,
        xrz_model::LogLevel::Warning,
        "日志级别应落盘"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn appearance_arrows_update_only_the_active_group_and_persist() -> Result<(), String> {
    use xrz_model::settings::AppearanceMode;
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("appearance-keyboard");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };
    let mut config = common::desktop_config(nsh_testing::windowed_root::<
        xrz_app::settings_window::SectionGeneralHost,
    >());
    config.environment.reduce_motion = true;
    config.clock = nsh_engine::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).map_err(|e| e.to_string())?;
    let system = "role:radio[外观模式：跟随系统]";
    let light = "role:radio[外观模式：浅色]";
    let dark = "role:radio[外观模式：深色]";
    let font = "role:radio[字体方案：现代精致]";
    app.wait_for(system)?;
    let initial = app.screen().view_style(system)?.unwrap().background_color;
    for _ in 0..app.screen().layout_nodes().len() {
        app.press_key("Tab")?;
        if app.screen().view_style(system)?.unwrap().background_color != initial {
            break;
        }
    }
    assert_ne!(
        app.screen().view_style(system)?.unwrap().background_color,
        initial
    );
    app.press_key("ArrowRight")?;
    wait_checked(&mut app, light, nsh_core::Checked::True, "方向键选择浅色");
    app.press_key("ArrowRight")?;
    wait_checked(&mut app, dark, nsh_core::Checked::True, "方向键选择深色");
    wait_settings(&mut app, &dir, "外观模式落盘", |s| {
        s.appearance == AppearanceMode::Dark
    });
    for id in [system, light] {
        assert_eq!(
            app.screen().accessibility_state(id)?.checked,
            Some(nsh_core::Checked::False)
        );
    }
    assert_eq!(
        app.screen().accessibility_state(font)?.checked,
        Some(nsh_core::Checked::True)
    );
    let first_accent = "role:radio[主题色：鼠尾草]";
    assert_eq!(
        app.screen().layout(first_accent)?.unwrap().bounds.size,
        app.screen().layout(system)?.unwrap().bounds.size,
        "主题色与外观选项应等宽等高"
    );
    let accent_rest = app
        .screen()
        .view_style(first_accent)?
        .unwrap()
        .background_color;
    app.press_key("Tab")?;
    assert_ne!(
        app.screen()
            .view_style(first_accent)?
            .unwrap()
            .background_color,
        accent_rest
    );
    app.press_key("ArrowRight")?;
    wait_settings(&mut app, &dir, "主题色落盘", |s| s.accent == "honey");
    wait_checked(
        &mut app,
        "role:radio[主题色：蜂蜜金]",
        nsh_core::Checked::True,
        "方向键选择主题色",
    );
    assert_eq!(
        app.screen().accessibility_state(dark)?.checked,
        Some(nsh_core::Checked::True)
    );
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
    Ok(())
}

#[test]
fn font_choice_previews_without_writing_and_survives_restart() {
    use xrz_model::settings::FontMode;
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-fonts");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };
    let store = xrz_model::Store::new(&dir);
    let mut app = start_section!(xrz_app::settings_window::SectionGeneralHost);
    let custom = "label:字体方案：自定义";
    let system = "label:字体方案：跟随系统";
    let modern = "label:字体方案：现代精致";
    app.wait_for_within(modern, Duration::from_secs(10))
        .unwrap();
    wait_checked(
        &mut app,
        modern,
        nsh_core::Checked::True,
        "默认选用现代精致",
    );
    app.press(system).unwrap();
    wait_settings(&mut app, &dir, "切换系统字体", |s| {
        s.fonts.mode == FontMode::System
    });
    app.press(custom).unwrap();
    app.wait_for_within("id:font-chinese", Duration::from_secs(5))
        .unwrap();
    app.type_text("id:font-latin", "Inter,Arial").unwrap();
    assert!(!app.screen().enabled("应用字体").unwrap());
    app.press("取消").unwrap();
    app.wait_for_gone("id:font-latin", Duration::from_secs(5))
        .unwrap();
    assert_eq!(store.load_settings().fonts.mode, FontMode::System);
    app.press(custom).unwrap();
    app.wait_for_within("id:font-latin", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().input_text("id:font-latin").unwrap(), Some(""));
    app.type_text("id:font-chinese", "思源黑体").unwrap();
    app.type_text("id:font-latin", "Inter").unwrap();
    app.type_text("id:font-mono", "Fira Code").unwrap();
    assert_eq!(store.load_settings().fonts.mode, FontMode::System);
    app.press("应用字体").unwrap();
    wait_settings(&mut app, &dir, "保存自定义字体", |s| {
        s.fonts.mode == FontMode::Custom
    });
    drop(app);
    let mut app = start_section!(xrz_app::settings_window::SectionGeneralHost);
    app.wait_for_within(custom, Duration::from_secs(10))
        .unwrap();
    wait_checked(&mut app, custom, nsh_core::Checked::True, "恢复自定义方案");
    for name in ["思源黑体", "Inter", "Fira Code"] {
        app.wait_for_within(&format!("text:{name}"), Duration::from_secs(5))
            .unwrap();
    }
    app.press("编辑字体…").unwrap();
    app.wait_for_within("id:font-mono", Duration::from_secs(5))
        .unwrap();
    for (field, expected) in [
        ("chinese", "思源黑体"),
        ("latin", "Inter"),
        ("mono", "Fira Code"),
    ] {
        assert_eq!(
            app.screen()
                .input_text(&format!("id:font-{field}"))
                .unwrap(),
            Some(expected)
        );
    }
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:font-mono", Duration::from_secs(5))
        .unwrap();
    app.press(modern).unwrap();
    wait_checked(&mut app, modern, nsh_core::Checked::True, "恢复现代精致");
    wait_settings(&mut app, &dir, "恢复默认方案", |s| {
        s.fonts.mode == FontMode::Modern && s.fonts.latin == "Inter"
    });
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn general_switches_save_immediately() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-general");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let store = xrz_model::Store::new(&dir);
        let mut settings = store.load_settings();
        settings.start_minimized = true;
        store.save_settings(&settings).unwrap();
    }

    let mut app = start_section!(xrz_app::settings_window::SectionGeneralHost);
    app.wait_for_within("label:打开应用时启动内核", Duration::from_secs(10))
        .unwrap();
    assert!(
        !xrz_model::Store::new(&dir).load_settings().auto_connect,
        "默认不开自动连接"
    );

    let scope = "text:/系统代理单独开启/";
    let positions = |app: &Headless| {
        ["role:switch[打开应用时启动内核]", "text:关闭主窗口"]
            .map(|id| app.screen().layout(id).unwrap().unwrap().bounds)
    };
    let initial = positions(&app);
    let title = app
        .screen()
        .layout("text:打开应用时启动内核")
        .unwrap()
        .unwrap()
        .bounds;
    assert!((title.center().y.0 - initial[0].center().y.0).abs() <= 1.0);
    for name in ["退出应用", "隐藏到托盘"] {
        let selector = format!("role:radio[关闭主窗口：{name}]");
        assert!(
            app.screen()
                .layout(&selector)
                .unwrap()
                .unwrap()
                .bounds
                .size
                .height
                .0
                >= 32.
        );
    }
    assert_eq!(app.screen().count(scope), Ok(0));
    app.press("label:打开应用时启动内核").unwrap();
    wait_settings(&mut app, &dir, "开启后应即时落盘", |s| {
        s.auto_connect
    });
    app.wait_for_within(scope, Duration::from_secs(5)).unwrap();
    assert_eq!(positions(&app), initial);

    app.press("label:打开应用时启动内核").unwrap();
    wait_settings(&mut app, &dir, "关闭后也应即时落盘", |s| {
        !s.auto_connect
    });
    app.wait_for_gone(scope, Duration::from_secs(5)).unwrap();
    assert_eq!(positions(&app), initial);

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        app.wait_for_within("label:启动方式：最小化", Duration::from_secs(10))
            .unwrap();
        app.press("label:启动方式：最小化").unwrap();
        wait_settings(&mut app, &dir, "开启后应即时落盘", |s| {
            s.start_minimized
        });
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        app.wait_for_gone("label:启动方式：最小化", Duration::from_secs(5))
            .unwrap();
        assert!(xrz_model::Store::new(&dir).load_settings().start_minimized);
    }
    app.press("label:后台异常通知").unwrap();
    wait_settings(&mut app, &dir, "关闭后台通知", |s| {
        !s.background_alerts
    });
    app.press("label:后台异常通知").unwrap();
    wait_settings(&mut app, &dir, "恢复后台通知", |s| {
        s.background_alerts
    });

    use xrz_model::settings::AppearanceMode;
    for (label, mode) in [
        ("浅色", AppearanceMode::Light),
        ("跟随系统", AppearanceMode::System),
        ("深色", AppearanceMode::Dark),
    ] {
        let selector = format!("label:外观模式：{label}");
        app.press(&selector).unwrap();
        wait_checked(
            &mut app,
            &selector,
            nsh_core::Checked::True,
            "当前外观应选中",
        );
        wait_settings(&mut app, &dir, "外观模式应即时保存", |s| {
            s.appearance == mode
        });
    }
    for (label, id) in [
        ("蜂蜜金", "honey"),
        ("石墨", "graphite"),
        ("鼠尾草", "sage"),
    ] {
        let selector = format!("label:主题色：{label}");
        app.press(&selector).unwrap();
        wait_checked(
            &mut app,
            &selector,
            nsh_core::Checked::True,
            "当前色样应选中",
        );
        wait_settings(&mut app, &dir, "主题色应即时保存", |s| {
            s.accent == id && s.appearance == AppearanceMode::Dark
        });
    }
    drop(app);
    let mut reopened = start_section!(xrz_app::settings_window::SectionGeneralHost);
    reopened
        .wait_for_within("label:外观模式：深色", Duration::from_secs(10))
        .unwrap();
    wait_checked(
        &mut reopened,
        "label:外观模式：深色",
        nsh_core::Checked::True,
        "重启后恢复外观",
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn close_to_tray_switch_preserves_preference_without_tray_binding() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-close-to-tray");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let store = xrz_model::Store::new(&dir);
    assert!(
        store.load_settings().close_to_tray,
        "默认关闭窗口时隐藏到托盘"
    );
    assert!(
        !store.load_settings().start_minimized,
        "启动时最小化默认关闭且独立保存"
    );

    let mut app = start_section!(xrz_app::settings_window::SectionGeneralHost);
    let selector = "label:关闭主窗口：隐藏到托盘";
    app.wait_for_within(selector, Duration::from_secs(10))
        .unwrap();
    assert!(!app.screen().enabled(selector).unwrap());
    app.wait_for_within("text:/不支持托盘隐藏/", Duration::from_secs(10))
        .unwrap();
    assert!(app.press(selector).is_err(), "不支持隐藏到托盘时开关应禁用");
    assert!(
        store.load_settings().close_to_tray,
        "禁用时不应改写已保存偏好"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_connect_connects_the_last_node_on_startup() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过启动自动连接");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };

    let (data_dir, socks_port) = common::preset_data_dir("auto-connect-on", &["香港 01"]);
    set_auto_connect(&data_dir, true);

    let mut app = start_app();
    if let Err(error) = app.wait_for_within("运行中", Duration::from_secs(20)) {
        if app.press("查看诊断…").is_ok() {
            let _ = app.press("label:诊断视图：日志");
            let _ = app.wait_for_within("role:button[日志操作]", Duration::from_secs(3));
        }
        panic!(
            "自动启动内核失败：{error}；隔离测试诊断：{:?}",
            app.screen().texts()
        );
    }
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", socks_port)).is_ok(),
        "自动连接后 SOCKS 入站 127.0.0.1:{socks_port} 应可连接"
    );

    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", Duration::from_secs(15))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn auto_connect_without_a_node_stays_stopped() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("auto-connect-empty", &[]);
    set_auto_connect(&data_dir, true);

    let mut app = start_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert!(
        app.screen().matches("已停止").expect("查舞台相位词"),
        "没有节点时应保持已停止"
    );
    assert!(
        !app.screen().matches("异常").expect("查舞台相位词"),
        "没有节点时不应进入异常态"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn start_minimized_startup_stays_healthy() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-start-minimized");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let store = xrz_model::Store::new(&dir);
    let mut settings = store.load_settings();
    settings.start_minimized = true;
    store.save_settings(&settings).expect("保存设置");

    let mut app = start_app();
    app.first_render().expect("启动主窗");
    let initial = app.window_state("main").unwrap().expect("主窗应已创建");
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        assert!(initial.minimized, "启动偏好应使主窗最小化");
        app.reopen().expect("唤回最小化的主窗");
    } else {
        assert!(initial.visible && !initial.minimized, "主窗应保持显示");
    }
    app.wait_for_within("已停止", Duration::from_secs(20))
        .expect("启动最小化偏好不应影响启动");
    let state = app.window_state("main").unwrap().expect("主窗仍应打开");
    assert!(state.visible && !state.minimized);
    assert!(store.load_settings().start_minimized);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inputs_expose_accessible_names() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-input-labels");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let mut app = start_section!(xrz_app::settings_window::SectionNetworkHost);
    app.wait_for_within("label:SOCKS5 端口", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("label:HTTP 端口", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("label:绕过列表", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

#[derive(Default)]
struct FakeLoginItem {
    enabled: std::sync::Mutex<bool>,
    pending: bool,
    written: std::sync::Mutex<Vec<bool>>,
}

impl nsh_core::desktop::LoginItemBackend for FakeLoginItem {
    fn status(&self) -> std::io::Result<nsh_core::desktop::LoginItemStatus> {
        use nsh_core::desktop::LoginItemStatus;
        Ok(if *self.enabled.lock().unwrap() {
            LoginItemStatus::Enabled
        } else if self.pending {
            LoginItemStatus::RequiresApproval
        } else {
            LoginItemStatus::Disabled
        })
    }

    fn set(&self, enabled: bool) -> std::io::Result<nsh_core::desktop::LoginItemStatus> {
        self.written.lock().unwrap().push(enabled);
        *self.enabled.lock().unwrap() = enabled && !self.pending;
        self.status()
    }
}

fn wait_checked(app: &mut Headless, selector: &str, want: nsh_core::Checked, msg: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let checked = app
            .screen()
            .accessibility_state(selector)
            .expect("读取开关状态")
            .checked;
        if checked == Some(want) {
            return;
        }
        assert!(Instant::now() < deadline, "{msg}（当前 {checked:?}）");
        pump(app);
    }
}

#[test]
fn login_at_startup_switch_follows_the_system_login_item() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-login-item");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let backend = std::sync::Arc::new(FakeLoginItem {
        enabled: std::sync::Mutex::new(true),
        ..FakeLoginItem::default()
    });
    let login_item: std::sync::Arc<dyn nsh_core::desktop::LoginItemBackend> = backend.clone();
    let mut app = Headless::start(EngineConfig {
        login_item: Some(login_item),
        ..EngineConfig::new(Root::of::<xrz_app::settings_window::SectionGeneralHost>())
    })
    .unwrap();

    app.wait_for_within("label:登录时启动", Duration::from_secs(10))
        .unwrap();
    wait_checked(
        &mut app,
        "role:switch[登录时启动]",
        nsh_core::Checked::True,
        "系统已登记登录项时开关应显示开启",
    );

    app.press("role:switch[登录时启动]").unwrap();
    wait_checked(
        &mut app,
        "role:switch[登录时启动]",
        nsh_core::Checked::False,
        "关闭后应显示系统报告的状态",
    );
    assert_eq!(*backend.written.lock().unwrap(), vec![false]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn login_at_startup_switch_shows_pending_approval_as_not_on() {
    let _guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("settings-login-pending");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };

    let backend = std::sync::Arc::new(FakeLoginItem {
        pending: true,
        ..FakeLoginItem::default()
    });
    let login_item: std::sync::Arc<dyn nsh_core::desktop::LoginItemBackend> = backend;
    let mut app = Headless::start(EngineConfig {
        login_item: Some(login_item),
        ..EngineConfig::new(Root::of::<xrz_app::settings_window::SectionGeneralHost>())
    })
    .unwrap();

    app.wait_for_within("label:登录时启动", Duration::from_secs(10))
        .unwrap();
    wait_checked(
        &mut app,
        "role:switch[登录时启动]",
        nsh_core::Checked::False,
        "待批准不算开启",
    );
    app.wait_for_gone("text:正在读取登录项…", Duration::from_secs(5))
        .unwrap();
    app.press("role:switch[登录时启动]").unwrap();
    app.wait_for_within(
        "text:请在系统启动项中批准登录时启动",
        Duration::from_secs(5),
    )
    .unwrap();
    wait_checked(
        &mut app,
        "role:switch[登录时启动]",
        nsh_core::Checked::False,
        "系统批准前仍显示关闭",
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[cfg(unix)]
fn configuration_write_failure_retires_the_previous_port_repair() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制，跳过启动诊断归属验证");
        return;
    };
    guard.set_kernel(&kernel);
    let (dir, _) = common::preset_data_dir("port-retry", &["本地测试"]);
    let port = xrz_model::Store::new(&dir).load_settings().http_port;
    let _occupied = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    set_auto_connect(&dir, true);
    let mut app = start_app();
    app.wait_for_within("id:repair-port", Duration::from_secs(12))
        .unwrap();
    let binding = format!("text:HTTP {port} 绑定失败");
    app.wait_for(&binding).unwrap();
    assert!(app.screen().enabled("id:edit-failed-port").unwrap());

    let config = dir.join("config.json");
    std::fs::remove_file(&config).unwrap();
    std::fs::create_dir(&config).unwrap();
    app.press("id:console-bigswitch").unwrap();
    app.wait_for_within("启动失败", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("id:repair-port").unwrap(), 0);
    assert_eq!(app.screen().count(&binding).unwrap(), 0);
    assert_eq!(app.screen().count("id:edit-failed-port").unwrap(), 0);
    assert_eq!(app.screen().count("text:/写入配置失败/").unwrap(), 0);
    app.press("role:button[查看诊断…]").unwrap();
    app.wait_for_within("text:/写入配置失败/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().count("id:diagnostic-kernel-failure").unwrap(),
        1
    );
    app.press("role:button[预览报告…]").unwrap();
    app.wait_for_within("id:diagnostic-preview", Duration::from_secs(5))
        .unwrap();
    for json in [false, true] {
        if json {
            app.press("label:报告格式：JSON").unwrap();
        }
        let report = app.screen().match_texts("id:diagnostic-preview").unwrap();
        assert_eq!(report.len(), 1);
        assert!(report[0].contains("启动失败"));
        assert!(!report[0].contains("写入配置失败"));
        assert!(!report[0].contains("config.json"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&report[0]).is_ok(),
            json
        );
    }
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[cfg(unix)]
fn occupied_http_port_opens_the_failed_field_and_returns_to_retry() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制，跳过端口修复验证");
        return;
    };
    guard.set_kernel(&kernel);
    let (dir, _) = common::preset_data_dir("port-recovery", &["本地测试"]);
    let store = xrz_model::Store::new(&dir);
    let port = store.load_settings().http_port;
    let address = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    set_auto_connect(&dir, true);
    let mut app = start_app();
    app.wait_for_within("id:repair-port", Duration::from_secs(12))
        .unwrap();
    app.wait_for_within("检查 HTTP 端口…", Duration::from_secs(2))
        .unwrap();
    let binding = format!("text:HTTP {port} 绑定失败");
    app.wait_for_within(&binding, Duration::from_secs(2))
        .unwrap();
    app.press("role:button[修改 HTTP 端口]").unwrap();
    let hint = format!("text:上次启动时，{port} 绑定失败");
    app.wait_for_within(&hint, Duration::from_secs(5)).unwrap();
    assert_eq!(
        app.screen().input_text("id:http-port").unwrap(),
        Some(port.to_string().as_str())
    );
    app.press("返回控制台").unwrap();
    app.wait_for_within(&binding, Duration::from_secs(5))
        .unwrap();
    assert!(app.screen().shows("启动失败"));
    app.press("id:console-section-stats-head").unwrap();
    app.wait_for_within(
        &format!("role:button[复制 HTTP 地址 127.0.0.1:{port}，绑定失败]"),
        Duration::from_secs(2),
    )
    .unwrap();
    assert_eq!(app.screen().count("id:edit-failed-port").unwrap(), 0);
    app.press("id:repair-port").unwrap();
    app.wait_for_within("id:http-port", Duration::from_secs(5))
        .unwrap();
    app.press_key("mod+a").unwrap();
    app.press_key("backspace").unwrap();
    assert_eq!(app.screen().input_text("id:http-port").unwrap(), Some(""));
    assert!(!app.screen().enabled("返回控制台").unwrap());
    assert!(app.screen().matches(&hint).unwrap());
    let replacement = common::free_ports(1)[0];
    app.type_text("id:http-port", &replacement.to_string())
        .unwrap();
    let settings = store.settings_path();
    let backup = dir.join("settings-before-repair.json");
    std::fs::rename(&settings, &backup).unwrap();
    std::fs::create_dir(&settings).unwrap();
    app.press("保存端口").unwrap();
    app.wait_for_within("role:button[查看记录…]", Duration::from_secs(2))
        .unwrap();
    app.press("role:button[查看记录…]").unwrap();
    app.wait_for_within("text:设置保存失败", Duration::from_secs(2))
        .unwrap();
    app.wait_for_within("text:/保存设置失败：.+/", Duration::from_secs(2))
        .unwrap();
    app.press("role:button[关闭]").unwrap();
    app.wait_for_gone("id:error-record-card", Duration::from_secs(2))
        .unwrap();
    assert!(app.screen().shows("启动失败"));
    assert!(app.screen().shows("端口未保存"));
    assert!(app.screen().matches(&hint).unwrap());
    assert!(!app.screen().enabled("返回控制台").unwrap());
    assert!(!app.screen().shows("HTTP 端口已保存"));
    assert_eq!(
        app.screen().input_text("id:http-port").unwrap(),
        Some(replacement.to_string().as_str())
    );
    std::fs::remove_dir(&settings).unwrap();
    std::fs::rename(&backup, &settings).unwrap();
    assert_eq!(store.load_settings().http_port, port);
    app.press("保存端口").unwrap();
    app.wait_for_within("text:HTTP 端口已保存", Duration::from_secs(2))
        .unwrap();
    assert_eq!(store.load_settings().http_port, replacement);
    assert!(!app.screen().matches(&hint).unwrap());
    app.press("返回控制台").unwrap();
    app.wait_for_within("已停止", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("id:repair-port").unwrap(), 0);
    assert_eq!(app.screen().count("id:console-failure-actions").unwrap(), 0);
    assert!(
        app.screen()
            .matches(&format!(
                "role:button[复制 HTTP 地址 127.0.0.1:{replacement}，未监听]"
            ))
            .unwrap()
    );
    app.press("id:console-bigswitch").unwrap();
    app.wait_for_within("运行中", Duration::from_secs(12))
        .unwrap();
    app.press("id:console-bigswitch").unwrap();
    app.wait_for_within("已停止", Duration::from_secs(12))
        .unwrap();
    drop(app);
    drop(address);
    std::fs::remove_dir_all(dir).unwrap();
}
