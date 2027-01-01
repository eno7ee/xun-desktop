use crate::common::{self, wait_for_saved_view};
use crate::console_min_window::assert_toast_floats_in_toolbar;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_core::desktop::{DesktopCommand, WindowRequest};
use nsh_core::{Command, MountItem, NodeId, Outline, Points, Size};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_model::ConsoleView;

fn layout_bounds(app: &Headless, test_id: &str) -> nsh_core::Bounds<Points> {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("缺少 {test_id}"))
        .bounds
}

fn console_control_anchor(app: &Headless, test_id: &str) -> (NodeId, Points) {
    let selector = format!("id:{test_id}");
    let id = app
        .screen()
        .id(&selector)
        .unwrap_or_else(|error| panic!("定位 {test_id} 失败：{error}"));
    (id, layout_bounds(app, test_id).origin.y)
}

#[test]
fn desktop_view_switch_resizes_only_the_main_window_and_restores_the_saved_mode() {
    let _guard = common::EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("app-view-size", &["香港 01", "日本 02"]);
    let start = || {
        let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
        config.environment.os = nsh_core::platform::Os::Windows;
        config.environment.pixel_ratio = 1.5;
        let mut app = Headless::start(config).unwrap();
        app.wait_for_within("更多操作", Duration::from_secs(10))
            .unwrap();
        app.wait_for_within("id:console-bigswitch", Duration::from_secs(10))
            .unwrap();
        let _ = app.settle();
        app
    };
    let window_metrics = |app: &mut Headless, id: &str| {
        let state = app.window_state(id).unwrap().expect("窗口已打开");
        (state.content_bounds.size, state.bounds.origin)
    };
    let check = |app: &mut Headless, id, width| {
        let (size, origin) = window_metrics(app, id);
        assert_eq!(size, Size::new(Points(width), Points(720.0)));
        if id == "main" {
            assert_eq!(
                (origin.x, origin.y),
                (
                    Points((1920.0 - width) / 2.0),
                    Points((1080.0 - 720.0) / 2.0)
                ),
                "主窗应居中于 NSH Headless 的 1920 × 1080 工作区"
            );
        }
    };
    let select = |app: &mut Headless, label: &str| {
        app.wait_for_within("id:console-menu", Duration::from_secs(10))
            .unwrap();
        app.press("id:console-menu").unwrap();
        app.wait_for_within("role:menuitem[设置…]", Duration::from_secs(10))
            .unwrap();
        let advanced = app.screen().matches("id:console-panel").unwrap();
        for view in [ConsoleView::Default, ConsoleView::Advanced] {
            let item = format!("role:menuitemradio[{}]", view.label());
            let expected = if (view == ConsoleView::Advanced) == advanced {
                nsh_core::Checked::True
            } else {
                nsh_core::Checked::False
            };
            assert_eq!(
                app.screen().accessibility_state(&item).unwrap().checked,
                Some(expected),
                "{item}"
            );
        }
        app.press(label).unwrap();
        app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
            .unwrap();
    };
    let check_split = |app: &mut Headless| {
        app.wait_for_within("id:console-panel", Duration::from_secs(10))
            .unwrap();
        app.wait_for_within("id:console-stage", Duration::from_secs(10))
            .unwrap();
        let _ = app.settle();
        assert!(!app.screen().matches("管理节点").unwrap());
        assert!(!app.screen().matches("返回控制台").unwrap());
    };
    let check_no_panel = |app: &mut Headless| {
        app.wait_for_gone("id:console-panel", Duration::from_secs(10))
            .unwrap();
        let _ = app.settle();
        assert!(app.screen().matches("id:console-stage").unwrap());
        assert!(!app.screen().matches("管理节点").unwrap());
    };

    let mut app = start();
    check(&mut app, "main", 560.0);
    let original_x = window_metrics(&mut app, "main").1.x;
    let bigswitch = console_control_anchor(&app, "console-bigswitch");
    let choices = console_control_anchor(&app, "console-choices");
    check_no_panel(&mut app);

    let default_stage = layout_bounds(&app, "console-stage").size.width.0;
    let stage_id = app.screen().id("id:console-stage").expect("定位主舞台");
    #[derive(Debug, PartialEq)]
    enum Resize {
        Limits(Option<f32>, Option<f32>),
        Width(f32),
    }
    use Resize::{Limits, Width};
    #[derive(Default)]
    struct Trace {
        resize: Vec<Resize>,
        widths: Vec<f32>,
        narrow: bool,
    }
    let observed = Arc::new(Mutex::new(Trace::default()));
    let captured = Arc::clone(&observed);
    app.observe(move |_, batch| {
        let mut state = captured.lock().expect("切换观察锁未中毒");
        let limit_width =
            |value: Option<Option<Size<Points>>>| value.flatten().map(|size| size.width.0);
        for item in &batch.items {
            match item {
                MountItem::Command {
                    command: Command::Desktop(desktop),
                    ..
                } => match &**desktop {
                    DesktopCommand::SetAttributes(attributes)
                        if attributes.min_size.is_some() || attributes.max_size.is_some() =>
                    {
                        state.resize.push(Limits(
                            limit_width(attributes.min_size),
                            limit_width(attributes.max_size),
                        ));
                    }
                    DesktopCommand::Request(WindowRequest::SetBounds(frame)) => state
                        .resize
                        .push(Width(frame.width.expect("主窗目标宽度").0)),
                    _ => {}
                },
                MountItem::Frame { id, frame } if *id == stage_id => {
                    state.widths.push(frame.size.width.0);
                }
                MountItem::Text { text, .. } => {
                    let label = text.visible_text();
                    if label == "管理节点" || label == "返回控制台" {
                        state.narrow = true;
                    }
                }
                _ => {}
            }
        }
    });

    select(&mut app, "高级视图");
    check(&mut app, "main", 960.0);
    check_split(&mut app);
    app.wait_for_within("id:node-list", Duration::from_secs(10))
        .unwrap();
    assert_eq!(console_control_anchor(&app, "console-bigswitch"), bigswitch);
    assert_eq!(console_control_anchor(&app, "console-choices"), choices);
    wait_for_saved_view(&mut app, &dir, ConsoleView::Advanced);
    let advanced_stage = layout_bounds(&app, "console-stage").size.width.0;
    assert!(
        (advanced_stage - default_stage).abs() > 1.0,
        "舞台宽度未随视图变化：{default_stage} / {advanced_stage}"
    );
    let check_switch = |commands: [Resize; 3], stage: f32| {
        let Trace {
            resize,
            widths,
            narrow,
        } = std::mem::take(&mut *observed.lock().unwrap());
        assert_eq!(resize, commands, "应先放宽尺寸约束，再定位，最后锁定");
        assert!(!narrow, "切换时闪现窄屏工具");
        assert_eq!(widths.last(), Some(&stage), "未到达目标舞台宽度");
        assert!(
            widths
                .iter()
                .all(|width| (advanced_stage - 0.5..=default_stage + 0.5).contains(width)),
            "切换期间舞台宽度超出两档范围：{widths:?}"
        );
    };
    check_switch(
        [
            Limits(None, Some(960.0)),
            Width(960.0),
            Limits(Some(960.0), None),
        ],
        advanced_stage,
    );

    select(&mut app, "默认视图");
    check(&mut app, "main", 560.0);
    check_no_panel(&mut app);
    check_switch(
        [
            Limits(Some(560.0), None),
            Width(560.0),
            Limits(None, Some(560.0)),
        ],
        default_stage,
    );
    assert_eq!(console_control_anchor(&app, "console-bigswitch"), bigswitch);
    assert_eq!(console_control_anchor(&app, "console-choices"), choices);
    assert_eq!(
        window_metrics(&mut app, "main").1.x,
        original_x,
        "默认视图恢复后主窗外窗 x 应回到原位置"
    );
    wait_for_saved_view(&mut app, &dir, ConsoleView::Default);

    select(&mut app, "高级视图");
    check_split(&mut app);
    wait_for_saved_view(&mut app, &dir, ConsoleView::Advanced);
    drop(app);

    let mut app = start();
    check(&mut app, "main", 960.0);
    check_split(&mut app);
    select(&mut app, "默认视图");
    select(&mut app, "高级视图");
    select(&mut app, "默认视图");
    check(&mut app, "main", 560.0);
    check_no_panel(&mut app);
    wait_for_saved_view(&mut app, &dir, ConsoleView::Default);
    drop(app);

    let mut app = start();
    check(&mut app, "main", 560.0);
    check_no_panel(&mut app);
    select(&mut app, "设置…");
    app.wait_for_within("id:settings-nav-item-general", Duration::from_secs(10))
        .unwrap();
    check(&mut app, "settings", 960.0);
    check(&mut app, "main", 560.0);
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn console_shell_fills_window() {
    let _guard = common::DataDirGuard::acquire("app-shell");
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.set_viewport(Size::new(Points(1120.0), Points(760.0)))
        .expect("设桌面视口");
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();

    let nodes = app.screen().layout_nodes();
    let find = |id: &str| {
        nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("缺少 {id}"))
    };
    let root = find("console-root");
    let header = find("console-header");

    assert_eq!(root.bounds.origin.x, Points(0.0));
    assert_eq!(root.bounds.origin.y, Points(0.0));
    assert_eq!(root.bounds.size.width, Points(1120.0));
    assert_eq!(root.bounds.size.height, Points(760.0));
    assert_eq!(header.bounds.origin.x, Points(0.0));
    assert_eq!(header.bounds.origin.y, Points(0.0));
    assert_eq!(header.bounds.size.width, Points(1120.0));
    assert_eq!(header.bounds.size.height, Points(32.0));
    let menu = find("console-menu").bounds;
    assert!(menu.origin.y > header.bounds.origin.y + header.bounds.size.height);
    assert_eq!(
        menu.origin.x + menu.size.width,
        root.bounds.size.width - Points(24.0)
    );
}

