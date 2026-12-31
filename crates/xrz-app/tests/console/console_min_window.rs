use crate::common::{self, EnvGuard, wait_for_saved_view};
use std::time::Duration;

use nsh_core::{Points, Size};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_model::ConsoleView;

const MIN_W: f32 = 640.0;
const MIN_H: f32 = 480.0;

fn assert_inside_window_at(nodes: &[nsh_testing::LayoutNode], id: &str, win_w: f32, win_h: f32) {
    let node = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("缺少 {id}"));
    let origin = &node.bounds.origin;
    let size = &node.bounds.size;
    assert!(
        origin.x >= Points(0.0) && origin.y >= Points(0.0),
        "{id} 原点越出窗口：({:?}, {:?})",
        origin.x,
        origin.y
    );
    assert!(
        origin.x.0 + size.width.0 <= win_w && origin.y.0 + size.height.0 <= win_h,
        "{id} 越出 {win_w}×{win_h} 窗口：右缘 {:?} 下缘 {:?}",
        origin.x.0 + size.width.0,
        origin.y.0 + size.height.0,
    );
    assert!(
        size.width > Points(0.0) && size.height > Points(0.0),
        "{id} 被压成零尺寸：{:?}×{:?}",
        size.width,
        size.height
    );
}

fn assert_inside_window(nodes: &[nsh_testing::LayoutNode], id: &str) {
    assert_inside_window_at(nodes, id, MIN_W, MIN_H);
}

fn assert_inside(nodes: &[nsh_testing::LayoutNode], inner_id: &str, outer_id: &str) {
    let find = |id: &str| {
        nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("缺少 {id}"))
    };
    let (inner, outer) = (find(inner_id), find(outer_id));
    let (i, o) = (&inner.bounds, &outer.bounds);
    assert!(
        i.origin.x >= o.origin.x
            && i.origin.y >= o.origin.y
            && i.origin.x.0 + i.size.width.0 <= o.origin.x.0 + o.size.width.0
            && i.origin.y.0 + i.size.height.0 <= o.origin.y.0 + o.size.height.0,
        "{inner_id} 越出 {outer_id}：inner ({:?},{:?}) {:?}×{:?}，outer ({:?},{:?}) {:?}×{:?}",
        i.origin.x,
        i.origin.y,
        i.size.width,
        i.size.height,
        o.origin.x,
        o.origin.y,
        o.size.width,
        o.size.height,
    );
}

fn assert_no_horizontal_overlap(nodes: &[nsh_testing::LayoutNode], left_id: &str, right_id: &str) {
    let find = |id: &str| {
        nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("缺少 {id}"))
    };
    let (left, right) = (find(left_id), find(right_id));
    assert!(
        left.bounds.origin.x.0 + left.bounds.size.width.0 <= right.bounds.origin.x.0,
        "{left_id} 与 {right_id} 水平重叠：左块右缘 {:?} > 右块左缘 {:?}",
        left.bounds.origin.x.0 + left.bounds.size.width.0,
        right.bounds.origin.x.0,
    );
}

fn overlaps(a: &nsh_core::Bounds<Points>, b: &nsh_core::Bounds<Points>) -> bool {
    a.origin.x.0 < b.origin.x.0 + b.size.width.0
        && a.origin.x.0 + a.size.width.0 > b.origin.x.0
        && a.origin.y.0 < b.origin.y.0 + b.size.height.0
        && a.origin.y.0 + a.size.height.0 > b.origin.y.0
}

fn assert_no_notification_slot(nodes: &[nsh_testing::LayoutNode]) {
    assert!(
        !nodes
            .iter()
            .any(|node| node.test_id.as_deref() == Some("console-notification-slot")),
        "主窗口不应保留底部通知槽"
    );
}

fn assert_no_bottom_gap(nodes: &[nsh_testing::LayoutNode], height: f32) {
    let choices = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("console-choices"))
        .unwrap_or_else(|| panic!("缺少 console-choices"))
        .bounds;
    let bottom_gap = height - (choices.origin.y.0 + choices.size.height.0);
    assert!(
        (0.0..=32.0).contains(&bottom_gap),
        "底部仍保留空槽：{bottom_gap}（{choices:?}）"
    );
}

