use crate::common;
use crate::common::wait_for_saved_view;

use crate::common::BackendGuard;
use std::time::Duration;

use nsh_core::prelude::{px, size};
use nsh_core::{Command, NodeId};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_core::connectivity::{LayerEvent, PingOutcome, ProbePlan, ProbeReport, TcpOutcome};
use xrz_core::probe_socks5;
use xrz_model::settings::ProbeMode;

use crate::common::EnvGuard;

const SEARCH: &str = "id:search";

fn panel_data_dir(tag: &str, names: &[&str]) -> (std::path::PathBuf, u16) {
    let (dir, port) = common::preset_data_dir(tag, names);
    let store = xrz_model::Store::new(&dir);
    let mut settings = store.load_settings();
    settings.console_view = xrz_model::ConsoleView::Advanced;
    store.save_settings(&settings).unwrap();
    (dir, port)
}

fn start_panel() -> Headless {
    let root = Root::of::<xrz_app::App>();
    open_panel(Headless::start(EngineConfig::new(root)).unwrap())
}

fn start_manual_panel() -> Headless {
    open_panel(common::manual_ui(Root::of::<xrz_app::App>()))
}

fn open_panel(mut app: Headless) -> Headless {
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    let (width, height) = xrz_app::DESKTOP_WINDOW_SIZE;
    app.set_viewport(size(px(width as f32), px(height as f32)))
        .unwrap();
    app.wait_for_within("id:node-list", Duration::from_secs(10))
        .unwrap();
    app
}