#[test]
fn corrupt_settings_fallback_is_reported_at_startup() {
    let _guard = common::DataDirGuard::acquire("app-corrupt");
    let dir = std::path::PathBuf::from(
        std::env::var_os("XUN_DESKTOP_DATA_DIR").expect("guard 设置了数据目录"),
    );
    std::fs::write(dir.join("settings.json"), "[]").expect("seed corrupt settings");

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("role:button[查看记录…]", Duration::from_secs(10))
        .unwrap();
    for (width, height) in [(560.0, 720.0), (640.0, 480.0), (1120.0, 920.0)] {
        app.set_viewport(Size::new(Points(width), Points(height)))
            .unwrap();
        assert_toast_floats_in_toolbar(&app.screen().layout_nodes(), width, height);
    }
    app.press("role:button[查看记录…]").unwrap();
    app.wait_for_within("text:/settings.json.corrupt-/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/SOCKS 10808/", Duration::from_secs(10))
        .unwrap();
}

#[allow(dead_code)]
fn pump(app: &mut Headless) {
    app.wait(Duration::from_millis(250)).expect("推进 UI 泵");
}

#[test]
fn quit_request_opens_the_exit_flow() {
    let _guard = common::DataDirGuard::acquire("app-quit");
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.quit_request().expect("发送退出请求");
    app.wait_for_within("text:/退出|正在退出/", Duration::from_secs(10))
        .unwrap();
}

