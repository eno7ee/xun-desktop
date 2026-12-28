use crate::common;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_app::data::DataStore;
use xrz_app::exit::ExitFlow;
use xrz_app::exit_ui::exit_dialog;
use xrz_app::proxy::{ProxyOp, ProxyService};
use xrz_app::session::{KernelSession, PUMP_INTERVAL};
use xrz_app::ui::default_button;

use crate::common::exit_fake::{
    EnvGuard, FakeBackend, ProxyMode, applied_snapshot, gate_path, sample_snapshot, scenario,
};

#[component]
fn ExitUiFixture() -> impl IntoElement {
    exit_view_with_snapshots(sample_snapshot(), applied_snapshot())
}

#[component]
fn UnchangedFixture() -> impl IntoElement {
    exit_view_with_snapshots(applied_snapshot(), sample_snapshot())
}

#[component]
fn SupersededFixture() -> impl IntoElement {
    exit_view_with_snapshots(
        sample_snapshot(),
        xrz_sysproxy::ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10810\n".into(),
        },
    )
}

fn exit_view_with_snapshots(
    original: xrz_sysproxy::ProxySnapshot,
    applied: xrz_sysproxy::ProxySnapshot,
) -> impl IntoElement {
    let scenario = scenario();
    let data = DataStore::open();
    let session = KernelSession::start();
    let backend = Arc::new(FakeBackend::new(scenario.restore));
    let proxy = ProxyService::with_backend(&data, backend.clone());
    if scenario.proxy != ProxyMode::None {
        let _ = data.set_sysproxy_enabled(true);
        proxy.seed_state_for_test(
            (scenario.proxy == ProxyMode::Snapshot).then_some(original),
            (scenario.proxy == ProxyMode::Snapshot).then_some(applied),
            scenario.proxy == ProxyMode::Snapshot,
        );
    }
    if scenario.pending {
        proxy.seed_pending_for_test(Some(ProxyOp::Checking));
    }
    if scenario.marker_fail {
        common::exit_fake::block_marker_write(&data.dir());
    }
    let toasts = xrz_app::ui::Toasts::new();
    provide_context(toasts.clone());
    provide_context(proxy.clone());
    provide_context(session.clone());
    provide_context(data.clone());
    provide_context(xrz_app::switch::SwitchFlow::new());
    let executions = signal(0);
    let flow = ExitFlow::with_executor(Rc::new(move || executions.update(|count| *count += 1)));
    if scenario.busy {
        flow.watch_busy(Rc::new(|| true));
    }
    let dirty = signal(false);
    flow.watch_drafts(Rc::new(move || {
        if dirty.get() {
            "分流规则与 DNS".into()
        } else {
            String::new()
        }
    }));
    let tick = signal(0_u64);
    {
        let toasts = toasts.clone();
        let (flow, session, proxy, data) =
            (flow.clone(), session.clone(), proxy.clone(), data.clone());
        set_interval(PUMP_INTERVAL, move || {
            session.pump();
            proxy.poll(&data, &toasts);
            flow.pump(&session, &proxy, &data);
            tick.update(|count| *count = count.wrapping_add(1));
        });
    }
    let (trigger_flow, trigger_session, trigger_proxy, trigger_data) =
        (flow.clone(), session.clone(), proxy.clone(), data.clone());
    let view_session = session.clone();
    let view_flow = flow.clone();
    view()
        .flex_col()
        .gap_2()
        .p_4()
        .child(text(move || format!("exec={}", executions.get())))
        .child(text(move || format!("ui={}", view_flow.is_open())))
        .child(text(move || {
            let _ = tick.get();
            format!("exiting={}", view_session.is_exiting())
        }))
        .child(default_button(
            "请求退出",
            || true,
            move || trigger_flow.begin(&trigger_session, &trigger_proxy, &trigger_data),
        ))
        .child(default_button("编辑规则", || true, move || dirty.set(true)))
        .child(xrz_app::console::sysproxy_choice())
        .child(text(move || {
            let _ = tick.get();
            format!(
                "restore={} clear={}",
                backend.restore_calls(),
                backend.clear_calls()
            )
        }))
        .child(exit_dialog(&flow, &session, &proxy, &data))
        .child(toasts.mount())
}

fn start() -> Headless {
    Headless::start(EngineConfig::new(Root::of::<ExitUiFixture>())).expect("headless 启动")
}