fn press_row_menu(app: &mut Headless, target: &str) {
    let mut last = String::new();
    for _ in 0..100 {
        match app.press(target) {
            Ok(()) => return,
            Err(error) => last = error,
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("行菜单触发器始终不可按（{target}）：{last}");
}

fn press_settled(app: &mut Headless, target: &str) {
    let mut last = None;
    let mut stable = 0;
    for _ in 0..20 {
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
    press_row_menu(app, target);
}

fn wait_for_saved_file(app: &mut Headless, path: &std::path::Path, timeout: Duration) {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => return,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("读取已保存文件失败（{}）：{error}", path.display()),
        }
        assert!(
            std::time::Instant::now() < deadline,
            "保存文件未写入（{}）：画面={:?}",
            path.display(),
            app.screen().texts()
        );
        app.wait(Duration::from_millis(10))
            .expect("推进界面等待保存文件");
    }
}

fn focus_target(app: &Headless, selector: &str) -> Option<NodeId> {
    app.screen()
        .press_target(selector)
        .ok()
        .flatten()
        .or_else(|| app.screen().id(selector).ok())
}

fn focus_command_count(app: &Headless, selector: &str) -> usize {
    let Some(target) = focus_target(app, selector) else {
        return 0;
    };
    app.screen()
        .commands()
        .iter()
        .filter(|(id, command)| *id == target && matches!(command, Command::Focus))
        .count()
}

fn focus_commands(app: &Headless) -> Vec<NodeId> {
    app.screen()
        .commands()
        .iter()
        .filter_map(|(id, command)| matches!(command, Command::Focus).then_some(*id))
        .collect()
}

fn focus_diagnostics(app: &Headless, selector: &str) -> String {
    format!(
        "目标={selector:?}/{:?} 样式={:?} 焦点命令={:?} 搜索文本={:?} 画面={:?}",
        focus_target(app, selector),
        app.screen().view_style(selector),
        focus_commands(app),
        app.screen().input_text(SEARCH).ok().flatten(),
        app.screen().texts()
    )
}

fn wait_for_keyboard_focus(app: &mut Headless, selector: &str, baseline: usize) {
    let what = format!("键盘焦点回到 `{selector}`");
    let observed = app.wait_until(&what, Duration::from_secs(5), |screen| {
        let target = screen
            .press_target(selector)
            .ok()
            .flatten()
            .or_else(|| screen.id(selector).ok());
        let Some(target) = target else {
            return false;
        };
        let mut count = 0;
        let mut latest = None;
        for (id, command) in screen.commands() {
            if matches!(command, Command::Focus) {
                latest = Some(*id);
                if *id == target {
                    count += 1;
                }
            }
        }
        count > baseline && latest == Some(target)
    });
    if let Err(error) = observed {
        panic!(
            "{what} 未就绪：{error}；{}",
            focus_diagnostics(app, selector)
        );
    }
    let _ = app.settle();
    let target = focus_target(app, selector);
    let latest = app
        .screen()
        .commands()
        .iter()
        .rev()
        .find_map(|(id, command)| matches!(command, Command::Focus).then_some(*id));
    assert_eq!(
        latest,
        target,
        "键盘焦点未停留在 `{selector}`：{}",
        focus_diagnostics(app, selector)
    );
}

#[test]
fn large_list_modes_are_local_and_keep_the_current_selection() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir(
        "list-modes",
        &["Zulu", "Alpha", "Bravo", "Charlie", "Delta", "Echo"],
    );
    let store = xrz_model::Store::new(&dir);
    let original = store.load_nodes();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        emit_stub(events, stub_report())
    }));
    let _backend = BackendGuard;
    let mut app = start_panel();
    let top = |app: &Headless, id: &str| {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.test_id.as_deref() == Some(id))
            .unwrap()
            .bounds
            .origin
            .y
            .0
    };
    let first = "row-menu-node-0";
    let second = "row-menu-node-1";
    assert!(top(&app, first) < top(&app, second));
    app.press("id:node-list-mode").unwrap();
    let by_name = "role:menuitemradio[按名称]";
    app.wait_for(by_name).unwrap();
    assert_eq!(
        app.screen().accessibility_state(by_name).unwrap().checked,
        Some(nsh_core::Checked::False)
    );
    app.press(by_name).unwrap();
    app.wait_for_within("label:节点筛选与排序，按名称", Duration::from_secs(10))
        .unwrap();
    assert!(top(&app, second) < top(&app, first));
    press_row_menu(&mut app, "id:row-menu-node-0");
    app.press("id:row-menu-probe").unwrap();
    app.wait_for_within("text:/35 ms/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_gone("id:row-menu-probe", Duration::from_secs(2))
        .unwrap();
    press_settled(&mut app, "id:node-list-mode");
    app.wait_for(by_name).unwrap();
    assert_eq!(
        app.screen().accessibility_state(by_name).unwrap().checked,
        Some(nsh_core::Checked::True)
    );
    app.press("仅未检测").unwrap();
    app.wait_for_within("节点 · 5/6", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("id:row-menu-node-0").unwrap(), 0);
    app.set_viewport(size(px(640.), px(480.))).unwrap();
    app.wait_for_within("管理节点", Duration::from_secs(10))
        .unwrap();
    app.press("管理节点").unwrap();
    app.wait_for_within("节点 · 5/6", Duration::from_secs(5))
        .unwrap();
    app.press("id:node-list-mode").unwrap();
    app.press("全部").unwrap();
    app.wait_for_within("id:node-selected", Duration::from_secs(5))
        .unwrap();
    assert!(top(&app, first) < top(&app, second));
    assert_eq!(store.load_nodes(), original);
    assert_eq!(
        store.load_settings().current_node,
        Some(original[0].id.clone())
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn panel_lists_and_filters_nodes() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = panel_data_dir("filter", &["香港 01", "日本 02"]);

    let mut app = start_manual_panel();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:日本 02", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:node-selected", Duration::from_secs(10))
        .unwrap();

    app.wait_for_within("id:toggle-search", Duration::from_secs(10))
        .unwrap();
    let trigger_bounds = |app: &Headless| {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some("toggle-search"))
            .unwrap()
            .bounds
    };
    let expanded = |app: &Headless| {
        app.screen()
            .accessibility_state("id:toggle-search")
            .unwrap()
            .expanded
    };
    let before = trigger_bounds(&app);
    assert_eq!(expanded(&app), Some(false));
    app.press("role:button[搜索节点]").unwrap();
    app.wait_for_within("role:button[收起并清空搜索]", Duration::from_secs(5))
        .unwrap();
    assert_eq!(trigger_bounds(&app), before);
    assert_eq!(expanded(&app), Some(true));
    app.type_text(SEARCH, "日本").unwrap();
    app.wait_for_within("text:日本 02", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("text:香港 01").unwrap(),
        1,
        "过滤后面板行消失，舞台身份块仍显示当前节点"
    );

    app.press_key("escape").unwrap();
    assert_eq!(app.screen().input_text(SEARCH).unwrap(), Some(""));
    app.type_text(SEARCH, "127.0.0.1:1").unwrap();
    assert_eq!(app.screen().count("text:日本 02").unwrap(), 1);
    app.type_text(SEARCH, "9").unwrap();
    app.wait_for_within("text:没有匹配的节点", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("text:试试名称的一部分或端口号").unwrap(),
        0,
        "搜索框已有名称地址或端口提示"
    );
    app.press("role:button[清空搜索]").unwrap();
    assert_eq!(app.screen().input_text(SEARCH).unwrap(), Some(""));
    assert_eq!(expanded(&app), Some(true));
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();
    assert!(
        app.screen().count("text:香港 01").unwrap() >= 2,
        "清空搜索后行恢复（舞台 + 面板行）"
    );
    app.type_text(SEARCH, "日本").unwrap();
    assert_eq!(app.screen().input_text(SEARCH).unwrap(), Some("日本"));
    assert_eq!(app.screen().count("text:日本 02").unwrap(), 1);

    app.press("role:button[收起并清空搜索]").unwrap();
    app.wait_for_within("role:button[搜索节点]", Duration::from_secs(5))
        .unwrap();
    assert_eq!(expanded(&app), Some(false));
    app.wait_for_gone(SEARCH, Duration::from_secs(5)).unwrap();
    app.press("role:button[搜索节点]").unwrap();
    app.wait_for(SEARCH).unwrap();
    assert_eq!(app.screen().input_text(SEARCH).unwrap(), Some(""));

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn node_edits_identify_the_running_target_until_explicit_restart() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };
    let (dir, _) = panel_data_dir("pending-edit", &["东京"]);
    let mut app = start_panel();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", Duration::from_secs(30))
        .unwrap();
    press_row_menu(&mut app, "id:row-menu-node-0");
    app.press("编辑…").unwrap();
    app.clear("id:m-port").unwrap();
    app.type_text("id:m-port", "8443").unwrap();
    app.press("text:保存").unwrap();
    app.wait_for_within("text:待生效地址：127.0.0.1:8443", Duration::from_secs(5))
        .unwrap();
    app.press("重启并应用").unwrap();
    app.wait_for_within("text:节点配置已生效 · 东京", Duration::from_secs(30))
        .unwrap();
    assert!(!app.screen().matches("id:node-pending-change").unwrap());
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", Duration::from_secs(15))
        .unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stale_node_dispatch_waits_for_proxy_operation_to_finish() {
    use common::exit_fake::{FakeBackend, RestoreMode};
    use nsh_core::prelude::Owner;
    use xrz_app::proxy::{ProxyOp, ProxyService};
    use xrz_app::switch::{SwitchFlow, execute_switch};

    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("proxy-switch", &["原节点", "新节点"]);
    let runtime = nsh_core::element::reactive::Runtime::default();
    let _entered = runtime.enter();
    Owner::detached().run(|| {
        let data = xrz_app::data::DataStore::open();
        let backend = std::sync::Arc::new(FakeBackend::new(RestoreMode::Ok));
        let proxy = ProxyService::with_backend(&data, backend);
        let session = xrz_app::session::KernelSession::start();
        let flow = SwitchFlow::with_proxy(proxy.clone());
        let toasts = xrz_app::ui::Toasts::new();
        let nodes = data.nodes();
        let dispatch = || execute_switch(&data, &session, &flow, &toasts, nodes[1].id.clone());
        for op in [ProxyOp::Checking, ProxyOp::TurningOn, ProxyOp::TurningOff] {
            proxy.seed_pending_for_test(Some(op));
            dispatch();
            assert_eq!(data.current_node().as_ref(), Some(&nodes[0]));
            assert!(flow.pending().is_none());
        }
        proxy.seed_pending_for_test(None);
        dispatch();
        assert_eq!(data.current_node().as_ref(), Some(&nodes[1]));
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn panel_click_switches_node_while_running() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过切换端到端");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };
    let (data_dir, socks_port) = panel_data_dir("switch", &["香港 01", "日本 02"]);

    xrz_app::probes::set_backend(std::sync::Arc::new(|_, _, _, _, events| {
        emit_stub(events, stub_report())
    }));
    let _backend = BackendGuard;

    let mut app = start_panel();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", Duration::from_secs(30))
        .unwrap();
    let proxy = format!("127.0.0.1:{socks_port}");
    let probe = |label: &str| {
        let outcome = probe_socks5(&proxy, "www.example.com", 443, Duration::from_secs(5));
        assert!(
            outcome.handshake_ok(),
            "{label}: SOCKS 探针应握手通过，实际 {outcome}"
        );
    };
    probe("切换前");

    app.wait_for_within("text:日本 02", Duration::from_secs(10))
        .unwrap();
    app.press("text:日本 02").unwrap();
    app.wait_for_within("text:已切换到 日本 02", Duration::from_secs(30))
        .unwrap();
    probe("切换后");

    app.press("role:button[验证]").unwrap();
    app.wait_for_within("text:/35 ms/", Duration::from_secs(10))
        .unwrap();

    app.wait_for_within("运行中", Duration::from_secs(15))
        .unwrap();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", Duration::from_secs(15))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

fn stub_report() -> ProbeReport {
    ProbeReport {
        tunnel_probes_exit: false,
        icmp: PingOutcome::Reachable {
            avg: Some(Duration::from_millis(32)),
        },
        tcp: TcpOutcome::Connected {
            rtt: Duration::from_millis(35),
        },
        tunnel: None,
    }
}

fn emit_stub(events: std::sync::mpsc::Sender<LayerEvent>, report: ProbeReport) {
    let _ = events.send(LayerEvent::Icmp(report.icmp.clone()));
    let _ = events.send(LayerEvent::Tcp(report.tcp.clone()));
    if let Some(tunnel) = report.tunnel.clone() {
        let _ = events.send(LayerEvent::Tunnel(tunnel));
    }
    let _ = events.send(LayerEvent::Done(report));
}

#[test]
fn panel_probe_reports_in_flight_then_latency_conclusion() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = panel_data_dir("probe", &["香港 01"]);

    let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
    let gate_in_stub = std::sync::Arc::new(std::sync::Mutex::new(gate_rx));
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let _ = gate_in_stub.lock().unwrap().recv();
        emit_stub(events, stub_report())
    }));
    let _backend = BackendGuard;

    let mut app = start_panel();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();

    assert_eq!(app.screen().count("id:probe-all").unwrap(), 0);
    press_row_menu(&mut app, "id:row-menu-node-0");
    app.press("id:row-menu-probe").unwrap();
    app.wait_for_within("text:/检测中/", Duration::from_secs(10))
        .unwrap();
    drop(gate_tx);
    app.wait_for_within("text:/35 ms/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/刚刚/", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn probe_receipt_keeps_launch_target_until_explicit_retest() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("probe-receipt-mode", &["A"]);
    let (tx, rx) = std::sync::mpsc::channel();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, plan, events| {
        tx.send((plan, events)).unwrap();
    }));
    let _backend = BackendGuard;
    let mut app = start_panel();
    let timeout = Duration::from_secs(5);
    let select = |app: &mut Headless, mode: ProbeMode| {
        press_settled(app, "id:console-probe-mode");
        app.wait_for_within(mode.detail(), timeout).unwrap();
        press_settled(app, mode.label());
        app.wait_for_gone(mode.detail(), timeout).unwrap();
        let trigger = format!("id:console-probe-mode >> text:{}", mode.label());
        app.wait_for_within(&trigger, timeout).unwrap();
    };
    let quick = "id:console-probe-receipt >> text:快速 · 目标：节点服务器";
    let changed = "id:console-probe-receipt >> text:档位已更改，需重新检测";
    select(&mut app, ProbeMode::Quick);
    press_settled(&mut app, "运行检测");
    let (plan, events) = rx.recv_timeout(timeout).unwrap();
    assert_eq!(plan, ProbePlan::QUICK);
    app.wait_for_within(quick, timeout).unwrap();
    select(&mut app, ProbeMode::TunnelExit);
    app.wait_for_within(changed, timeout).unwrap();
    assert!(app.screen().matches(quick).unwrap());
    assert!(app.screen().matches("取消检测").unwrap());
    let mut report = stub_report();
    report.icmp = PingOutcome::Skipped;
    report.tunnel = Some(xrz_core::connectivity::TunnelOutcome::Connected {
        rtt: Duration::from_millis(44),
    });
    emit_stub(events, report.clone());
    app.wait_for_within(
        "id:console-probe-receipt >> text:链路可用 · 未检测 ICMP",
        timeout,
    )
    .unwrap();
    app.wait_for_within("重新检测", timeout).unwrap();
    assert!(app.screen().matches(quick).unwrap());
    assert!(app.screen().matches(changed).unwrap());
    select(&mut app, ProbeMode::Quick);
    app.wait_for_gone(changed, timeout).unwrap();
    select(&mut app, ProbeMode::TunnelExit);
    app.wait_for_within(changed, timeout).unwrap();
    assert!(app.screen().matches(quick).unwrap());
    assert!(matches!(
        rx.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    press_settled(&mut app, "重新检测");
    let (plan, events) = rx.recv_timeout(timeout).unwrap();
    assert_eq!(plan, ProbePlan::TUNNEL_EXIT);
    report.tunnel_probes_exit = true;
    report.tcp = TcpOutcome::Connected {
        rtt: Duration::from_millis(51),
    };
    emit_stub(events, report);
    app.wait_for_within("id:console-probe-receipt >> text:51 ms", timeout)
        .unwrap();
    app.wait_for_within("重新检测", timeout).unwrap();
    app.wait_for_within(
        "id:console-probe-receipt >> text:经隧道检测出口 · TCP：节点服务器 · 隧道目标：www.gstatic.com:80",
        timeout,
    ).unwrap();
    assert!(!app.screen().matches(changed).unwrap());
    assert!(!app.screen().matches(quick).unwrap());
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn batch_freezes_plan_before_first_dispatch_and_through_refills() {
    use nsh_core::prelude::Owner;
    use xrz_app::probes::{ProbeService, StartOutcome};

    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("batch-plan", &["A", "B", "C", "D", "E"]);
    let (tx, rx) = std::sync::mpsc::channel();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, plan, events| {
        tx.send((plan, events)).unwrap();
    }));
    let _backend = BackendGuard;
    let runtime = nsh_core::element::reactive::Runtime::default();
    let _entered = runtime.enter();
    Owner::detached().run(|| {
        let data = xrz_app::data::DataStore::open();
        let session = xrz_app::session::KernelSession::start();
        let probes = ProbeService::new();
        assert_eq!(probes.start_batch(&session, &data), StartOutcome::Started);
        data.set_probe_mode(ProbeMode::Quick).unwrap();
        probes.pump(&session, &data);
        let receive = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut first = (0..4).map(|_| receive()).collect::<Vec<_>>();
        assert!(first.iter().all(|(plan, _)| *plan == ProbePlan::FULL));
        data.set_probe_mode(ProbeMode::TunnelExit).unwrap();
        emit_stub(first.pop().unwrap().1, stub_report());
        probes.pump(&session, &data);
        let (plan, last) = receive();
        assert_eq!(plan, ProbePlan::FULL);
        assert_eq!(probes.batch_progress(), Some((1, 5)));
        emit_stub(last, stub_report());
        for (_, events) in first {
            emit_stub(events, stub_report());
        }
        probes.pump(&session, &data);
        assert_eq!(probes.batch_progress(), None);
        assert_eq!(probes.start_batch(&session, &data), StartOutcome::Started);
        probes.pump(&session, &data);
        for _ in 0..4 {
            assert_eq!(receive().0, ProbePlan::TUNNEL_EXIT);
        }
        probes.cancel_batch();
    });
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn four_standalone_probes_leave_four_batch_slots_and_survive_cancel() {
    use nsh_core::prelude::Owner;
    use xrz_app::probes::{ProbeService, StartOutcome};

    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir(
        "batch-independent",
        &["A", "B", "C", "D", "E", "F", "G", "H", "I"],
    );
    let (tx, rx) = std::sync::mpsc::channel();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        tx.send(events).unwrap();
    }));
    let _backend = BackendGuard;
    let runtime = nsh_core::element::reactive::Runtime::default();
    let _entered = runtime.enter();
    Owner::detached().run(|| {
        let data = xrz_app::data::DataStore::open();
        let session = xrz_app::session::KernelSession::start();
        let probes = ProbeService::new();
        let nodes = data.nodes();
        for node in &nodes[..4] {
            assert_eq!(probes.start(node, &session, &data), StartOutcome::Started);
        }
        let receive = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let singles = (0..4).map(|_| receive()).collect::<Vec<_>>();
        assert_eq!(probes.start_batch(&session, &data), StartOutcome::Started);
        probes.pump(&session, &data);
        assert_eq!(probes.batch_progress(), Some((0, 5)));
        let batch = (0..4).map(|_| receive()).collect::<Vec<_>>();
        assert!(nodes[..8].iter().all(|n| probes.is_inflight(&n.id)));
        assert!(!probes.is_inflight(&nodes[8].id));
        probes.cancel_batch();
        assert_eq!(probes.batch_progress(), None);
        assert!(nodes[..4].iter().all(|n| probes.is_inflight(&n.id)));
        assert!(nodes[4..].iter().all(|n| !probes.is_inflight(&n.id)));
        for events in singles.into_iter().chain(batch) {
            emit_stub(events, stub_report());
        }
        probes.pump(&session, &data);
        for node in &nodes[..4] {
            assert_eq!(
                probes.state_of(&node.id).unwrap().state,
                xrz_app::probes::ProbeState::Done(stub_report())
            );
        }
        assert!(nodes[4..].iter().all(|n| probes.state_of(&n.id).is_none()));
        assert!(nodes.iter().all(|n| !probes.is_inflight(&n.id)));
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn panel_batch_cancel_preserves_standalone_probe() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) =
        panel_data_dir("batch-skip", &["香港 01", "日本 02", "新加坡 03"]);

    let (tx, rx) = std::sync::mpsc::channel();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        tx.send(events).unwrap();
    }));
    let _backend = BackendGuard;

    let mut app = start_panel();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();

    press_row_menu(&mut app, "id:row-menu-node-0");
    app.press("id:row-menu-probe").unwrap();
    app.wait_for_within("text:/检测中/", Duration::from_secs(10))
        .unwrap();

    let standalone = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    press_settled(&mut app, "id:probe-all");
    app.wait_for_within("role:button[取消检测，已完成 0/2]", Duration::from_secs(10))
        .unwrap();
    press_settled(&mut app, "id:probe-all");
    app.wait_for_within("text:检测全部", Duration::from_secs(5))
        .unwrap();
    emit_stub(standalone, stub_report());
    app.wait_for_within("text:35 ms", Duration::from_secs(5))
        .unwrap();
    app.wait_for_gone("text:检测中", Duration::from_secs(2))
        .unwrap();
    app.wait_for_within("text:检测全部", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn panel_batch_probe_reports_progress_and_resets_entry() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = panel_data_dir("batch", &["香港 01", "日本 02", "新加坡 03"]);

    let (release, wait) = std::sync::mpsc::channel::<()>();
    let first_job = std::sync::Mutex::new(Some(wait));
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let gate = first_job.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.recv();
        }
        emit_stub(events, stub_report());
    }));
    let _backend = BackendGuard;

    let mut app = start_panel();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();

    press_row_menu(&mut app, "id:probe-all");
    app.wait_for_within("role:button[取消检测，已完成 2/3]", Duration::from_secs(10))
        .unwrap();
    drop(release);
    app.wait_until(
        "三个节点都落位（延迟列 35 ms）",
        Duration::from_secs(10),
        |screen| screen.count("text:/35 ms/").unwrap_or(0) >= 3,
    )
    .unwrap();
    app.wait_for_within("text:检测全部", Duration::from_secs(10))
        .unwrap();
    app.wait_for_gone("text:检测中", Duration::from_secs(2))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn panel_batch_probe_cancel_clears_in_flight_immediately() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) =
        panel_data_dir("batch-cancel", &["香港 01", "日本 02", "新加坡 03"]);

    xrz_app::probes::set_backend(std::sync::Arc::new(|_, _, _, _, _| {
        loop {
            std::thread::sleep(Duration::from_millis(200));
        }
    }));
    let _backend = BackendGuard;

    let mut app = start_panel();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();

    press_row_menu(&mut app, "id:probe-all");
    app.wait_for_within("role:button[取消检测，已完成 0/3]", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:检测中", Duration::from_secs(10))
        .unwrap();
    press_row_menu(&mut app, "id:probe-all");
    app.wait_for_gone("text:检测中", Duration::from_secs(2))
        .unwrap();
    app.wait_for_within("text:检测全部", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn panel_batch_probe_caps_concurrent_backends_at_four() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = panel_data_dir(
        "batch-cap",
        &[
            "香港 01",
            "日本 02",
            "新加坡 03",
            "美国 04",
            "德国 05",
            "英国 06",
            "法国 07",
            "加拿大 08",
            "澳洲 09",
        ],
    );

    let inflight = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let peak = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (inflight_for_backend, peak_for_backend) = (inflight.clone(), peak.clone());
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let now = inflight_for_backend.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        peak_for_backend.fetch_max(now, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(150));
        emit_stub(events, stub_report());
        inflight_for_backend.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }));
    let _backend = BackendGuard;

    let mut app = start_panel();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();

    press_row_menu(&mut app, "id:probe-all");
    app.wait_for_within("text:/取消 · /", Duration::from_secs(10))
        .unwrap();
    app.wait_until(
        "九个节点都落位（延迟列 35 ms）",
        Duration::from_secs(10),
        |screen| screen.count("text:/35 ms/").unwrap_or(0) >= 9,
    )
    .unwrap();
    app.wait_for_gone("text:/取消 · /", Duration::from_secs(2))
        .unwrap();
    assert_eq!(
        peak.load(std::sync::atomic::Ordering::SeqCst),
        4,
        "并发峰值恰为上限"
    );
    assert_eq!(
        inflight.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "全部结算后无残留"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn cancelling_an_edit_keeps_the_manual_import_draft() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _) = panel_data_dir("edit-draft", &["香港 01"]);
    let mut app = start_manual_panel();

    let open_import = |app: &mut Headless| {
        press_settled(app, "id:console-add-node");
        app.wait_for_within("text:导入节点", Duration::from_secs(10))
            .unwrap();
    };
    open_import(&mut app);
    app.press("text:手动填写").unwrap();
    app.type_text("id:m-name", "新节点草稿").unwrap();
    app.press("text:取消").unwrap();
    app.wait_for_gone("text:导入节点", Duration::from_secs(10))
        .unwrap();

    press_row_menu(&mut app, "id:row-menu-node-0");
    app.press("编辑…").unwrap();
    app.wait_for_within("text:编辑节点", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:m-name").unwrap(),
        Some("香港 01")
    );
    app.press("text:取消").unwrap();
    app.wait_for_gone("text:编辑节点", Duration::from_secs(10))
        .unwrap();

    open_import(&mut app);
    assert_eq!(
        app.screen().input_text("id:m-name").unwrap(),
        Some("新节点草稿")
    );
    assert_eq!(app.screen().input_text("id:m-uuid").unwrap(), Some(""));
    std::fs::remove_dir_all(data_dir).unwrap();
}