pub(crate) fn assert_toast_floats_in_toolbar(
    nodes: &[nsh_testing::LayoutNode],
    width: f32,
    height: f32,
) {
    assert_no_notification_slot(nodes);
    let bounds = |id: &str| {
        &nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("缺少 {id}"))
            .bounds
    };
    let toast = bounds("notification-toast");
    let row = bounds("console-menu-row");
    let menu = bounds("console-menu");
    assert!(
        toast.size.width.0 > 0.0 && toast.size.height.0 > 0.0,
        "{toast:?}"
    );
    assert!(
        toast.origin.x.0 >= row.origin.x.0
            && toast.origin.x.0 <= row.origin.x.0 + 64.0
            && toast.origin.x.0 + toast.size.width.0 <= row.origin.x.0 + row.size.width.0,
        "toast 应位于工具栏左侧：{toast:?} {row:?}"
    );
    assert!(
        toast.origin.y.0 < row.origin.y.0 + row.size.height.0
            && toast.origin.y.0 + toast.size.height.0 > row.origin.y.0,
        "toast 应与工具栏处于同一高度带：{toast:?} {row:?}"
    );
    assert!(
        toast.origin.x.0 + toast.size.width.0 <= width
            && toast.origin.y.0 + toast.size.height.0 <= height,
        "toast 越出 {width}×{height} 窗口：{toast:?}"
    );
    assert!(
        toast.origin.x.0 + toast.size.width.0 <= menu.origin.x.0,
        "toast 应位于菜单左侧：{toast:?} {menu:?}"
    );
    for id in ["console-add-node", "error-record-entry"] {
        if let Some(blocker) = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
        {
            let other = blocker.bounds;
            assert!(
                !overlaps(toast, &other),
                "toast 遮挡 {id}：{toast:?} / {other:?}"
            );
        }
    }
    assert_no_bottom_gap(nodes, height);
}

fn assert_workspace_aligned(nodes: &[nsh_testing::LayoutNode]) {
    let bounds = |id: &str| {
        &nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("缺少 {id}"))
            .bounds
    };
    let panel = bounds("console-panel");
    let choices = bounds("console-choices");
    let bottom = |bounds: &nsh_core::Bounds<Points>| bounds.origin.y.0 + bounds.size.height.0;
    let stage = bounds("console-stage");
    assert!(
        (bottom(stage) - bottom(panel)).abs() <= 16.5,
        "列表应填满可用高度"
    );
    assert!(
        (bottom(panel) - bottom(choices)).abs() <= 1.0,
        "节点面板底边未与系统代理卡对齐：{} / {}",
        bottom(panel),
        bottom(choices)
    );
}

