mod common;

use nsh_core::desktop::{DesktopCommand, WindowAttributes, WindowEvent, WindowRequest};
use nsh_core::platform::Os;
use nsh_core::prelude::{px, size};
use nsh_core::{Command, EventKind, EventPayload, NodeId};
use nsh_engine::{Bundle, EngineConfig};
use nsh_testing::Headless;
use std::time::{Duration, Instant};
use xrz_model::ConsoleView;

const READY: Duration = Duration::from_secs(15);

fn isolated(tag: &str) -> common::DataDirGuard {
    let guard = common::DataDirGuard::acquire(tag);
    let bin = guard.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let source = common::pinned_kernel_bin().expect("需要固定内核 bin/xun");
    let kernel = bin.join(source.file_name().unwrap());
    std::fs::copy(source, &kernel).unwrap();
    guard.set_kernel(&kernel);
    guard
}

fn desktop() -> Headless {
    desktop_on(Os::Linux)
}

fn desktop_config(os: Os) -> EngineConfig {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../../nsh.json")).unwrap();
    let source = Bundle::source(include_str!(env!("XRZ_UI_SOURCE")).to_owned())
        .with_capabilities_json(Some(include_str!(env!("XRZ_UI_POLICY"))))
        .expect("混合入口能力清单")
        .with_main_window(Some(&manifest["window"].to_string()));
    let viewport = source
        .main_window
        .as_ref()
        .and_then(|window| window.default_size)
        .expect("主窗启动尺寸");
    let mut config = EngineConfig::new(source);
    config.ui_sets = vec![
        nsh_base::registry_of([nsh_base::parts::core as nsh_base::parts::Part]),
        xrz_app::__nsh_native_module(),
        nsh_ui::__nsh_native_module(),
    ];
    config.environment.os = os;
    config.viewport = viewport;
    config
}

fn desktop_on(os: Os) -> Headless {
    let mut app = Headless::start(desktop_config(os)).unwrap();
    app.wait_for_within("id:console-stage", READY).unwrap();
    assert_eq!(app.window_ids().unwrap(), ["main"]);
    app
}

fn select_view(app: &mut Headless, view: ConsoleView) {
    app.press("id:console-menu").unwrap();
    let item = format!("role:menuitemradio[{}]", view.label());
    app.wait_for_within(&item, READY).unwrap();
    app.press(&item).unwrap();
    app.wait_for_gone(&item, READY).unwrap();
}

#[track_caller]
fn check_main_window(app: &mut Headless, width: f32, x: f32, frames: &[(f32, f32)]) -> NodeId {
    let _ = app.settle();
    let state = app.window_state("main").unwrap().expect("主窗已打开");
    let expected = size(px(width), px(720.0));
    assert_eq!(state.content_bounds.size, expected);
    assert_eq!(state.bounds.origin.x, px(x));
    assert_eq!(state.bounds.origin.y, px(180.0));
    let mut main = None;
    let mut attributes = WindowAttributes::default();
    let mut positions = Vec::new();
    for (id, command) in app.screen().commands() {
        let Command::Desktop(command) = command else {
            continue;
        };
        match &**command {
            DesktopCommand::OpenWindow(open) if open.options.id == "main" => {
                assert!(main.replace(*id).is_none(), "切换视图不应重建主窗");
                attributes = open.options.attributes.clone();
            }
            DesktopCommand::SetAttributes(diff) if Some(*id) == main => attributes.merge(diff),
            DesktopCommand::Request(WindowRequest::SetBounds(frame)) if Some(*id) == main => {
                assert_eq!(attributes.min_size, Some(Some(size(px(560.0), px(720.0)))));
                assert_eq!(attributes.max_size, Some(Some(size(px(960.0), px(720.0)))));
                assert_eq!(attributes.resizable, Some(false));
                assert_eq!(attributes.maximizable, Some(false));
                positions.push((frame.x.expect("横坐标").0, frame.width.expect("宽度").0));
            }
            _ => {}
        }
    }
    assert_eq!(positions, frames);
    assert_eq!(attributes.min_size, Some(Some(expected)));
    assert_eq!(attributes.max_size, Some(Some(expected)));
    assert_eq!(attributes.resizable, Some(false));
    assert_eq!(attributes.maximizable, Some(false));
    main.expect("主窗创建命令")
}