#[test]
fn panel_edit_prefills_and_saves_in_place() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = panel_data_dir("edit", &["香港 01"]);
    let store = xrz_model::Store::new(&data_dir);
    let mut nodes = store.load_nodes();
    nodes[0].note = Some("保留本地备注".into());
    let reality = nodes[0].reality.as_mut().unwrap();
    reality.spider_x = Some("/path".into());
    reality.post_quantum = Some(true);
    reality.mldsa65_verify = Some("verify".into());
    reality.mldsa65_seed = Some("seed".into());
    store.save_nodes(&nodes).unwrap();

    let mut app = start_manual_panel();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();

    press_row_menu(&mut app, "id:row-menu-node-0");
    app.press("编辑…").unwrap();
    app.wait_for_within("text:编辑节点", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:m-name").unwrap(),
        Some("香港 01")
    );
    assert_eq!(app.screen().input_text("id:m-port").unwrap(), Some("1"));
    assert_eq!(
        app.screen().input_text("id:m-sni").unwrap(),
        Some("www.microsoft.com")
    );

    app.clear("id:m-name").unwrap();
    app.type_text("id:m-name", "香港 01 改").unwrap();
    app.press("text:保存").unwrap();
    app.wait_for_within("text:已保存 香港 01 改", Duration::from_secs(10))
        .unwrap();
    app.wait_for_gone("text:编辑节点", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:香港 01 改", Duration::from_secs(10))
        .unwrap();

    app.wait_for_within("text:已改名", Duration::from_secs(2))
        .unwrap();
    app.wait_for_gone("text:已改名", Duration::from_secs(4))
        .unwrap();
    let stored = xrz_model::Store::new(&data_dir).load_nodes();
    assert_eq!(stored.len(), 1);
    nodes[0].name = "香港 01 改".into();
    assert_eq!(stored, nodes, "改名不应改变未编辑的参数或备注");

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn stage_controls_expose_accessible_names() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = panel_data_dir("labels", &["香港 01", "日本 02"]);

    let mut app = start_panel();
    assert!(
        app.screen().count("label:/香港 01/").unwrap() >= 1,
        "节点身份块应暴露带当前节点名的按钮名称"
    );
    assert!(
        app.screen().count("label:/完整/").unwrap() >= 1,
        "探测档位触发器应暴露带当前档位的按钮名称"
    );
    assert!(
        app.screen().count(r"label:/127\.0\.0\.1:1/").unwrap() >= 1,
        "地址芯片应暴露复制动作名称"
    );
    app.press("id:console-node-addr").unwrap();
    assert_eq!(app.screen().clipboard(), Some("127.0.0.1:1"));
    assert_eq!(app.screen().count("id:console-probe-receipt").unwrap(), 0);

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn deletion_distinguishes_same_name_nodes_and_preserves_the_other_selection() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("same-name", &["香港", "香港"]);
    let store = xrz_model::Store::new(&dir);
    let mut nodes = store.load_nodes();
    nodes[1].address = "2001:db8::7".to_owned();
    nodes[1].port = 8443;
    store.save_nodes(&nodes).unwrap();

    let mut app = start_manual_panel();
    app.answer_dialogs_myself();
    for (row, endpoint, notice, answer) in [
        ("node-0", "127.0.0.1:1", "清空当前选择", "取消"),
        ("node-1", "[2001:db8::7]:8443", "当前选择不变", "删除"),
    ] {
        press_row_menu(&mut app, &format!("id:row-menu-{row}"));
        app.press("role:menuitem[删除节点…]").unwrap();
        let dialog = app.pending_dialog().expect("删除前应确认");
        let message = dialog.message.as_deref().unwrap();
        assert!(
            message.contains(endpoint) && message.contains(notice),
            "{message}"
        );
        app.answer_dialog(nsh_testing::DialogAnswer::Press(answer.into()))
            .unwrap();
        app.wait_for_gone("role:menuitem[删除节点…]", Duration::from_secs(5))
            .unwrap();
    }
    app.wait_for_within("text:已删除 香港", Duration::from_secs(10))
        .unwrap();
    assert_eq!(store.load_nodes(), nodes[..1]);
    assert_eq!(
        store.load_settings().current_node.as_deref(),
        Some("node-0")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn panel_delete_current_node_is_blocked_while_running() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过删除保护端到端");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };
    let (data_dir, _socks_port) = panel_data_dir("delete-current", &["香港 01", "日本 02"]);

    let mut app = start_panel();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", Duration::from_secs(30))
        .unwrap();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();

    press_row_menu(&mut app, "id:row-menu-node-0");
    app.wait_for_within("role:menuitem[删除节点…]", Duration::from_secs(10))
        .expect("运行中当前节点仍应看到删除项，只是禁用");
    assert!(
        !app.screen()
            .enabled("role:menuitem[删除节点…]")
            .expect("读取删除项状态"),
        "运行中当前节点的删除项必须禁用"
    );
    press_settled(&mut app, "role:menuitem[编辑…]");
    app.wait_for_within("id:node-import-footer", Duration::from_secs(5))
        .unwrap();
    app.press("text:取消").unwrap();
    app.wait_for_gone("text:编辑节点", Duration::from_secs(10))
        .unwrap();

    let stored = xrz_model::Store::new(&data_dir).load_nodes();
    assert_eq!(stored.len(), 2, "被禁用的删除不得动到节点");

    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", Duration::from_secs(15))
        .unwrap();
    press_row_menu(&mut app, "id:row-menu-node-0");
    app.wait_for_within("role:menuitem[删除节点…]", Duration::from_secs(10))
        .unwrap();
    assert!(
        app.screen()
            .enabled("role:menuitem[删除节点…]")
            .expect("读取删除项状态"),
        "停止后当前节点的删除项应恢复可用"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn sharing_hides_identity_search_and_shortcuts_then_restores_the_workspace() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("sharing", &["私有节点甲", "私有节点乙"]);
    let store = xrz_model::Store::new(&dir);
    let original = store.load_nodes();
    let mut app = start_manual_panel();
    app.wait_for_within("id:toggle-search", Duration::from_secs(10))
        .unwrap();
    app.press("id:toggle-search").unwrap();
    app.type_text(SEARCH, "私有节点乙").unwrap();
    app.press("更多操作").unwrap();
    app.press("id:share-view").unwrap();
    app.wait_for_within("id:private-workspace", Duration::from_secs(10))
        .unwrap();
    for selector in [
        "text:/私有节点/",
        "label:/私有节点/",
        "id:search",
        "id:console-node-addr",
        "id:console-panel",
        "id:console-add-node",
        "id:local-port-options",
        "id:open-local-ports",
        "label:/复制 (SOCKS5|HTTP) 地址/",
    ] {
        assert_eq!(app.screen().count(selector).unwrap(), 0, "{selector}");
    }
    app.press_key("mod+k").unwrap();
    app.press_key("mod+,").unwrap();
    assert_eq!(app.screen().count("id:quick-switch").unwrap(), 0);
    assert_eq!(
        app.screen().count("id:settings-nav-item-general").unwrap(),
        0
    );
    app.press("id:leave-share-view").unwrap();
    app.wait_for_within("id:console-node-addr", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().input_text(SEARCH).unwrap(), Some("私有节点乙"));
    assert_eq!(store.load_nodes(), original);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn privacy_layout_centers_content_and_scrolls_when_short() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("privacy-layout", &["私有节点甲"]);
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("id:console-menu", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-menu").unwrap();
    app.press("id:share-view").unwrap();
    app.wait_for_within("id:private-workspace", Duration::from_secs(10))
        .unwrap();
    let bounds = |app: &Headless, id: &str| {
        app.screen()
            .layout(&format!("id:{id}"))
            .unwrap()
            .unwrap()
            .bounds
    };
    let center_x =
        |bounds: &nsh_core::Bounds<nsh_core::Points>| bounds.origin.x.0 + bounds.size.width.0 / 2.0;
    for width in [560.0, 960.0] {
        app.set_viewport(size(px(width), px(720.0))).unwrap();
        let _ = app.settle();
        let scroll = bounds(&app, "private-scroll");
        let content = bounds(&app, "private-content");
        let top = content.origin.y.0 - scroll.origin.y.0;
        let bottom =
            scroll.origin.y.0 + scroll.size.height.0 - (content.origin.y.0 + content.size.height.0);
        assert!(top >= 23.5, "{width}: 标题栏下缺少上间距 {top}");
        assert!(
            (top - bottom).abs() <= 1.0 && (center_x(&content) - center_x(&scroll)).abs() <= 1.0,
            "{width}: 内容组未居中 {top}/{bottom} {content:?} {scroll:?}"
        );
        assert!(content.size.width.0 <= 616.5, "{width}: 阅读宽度超限");
    }
    let switch = bounds(&app, "console-bigswitch");
    let label = bounds(&app, "private-node-label");
    assert!((center_x(&switch) - center_x(&label)).abs() <= 1.5);
    app.set_viewport(size(px(560.0), px(420.0))).unwrap();
    app.set_environment("隐私矮窗放大文字", |env| env.font_scale = 1.5)
        .unwrap();
    let _ = app.settle();
    let scroll_node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("private-scroll"))
        .expect("缺少 private-scroll");
    let info = scroll_node.scroll.as_ref().expect("隐私内容区应可滚动");
    assert!(!info.horizontal, "隐私内容只应竖向滚动");
    let content_size = info.content_size.expect("隐私滚动内容应有尺寸");
    assert!(
        content_size.height.0 > scroll_node.bounds.size.height.0 + 1.0,
        "矮窗大字下应可滚动：{content_size:?}/{}",
        scroll_node.bounds.size.height.0
    );
    app.scroll("id:private-scroll", px(10000.0)).unwrap();
    let warning = app
        .screen()
        .layout("id:private-warning")
        .unwrap()
        .expect("缺少 private-warning");
    assert!(
        !warning.hidden && !warning.clipped && warning.bounds.size.height.0 > 0.0,
        "滚动到底后警告应完整可见：{warning:?}"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reading_position_survives_search_and_view_changes() {
    let _guard = EnvGuard::acquire();
    let names = (0..90).map(|i| format!("站点{i:02}")).collect::<Vec<_>>();
    let (dir, _) = panel_data_dir(
        "reading",
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let mut app = start_panel();
    app.set_viewport(size(px(1120.), px(760.))).unwrap();
    for _ in 0..4 {
        app.scroll("id:node-list", px(420.)).unwrap();
    }
    let visible = |app: &Headless| {
        (1..90)
            .filter(|index| {
                app.screen()
                    .layout(&format!("text:站点{index:02}"))
                    .unwrap()
                    .is_some_and(|item| !item.hidden && !item.clipped)
            })
            .collect::<Vec<_>>()
    };
    let before = visible(&app);
    assert!(before.len() > 2 && before[0] > 10, "{before:?}");
    app.type_text(SEARCH, "站点01").unwrap();
    app.wait_for_within("text:站点01", Duration::from_secs(5))
        .unwrap();
    app.press_key("escape").unwrap();
    let after = visible(&app);
    assert!(after.contains(&before[1]), "{before:?} -> {after:?}");
    app.press("id:console-menu").unwrap();
    app.press("默认视图").unwrap();
    app.wait_for_gone(SEARCH, Duration::from_secs(10)).unwrap();
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    wait_for_saved_view(&mut app, &dir, xrz_model::ConsoleView::Default);
    app.press("id:console-menu").unwrap();
    app.press("高级视图").unwrap();
    app.wait_for_within(SEARCH, Duration::from_secs(10))
        .unwrap();
    wait_for_saved_view(&mut app, &dir, xrz_model::ConsoleView::Advanced);
    let after = visible(&app);
    assert!(after.contains(&before[1]), "{before:?} -> {after:?}");
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn delete_returns_keyboard_focus_to_the_successor_without_selecting_it() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("successor", &["第一", "第二", "第三"]);
    let store = xrz_model::Store::new(&dir);
    let mut app = start_manual_panel();
    app.answer_dialogs_myself();
    let successor_focus = focus_command_count(&app, "text:第三");
    press_row_menu(&mut app, "id:row-menu-node-1");
    app.press("role:menuitem[删除节点…]").unwrap();
    app.answer_dialog(nsh_testing::DialogAnswer::Press("删除".into()))
        .unwrap();
    app.wait_for_within("text:已删除 第二", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        store.load_settings().current_node.as_deref(),
        Some("node-0")
    );
    wait_for_keyboard_focus(&mut app, "text:第三", successor_focus);
    app.press_key("enter").unwrap();
    app.wait_for_within("role:button[切换节点，当前 第三]", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        store.load_settings().current_node.as_deref(),
        Some("node-2")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn filtered_edit_falls_back_to_search_and_last_deletion_to_import() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("fallback", &["旧名称"]);
    let mut app = start_manual_panel();
    app.wait_for_within("id:toggle-search", Duration::from_secs(10))
        .unwrap();
    app.press("id:toggle-search").unwrap();
    app.type_text(SEARCH, "旧名称").unwrap();
    press_row_menu(&mut app, "id:row-menu-node-0");
    app.press("编辑…").unwrap();
    app.clear("id:m-name").unwrap();
    app.type_text("id:m-name", "新名称").unwrap();
    assert_eq!(
        app.screen().input_text("id:m-name").unwrap(),
        Some("新名称")
    );
    app.settle();
    let search_focus = focus_command_count(&app, SEARCH);
    let blurred_search = app
        .screen()
        .view_style(SEARCH)
        .unwrap()
        .unwrap()
        .background_color;
    app.press("role:button[保存]").unwrap();
    app.wait_for_gone("text:编辑节点", Duration::from_secs(5))
        .unwrap();
    app.wait_for_within("没有匹配的节点", Duration::from_secs(5))
        .unwrap();
    wait_for_keyboard_focus(&mut app, SEARCH, search_focus);
    assert_ne!(
        app.screen()
            .view_style(SEARCH)
            .unwrap()
            .unwrap()
            .background_color,
        blurred_search,
        "搜索框未恢复可见焦点：{}",
        focus_diagnostics(&app, SEARCH)
    );
    app.press_key("escape").unwrap();
    assert_eq!(
        app.screen().input_text(SEARCH).unwrap(),
        Some(""),
        "单次 Escape 未清空搜索：{}",
        focus_diagnostics(&app, SEARCH)
    );
    let import_selector = "id:console-panel-import >> role:button[导入节点…]";
    let import_focus = focus_command_count(&app, import_selector);
    app.answer_dialogs_myself();
    press_settled(&mut app, "id:row-menu-node-0");
    press_settled(&mut app, "role:menuitem[删除节点…]");
    app.answer_dialog(nsh_testing::DialogAnswer::Press("删除".into()))
        .unwrap();
    app.wait_for_within("id:console-panel-import", Duration::from_secs(5))
        .unwrap();
    wait_for_keyboard_focus(&mut app, import_selector, import_focus);
    app.press_key("enter").unwrap();
    app.wait_for_within("id:node-import-footer", Duration::from_secs(5))
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn closing_the_editor_restores_keyboard_control_of_the_same_node() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("edit-focus", &["甲", "乙"]);
    let mut app = start_manual_panel();
    let row_focus = focus_command_count(&app, "text:乙");
    press_row_menu(&mut app, "id:row-menu-node-1");
    app.press("编辑…").unwrap();
    app.press("text:取消").unwrap();
    app.wait_for_gone("text:编辑节点", Duration::from_secs(5))
        .unwrap();
    let store = xrz_model::Store::new(&dir);
    assert_eq!(
        store.load_settings().current_node.as_deref(),
        Some("node-0")
    );
    wait_for_keyboard_focus(&mut app, "text:乙", row_focus);
    app.press_key("enter").unwrap();
    app.wait_for_within("role:button[切换节点，当前 乙]", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        store.load_settings().current_node.as_deref(),
        Some("node-1")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn filtered_rename_restores_search_focus_before_single_escape() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("focus-fast", &["旧名称"]);
    let mut app = start_manual_panel();
    app.wait_for_within("id:toggle-search", Duration::from_secs(10))
        .unwrap();
    app.press("id:toggle-search").unwrap();
    app.type_text(SEARCH, "旧名称").unwrap();
    press_row_menu(&mut app, "id:row-menu-node-0");
    app.press("编辑…").unwrap();
    app.clear("id:m-name").unwrap();
    app.type_text("id:m-name", "新名称").unwrap();
    app.settle();
    let search_focus = focus_command_count(&app, SEARCH);
    app.press("role:button[保存]").unwrap();
    wait_for_keyboard_focus(&mut app, SEARCH, search_focus);
    app.wait_for_gone("text:编辑节点", Duration::from_secs(5))
        .unwrap();
    app.wait_for_within("没有匹配的节点", Duration::from_secs(5))
        .unwrap();
    app.press_key("escape").unwrap();
    assert_eq!(
        app.screen().input_text(SEARCH).unwrap(),
        Some(""),
        "单次 Escape 未清空搜索：{}",
        focus_diagnostics(&app, SEARCH)
    );
    app.wait_for_within("text:新名称", Duration::from_secs(5))
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn renaming_keeps_readings_but_a_new_target_discards_the_old_probe() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("reading-target", &["甲", "乙"]);
    let (tx, rx) = std::sync::mpsc::channel();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, port, _, _, events| {
        tx.send((port, events)).unwrap();
    }));
    let _backend = BackendGuard;
    let mut app = start_panel();
    let probe = |app: &mut Headless| {
        press_row_menu(app, "id:row-menu-node-1");
        app.press("id:row-menu-probe").unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap()
    };
    let edit = |app: &mut Headless, field: &str, value: &str| {
        press_row_menu(app, "id:row-menu-node-1");
        app.press("编辑…").unwrap();
        app.clear(field).unwrap();
        app.type_text(field, value).unwrap();
        app.press("text:保存").unwrap();
        app.wait_for_gone("id:node-import-card", Duration::from_secs(10))
            .unwrap();
    };
    let (_, initial) = probe(&mut app);
    emit_stub(initial, stub_report());
    app.wait_for_within("text:35 ms", Duration::from_secs(5))
        .unwrap();
    edit(&mut app, "id:m-name", "改名");
    assert_eq!(app.screen().count("text:35 ms").unwrap(), 1);
    edit(&mut app, "id:m-port", "444");
    assert_eq!(app.screen().count("text:35 ms").unwrap(), 0);
    let (port, pending) = probe(&mut app);
    assert_eq!(port, 444);
    edit(&mut app, "id:m-port", "445");
    assert!(pending.send(LayerEvent::Done(stub_report())).is_err());
    assert_eq!(app.screen().count("text:检测中").unwrap(), 0);
    assert!(rx.try_recv().is_err(), "改端口不应自动重测");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn advanced_quality_distinguishes_refused_tcp_without_a_tunnel() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("multi-quality", &["质量样本"]);
    let rounds = std::sync::Arc::new(AtomicUsize::new(0));
    let calls = rounds.clone();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let mut report = stub_report();
        if calls.fetch_add(1, Ordering::SeqCst) == 1 {
            report.tcp = TcpOutcome::Refused;
        }
        emit_stub(events, report);
    }));
    let _backend = BackendGuard;
    let mut app = start_panel();
    app.press("多轮检测").unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("text:/TCP 成功 4.5/", timeout).unwrap();
    app.wait_for_within("text:/80%/", timeout).unwrap();
    assert_eq!(rounds.load(Ordering::SeqCst), 5);
    assert_eq!(app.screen().count("id:probe-stats-tunnel").unwrap(), 0);
    app.press("重新检测").unwrap();
    app.wait_for_gone("id:console-probe-stats", timeout)
        .unwrap();
    app.wait_for_within("重新检测", timeout).unwrap();
    assert_eq!(rounds.load(Ordering::SeqCst), 6);
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn advanced_quality_reports_link_failures_separately_from_tcp() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use xrz_core::connectivity::TunnelOutcome;

    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("quality-link", &["链路样本"]);
    let calls = AtomicUsize::new(0);
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let mut report = stub_report();
        report.tunnel = Some(match calls.fetch_add(1, Ordering::SeqCst) {
            0 => TunnelOutcome::TimedOut,
            1 => TunnelOutcome::Rejected { reply: 5 },
            _ => TunnelOutcome::Connected {
                rtt: Duration::from_millis(60),
            },
        });
        emit_stub(events, report);
    }));
    let _backend = BackendGuard;
    let mut app = start_panel();
    app.press("多轮检测").unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("text:/链路成功率 60%/", timeout)
        .unwrap();
    app.wait_for_within("text:/隧道 成功 3.5/", timeout)
        .unwrap();
    app.wait_for_within("text:/TCP 成功 5.5/", timeout).unwrap();
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cancelled_quality_cannot_publish_late_samples() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("cancel-quality", &["取消样本"]);
    let (release, gate) = std::sync::mpsc::channel();
    let gate = std::sync::Mutex::new(gate);
    let (started, entered) = std::sync::mpsc::channel();
    let (finished, returned) = std::sync::mpsc::channel();
    xrz_app::probes::set_backend(std::sync::Arc::new(move |_, _, _, _, events| {
        let _ = started.send(());
        let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(10));
        emit_stub(events, stub_report());
        let _ = finished.send(());
    }));
    let _backend = BackendGuard;
    let mut app = start_panel();
    app.press("多轮检测").unwrap();
    let timeout = Duration::from_secs(5);
    entered.recv_timeout(timeout).unwrap();
    app.wait_for_within("取消检测", timeout).unwrap();
    app.press("取消检测").unwrap();
    app.wait_for_within("运行检测", timeout).unwrap();
    assert_eq!(app.screen().count("id:console-probe-receipt").unwrap(), 0);
    let _replacement = common::stub_refused_probe();
    app.press("运行检测").unwrap();
    app.wait_for_within("text:TCP 端口被拒绝", timeout).unwrap();
    release.send(()).unwrap();
    returned.recv_timeout(timeout).unwrap();
    app.wait(xrz_app::session::PUMP_INTERVAL * 3).unwrap();
    assert_eq!(app.screen().count("text:TCP 端口被拒绝").unwrap(), 1);
    assert_eq!(app.screen().count("id:console-probe-stats").unwrap(), 0);
    assert!(entered.try_recv().is_err());
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn qr_share_requires_reveal_each_time() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("qr-reveal", &["私密节点"]);
    let mut app = start_panel();
    let timeout = Duration::from_secs(5);
    let path = dir.join("share.png");
    app.on_save_dialog(Some(path.clone())).unwrap();
    for attempt in 0..2 {
        press_settled(&mut app, "id:row-menu-node-0");
        press_settled(&mut app, "role:menuitem[分享二维码…]");
        app.wait_for_within("id:qr-hidden", timeout).unwrap();
        common::assert_dialog_actions(&app, "id:qr-share-card", &["关闭"]);
        let reveal = app.screen().layout("id:qr-reveal").unwrap().unwrap();
        assert!(!reveal.hidden && !reveal.clipped, "{reveal:?}");
        assert_eq!(app.screen().count("id:qr-image").unwrap(), 0);
        app.press("id:qr-reveal").unwrap();
        app.wait_for_within("id:qr-image", timeout).unwrap();
        let image = app.screen().layout("id:qr-image").unwrap().unwrap();
        assert!(!image.hidden && !image.clipped, "{image:?}");
        common::assert_dialog_actions(
            &app,
            "id:qr-share-card",
            &["复制分享链接", "保存二维码…", "关闭"],
        );
        if attempt == 1 {
            app.set_viewport(size(px(450.), px(480.))).unwrap();
            app.wait_for_gone("id:qr-share-card", timeout).unwrap();
            press_settled(&mut app, "管理节点");
            press_settled(&mut app, "id:row-menu-node-0");
            press_settled(&mut app, "role:menuitem[分享二维码…]");
            app.wait_for_within("id:qr-hidden", timeout).unwrap();
            assert_eq!(app.screen().count("id:qr-image").unwrap(), 0);
            app.press("id:qr-reveal").unwrap();
            app.wait_for_within("id:qr-image", timeout).unwrap();
            app.scroll("id:qr-body", px(400.)).unwrap();
            let image = app.screen().layout("id:qr-image").unwrap().unwrap();
            assert!(!image.hidden && !image.clipped, "{image:?}");
            common::assert_dialog_actions(
                &app,
                "id:qr-share-card",
                &["复制分享链接", "保存二维码…", "关闭"],
            );
            let (width, height) = xrz_app::DESKTOP_WINDOW_SIZE;
            app.set_viewport(size(px(width as f32), px(height as f32)))
                .unwrap();
            app.press("id:qr-save").unwrap();
            wait_for_saved_file(&mut app, &path, Duration::from_secs(10));
            app.wait_for_within("已保存二维码", timeout).unwrap();
        }
        app.press("id:qr-close").unwrap();
        app.wait_for_gone("id:qr-share-card", timeout).unwrap();
    }
    let nodes = xrz_model::Store::new(&dir).load_nodes();
    app.on_open_dialog(vec![path]).unwrap();
    press_settled(&mut app, "id:console-add-node");
    app.press("id:import-qr").unwrap();
    app.wait_for_within("已从二维码填入 1 条链接", timeout)
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some(nodes[0].share_link().as_str())
    );
    assert_eq!(xrz_model::Store::new(&dir).load_nodes(), nodes);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_controls_fit_above_the_node_list_at_compact_and_desktop_sizes() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("batch-layout", &["A", "B", "C", "D", "E", "F"]);
    let mut app = start_manual_panel();
    press_settled(&mut app, "id:batch-mode");
    for width in [960., 450.] {
        if width == 450. {
            app.set_viewport(size(px(width), px(480.)))?;
            app.wait_for("管理节点")?;
            press_settled(&mut app, "管理节点");
        }
        app.wait_for("id:batch-select-all")?;
        let search_top = app.screen().layout(SEARCH)?.unwrap().bounds.top();
        let clear = "role:button[清除全部勾选]";
        assert!(app.screen().layout(clear)?.unwrap().bounds.bottom() <= search_top);
        app.run_for(Duration::from_millis(350))?;
        let screen = app.screen();
        let list = screen.layout("id:node-list")?.unwrap().bounds;
        assert!(list.size.height.0 > 0.);
        let search = screen.layout(SEARCH)?.unwrap().bounds;
        let mut right = px(0.);
        for id in [
            clear,
            "id:batch-select-all",
            "id:batch-export",
            "id:batch-delete",
        ] {
            let item = screen.layout(id)?.unwrap();
            let bounds = item.bounds;
            assert!(!item.hidden && !item.clipped, "{width} {id}: {item:?}");
            assert!(bounds.size.width.0 > 0. && bounds.size.height.0 > 0.);
            assert!(
                bounds.left() >= right && bounds.right() <= px(width),
                "{id}: {bounds:?}"
            );
            assert!(
                bounds.bottom() <= search.top() && bounds.bottom() <= list.top(),
                "{id}: {bounds:?}"
            );
            right = bounds.right();
        }
    }
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
    Ok(())
}

