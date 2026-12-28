use crate::common;

use std::time::Duration;

use nsh_core::prelude::px;
use nsh_core::{Points, Size};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, LayoutNode};

fn has_text(app: &Headless, needle: &str) -> bool {
    app.screen().count(&format!("text:{needle}")).unwrap_or(0) > 0
}

#[test]
fn section_heads_expose_collapsible_accessibility_names() {
    let _guard = common::EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("stage-section-labels", &["香港 01"]);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.set_viewport(Size::new(Points(640.0), Points(480.0)))
        .expect("设最小视口");
    app.wait_for_within(
        "role:button[本地端口分区，当前收起]",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        app.screen()
            .accessibility_state("id:console-section-stats-head")
            .unwrap()
            .expanded,
        Some(false)
    );

    app.press("id:console-section-stats-head").unwrap();
    app.wait_for_within(
        "role:button[本地端口分区，当前展开]",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        app.screen()
            .accessibility_state("id:console-section-stats-head")
            .unwrap()
            .expanded,
        Some(true)
    );

    app.set_viewport(Size::new(Points(1120.0), Points(760.0)))
        .expect("放大窗口");
    app.wait_for_within("运行检测", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "role:button[本地端口分区，当前展开]",
        Duration::from_secs(10),
    )
    .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

fn scroll_fits(app: &Headless) -> bool {
    let nodes = app.screen().layout_nodes();
    let scroll = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("console-stage-scroll"))
        .expect("缺少 console-stage-scroll");
    let viewport = scroll.bounds.size.height.0;
    let content = scroll
        .scroll
        .as_ref()
        .and_then(|s| s.content_size)
        .map(|size| size.height.0)
        .unwrap_or(viewport);
    content <= viewport + 1.0
}