#[test]
fn saved_view_centers_and_locks_the_main_window_once_per_launch() {
    let guard = isolated("hybrid-window");
    let store = xrz_model::Store::new(guard.path());
    common::preset_nodes(&store, &["视图测试"]);
    let controls = |app: &Headless| {
        [
            "id:console-stage",
            "id:console-bigswitch",
            "id:console-choices",
        ]
        .map(|selector| app.screen().id(selector).unwrap())
    };
    let mut app = desktop_on(Os::Windows);
    check_main_window(&mut app, 560.0, 680.0, &[]);
    let original = controls(&app);
    select_view(&mut app, ConsoleView::Advanced);
    app.wait_for_within("id:console-panel", READY).unwrap();
    check_main_window(&mut app, 960.0, 480.0, &[(480.0, 960.0)]);
    assert_eq!(controls(&app), original);
    common::wait_for_saved_view(&mut app, guard.path(), ConsoleView::Advanced);
    drop(app);

    let mut app = desktop_on(Os::Windows);
    app.wait_for_within("id:console-panel", READY).unwrap();
    let main = check_main_window(&mut app, 960.0, 480.0, &[(480.0, 960.0)]);
    let restored = controls(&app);
    let mut moved = app.window_state("main").unwrap().unwrap();
    moved.bounds.origin.x = px(120.0);
    moved.content_bounds.origin.x = px(120.0);
    moved.placement.bounds = moved.bounds;
    app.engine().control().dispatch_event(
        main,
        EventKind::Window,
        EventPayload::Window(Box::new(WindowEvent::State(Box::new(moved)))),
    );
    select_view(&mut app, ConsoleView::Default);
    app.wait_for_gone("id:console-panel", READY).unwrap();
    check_main_window(&mut app, 560.0, 320.0, &[(480.0, 960.0), (320.0, 560.0)]);
    assert_eq!(controls(&app), restored);
    common::wait_for_saved_view(&mut app, guard.path(), ConsoleView::Default);
}

#[test]
fn without_window_reports_only_explicit_view_changes_resize_the_window() {
    use nsh_core::desktop::{WindowBackend, WindowFrame};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct SilentWindow {
        frames: Mutex<Vec<WindowFrame>>,
        limits: Mutex<WindowAttributes>,
    }

    impl WindowBackend for SilentWindow {
        fn command(&self, _: NodeId, command: &DesktopCommand) {
            match command {
                DesktopCommand::Request(WindowRequest::SetBounds(frame)) => {
                    self.frames.lock().unwrap().push(*frame);
                }
                DesktopCommand::SetAttributes(diff) => self.limits.lock().unwrap().merge(diff),
                _ => {}
            }
        }
    }

    let guard = isolated("hybrid-window-no-reports");
    xrz_model::Store::new(guard.path())
        .save_settings(&xrz_model::Settings {
            console_view: ConsoleView::Advanced,
            ..Default::default()
        })
        .unwrap();
    let window = Arc::new(SilentWindow::default());
    let mut config = desktop_config(Os::Windows);
    config.windows = Some(window.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("id:console-menu", READY).unwrap();
    let _ = app.settle();
    assert!(window.frames.lock().unwrap().is_empty());
    assert!(window.limits.lock().unwrap().min_size.is_none());
    assert!(window.limits.lock().unwrap().max_size.is_none());
    select_view(&mut app, ConsoleView::Default);
    common::wait_for_saved_view(&mut app, guard.path(), ConsoleView::Default);
    select_view(&mut app, ConsoleView::Advanced);
    common::wait_for_saved_view(&mut app, guard.path(), ConsoleView::Advanced);
    let frames = window.frames.lock().unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].width, Some(px(560.0)));
    assert_eq!(frames[1].width, Some(px(960.0)));
    assert!(frames.iter().all(|frame| frame.x.is_none()));
}