#[test]
fn batch_clear_has_keyboard_focus_and_escape_only_cancels_pending_deletion() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("batch-keyboard", &["甲", "乙"]);
    let store = xrz_model::Store::new(&dir);
    let nodes = store.load_nodes();
    let mut config = common::desktop_config(Root::of::<xrz_app::App>());
    config.clock = nsh_engine::Clock::manual(std::time::SystemTime::now());
    config.environment.reduce_motion = true;
    let mut app = open_panel(Headless::start(config).unwrap());
    press_settled(&mut app, "id:batch-mode");
    press_settled(&mut app, "role:checkbox[选择 乙]");
    app.wait_for("已选 1 个")?;
    app.run_for(Duration::from_millis(350))?;
    let clear = "role:button[清除全部勾选]";
    let mut fill = None;
    for item in [
        clear,
        "id:batch-select-all",
        "id:batch-export",
        "id:batch-delete",
    ] {
        let rest = app.screen().view_style(item)?.unwrap().background_color;
        if item == clear {
            for _ in 0..40 {
                app.press_key("Tab")?;
                app.run_for(Duration::from_millis(50))?;
                if app.screen().view_style(item)?.unwrap().background_color != rest {
                    break;
                }
            }
        } else {
            app.press_key("ArrowRight")?;
            app.run_for(Duration::from_millis(50))?;
        }
        let focused = app.screen().view_style(item)?.unwrap();
        assert_ne!(focused.background_color, rest, "{item}");
        assert_eq!(focused.border_widths, [px(0.); 4], "{item}");
        assert_eq!(
            focused.background_color,
            *fill.get_or_insert(focused.background_color),
            "{item}"
        );
    }
    app.press_key("enter")?;
    app.wait_for("id:batch-delete-card")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:batch-delete-card", Duration::from_secs(5))?;
    app.wait_for("已选 1 个")?;
    assert_eq!(store.load_nodes(), nodes);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
    Ok(())
}