fn primary_button_background(app: &Headless, selector: &str) -> Option<u32> {
    app.screen()
        .view_style(selector)
        .expect("解析主按钮样式")
        .expect("主按钮在屏幕上")
        .background_color
}

fn primary_button_outline(outlines: &Arc<Mutex<HashMap<NodeId, Outline>>>, id: NodeId) -> Outline {
    outlines
        .lock()
        .expect("样式观察锁未中毒")
        .get(&id)
        .copied()
        .unwrap_or(Outline::NONE)
}

fn max_channel_delta(a: u32, b: u32) -> u8 {
    let mut max = 0;
    for shift in [24, 16, 8, 0] {
        let left = ((a >> shift) & 0xff) as u8;
        let right = ((b >> shift) & 0xff) as u8;
        max = max.max(left.abs_diff(right));
    }
    max
}

#[test]
fn empty_stage_primary_button_has_keyboard_focus_style_without_outline() {
    let _guard = common::DataDirGuard::acquire("app-primary-button-focus");
    let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
    config.environment.os = nsh_core::platform::Os::Windows;
    let mut app = Headless::start(config).unwrap();
    let outlines: Arc<Mutex<HashMap<NodeId, Outline>>> = Arc::default();
    let observed = Arc::clone(&outlines);
    app.observe(move |_, batch| {
        let mut outlines = observed.lock().expect("样式观察锁未中毒");
        for item in &batch.items {
            if let MountItem::ViewStyle { id, style } = item {
                outlines.insert(*id, style.outline);
            }
        }
    });
    let selector = "id:console-empty-guidance >> role:button[导入节点…]";
    app.wait_for_within(selector, Duration::from_secs(10))
        .unwrap();
    let target = app.screen().id(selector).expect("定位导入节点主按钮");
    let resting_bg = primary_button_background(&app, selector).expect("主按钮应有实底");
    let resting_outline = primary_button_outline(&outlines, target);
    assert!(
        !resting_outline.is_visible(),
        "主按钮静态不应有 outline：{resting_outline:?}"
    );

    let mut reached = false;
    for _ in 0..32 {
        app.press_key("tab").unwrap();
        let bg = primary_button_background(&app, selector).expect("主按钮应有实底");
        let outline = primary_button_outline(&outlines, target);
        if bg != resting_bg || outline != resting_outline {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab 应能聚焦到空舞台的导入节点主按钮");

    let focused_outline = primary_button_outline(&outlines, target);
    assert!(
        !focused_outline.is_visible(),
        "Tab 聚焦不应绘制 outline：{focused_outline:?}"
    );
    let focused_bg = primary_button_background(&app, selector).expect("主按钮应有实底");
    assert!(
        max_channel_delta(focused_bg, resting_bg) >= 6,
        "Tab 聚焦应可见地改变主按钮底色：{resting_bg:08x} -> {focused_bg:08x}"
    );

    app.press_key("tab").unwrap();
    assert_eq!(
        primary_button_background(&app, selector),
        Some(resting_bg),
        "移焦后主按钮底色应恢复"
    );
    assert!(
        !primary_button_outline(&outlines, target).is_visible(),
        "移焦后主按钮不应残留 outline"
    );

    app.press_key("shift+tab").unwrap();
    app.press_key("enter").unwrap();
    app.wait_for_within("id:paste-input", Duration::from_secs(10))
        .unwrap();
}