#[test]
fn resizing_preserves_probe_action_and_stats_summary() {
    let _guard = common::EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("stage-compact", &["香港 01"]);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.set_viewport(Size::new(Points(640.0), Points(480.0)))
        .expect("设最小视口");
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait(Duration::from_millis(300)).unwrap();

    assert!(
        app.screen().count("text:SOCKS").unwrap_or(0) == 0,
        "最小窗口下本地端口分区默认收起，不渲染端口行"
    );
    assert!(
        has_text(&app, "今日流量"),
        "收起的本地端口分区仍以摘要说明当前状态"
    );
    assert!(
        app.screen().count("text:ICMP").unwrap_or(0) == 0,
        "最小窗口下连通分区同样收起，三层格子不渲染"
    );
    assert!(has_text(&app, "运行检测"));
    assert!(
        scroll_fits(&app),
        "最小窗口下折叠后内容不需要滚动：卡片与决策槽都完整可见"
    );

    app.set_viewport(Size::new(Points(1120.0), Points(760.0)))
        .expect("恢复默认视口");
    app.wait(Duration::from_millis(300)).unwrap();

    assert!(!has_text(&app, "SOCKS"), "宽窗也默认只显示统计摘要");
    assert!(has_text(&app, "今日流量"));
    assert_eq!(app.screen().count("id:console-probe-receipt").unwrap(), 0);

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn compact_probe_opens_receipt_on_press() {
    let _guard = common::EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("stage-fold-conn", &["香港 01"]);
    let _backend = common::stub_refused_probe();

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.set_viewport(Size::new(Points(640.0), Points(480.0)))
        .expect("设最小视口");
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert!(!has_text(&app, "ICMP"), "折叠时三层格子不可见");

    app.press("运行检测").unwrap();
    app.wait_for_within("id:console-probe-receipt", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:TCP 端口被拒绝", Duration::from_secs(10))
        .unwrap();
    drop(app);

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn collapsed_section_opens_on_press_and_stays_open() {
    let _guard = common::EnvGuard::acquire();
    let (data_dir, socks_port) = common::preset_data_dir("stage-fold", &["香港 01"]);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.set_viewport(Size::new(Points(640.0), Points(480.0)))
        .expect("设最小视口");
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert!(!has_text(&app, "SOCKS"), "折叠时端口行不可见");

    app.press("id:console-section-stats-head").unwrap();
    app.wait_for_within("text:SOCKS", Duration::from_secs(10))
        .unwrap();

    app.wait(Duration::from_millis(300)).unwrap();
    assert!(has_text(&app, "SOCKS"), "手动展开后保持展开");
    assert_eq!(app.screen().count("id:console-section-summary").unwrap(), 0);
    let http_port = xrz_model::Store::new(&data_dir).load_settings().http_port;
    for (protocol, port) in [("SOCKS", socks_port), ("HTTP", http_port)] {
        let address = format!("127.0.0.1:{port}");
        app.press(&format!(
            "role:button[复制 {protocol} 地址 {address}，未监听]"
        ))
        .unwrap();
        assert_eq!(app.screen().clipboard(), Some(address.as_str()));
    }

    app.press("id:console-section-stats-head").unwrap();
    app.wait_for_gone("text:SOCKS", Duration::from_secs(10))
        .unwrap();

    app.press("id:console-section-stats-head").unwrap();
    app.wait_for_within("text:SOCKS", Duration::from_secs(10))
        .unwrap();
    app.set_viewport(Size::new(Points(1120.0), Points(760.0)))
        .expect("放大窗口");
    app.wait(Duration::from_millis(300)).unwrap();
    assert!(has_text(&app, "SOCKS"), "放大窗口后用户的选择保持不变");

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn expanding_ports_keeps_switch_and_section_anchor() {
    let _guard = common::EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("stage-anchor", &["香港 01"]);

    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.set_viewport(Size::new(Points(560.0), Points(720.0)))
        .expect("设默认视口");
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:console-section-stats-head", Duration::from_secs(10))
        .unwrap();
    app.wait(Duration::from_millis(300)).unwrap();

    let anchor = |app: &Headless| {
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
        (
            y("console-bigswitch"),
            y("console-section-stats-head"),
            y("console-choices"),
        )
    };
    let before = anchor(&app);

    app.press("id:console-section-stats-head").unwrap();
    app.wait_for_within(
        "role:button[本地端口分区，当前展开]",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:SOCKS", Duration::from_secs(10))
        .unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    let expanded = anchor(&app);
    assert_eq!(expanded.0, before.0, "展开本地端口不应移动主开关");
    assert_eq!(expanded.1, before.1, "展开本地端口不应移动分区标题");
    assert_eq!(expanded.2, before.2, "展开本地端口不应移动底部控制");

    app.press("id:console-section-stats-head").unwrap();
    app.wait_for_within(
        "role:button[本地端口分区，当前收起]",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_gone("text:SOCKS", Duration::from_secs(10))
        .unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert_eq!(anchor(&app), before, "收起本地端口后应恢复原锚点");

    let _ = std::fs::remove_dir_all(&data_dir);
}

const LONG_NODE: &str = "香港 · Hong Kong 01 · REALITY · 长名称节点用于验证中英文混排与截断";

fn ipv4_probe(tunnel: bool) -> common::BackendGuard {
    use xrz_core::connectivity as c;
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let _ = events.send(c::LayerEvent::Dns(c::DnsOutcome {
            duration: Duration::from_millis(1),
            ipv4: c::DnsFamily::Resolved(vec!["127.0.0.1".parse().expect("ipv4")]),
            ipv6: c::DnsFamily::Skipped,
            failure: None,
        }));
        let _ = events.send(c::LayerEvent::Done(c::ProbeReport {
            icmp: c::PingOutcome::Reachable { avg: None },
            tcp: c::TcpOutcome::Connected {
                rtt: Duration::from_millis(134),
            },
            tunnel: tunnel.then_some(c::TunnelOutcome::Connected {
                rtt: Duration::from_millis(221),
            }),
            tunnel_probes_exit: false,
        }));
    }));
    common::BackendGuard
}

fn layout_node<'a>(nodes: &'a [LayoutNode], id: &str) -> &'a LayoutNode {
    nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("缺少 {id}"))
}