#[test]
fn batch_checkbox_and_row_share_selection_without_changing_the_current_node() -> Result<(), String>
{
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("batch-checkbox", &["北区", "南区"]);
    let store = xrz_model::Store::new(&dir);
    let current = store.load_settings().current_node;
    let mut app = start_manual_panel();
    press_settled(&mut app, "id:batch-mode");
    let checkbox = "role:checkbox[选择 南区]";
    app.wait_for(checkbox)?;
    app.wait_for("已选 0 个")?;
    assert!(!app.screen().enabled("id:batch-export")?);
    assert!(!app.screen().enabled("id:batch-delete")?);
    press_settled(&mut app, checkbox);
    app.wait_for("已选 1 个")?;
    assert_eq!(
        app.screen().accessibility_state(checkbox)?.checked,
        Some(nsh_core::Checked::True)
    );
    assert!(app.screen().enabled("id:batch-delete")?);
    press_settled(&mut app, "text:南区");
    app.wait_for("已选 0 个")?;
    assert_eq!(
        app.screen().accessibility_state(checkbox)?.checked,
        Some(nsh_core::Checked::False)
    );
    press_settled(&mut app, "id:batch-select-all");
    app.wait_for("已选 2 个")?;
    press_settled(&mut app, "role:button[清除全部勾选]");
    app.wait_for("已选 0 个")?;
    assert!(!app.screen().enabled("id:batch-export")?);
    assert!(!app.screen().enabled("id:batch-delete")?);
    press_settled(&mut app, "id:batch-mode");
    app.wait_for_gone(checkbox, Duration::from_secs(5))?;
    assert_eq!(store.load_settings().current_node, current);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
    Ok(())
}