#[test]
fn console_holds_together_at_minimum_window_size() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("min-window", &["香港 01", "日本 02"]);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.set_viewport(Size::new(Points(MIN_W), Points(MIN_H)))
        .expect("设最小视口");
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();

    let nodes = app.screen().layout_nodes();
    for n in &nodes {
        if let Some(id) = &n.test_id
            && id.starts_with("console-")
        {
            eprintln!(
                "layout {id}: ({:?},{:?}) {:?}×{:?}",
                n.bounds.origin.x, n.bounds.origin.y, n.bounds.size.width, n.bounds.size.height
            );
        }
    }
    let nodes = &nodes;
    let root = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("console-root"))
        .expect("缺少 console-root");
    assert_eq!(root.bounds.size.width, Points(MIN_W));
    assert_eq!(root.bounds.size.height, Points(MIN_H));
    for id in ["console-header", "console-menu-row", "console-stage-scroll"] {
        assert_inside_window(nodes, id);
    }
    for n in nodes.iter() {
        if let Some(id) = &n.test_id
            && id.starts_with("console-")
        {
            assert!(
                n.bounds.origin.x >= Points(0.0)
                    && n.bounds.origin.x.0 + n.bounds.size.width.0 <= MIN_W,
                "{id} 水平越界：({:?},{:?}) {:?}×{:?}",
                n.bounds.origin.x,
                n.bounds.origin.y,
                n.bounds.size.width,
                n.bounds.size.height
            );
        }
    }
    let stage_scroll = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("console-stage-scroll"))
        .expect("缺少 console-stage-scroll");
    let scroll = stage_scroll.scroll.as_ref().expect("舞台应是滚动视口");
    assert!(!scroll.horizontal, "舞台只应竖向滚动");
    assert_inside_window(nodes, "console-choices");
    let choices = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("console-choices"))
        .expect("缺少 console-choices");
    assert!(
        choices.bounds.origin.y.0
            >= stage_scroll.bounds.origin.y.0 + stage_scroll.bounds.size.height.0,
        "决策槽应固定在滚动区之下：决策槽顶 {:?}，滚动区下缘 {:?}",
        choices.bounds.origin.y.0,
        stage_scroll.bounds.origin.y.0 + stage_scroll.bounds.size.height.0
    );
    let sysproxy = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("console-sysproxy-choice"))
        .expect("缺少 console-sysproxy-choice");
    assert!(
        sysproxy.bounds.origin.y.0 + sysproxy.bounds.size.height.0
            <= choices.bounds.origin.y.0 + choices.bounds.size.height.0,
        "决策槽必须不滚动即可见"
    );
    let bigswitch = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("console-bigswitch"))
        .expect("缺少 console-bigswitch");
    let bigswitch_far = bigswitch.bounds.origin.y.0 + bigswitch.bounds.size.height.0
        - stage_scroll.bounds.origin.y.0;
    assert!(
        bigswitch_far <= stage_scroll.bounds.size.height.0,
        "大开关在首屏折叠之下：下缘距视口顶 {bigswitch_far}"
    );
    assert!(
        !nodes
            .iter()
            .any(|n| n.test_id.as_deref() == Some("console-panel")),
        "默认视图不渲染节点面板"
    );

    app.press("更多操作").unwrap();
    app.press("高级视图").unwrap();
    app.wait_for_within("管理节点", Duration::from_secs(10))
        .unwrap();
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    wait_for_saved_view(&mut app, &data_dir, ConsoleView::Advanced);
    app.press("管理节点").unwrap();
    app.wait_for_within("id:toggle-search", Duration::from_secs(10))
        .unwrap();
    app.press("id:toggle-search").unwrap();
    app.wait_for_within("id:probe-all", Duration::from_secs(10))
        .unwrap();

    let nodes = app.screen().layout_nodes();
    assert_inside_window(&nodes, "console-panel");
    assert!(!app.screen().matches("id:console-stage").unwrap());
    for n in nodes.iter() {
        if let Some(id) = &n.test_id
            && (id.starts_with("console-") || matches!(id.as_ref(), "search" | "probe-all"))
        {
            assert!(
                n.bounds.origin.x >= Points(0.0)
                    && n.bounds.origin.x.0 + n.bounds.size.width.0 <= MIN_W,
                "{id} 水平越界：({:?},{:?}) {:?}×{:?}",
                n.bounds.origin.x,
                n.bounds.origin.y,
                n.bounds.size.width,
                n.bounds.size.height
            );
        }
    }
    assert_inside(&nodes, "search", "console-panel");
    assert_inside(&nodes, "probe-all", "console-panel");
    let search = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("search"))
        .expect("缺少 search");
    assert!(
        search.bounds.size.width >= Points(120.0),
        "搜索框在最小窗口下被压到 {:?}（应 ≥ 120pt）",
        search.bounds.size.width
    );

    let search_bounds = search.bounds;
    app.type_text("id:search", "不存在的节点").unwrap();
    app.wait_for_within("text:没有匹配的节点", Duration::from_secs(10))
        .unwrap();
    let filtered = app.screen().layout_nodes();
    let after = filtered
        .iter()
        .find(|n| n.test_id.as_deref() == Some("search"))
        .unwrap();
    assert_eq!(
        after.bounds.origin, search_bounds.origin,
        "筛选不应移动搜索框"
    );
    assert_eq!(after.bounds.size.width, search_bounds.size.width);
    app.press("返回控制台").unwrap();
    assert_inside_window(&app.screen().layout_nodes(), "console-bigswitch");
    app.wait_for_within("管理节点", Duration::from_secs(10))
        .unwrap();
    app.press("管理节点").unwrap();
    assert_eq!(
        app.screen().input_text("id:search").unwrap(),
        Some("不存在的节点")
    );

    app.set_viewport(Size::new(Points(860.0), Points(720.0)))
        .expect("设 860 视口");
    app.wait_for_within("id:console-stage", Duration::from_secs(10))
        .unwrap();
    app.wait_for_gone("返回控制台", Duration::from_secs(10))
        .unwrap();
    let _ = app.settle();
    assert!(app.screen().matches("id:console-panel").unwrap());
    assert!(!app.screen().matches("管理节点").unwrap());
    assert_eq!(
        app.screen().input_text("id:search").unwrap(),
        Some("不存在的节点")
    );
    assert_no_horizontal_overlap(
        &app.screen().layout_nodes(),
        "console-stage",
        "console-panel",
    );

    app.set_viewport(Size::new(Points(859.0), Points(720.0)))
        .expect("设 859 视口");
    app.wait_for_within("返回控制台", Duration::from_secs(10))
        .unwrap();
    let _ = app.settle();
    assert!(app.screen().matches("id:console-panel").unwrap());
    assert!(!app.screen().matches("id:console-stage").unwrap());
    assert!(!app.screen().matches("管理节点").unwrap());
    assert_eq!(
        app.screen().input_text("id:search").unwrap(),
        Some("不存在的节点")
    );

    app.press("返回控制台").unwrap();
    app.wait_for_within("管理节点", Duration::from_secs(10))
        .unwrap();
    assert!(app.screen().matches("id:console-stage").unwrap());
    assert!(!app.screen().matches("id:console-panel").unwrap());
    app.press("管理节点").unwrap();
    app.wait_for_within("id:console-panel", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:search").unwrap(),
        Some("不存在的节点")
    );
    app.press_key("escape").unwrap();

    app.set_viewport(Size::new(Points(1120.0), Points(760.0)))
        .expect("恢复默认视口");
    let nodes = app.screen().layout_nodes();
    assert_inside(&nodes, "console-routing-segments", "console-routing-choice");
    assert_inside_window_at(&nodes, "console-sysproxy-choice", 1120.0, 760.0);
    assert_workspace_aligned(&nodes);
    let top = |id: &str| {
        nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some(id))
            .unwrap()
            .bounds
            .origin
            .y
            .0
    };
    assert_no_horizontal_overlap(&nodes, "console-stage", "console-panel");
    let controls_top = top("console-choices");
    let switch_top = top("console-bigswitch");

    app.set_viewport(Size::new(Points(1120.0), Points(820.0)))
        .expect("抬高视口");
    let nodes = app.screen().layout_nodes();
    assert_inside(&nodes, "console-routing-segments", "console-routing-choice");
    assert_inside_window_at(&nodes, "console-sysproxy-choice", 1120.0, 820.0);
    assert_workspace_aligned(&nodes);
    let choices = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("console-choices"))
        .unwrap();
    assert!(
        (choices.bounds.origin.y.0 - controls_top - 60.0).abs() <= 2.0,
        "底部控制区应随窗口增高下移"
    );
    let switch = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("console-bigswitch"))
        .unwrap();
    assert!(
        (switch.bounds.origin.y.0 - switch_top - 30.).abs() <= 2.,
        "连接信息应居中"
    );

    drop(app);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn proxy_scope_keeps_console_controls_in_place() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("proxy-scope-layout", &["节点一", "节点二"]);
    let mut config = common::desktop_config(Root::of::<xrz_app::App>());
    config.environment.os = nsh_core::platform::Os::Windows;
    config.environment.pixel_ratio = 1.5;
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for("已停止")?;
    let trigger = "role:button[适用范围]";
    let scope = "text:开启后，仅遵循系统代理且未绕过的流量会交给本机内核。";
    let bounds = |app: &Headless, id: &str| {
        app.screen()
            .layout(id)
            .unwrap()
            .unwrap_or_else(|| panic!("缺少 {id}"))
            .bounds
    };
    let frames = |app: &Headless| {
        [
            "id:console-choices",
            "id:console-routing-segments",
            "id:console-sysproxy-sub",
            trigger,
            "id:console-sysproxy-choice",
            "id:console-bigswitch",
            "id:console-stage-scroll",
        ]
        .map(|id| bounds(app, id))
    };
    for (width, height, scale) in [(560., 720., 1.), (MIN_W, MIN_H, 1.5), (960., 720., 1.)] {
        app.set_viewport(Size::new(Points(width), Points(height)))?;
        app.set_environment("调整字号", |env| env.font_scale = scale)?;
        if width == 960. {
            app.press("更多操作")?;
            app.press("高级视图")?;
            app.wait_for("id:probe-all")?;
        }
        app.settle();
        let before = frames(&app);
        app.press(trigger)?;
        app.wait_for(scope)?;
        app.settle();
        assert_eq!(frames(&app), before, "{width}×{height} 展开说明");
        assert_eq!(
            app.screen().accessibility_state(trigger)?.expanded,
            Some(true)
        );
        let hint = app.screen().layout(scope)?.unwrap();
        assert!(!hint.hidden && !hint.clipped && hint.bounds.size.height.0 > 0.);
        assert!(hint.bounds.bottom() <= bounds(&app, trigger).top());
        app.press_key("escape")?;
        app.wait_for_gone(scope, Duration::from_secs(2))?;
        app.settle();
        assert_eq!(frames(&app), before, "{width}×{height} 收起说明");
        assert_eq!(
            app.screen().accessibility_state(trigger)?.expanded,
            Some(false)
        );
    }
    app.press(trigger)?;
    app.wait_for(scope)?;
    app.press("更多操作")?;
    app.wait_for_gone(scope, Duration::from_secs(2))?;
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn advanced_panel_height_settles_across_resizes() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("panel-settle", &["香港 01", "日本 02"]);

    let mut app = common::manual_ui(Root::of::<xrz_app::App>());
    app.set_viewport(Size::new(Points(900.0), Points(640.0)))
        .expect("设初始视口");
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.press("更多操作").unwrap();
    app.press("高级视图").unwrap();
    app.wait_for_within("id:probe-all", Duration::from_secs(10))
        .unwrap();
    wait_for_saved_view(&mut app, &data_dir, ConsoleView::Advanced);

    let bounds = |nodes: &[nsh_testing::LayoutNode], id: &str| {
        nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("缺少 {id}"))
            .bounds
    };
    let sizes = [
        (960.0, 720.0),
        (860.0, 480.0),
        (1600.0, 1100.0),
        (900.0, 640.0),
        (1120.0, 760.0),
        (1120.0, 820.0),
        (900.0, 560.0),
        (1120.0, 760.0),
    ];
    for (width, height) in sizes {
        app.set_viewport(Size::new(Points(width), Points(height)))
            .expect("缩放视口");
        app.wait(Duration::from_millis(120)).unwrap();
        let first = app.screen().layout_nodes();
        app.wait(Duration::from_millis(160)).unwrap();
        let second = app.screen().layout_nodes();

        let before = bounds(&first, "console-panel");
        let settled = bounds(&second, "console-panel");
        assert_eq!(
            (
                before.origin.x.0,
                before.origin.y.0,
                before.size.width.0,
                before.size.height.0
            ),
            (
                settled.origin.x.0,
                settled.origin.y.0,
                settled.size.width.0,
                settled.size.height.0
            ),
            "{width}×{height} 下面板高度仍在漂移"
        );
        let right = |id| {
            let frame = bounds(&second, id);
            frame.origin.x.0 + frame.size.width.0
        };
        assert!(
            (right("probe-all") - right("node-list")).abs() <= 1.0,
            "{width}×{height} 检测全部与节点列表右边缘错位"
        );
        if height >= 660.0 {
            let center = |id| {
                let frame = bounds(&second, id);
                frame.origin.y.0 + frame.size.height.0 / 2.0
            };
            let probe = center("console-probe-label");
            let traffic = center("console-traffic-label");
            let ports = center("console-ports-label");
            assert!(
                (traffic - probe - (ports - traffic)).abs() <= 1.0,
                "信息行间距不均：{probe} / {traffic} / {ports}"
            );
            assert!((right("console-usage-day") - right("console-section-summary")).abs() <= 1.0);
        }
        assert_workspace_aligned(&second);

        assert_no_notification_slot(&second);
        assert_no_bottom_gap(&second, height);
        assert_no_horizontal_overlap(&second, "console-stage", "console-panel");
    }

    app.set_viewport(Size::new(Points(960.0), Points(720.0)))
        .unwrap();
    let before = app.screen().layout_nodes();
    let before_choices_y = bounds(&before, "console-choices").origin.y;
    let before_switch_y = bounds(&before, "console-bigswitch").origin.y;
    app.press("label:分流：全局代理").unwrap();
    app.wait_for_within("id:notification-toast", Duration::from_secs(5))
        .unwrap();
    app.wait(Duration::from_millis(400)).unwrap();
    let nodes = app.screen().layout_nodes();
    assert_eq!(
        bounds(&nodes, "console-choices").origin.y,
        before_choices_y,
        "高级视图通知不应移动底部卡"
    );
    assert_eq!(
        bounds(&nodes, "console-bigswitch").origin.y,
        before_switch_y,
        "高级视图通知不应移动主开关"
    );
    assert_toast_floats_in_toolbar(&nodes, 960.0, 720.0);
    let toast = bounds(&nodes, "notification-toast");
    let panel = bounds(&nodes, "console-panel");
    assert!(
        !overlaps(&toast, &panel),
        "toast 遮挡节点面板：{toast:?} / {panel:?}"
    );

    drop(app);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn notifications_float_without_moving_default_workspace_at_desktop_and_compact_sizes() {
    let _guard = EnvGuard::acquire();
    for (tag, width, height) in [
        ("toast-layout-560", 560.0, 720.0),
        ("toast-layout-compact", MIN_W, MIN_H),
    ] {
        let (data_dir, _) = common::preset_data_dir(tag, &["香港 01"]);
        let store = xrz_model::Store::new(&data_dir);
        let mut app = common::manual_ui(Root::of::<xrz_app::App>());
        app.set_viewport(Size::new(Points(width), Points(height)))
            .unwrap();
        app.wait_for_within("已停止", Duration::from_secs(10))
            .unwrap();
        app.wait_for_within("label:分流：全局代理", Duration::from_secs(10))
            .unwrap();
        let _ = app.settle();
        let positions = |app: &Headless| {
            let nodes = app.screen().layout_nodes();
            let y = |id: &str| {
                nodes
                    .iter()
                    .find(|node| node.test_id.as_deref() == Some(id))
                    .unwrap_or_else(|| panic!("缺少 {id}"))
                    .bounds
                    .origin
                    .y
            };
            (y("console-choices"), y("console-bigswitch"))
        };
        let before = positions(&app);
        let settings = store.settings_path();
        if settings.is_file() {
            std::fs::remove_file(&settings).unwrap();
        }
        std::fs::create_dir(&settings).unwrap();
        app.press("label:分流：全局代理").unwrap();
        app.wait_for_within("role:button[查看记录…]", Duration::from_secs(10))
            .unwrap();
        app.wait(Duration::from_millis(400)).unwrap();
        let after = positions(&app);
        assert_eq!(after.0, before.0, "{width}×{height} 通知移动了底部卡");
        assert_eq!(after.1, before.1, "{width}×{height} 通知移动了主开关");
        assert_toast_floats_in_toolbar(&app.screen().layout_nodes(), width, height);

        app.press("role:button[查看记录…]").unwrap();
        app.wait_for_within("id:error-record-card", Duration::from_secs(10))
            .unwrap();
        app.wait_for_within("text:保存分流档位失败", Duration::from_secs(10))
            .unwrap();
        app.wait_for_within("id:error-record-detail", Duration::from_secs(10))
            .unwrap();
        app.wait_for_within("text:/保存设置失败：.+/", Duration::from_secs(10))
            .unwrap();
        assert_eq!(app.screen().count("role:button[收起详情]").unwrap(), 1);
        assert_eq!(app.screen().count("role:button[查看详情]").unwrap(), 0);
        let detail = app
            .screen()
            .layout("id:error-record-detail")
            .unwrap()
            .expect("错误详情应布局");
        assert!(
            !detail.hidden
                && !detail.clipped
                && detail.bounds.size.width.0 > 0.0
                && detail.bounds.size.height.0 > 0.0,
            "{width}×{height} 错误详情不可见：{detail:?}"
        );
        drop(app);
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}

#[test]
fn enlarged_text_keeps_node_actions_reachable_with_reduced_motion() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir(
        "large-text",
        &[
            "香港 · Hong Kong 01 · REALITY · 长名称节点用于验证中英文混排与截断",
            "大阪",
        ],
    );
    let store = xrz_model::Store::new(&dir);
    let mut nodes = store.load_nodes();
    nodes[0].address = "hong-kong.long-server-name-for-layout-testing.edge.example.net".to_owned();
    nodes[0].port = 18443;
    store.save_nodes(&nodes).unwrap();
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.set_viewport(Size::new(Points(MIN_W), Points(MIN_H)))
        .unwrap();
    app.wait_for_within("id:console-node-switch", Duration::from_secs(10))
        .unwrap();
    app.set_environment("放大文字并减少动态效果", |env| {
        env.font_scale = 1.25;
        env.reduce_motion = true;
    })
    .unwrap();

    let nodes = app.screen().layout_nodes();
    for id in [
        "console-phase-word",
        "console-node-switch",
        "console-bigswitch",
        "console-add-node",
        "console-routing-segments",
        "console-sysproxy-choice",
    ] {
        assert_inside_window(&nodes, id);
    }
    assert_inside(&nodes, "console-node-name", "console-node-switch");
    assert_inside(&nodes, "console-node-addr", "console-node-id");
    assert_inside(&nodes, "console-node-port", "console-node-addr");
    let address = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("console-node-addr"))
        .unwrap();
    let children: Vec<_> = nodes
        .iter()
        .filter(|node| node.parent == address.id && !node.hidden && node.bounds.size.width.0 > 0.)
        .collect();
    assert!(!children.is_empty());
    for child in children {
        assert!(child.bounds.left().0 - address.bounds.left().0 >= 7.);
        assert!(address.bounds.right().0 - child.bounds.right().0 >= 7.);
    }
    assert_eq!(
        app.screen()
            .count("label:/edge.example.net:18443/")
            .unwrap(),
        1
    );
    assert_no_horizontal_overlap(&nodes, "console-add-node", "console-menu");
    app.press("id:console-add-node").unwrap();
    app.wait_for_within("id:paste-input", Duration::from_secs(10))
        .unwrap();
    let nodes = app.screen().layout_nodes();
    assert_inside_window(&nodes, "node-import-card");
    assert_inside(&nodes, "node-import-footer", "node-import-card");
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:paste-input", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-node-switch").unwrap();
    app.wait_for_within("id:quick-switch", Duration::from_secs(10))
        .unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:quick-switch", Duration::from_secs(10))
        .unwrap();
    app.set_viewport(Size::new(Points(860.), Points(680.)))
        .unwrap();
    app.press("更多操作").unwrap();
    app.press("高级视图").unwrap();
    app.wait_for_within("id:node-row-name", Duration::from_secs(10))
        .unwrap();
    wait_for_saved_view(&mut app, &dir, ConsoleView::Advanced);
    let nodes = app.screen().layout_nodes();
    for id in [
        "node-row-name",
        "node-selected",
        "node-latency",
        "row-menu-node-0",
    ] {
        assert_inside(&nodes, id, "console-panel");
    }
    assert_inside(&nodes, "node-status-dot", "node-selected");
    assert_no_horizontal_overlap(&nodes, "node-selected", "node-row-name");
    assert_no_horizontal_overlap(&nodes, "node-row-name", "node-latency");
    assert_no_horizontal_overlap(&nodes, "node-latency", "row-menu-node-0");
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}