fn assert_visible(app: &Headless, ids: &[&str]) {
    let nodes = app.screen().layout_nodes();
    let by_id: std::collections::HashMap<_, _> = nodes.iter().map(|node| (node.id, node)).collect();
    for id in ids {
        let node = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("缺少 {id}"));
        assert!(!node.hidden, "{id} 应可见");
        let mut parent = by_id.get(&node.parent).copied();
        while let Some(ancestor) = parent {
            if ancestor.clips || ancestor.scroll.is_some() {
                assert!(
                    node.bounds.is_contained_within(&ancestor.bounds),
                    "{id} 被 {:?} 裁剪：{:?} 超出 {:?}",
                    ancestor.test_id,
                    node.bounds,
                    ancestor.bounds
                );
            }
            parent = by_id.get(&ancestor.parent).copied();
        }
    }
}

#[test]
fn running_ipv4_receipt_keeps_switch_and_ports_visible() {
    let guard = common::EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 缺少内核，跳过运行态回执布局");
        return;
    };
    guard.set_kernel(&kernel);
    let (dir, _) = common::preset_data_dir("stage-running-fit", &[LONG_NODE]);
    let _backend = ipv4_probe(true);
    let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
    config.environment.os = nsh_core::platform::Os::Windows;
    config.environment.pixel_ratio = 1.5;
    let mut app = Headless::start(config).unwrap();
    let wait = Duration::from_secs(15);
    app.wait_for_within("已停止", wait).unwrap();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", wait).unwrap();
    app.press("运行检测").unwrap();
    app.wait_for_within("全链路可用", wait).unwrap();
    let _ = app.settle();
    assert!(scroll_fits(&app));
    assert_visible(
        &app,
        &[
            "console-bigswitch",
            "probe-target",
            "probe-dns",
            "probe-tcp",
            "console-section-stats-head",
        ],
    );
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", wait).unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stopped_ipv4_probe_and_ports_adapt_to_default_and_compact_windows() {
    let _guard = common::EnvGuard::acquire();
    let wait = Duration::from_secs(10);
    for (tag, width, height, ratio, must_scroll) in [
        ("stage-probe-fit", 560.0, 720.0, 1.5_f32, false),
        ("stage-compact-probe-scroll", 640.0, 480.0, 1.0_f32, true),
    ] {
        let (data_dir, _) = common::preset_data_dir(tag, &[LONG_NODE]);
        let store = xrz_model::Store::new(&data_dir);
        let mut settings = store.load_settings();
        settings.socks_port = 10808;
        settings.http_port = 10809;
        store.save_settings(&settings).unwrap();
        let _backend = ipv4_probe(false);
        let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
        config.environment.pixel_ratio = ratio;
        let mut app = Headless::start(config).unwrap();
        app.set_viewport(Size::new(Points(width), Points(height)))
            .unwrap();
        app.wait_for_within("已停止", wait).unwrap();
        app.press("运行检测").unwrap();
        app.wait_for_within("id:probe-dns", wait).unwrap();
        app.wait_for_within("text:134 ms", wait).unwrap();
        let _ = app.settle();
        let before = app.screen().layout_nodes();
        let controls = layout_node(&before, "console-choices").bounds;
        let switch = layout_node(&before, "console-bigswitch").bounds;
        assert_visible(&app, &["console-bigswitch", "console-choices"]);
        if !must_scroll {
            assert!(scroll_fits(&app), "默认窗应完整可见");
            assert_visible(
                &app,
                &[
                    "console-stage-scroll",
                    "probe-target",
                    "probe-dns",
                    "probe-tcp",
                    "console-section-stats-head",
                    "console-ports-label",
                ],
            );
        }
        app.press("id:console-section-stats-head").unwrap();
        app.wait_for_within("text:SOCKS", wait).unwrap();
        let _ = app.settle();
        let nodes = app.screen().layout_nodes();
        assert_eq!(
            layout_node(&nodes, "console-bigswitch").bounds,
            switch,
            "展开端口不应移动主开关"
        );
        assert_eq!(
            layout_node(&nodes, "console-choices").bounds,
            controls,
            "展开端口不应移动底部控制区"
        );
        let node_name = layout_node(&nodes, "console-node-name");
        let name_text = &node_name.text.as_ref().expect("节点名称应有布局文本").text;
        assert_eq!(name_text.ellipsize, nsh_core::EllipsizeMode::Middle);
        assert_eq!(name_text.max_lines, 1);
        assert_eq!(name_text.text, LONG_NODE, "节点名称原文不应被改写");
        assert_eq!(
            app.screen()
                .accessibility(Some("id:console-node-name"))
                .unwrap()
                .expect("节点名称辅助节点")
                .name,
            LONG_NODE,
            "节点名称辅助名应保留全名"
        );
        assert_eq!(
            app.screen()
                .accessibility(Some("id:console-node-edit"))
                .unwrap()
                .expect("单节点编辑入口")
                .name,
            format!("编辑节点，当前 {LONG_NODE}"),
            "编辑入口辅助名应保留全名"
        );
        let head = layout_node(&nodes, "console-section-stats-head");
        let section = layout_node(&nodes, "console-section-stats");
        let socks = layout_node(&nodes, "port-socks");
        let http = layout_node(&nodes, "port-http");
        let (sb, hb) = (&socks.bounds, &http.bounds);
        assert!((sb.size.width.0 - hb.size.width.0).abs() <= 0.5);
        assert!((sb.origin.y.0 - hb.origin.y.0).abs() <= 0.5);
        let top = sb.origin.y.0 - head.bounds.origin.y.0 - head.bounds.size.height.0;
        let section_bottom = section.bounds.origin.y.0 + section.bounds.size.height.0;
        let bottom = section_bottom - sb.origin.y.0 - sb.size.height.0;
        assert!(top >= 7.5 && bottom >= 7.5, "端口留白不足：{top}/{bottom}");
        for (button, protocol, port) in [(socks, "SOCKS", "10808"), (http, "HTTP", "10809")] {
            let labels: Vec<_> = nodes
                .iter()
                .filter(|node| node.parent == button.id)
                .filter_map(|node| {
                    let text = &node.text.as_ref()?.text;
                    assert!(
                        text.no_wrap && node.bounds.size.height.0 <= 20.5,
                        "{protocol}"
                    );
                    Some(text.text.as_str())
                })
                .collect();
            assert_eq!(labels, [protocol, port]);
        }
        let needs_scroll = !scroll_fits(&app);
        if must_scroll {
            assert!(needs_scroll, "紧凑窗应实际滚动");
            let scroll = layout_node(&nodes, "console-stage-scroll");
            assert!(!scroll.scroll.as_ref().expect("舞台应可滚动").horizontal);
        }
        if needs_scroll {
            app.scroll("id:console-stage-scroll", px(10000.0)).unwrap();
            let _ = app.settle();
            assert_eq!(
                layout_node(&app.screen().layout_nodes(), "console-choices").bounds,
                controls,
                "滚动端口详情不应移动底部控制区"
            );
        }
        assert_visible(&app, &["port-socks", "port-http", "console-choices"]);
        if needs_scroll {
            app.scroll("id:console-stage-scroll", px(-10000.0)).unwrap();
            let _ = app.settle();
        }
        app.press("id:console-section-stats-head").unwrap();
        app.wait_for_gone("text:SOCKS", wait).unwrap();
        let _ = app.settle();
        let collapsed = app.screen().layout_nodes();
        assert_eq!(layout_node(&collapsed, "console-bigswitch").bounds, switch);
        assert_eq!(layout_node(&collapsed, "console-choices").bounds, controls);
        assert_visible(&app, &["console-bigswitch", "console-choices"]);
        drop(app);
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