#[test]
fn settings_records_are_shared_but_the_dialog_closes_with_its_window() {
    let guard = isolated("hybrid-records");
    std::fs::write(guard.path().join("settings.json"), "[]").unwrap();
    let mut app = desktop();
    app.wait_for_within("id:error-record-entry", READY).unwrap();
    app.press("id:error-record-entry").unwrap();
    app.wait_for_within("id:error-record-card", READY).unwrap();
    app.press("id:error-record-card >> role:button[关闭]")
        .unwrap();
    app.wait_for_gone("id:error-record-card", READY).unwrap();
    for first in [true, false] {
        app.press("id:console-menu").unwrap();
        app.press("role:menuitem[设置…]").unwrap();
        app.wait_for_within("id:settings-nav-item-diagnostics", READY)
            .unwrap();
        if first {
            app.press("id:settings-nav-item-diagnostics").unwrap();
        }
        app.wait_for_within("id:diagnostic-probe", READY).unwrap();
        assert_eq!(app.screen().count("id:error-record-card").unwrap(), 0);
        assert_eq!(
            app.screen()
                .count("id:settings-content >> id:error-record-entry")
                .unwrap(),
            1
        );
        if first {
            app.press("id:settings-content >> id:error-record-entry")
                .unwrap();
            app.wait_for_within("id:error-record-card", READY).unwrap();
        }
        app.press_window_close("settings").unwrap();
        app.wait_for_gone("id:settings-rail", READY).unwrap();
        assert_eq!(app.window_ids().unwrap(), ["main"]);
    }
    app.press("id:error-record-entry").unwrap();
    app.wait_for_within("id:error-record-card", READY).unwrap();
    app.answer_dialogs_myself();
    for answer in ["取消", "移除"] {
        app.press("id:error-record-card >> role:button[移除]")
            .unwrap();
        assert!(app.pending_dialog().is_some());
        app.answer_dialog(nsh_testing::DialogAnswer::Press(answer.into()))
            .unwrap();
    }
    app.wait_for_within("text:暂无错误记录", READY).unwrap();
    app.press("id:error-record-card >> role:button[关闭]")
        .unwrap();
    app.wait_for_gone("id:error-record-entry", READY).unwrap();
}

#[test]
fn network_rejects_invalid_ports_and_reloads_the_saved_value() {
    let guard = isolated("hybrid-ports");
    let store = xrz_model::Store::new(guard.path());
    let mut settings = xrz_model::Settings::default();
    store.save_settings(&settings).unwrap();
    let before = std::fs::read(store.settings_path()).unwrap();
    let open_network = || {
        let mut app = desktop();
        app.press("id:console-menu").unwrap();
        app.press("role:menuitem[设置…]").unwrap();
        app.wait_for_within("id:settings-nav-item-network", READY)
            .unwrap();
        app.press("id:settings-nav-item-network").unwrap();
        app.wait_for_within("id:http-port", READY).unwrap();
        app
    };
    let mut app = open_network();
    app.clear("id:http-port").unwrap();
    app.type_text("id:http-port", "99999").unwrap();
    app.press("保存端口").unwrap();
    let error = "text:/HTTP 端口需为 1–65535 的整数/";
    app.wait_for_within(error, READY).unwrap();
    assert_eq!(std::fs::read(store.settings_path()).unwrap(), before);
    settings.http_port = 19999;
    let value = settings.http_port.to_string();
    app.clear("id:http-port").unwrap();
    app.type_text("id:http-port", &value).unwrap();
    app.wait_for_gone(error, READY).unwrap();
    app.press("保存端口").unwrap();
    app.wait_for_within("text:HTTP 端口已保存", READY).unwrap();
    assert_eq!(store.load_settings(), settings);
    drop(app);
    let app = open_network();
    assert_eq!(
        app.screen().input_text("id:http-port").unwrap(),
        Some(value.as_str())
    );
    assert!(!app.screen().enabled("保存端口").unwrap());
}