#[test]
fn empty_filter_disables_select_all_without_losing_the_batch() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("empty-select-all", &["A", "B", "C", "D", "E", "F"]);
    let mut app = start_manual_panel();
    let timeout = Duration::from_secs(5);
    let select_all = "id:batch-select-all";
    press_settled(&mut app, "id:batch-mode");
    press_settled(&mut app, select_all);
    app.wait_for_within("已选 6 个", timeout).unwrap();
    app.type_text(SEARCH, "missing").unwrap();
    app.wait_for_within("节点 · 0/6", timeout).unwrap();
    assert!(!app.screen().enabled(select_all).unwrap());
    assert!(app.screen().matches("已选 6 个").unwrap());
    assert!(app.screen().enabled("id:batch-export").unwrap());
    app.clear(SEARCH).unwrap();
    app.wait_for_within("清空选择", timeout).unwrap();
    assert!(app.screen().enabled(select_all).unwrap());
    press_settled(&mut app, select_all);
    app.wait_for_within("已选 0 个", timeout).unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_delete_reviews_all_hidden_nodes_and_cancel_keeps_selection() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir(
        "batch-hidden",
        &["香港", "东京", "台北", "首尔", "伦敦", "香港"],
    );
    let store = xrz_model::Store::new(&dir);
    let mut nodes = store.load_nodes();
    nodes[5].address = "2001:db8::7".to_owned();
    nodes[5].port = 8443;
    store.save_nodes(&nodes).unwrap();
    let mut app = start_manual_panel();
    let timeout = Duration::from_secs(5);
    press_settled(&mut app, "id:batch-mode");
    press_settled(&mut app, "id:batch-select-all");
    app.type_text(SEARCH, "missing").unwrap();
    app.wait_for_within("节点 · 0/6", timeout).unwrap();
    press_settled(&mut app, "id:batch-delete");
    app.wait_for_within(
        "已选 6 个（筛选外 6 个） · 将删除 6 个 · 保留 0 个",
        timeout,
    )
    .unwrap();
    app.wait_for_within("删除后将清空当前选择，不会自动切换到其他节点。", timeout)
        .unwrap();
    app.wait_for_within("将删除 · 当前节点 · 筛选外", timeout)
        .unwrap();
    for node in &nodes {
        if !app
            .screen()
            .shows(&format!("{} · {}", node.name, node.endpoint()))
        {
            app.scroll("id:batch-delete-list", px(240.0)).unwrap();
        }
        app.wait_for_within(
            &format!("text:{} · {}", node.name, node.endpoint()),
            timeout,
        )
        .unwrap();
    }
    press_settled(&mut app, "取消");
    app.wait_for_gone("id:batch-delete-card", timeout).unwrap();
    app.wait_for_within("已选 6 个", timeout).unwrap();
    assert_eq!(store.load_nodes(), nodes);
    assert_eq!(
        store.load_settings().current_node.as_deref(),
        Some("node-0")
    );
    press_settled(&mut app, "id:batch-delete");
    press_settled(&mut app, "删除 6 个节点");
    app.wait_for_within("已删除 6 个节点", timeout).unwrap();
    assert!(store.load_nodes().is_empty());
    assert_eq!(store.load_settings().current_node, None);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_delete_scrolls_to_the_last_of_a_hundred_without_moving_actions() {
    let _guard = EnvGuard::acquire();
    let mut names = ["普通节点"; 100];
    names[99] = "末尾节点";
    let (dir, _) = panel_data_dir("batch-scroll", &names);
    let mut app = start_manual_panel();
    let timeout = Duration::from_secs(5);
    press_settled(&mut app, "id:batch-mode");
    press_settled(&mut app, "id:batch-select-all");
    press_settled(&mut app, "id:batch-delete");
    app.wait_for_within(
        "已选 100 个（筛选外 0 个） · 将删除 100 个 · 保留 0 个",
        timeout,
    )
    .unwrap();
    let last = "text:末尾节点 · 127.0.0.1:1";
    let action = "role:button[删除 100 个节点]";
    common::assert_dialog_actions(&app, "id:batch-delete-card", &["取消", "删除 100 个节点"]);
    let before = app.screen().layout(action).unwrap().unwrap();
    let row = app.screen().layout(last).unwrap().unwrap();
    assert!(row.clipped || row.hidden, "{row:?}");
    app.scroll("id:batch-delete-list", px(10000.0)).unwrap();
    let row = app.screen().layout(last).unwrap().unwrap();
    assert!(
        !row.clipped && !row.hidden && row.bounds.size.height.0 > 0.0,
        "{row:?}"
    );
    let after = app.screen().layout(action).unwrap().unwrap();
    assert_eq!(before.bounds, after.bounds);
    assert!(!after.clipped && app.screen().enabled(action).unwrap());
    press_settled(&mut app, "取消");
    app.wait_for_gone("id:batch-delete-card", timeout).unwrap();
    assert_eq!(xrz_model::Store::new(&dir).load_nodes().len(), 100);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_delete_keeps_rule_target_and_disables_delete_when_all_protected() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("batch-rule", &["北区", "南区"]);
    let store = xrz_model::Store::new(&dir);
    let nodes = store.load_nodes();
    let mut settings = store.load_settings();
    let rule = settings
        .routing
        .add_rule(
            xrz_model::routing::RuleKind::Domain,
            "full:protected.example",
            xrz_model::RuleAction::Proxy,
        )
        .unwrap();
    let rule = settings
        .routing
        .rules
        .iter_mut()
        .find(|item| item.id == rule)
        .unwrap();
    rule.fixed_node_id = Some(nodes[0].id.clone());
    rule.enabled = false;
    store.save_settings(&settings).unwrap();
    let mut app = start_manual_panel();
    let timeout = Duration::from_secs(5);
    press_settled(&mut app, "id:batch-mode");
    press_settled(&mut app, "id:batch-select-all");
    press_settled(&mut app, "id:batch-delete");
    app.wait_for_within(
        "已选 2 个（筛选外 0 个） · 将删除 1 个 · 保留 1 个",
        timeout,
    )
    .unwrap();
    app.wait_for_within("当前选择不变。", timeout).unwrap();
    app.wait_for_within("text:/保留 · 当前节点 .*指定为固定出口/", timeout)
        .unwrap();
    press_settled(&mut app, "删除 1 个节点");
    app.wait_for_within("已删除 1 个节点，已保留 1 个节点", timeout)
        .unwrap();
    assert_eq!(store.load_nodes(), nodes[..1]);
    assert_eq!(
        store.load_settings().current_node.as_deref(),
        Some("node-0")
    );
    press_settled(&mut app, "id:batch-delete");
    app.wait_for_within(
        "已选 1 个（筛选外 0 个） · 将删除 0 个 · 保留 1 个",
        timeout,
    )
    .unwrap();
    assert!(!app.screen().enabled("role:button[删除 0 个节点]").unwrap());
    press_settled(&mut app, "取消");
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_export_only_writes_selected_links_and_keeps_current_node() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("batch-export", &["北区", "南区"]);
    let store = xrz_model::Store::new(&dir);
    let before = store.load_settings().current_node;
    let path = dir.join("selected.txt");
    let mut app = start_panel();
    let timeout = Duration::from_secs(5);
    app.on_save_dialog(Some(path.clone())).unwrap();
    press_settled(&mut app, "id:batch-mode");
    app.press("id:batch-select-all").unwrap();
    app.wait_for_within("已选 2 个", timeout).unwrap();
    app.press("id:batch-export").unwrap();
    app.wait_for_within("text:/已导出 2 个节点/", timeout)
        .unwrap();
    let links = std::fs::read_to_string(path).unwrap();
    assert_eq!(links.lines().count(), 2);
    assert!(links.lines().all(|link| xrz_share::parse(link).is_ok()));
    assert_eq!(store.load_settings().current_node, before);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn favorite_filter_keeps_recovery_menu_below_six_nodes_and_after_closing_search() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("filter-small-recovery", &["A", "B", "C", "D", "E", "F"]);
    let store = xrz_model::Store::new(&dir);
    let timeout = Duration::from_secs(10);
    let mut app = start_manual_panel();
    press_settled(&mut app, "id:row-menu-node-1");
    app.press("id:row-menu-favorite").unwrap();
    app.wait_for_gone("id:row-menu-favorite", timeout).unwrap();
    press_settled(&mut app, "id:node-list-mode");
    app.press("仅收藏").unwrap();
    app.wait_for_within("text:节点 · 1/6", timeout).unwrap();
    app.answer_dialogs_myself();
    press_settled(&mut app, "id:row-menu-node-1");
    press_settled(&mut app, "role:menuitem[删除节点…]");
    app.answer_dialog(nsh_testing::DialogAnswer::Press("删除".into()))
        .unwrap();
    app.wait_for_within("text:节点 · 0/5", timeout).unwrap();
    app.wait_for_within("text:暂无收藏节点", timeout).unwrap();
    assert_eq!(store.load_nodes().len(), 5);
    assert_eq!(app.screen().count("id:node-list-mode").unwrap(), 1);
    assert_eq!(app.screen().count("id:search").unwrap(), 0);
    app.wait_for_within("role:button[搜索节点]", timeout)
        .unwrap();
    press_settled(&mut app, "id:toggle-search");
    app.wait_for_within("id:search", timeout).unwrap();
    assert_eq!(app.screen().count("id:node-list-mode").unwrap(), 1);
    press_settled(&mut app, "id:toggle-search");
    app.wait_for_gone("id:search", timeout).unwrap();
    assert_eq!(app.screen().count("id:node-list-mode").unwrap(), 1);
    app.wait_for_within("role:button[搜索节点]", timeout)
        .unwrap();
    press_settled(&mut app, "id:node-list-mode");
    app.press("全部").unwrap();
    app.wait_for_within("text:节点 · 5", timeout).unwrap();
    app.wait_for_within("id:row-menu-node-0", timeout).unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clearing_the_library_resets_the_filter_before_the_next_import() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("filter-empty-reset", &["唯一"]);
    let timeout = Duration::from_secs(10);
    let mut app = start_manual_panel();
    press_settled(&mut app, "id:row-menu-node-0");
    app.press("id:row-menu-favorite").unwrap();
    app.wait_for_gone("id:row-menu-favorite", timeout).unwrap();
    press_settled(&mut app, "id:toggle-search");
    app.wait_for_within("id:search", timeout).unwrap();
    press_settled(&mut app, "id:node-list-mode");
    app.press("仅收藏").unwrap();
    app.wait_for_within("label:节点筛选与排序，仅收藏", timeout)
        .unwrap();
    app.answer_dialogs_myself();
    press_settled(&mut app, "id:row-menu-node-0");
    press_settled(&mut app, "role:menuitem[删除节点…]");
    app.answer_dialog(nsh_testing::DialogAnswer::Press("删除".into()))
        .unwrap();
    app.wait_for_within("id:console-panel-import", timeout)
        .unwrap();
    app.press("id:console-panel-import >> role:button[导入节点…]")
        .unwrap();
    app.wait_for_within("id:paste-input", timeout).unwrap();
    let link = "vless://b831381d-6324-4d53-ad4f-8cda48b30811@fresh.example.com:443\
                ?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
                &sid=6ba85179&sni=www.microsoft.com&fp=chrome#新节点";
    app.type_text("id:paste-input", link).unwrap();
    app.wait_for_within("text:新节点", timeout).unwrap();
    app.press("role:button[导入]").unwrap();
    app.wait_for_gone("id:paste-input", timeout).unwrap();
    app.wait_for_within("text:节点 · 1", timeout).unwrap();
    app.wait_for_within("text:新节点", timeout).unwrap();
    assert_eq!(xrz_model::Store::new(&dir).load_nodes().len(), 1);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn favorite_filter_survives_restart_without_changing_the_selected_node() {
    let _guard = EnvGuard::acquire();
    let name = "B · 收藏节点长名称用于验证悬停提示完整信息与换行";
    let (dir, _) = panel_data_dir("favorite-filter", &["A", name, "C", "D", "E", "F"]);
    let store = xrz_model::Store::new(&dir);
    let original = store.load_nodes();
    let endpoint = original[1].endpoint();
    let mut app = start_panel();
    let timeout = Duration::from_secs(5);
    press_settled(&mut app, "id:row-menu-node-1");
    app.press("id:row-menu-favorite").unwrap();
    app.wait_for_gone("id:row-menu-favorite", timeout).unwrap();
    drop(app);
    let mut app = start_panel();
    press_settled(&mut app, "id:node-list-mode");
    app.press("仅收藏").unwrap();
    app.wait_for_within("text:节点 · 1/6", timeout).unwrap();
    assert_eq!(app.screen().count("id:row-menu-node-1").unwrap(), 1);
    assert_eq!(app.screen().count("id:row-menu-node-0").unwrap(), 0);
    assert_eq!(app.screen().count("text:收藏").unwrap(), 0);
    let screen = app.screen();
    let style = screen.view_style("id:node-favorite").unwrap().unwrap();
    assert!(style.effective_opacity > 0.5, "收藏星标应可见");
    let star = screen.accessibility(Some("id:node-favorite"));
    assert_eq!(star.unwrap().unwrap().label.as_deref(), Some("已收藏"));
    let title = screen.layout("id:node-row-name").unwrap().unwrap().bounds;
    let star = screen.layout("id:node-favorite").unwrap().unwrap().bounds;
    let gap = star.origin.x.0 - title.origin.x.0 - title.size.width.0;
    assert!((0.0..=8.0).contains(&gap), "星标应紧邻名称，实际间距 {gap}");
    assert!((title.center().y.0 - star.center().y.0).abs() <= 1.0);
    let current = store.load_settings().current_node;
    assert_eq!(current.as_deref(), Some("node-0"));
    assert_eq!(store.load_nodes(), original);
    app.set_environment("桌面指针", |env| env.os = nsh_core::platform::Os::Linux)
        .unwrap();
    app.hover(&format!("text:{name}")).unwrap();
    app.wait_until("节点行悬停提示", timeout, |screen| {
        screen.layout_nodes().iter().any(|node| {
            node.text.as_ref().is_some_and(|t| {
                !t.text.no_wrap && t.text.text.contains(name) && t.text.text.contains(&endpoint)
            })
        })
    })
    .unwrap();
    let screen = app.screen();
    let nodes = screen.layout_nodes();
    let tip = nodes
        .iter()
        .find(|node| {
            node.text.as_ref().is_some_and(|t| {
                let text = &t.text.text;
                !t.text.no_wrap && text.contains(name) && text.contains(&endpoint)
            })
        })
        .expect("节点悬停提示应换行显示完整信息");
    let parent = nodes.iter().find(|node| node.id == tip.parent).unwrap();
    let parent_style = screen.view_style(&format!("view:{}", parent.id));
    let style = parent_style.unwrap().unwrap();
    let opaque = style.background_color.is_some_and(|c| c & 0xff == 0xff);
    assert!(
        parent.bounds.size.width.0 <= 280.5 && opaque,
        "悬停提示应限制宽度且背景不透明"
    );
    let bar = screen.layout("id:console-menu-row").unwrap().unwrap();
    let row = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("row-menu-node-1"))
        .unwrap();
    assert!(parent.bounds.origin.y.0 >= bar.bounds.origin.y.0 + bar.bounds.size.height.0);
    assert!(parent.bounds.origin.y.0 >= row.bounds.origin.y.0 + row.bounds.size.height.0);
    press_settled(&mut app, "id:node-list-mode");
    app.press("全部").unwrap();
    app.wait_for_within("id:row-menu-node-0", timeout).unwrap();
    let screen = app.screen();
    let nodes = screen.layout_nodes();
    let row = screen.id(&format!("text:{name}")).unwrap();
    let parent = nodes.iter().find(|n| n.id == row).unwrap().parent;
    let star_id = nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some("node-favorite") && n.parent == parent)
        .unwrap()
        .id;
    press_settled(&mut app, "id:row-menu-node-1");
    app.press("id:row-menu-favorite").unwrap();
    app.wait_for_gone("id:row-menu-favorite", timeout).unwrap();
    app.wait_until("收藏星标隐藏", timeout, |screen| {
        screen
            .view_style(&format!("view:{star_id}"))
            .unwrap()
            .is_some_and(|style| style.effective_opacity == 0.0)
    })
    .unwrap();
    let screen = app.screen();
    let star_view = screen.view_style(&format!("view:{star_id}"));
    let style = star_view.unwrap().unwrap();
    assert!(style.effective_opacity == 0.0, "取消收藏后星标应隐藏");
    let star = screen.accessibility(Some(&format!("view:{star_id}")));
    assert!(
        star.unwrap().unwrap().label.is_none(),
        "取消收藏后星标不应再向辅助技术播报"
    );
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn node_menu_add_rule_prefills_fixed_node_and_saves_without_switching_current() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = panel_data_dir("node-add-rule", &["香港 01", "日本 02"]);
    let store = xrz_model::Store::new(&dir);
    let mut app = start_panel();
    app.wait_for_within("text:香港 01", Duration::from_secs(10))
        .unwrap();
    press_settled(&mut app, "id:row-menu-node-1");
    app.press("id:row-menu-add-rule").unwrap();
    app.wait_for_within("id:rule-pattern", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:rule-pattern", "full:example.test")
        .unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:full:example.test", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:设置未保存", Duration::from_secs(10))
        .unwrap();
    let draft = store.load_settings();
    assert!(
        draft
            .routing
            .rules
            .iter()
            .all(|rule| rule.pattern != "full:example.test"),
        "添加规则只改草稿，不应立即落盘"
    );
    common::wait_enabled(&mut app, "保存", true, "规则改动后保存应可点");
    app.press("保存").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let saved = loop {
        let settings = store.load_settings();
        if settings
            .routing
            .rules
            .iter()
            .any(|rule| rule.pattern == "full:example.test")
        {
            break settings;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "固定出口规则未落盘：{settings:?}"
        );
        app.wait(Duration::from_millis(50)).unwrap();
    };
    let rule = saved
        .routing
        .rules
        .iter()
        .find(|rule| rule.pattern == "full:example.test")
        .expect("新规则应存在");
    assert_eq!(rule.action, xrz_model::RuleAction::Proxy);
    assert_eq!(rule.fixed_node_id.as_deref(), Some("node-1"));
    assert_eq!(saved.current_node.as_deref(), Some("node-0"));
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}