#[test]
fn exit_dialog_distinguishes_a_pending_check_from_restore_on_reentry() {
    let (_guard, data_dir) =
        EnvGuard::acquire_with("exit-ui-check", "snapshot", "ok", None, false, false, true);
    let mut app = start();
    app.wait_for("ui=false").unwrap();
    for _ in 0..2 {
        app.press("text:请求退出").unwrap();
        app.wait_for("等待系统代理核对完成…").unwrap();
        app.wait_for("已确认停止").unwrap();
        assert!(!app.shows("正在恢复原设置…"));
        assert!(!app.shows("text:仍然退出"));
        assert!(app.shows("restore=0 clear=0"));
        assert!(app.shows("exec=0"));
        app.press("返回应用").unwrap();
        app.wait_for("ui=false").unwrap();
        app.wait_for("exiting=false").unwrap();
    }
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn reopening_exit_preserves_the_backend_verdict_until_marker_is_saved() {
    for (tag, root, verdict, calls) in [
        (
            "reopen-restored",
            Root::of::<ExitUiFixture>(),
            "已恢复原设置",
            "restore=1 clear=0",
        ),
        (
            "reopen-handoff",
            Root::of::<SupersededFixture>(),
            "系统代理已变化，未写回原设置",
            "restore=0 clear=0",
        ),
        (
            "reopen-unchanged",
            Root::of::<UnchangedFixture>(),
            "无需修改系统代理",
            "restore=0 clear=0",
        ),
    ] {
        let (_guard, dir) = EnvGuard::acquire_with(tag, "snapshot", "ok", None, true, false, false);
        let mut app = Headless::start(EngineConfig::new(root)).unwrap();
        let timeout = Duration::from_secs(10);
        app.wait_for_within("ui=false", timeout).unwrap();
        app.press("请求退出").unwrap();
        app.wait_for_within(verdict, timeout).unwrap();
        app.wait_for_within("text:/保存失败/", timeout).unwrap();
        app.press("返回应用").unwrap();
        app.wait_for_within("exiting=false", timeout).unwrap();
        app.wait_for_gone(verdict, timeout).unwrap();
        app.press("请求退出").unwrap();
        app.wait_for_within(verdict, timeout).unwrap();
        app.wait_for_within("text:/保存失败/", timeout).unwrap();
        app.wait_for_within(calls, timeout).unwrap();
        assert!(app.shows("exec=0"));
        assert_eq!(app.shows("已恢复原设置"), verdict == "已恢复原设置");
        let settings = dir.join("settings.json");
        std::fs::remove_dir(&settings).unwrap();
        std::fs::rename(dir.join("original.json"), settings).unwrap();
        app.press("text:重试").unwrap();
        app.wait_for_within("exec=1", timeout).unwrap();
        assert!(app.shows(calls));
        assert!(!xrz_model::Store::new(&dir).load_settings().sysproxy.enabled);
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn cancel_discard_keeps_the_session_open_before_cleanup() {
    let (_guard, dir) = EnvGuard::acquire("exit-drafts", "none", "ok", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .unwrap();
    app.press("编辑规则").unwrap();
    app.on_dialog(|_| nsh_testing::DialogAnswer::Press("返回编辑".into()));
    app.press("请求退出").unwrap();
    let _ = app.settle();
    assert!(app.shows("exiting=false") && app.shows("exec=0") && app.shows("ui=false"));
    app.on_dialog(|_| nsh_testing::DialogAnswer::Press("放弃并退出".into()));
    app.press("请求退出").unwrap();
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn progress_shows_no_force_until_something_fails() {
    let gate = gate_path("ui-progress");
    let (_guard, data_dir) = EnvGuard::acquire(
        "exit-ui-progress",
        "snapshot",
        "gated",
        Some(gate.display().to_string()),
    );
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("exiting=true", Duration::from_secs(10))
        .expect("进入退出流程");

    assert!(!app.shows("重试"), "进行中不应提供重试");
    assert!(!app.shows("仍然退出"), "进行中不应提供强制退出");
    assert!(app.shows("返回应用"), "进行中必须能返回应用");

    std::fs::write(&gate, b"go").expect("放行");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("两项完成后退");

    let _ = std::fs::remove_file(&gate);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn marker_write_failure_never_announces_restore_before_backend_reply() {
    let gate = gate_path("restore-marker");
    let (_guard, dir) = EnvGuard::acquire_with(
        "restore-marker",
        "snapshot",
        "gated",
        Some(gate.display().to_string()),
        true,
        false,
        false,
    );
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .unwrap();
    app.press("role:switch[系统代理]").unwrap();
    app.wait_for_within("text:/未能记录还原操作/", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().matches("text:/已还原/").unwrap());
    assert!(!app.screen().enabled("role:switch[系统代理]").unwrap());
    std::fs::write(&gate, b"go").unwrap();
    app.wait_for_within("text:/状态标记待保存/", Duration::from_secs(5))
        .unwrap();
    assert!(app.shows("restore=1 clear=0"));
    let _ = std::fs::remove_file(gate);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stopped_kernel_can_restore_from_console_after_exit_failure() {
    let (_guard, dir) = EnvGuard::acquire("exit-recover-console", "snapshot", "fail-once", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .unwrap();
    app.press("请求退出").unwrap();
    app.wait_for_within("text:/注入 restore 失败/", Duration::from_secs(10))
        .unwrap();
    app.press("返回应用").unwrap();
    app.wait_for_within("exiting=false", Duration::from_secs(10))
        .unwrap();
    assert!(!app.screen().matches("role:switch[系统代理]").unwrap());
    app.press("role:button[重试还原]").unwrap();
    app.wait_for_within("text:/未开启 · 启动内核后可开启/", Duration::from_secs(10))
        .unwrap();
    assert!(app.shows("restore=2 clear=0"));
    assert!(app.shows("exec=0"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn failure_stays_with_reason_and_actions() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-ui-failure", "snapshot", "always-fail", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("text:/注入 restore 失败/", Duration::from_secs(10))
        .expect("失败原因可见");
    assert!(app.shows("exec=0"), "失败时不得退出应用");

    assert!(app.shows("重试"));
    assert!(app.shows("返回应用"));
    assert!(app.shows("仍然退出"));
    common::assert_dialog_actions(&app, "id:exit-card", &["返回应用", "重试"]);

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn force_confirmation_lists_only_applicable_risks() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-ui-force", "snapshot", "always-fail", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("text:仍然退出", Duration::from_secs(10))
        .expect("失败落定后提供强制退出");
    app.press("text:仍然退出").expect("请求强制退出");
    app.wait_for_within("text:仍然退出？", Duration::from_secs(10))
        .expect("确认页");
    assert!(app.shows("取消"), "危险确认必须有取消路径");
    app.set_viewport(size(px(400.), px(360.))).unwrap();
    app.set_environment("退出确认字号", |env| env.font_scale = 1.5)
        .unwrap();
    common::assert_dialog_actions(&app, "id:exit-card", &["取消", "仍然退出"]);

    app.press("text:取消").expect("取消确认");
    let _ = app.settle();
    assert!(app.shows("exec=0"));

    app.press("text:仍然退出").expect("请求强制退出");
    app.wait_for_within("text:仍然退出？", Duration::from_secs(10))
        .expect("确认页");
    app.press("text:仍然退出").expect("确认强制退出");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("确认后执行退出");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn escape_on_results_returns_to_the_app() {
    let gate = gate_path("ui-escape");
    let (_guard, data_dir) = EnvGuard::acquire(
        "exit-ui-escape",
        "snapshot",
        "gated",
        Some(gate.display().to_string()),
    );
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("exiting=true", Duration::from_secs(10))
        .expect("进入退出流程");
    app.press_key("escape").expect("Esc");
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("界面关闭");
    app.wait_for_within("exiting=false", Duration::from_secs(10))
        .expect("闸门重开");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "Esc 之后不得退出");

    std::fs::write(&gate, b"go").expect("放行在途作业");
    let _ = std::fs::remove_file(&gate);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn escape_on_confirmation_returns_to_results() {
    let (_guard, data_dir) =
        EnvGuard::acquire("exit-ui-escape-confirm", "snapshot", "always-fail", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("text:仍然退出", Duration::from_secs(10))
        .expect("失败落定后提供强制退出");
    app.press("text:仍然退出").expect("请求强制退出");
    app.wait_for_within("text:仍然退出？", Duration::from_secs(10))
        .expect("确认页");

    app.press_key("escape").expect("Esc");
    let _ = app.settle();
    assert!(app.shows("ui=true"), "Esc 只取消确认，不关闭退出界面");
    assert!(!app.shows("text:仍然退出？"), "确认页应已关闭");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "Esc 之后不得退出");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn enter_after_force_confirmation_does_not_exit_without_explicit_confirmation() {
    let (_guard, data_dir) =
        EnvGuard::acquire("exit-ui-enter-confirm", "snapshot", "always-fail", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("text:仍然退出", Duration::from_secs(10))
        .expect("失败落定后提供强制退出");
    app.press("text:仍然退出").expect("请求强制退出");
    app.wait_for_within("text:仍然退出？", Duration::from_secs(10))
        .expect("确认页");
    app.press_key("enter").expect("Enter");
    assert!(app.shows("exec=0"), "确认页打开后不得隐式执行强制退出");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn force_confirmation_discloses_busy_installation() {
    let (_guard, data_dir) = EnvGuard::acquire_with(
        "exit-ui-busy",
        "snapshot",
        "always-fail",
        None,
        false,
        true,
        false,
    );
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("text:仍然退出", Duration::from_secs(10))
        .expect("失败落定后提供强制退出");
    app.press("text:仍然退出").expect("请求强制退出");
    app.wait_for_within("text:仍然退出？", Duration::from_secs(10))
        .expect("确认页");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "披露风险前不得退出");

    let _ = std::fs::remove_dir_all(data_dir);
}