#[test]
fn unselected_node_requires_an_explicit_choice_and_stays_stopped() {
    let guard = isolated("hybrid-unselected");
    let store = xrz_model::Store::new(guard.path());
    let node = common::unreachable_reality_node("回环节点", "unselected");
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    let mut app = desktop();
    let guidance = "id:console-unselected-guidance";
    app.wait_for_within(guidance, READY).unwrap();
    assert!(!app.screen().enabled("role:switch[本地内核]").unwrap());
    assert_eq!(app.screen().count("id:console-import-first").unwrap(), 0);
    app.press("id:console-unselected-guidance >> role:button[选择节点…]")
        .unwrap();
    app.wait_for_within("id:quick-switch", READY).unwrap();
    app.press("text:回环节点").unwrap();
    app.wait_for_gone(guidance, READY).unwrap();
    app.wait_for_within("id:console-profile >> text:回环节点", READY)
        .unwrap();
    app.wait_for_within("已停止", READY).unwrap();
    assert_eq!(store.load_settings().current_node, Some(node.id));
}

#[test]
fn running_switch_persists_and_quit_releases_the_listener() {
    let guard = isolated("hybrid-switch");
    let kernel = xrz_core::locate_kernel(guard.path()).unwrap();
    assert!(kernel.starts_with(guard.path()));
    let expected = include_str!("../../../KERNEL_VERSION").trim();
    assert_eq!(
        xrz_app::update::installed_version(&kernel).unwrap(),
        xrz_core::update::Version::parse(expected).unwrap()
    );
    let store = xrz_model::Store::new(guard.path());
    let port = common::preset_nodes(&store, &["回环甲", "回环乙"]);
    let mut nodes = store.load_nodes();
    nodes[1].port = 2;
    store.save_nodes(&nodes).unwrap();
    let mut app = desktop();
    app.wait_for_within("已停止", READY).unwrap();
    app.press("role:switch[本地内核]").unwrap();
    let addr = format!("127.0.0.1:{port}");
    let ready = || xrz_core::probe_socks5_inbound(&addr, Duration::from_secs(1)).handshake_ok();
    let pidfile = guard.path().join(xrz_core::PIDFILE_NAME);
    let outbound_port = || {
        let bytes = std::fs::read(guard.path().join("config.json")).unwrap();
        let config: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        config["outbounds"][0]["settings"]["vnext"][0]["port"]
            .as_u64()
            .unwrap()
    };
    app.wait_for_within("运行中", Duration::from_secs(30))
        .unwrap();
    assert!(ready());
    assert_eq!(outbound_port(), 1);
    let first = std::fs::read(&pidfile).unwrap();
    app.press("id:console-node-switch").unwrap();
    app.wait_for_within("id:quick-switch", READY).unwrap();
    app.press("text:回环乙").unwrap();
    app.wait_for_within("text:已切换到 回环乙", Duration::from_secs(30))
        .unwrap();
    assert!(ready());
    assert_eq!(outbound_port(), 2);
    assert_ne!(std::fs::read(&pidfile).unwrap(), first);
    assert_eq!(
        store.load_settings().current_node,
        Some(nodes[1].id.clone())
    );
    app.quit_request().unwrap();
    let deadline = Instant::now() + READY;
    while !app.quit() {
        assert!(Instant::now() < deadline, "未完成退出清理");
        app.wait(Duration::from_millis(20)).unwrap();
    }
    assert!(std::net::TcpStream::connect(&addr).is_err());
    assert!(!pidfile.exists());
}
