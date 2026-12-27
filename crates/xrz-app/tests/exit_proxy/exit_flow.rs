use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_app::data::DataStore;
use xrz_app::exit::ExitFlow;
use xrz_app::install::InstallPlan;
use xrz_app::proxy::{ProxyOp, ProxyService};
use xrz_app::session::{KernelSession, PUMP_INTERVAL};
use xrz_app::ui::{Toasts, default_button};

use crate::common::exit_fake::{
    ENV_GATE, EnvGuard, FakeBackend, ProxyMode, applied_snapshot, block_marker_write, gate_path,
    kernel_label, proxy_label, sample_snapshot, scenario,
};
use crate::common::fake_kernel::spec as fake_spec;

#[component]
fn ExitFixture() -> impl IntoElement {
    let scenario = scenario();
    let data = DataStore::open();
    let session = KernelSession::start();
    let backend = Arc::new(FakeBackend::new(scenario.restore));
    let proxy = ProxyService::with_backend(&data, backend.clone());
    let toasts = Toasts::new();
    if scenario.proxy != ProxyMode::None {
        let _ = data.set_sysproxy_enabled(true);
        proxy.seed_state_for_test(
            match scenario.proxy {
                ProxyMode::Snapshot => Some(sample_snapshot()),
                _ => None,
            },
            (scenario.proxy == ProxyMode::Snapshot).then(applied_snapshot),
            scenario.proxy == ProxyMode::Snapshot,
        );
    }
    if scenario.pending {
        proxy.seed_pending_for_test(Some(if scenario.proxy == ProxyMode::None {
            ProxyOp::Checking
        } else {
            ProxyOp::TurningOn
        }));
    }
    if scenario.marker_fail {
        block_marker_write(&data.dir());
    }
    let gate_target = data.dir().join("gate-target");
    let gate_staged = data.dir().join("gate-staged");
    let _ = std::fs::write(&gate_target, b"old-kernel");
    let _ = std::fs::write(&gate_staged, b"new-kernel");
    let executions = signal(0);
    let flow = ExitFlow::with_executor(Rc::new(move || executions.update(|count| *count += 1)));
    let tick = signal(0_u64);
    let pending_gate = scenario
        .pending
        .then(|| PathBuf::from(std::env::var(ENV_GATE).unwrap_or_default()));
    {
        let (flow, session, proxy, data) =
            (flow.clone(), session.clone(), proxy.clone(), data.clone());
        let toasts = toasts.clone();
        set_interval(PUMP_INTERVAL, move || {
            session.pump();
            proxy.poll(&data, &toasts);
            if let Some(gate) = &pending_gate
                && gate.exists()
            {
                proxy.seed_pending_for_test(None);
            }
            flow.pump(&session, &proxy, &data);
            tick.update(|count| *count = count.wrapping_add(1));
        });
    }
    let (view_flow, view_session, view_backend, view_data) =
        (flow.clone(), session.clone(), backend.clone(), data.clone());
    let (phase_session, stage_session) = (session.clone(), session.clone());
    view()
        .flex_col()
        .gap_2()
        .p_4()
        .child(text(move || format!("exec={}", executions.get())))
        .child(text({
            let flow = view_flow.clone();
            move || format!("ui={}", flow.is_open())
        }))
        .child(text({
            let flow = view_flow.clone();
            move || {
                let machine = flow.machine();
                format!("kernel={}", kernel_label(machine.kernel()))
            }
        }))
        .child(text({
            let flow = view_flow.clone();
            move || {
                let machine = flow.machine();
                format!("proxy={}", proxy_label(machine.proxy()))
            }
        }))
        .child(text({
            let flow = view_flow.clone();
            move || format!("confirm={}", flow.confirming_force())
        }))
        .child(text({
            let session = view_session.clone();
            move || {
                let _ = tick.get();
                format!("exiting={}", session.is_exiting())
            }
        }))
        .child(text(move || format!("phase={:?}", phase_session.phase())))
        .child(text(move || {
            format!("stage={:?}", stage_session.install_stage())
        }))
        .child(text({
            let backend = view_backend.clone();
            move || {
                let _ = tick.get();
                format!("restores={}", backend.restore_calls())
            }
        }))
        .child(text({
            let backend = view_backend.clone();
            move || {
                let _ = tick.get();
                format!("clears={}", backend.clear_calls())
            }
        }))
        .child(text({
            let data = view_data.clone();
            move || format!("marker={}", data.settings().sysproxy.enabled)
        }))
        .child(text({
            let proxy = proxy.clone();
            move || format!("readback={:?}", proxy.last_readback_for_test())
        }))
        .child(default_button("请求退出", || true, {
            let (flow, session, proxy, data) =
                (flow.clone(), session.clone(), proxy.clone(), data.clone());
            move || flow.begin(&session, &proxy, &data)
        }))
        .children([false, true].map(|auto| {
            let (flow, session, proxy, data, toasts) = (
                flow.clone(),
                session.clone(),
                proxy.clone(),
                data.clone(),
                toasts.clone(),
            );
            default_button(
                if auto {
                    "自动还原并退出"
                } else {
                    "关闭代理并退出"
                },
                || true,
                move || {
                    if auto {
                        proxy.auto_restore(&data, &toasts);
                    } else {
                        proxy.turn_off(&session, &data, &toasts);
                    }
                    assert!(proxy.pending().is_some());
                    flow.begin(&session, &proxy, &data);
                },
            )
        }))
        .child(default_button("重试", || true, {
            let (flow, session, proxy, data) =
                (flow.clone(), session.clone(), proxy.clone(), data.clone());
            move || flow.retry(&session, &proxy, &data)
        }))
        .child(default_button("返回应用", || true, {
            let (flow, session) = (flow.clone(), session.clone());
            move || flow.cancel(&session)
        }))
        .child(default_button("仍然退出", || true, {
            let flow = flow.clone();
            move || flow.ask_force()
        }))
        .child(default_button("确认强制退出", || true, {
            let flow = flow.clone();
            move || flow.force_exit()
        }))
        .child(default_button("尝试启动", || true, {
            let session = session.clone();
            move || session.start_kernel(fake_spec(), 10808, 10809)
        }))
        .child(default_button("尝试安装", || true, {
            let session = session.clone();
            let (target, staged) = (gate_target.clone(), gate_staged.clone());
            move || {
                session.install_kernel(InstallPlan {
                    staged: staged.clone(),
                    target: target.clone(),
                    spec: fake_spec(),
                    socks_port: 10808,
                })
            }
        }))
        .child(default_button("取消强制退出", || true, {
            let flow = flow.clone();
            move || flow.cancel_force()
        }))
}

fn start() -> Headless {
    Headless::start(EngineConfig::new(Root::of::<ExitFixture>())).expect("headless 启动")
}

#[test]
fn idle_kernel_and_no_proxy_exit_once() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-none", "none", "ok", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("确认后退出");

    app.press("text:请求退出").expect("重复请求");
    let _ = app.settle();
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("仍只执行一次");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn restore_success_exits_after_both_items() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-restore", "snapshot", "ok", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("两项确认后退出");
    app.wait_for_within("proxy=restored", Duration::from_secs(10))
        .expect("代理项已还原");
    app.wait_for_within("kernel=confirmed", Duration::from_secs(10))
        .expect("内核项已确认");
    app.wait_for_within("restores=1", Duration::from_secs(10))
        .expect("系统写入只发生一次");
    app.wait_for_within("marker=false", Duration::from_secs(10))
        .expect("标记已清除");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn successful_write_with_an_owned_readback_keeps_the_exit_guard() {
    let (_guard, dir) = EnvGuard::acquire("exit-unconfirmed", "snapshot", "ignore-once", None);
    let mut app = start();
    app.wait_for("ui=false").unwrap();
    app.press("text:请求退出").unwrap();
    app.wait_for("proxy=failed").unwrap();
    assert!(app.shows("readback=Some(Owned)"));
    assert!(app.shows("exec=0") && app.shows("marker=true"));
    assert!(xrz_model::Store::new(&dir).load_settings().sysproxy.enabled);
    app.press("text:重试").unwrap();
    app.wait_for("exec=1").unwrap();
    assert!(app.shows("restores=2") && app.shows("readback=Some(Original)"));
    assert!(!xrz_model::Store::new(&dir).load_settings().sysproxy.enabled);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restore_failure_keeps_app_and_retry_exits() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-retry", "snapshot", "fail-once", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("proxy=failed", Duration::from_secs(10))
        .expect("失败如实上报");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "还原失败时不得退出应用");
    assert!(app.shows("kernel=confirmed"), "内核项不受代理失败影响");

    app.press("text:重试").expect("重试");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("重试成功后退出");
    app.wait_for_within("restores=2", Duration::from_secs(10))
        .expect("重试再写一次系统设置");
    assert!(!app.shows("proxy=failed"));

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn no_snapshot_stays_for_manual_handling() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-nosnap", "no-snapshot", "ok", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("proxy=no-snapshot", Duration::from_secs(10))
        .expect("如实标记无快照");
    app.wait_for_within("kernel=confirmed", Duration::from_secs(10))
        .expect("内核项已确认");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "无快照不得自动退出");
    assert!(app.shows("restores=0"), "无快照绝不清除系统代理");
    assert!(app.shows("clears=0"), "无快照绝不清除系统代理");

    app.press("text:确认强制退出").expect("未确认时按下");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "确认页未展示时不得强制退出");
    app.press("text:仍然退出").expect("请求强制退出");
    app.wait_for_within("confirm=true", Duration::from_secs(10))
        .expect("确认页可见");
    app.press("text:确认强制退出").expect("确认强制退出");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("确认后才退出");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn force_exit_requires_explicit_confirmation() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-force", "snapshot", "always-fail", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("proxy=failed", Duration::from_secs(10))
        .expect("失败");

    app.press("text:确认强制退出").expect("未确认时按下");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "确认页未展示时不得强制退出");

    app.press("text:仍然退出").expect("请求强制退出");
    app.wait_for_within("confirm=true", Duration::from_secs(10))
        .expect("确认页可见");
    app.press("text:取消强制退出").expect("取消");
    app.wait_for_within("confirm=false", Duration::from_secs(10))
        .expect("回到结果界面");
    app.press("text:确认强制退出").expect("取消后按下");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "取消确认后不得强制退出");

    app.press("text:仍然退出").expect("请求强制退出");
    app.wait_for_within("confirm=true", Duration::from_secs(10))
        .expect("确认页可见");
    app.press("text:确认强制退出").expect("确认强制退出");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("确认后执行退出");
    app.wait_for_within("proxy=failed", Duration::from_secs(10))
        .expect("未完成的项如实保留");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn returning_to_app_reopens_work_and_keeps_results_retryable() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-return", "snapshot", "always-fail", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("proxy=failed", Duration::from_secs(10))
        .expect("失败");
    app.press("text:返回应用").expect("返回应用");
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("界面关闭");
    app.wait_for_within("exiting=false", Duration::from_secs(10))
        .expect("退出闸门重新打开");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "返回应用不得执行退出");

    app.press("text:请求退出").expect("再次请求退出");
    app.wait_for_within("proxy=failed", Duration::from_secs(10))
        .expect("重新尝试后仍如实失败");
    let _ = app.settle();
    assert!(app.shows("exec=0"));

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn cancel_during_restore_still_settles_the_job() {
    let gate = gate_path("flow");
    let (_guard, data_dir) = EnvGuard::acquire(
        "exit-cancel-race",
        "snapshot",
        "gated",
        Some(gate.display().to_string()),
    );
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("proxy=running", Duration::from_secs(10))
        .expect("恢复进行中");
    app.wait_for_within("restores=1", Duration::from_secs(10))
        .expect("后台线程已开始系统写入");
    app.press("text:返回应用").expect("返回应用");
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("界面关闭");

    std::fs::write(&gate, b"go").expect("放行");
    app.wait_for_within("marker=false", Duration::from_secs(10))
        .expect("在途作业仍被结算");
    app.wait_for_within("readback=Some(Original)", Duration::from_secs(10))
        .expect("取消退出后仍记录假后端实际返回的配置");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "返回应用后不得执行退出");

    let _ = std::fs::remove_file(&gate);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn re_exit_reuses_the_in_flight_restore_job() {
    let gate = gate_path("flow-reuse");
    let (_guard, data_dir) = EnvGuard::acquire(
        "exit-reuse",
        "snapshot",
        "gated",
        Some(gate.display().to_string()),
    );
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("proxy=running", Duration::from_secs(10))
        .expect("恢复进行中");
    app.wait_for_within("restores=1", Duration::from_secs(10))
        .expect("后台线程已开始系统写入");

    app.press("text:返回应用").expect("返回应用");
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("界面关闭");

    app.press("text:请求退出").expect("再次请求退出");
    app.wait_for_within("ui=true", Duration::from_secs(10))
        .expect("界面重新打开");
    app.wait_for_within("proxy=running", Duration::from_secs(10))
        .expect("复用的作业仍在进行");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "作业完成前不得退出");
    assert!(
        app.shows("restores=1"),
        "再次退出不得重复写系统代理：restores 应保持 1"
    );

    std::fs::write(&gate, b"go").expect("放行");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("作业结算后退出");
    app.wait_for_within("proxy=restored", Duration::from_secs(10))
        .expect("复用的结果被结算");
    app.wait_for_within("marker=false", Duration::from_secs(10))
        .expect("标记已清除");
    assert!(app.shows("restores=1"), "整个流程只写一次系统代理");

    let _ = std::fs::remove_file(&gate);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn restore_thread_panic_settles_as_failure() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-panic", "snapshot", "panic", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("proxy=failed", Duration::from_secs(10))
        .expect("断线结算为失败");
    app.wait_for_within("kernel=confirmed", Duration::from_secs(10))
        .expect("内核项独立确认");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "后台线程异常不得静默退出");
    assert!(app.shows("restores=1"), "只做了一次系统写入尝试");

    app.press("text:重试").expect("重试");
    app.wait_for_within("proxy=failed", Duration::from_secs(10))
        .expect("再次失败仍如实上报");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "失败重试后仍不得退出");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn marker_failure_retry_only_rewrites_marker() {
    let (_guard, data_dir) =
        EnvGuard::acquire_with("exit-marker", "snapshot", "ok", None, true, false, false);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("proxy=marker-failed", Duration::from_secs(10))
        .expect("标记失败单独呈现");
    app.wait_for_within("kernel=confirmed", Duration::from_secs(10))
        .expect("内核已确认");
    let _ = app.settle();
    assert!(app.shows("exec=0"), "标记未保存时不得自动退出");
    assert!(app.shows("restores=1"), "系统只还原一次");
    assert!(app.shows("marker=true"), "标记未清除");

    let blocker = data_dir.join("settings.json");
    std::fs::remove_dir(&blocker).expect("移除标记写入占位");
    std::fs::rename(data_dir.join("original.json"), &blocker).expect("恢复测试设置");
    app.press("text:重试").expect("重试只保存标记");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("标记保存成功后退出");
    app.wait_for_within("marker=false", Duration::from_secs(10))
        .expect("标记已清除");
    assert!(app.shows("restores=1"), "重试不得重复系统写入");

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn exit_gate_rejects_start_and_install_during_exit() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-gate", "none", "ok", None);
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("空闲宿主确认后退出意图");

    app.press("text:尝试启动").expect("退出中尝试启动");
    app.press("text:尝试安装").expect("退出中尝试安装");
    let _ = app.settle();
    assert!(app.shows("phase=Stopped"), "退出中的启动不得进入 Starting");
    assert!(app.shows("stage=None"), "退出中的安装不得开始");
    assert_eq!(
        std::fs::read(data_dir.join("gate-target")).expect("read target"),
        b"old-kernel",
        "退出中的安装不得替换文件"
    );

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn exit_joins_restore_failure_and_only_retries_on_request() {
    for action in ["自动还原并退出", "关闭代理并退出"] {
        let (_guard, data_dir) =
            EnvGuard::acquire("exit-join-failure", "snapshot", "fail-once", None);
        let mut app = start();
        app.wait_for("ui=false").unwrap();
        app.press(action).unwrap();
        app.wait_for("proxy=failed").unwrap();
        app.wait_for("kernel=confirmed").unwrap();
        assert!(app.shows("exec=0"));
        assert!(app.shows("restores=1"));
        assert!(app.shows("marker=true"));
        app.press("text:重试").unwrap();
        app.wait_for("exec=1").unwrap();
        assert!(app.shows("restores=2"));
        assert!(app.shows("marker=false"));
        drop(app);
        std::fs::remove_dir_all(data_dir).unwrap();
    }
}

#[test]
fn exit_uses_the_result_of_an_inflight_restore() {
    let (_guard, data_dir) = EnvGuard::acquire("exit-join-success", "snapshot", "ok", None);
    let mut app = start();
    app.wait_for("ui=false").unwrap();
    app.press("自动还原并退出").unwrap();
    app.wait_for("exec=1").unwrap();
    assert!(app.shows("proxy=restored"));
    assert!(app.shows("restores=1"));
    assert!(app.shows("marker=false"));
    drop(app);
    std::fs::remove_dir_all(data_dir).unwrap();
}

#[test]
fn exit_waits_for_check_then_finishes_without_writing() {
    let gate = gate_path("exit-check");
    let (_guard, data_dir) = EnvGuard::acquire_with(
        "exit-check",
        "none",
        "ok",
        Some(gate.to_string_lossy().into_owned()),
        false,
        false,
        true,
    );
    let mut app = start();
    app.wait_for("ui=false").unwrap();
    app.press("text:请求退出").unwrap();
    app.wait_for("kernel=confirmed").unwrap();
    assert!(app.shows("proxy=waiting"));
    assert!(app.shows("exec=0"));
    assert!(app.shows("restores=0"));
    assert!(app.shows("clears=0"));

    std::fs::write(&gate, b"settled").unwrap();
    app.wait_for("exec=1").unwrap();
    assert!(app.shows("proxy=not-needed"));
    assert!(app.shows("restores=0"));
    assert!(app.shows("clears=0"));
    let _ = std::fs::remove_dir_all(data_dir);
    let _ = std::fs::remove_file(gate);
}

#[test]
fn exit_waits_for_inflight_toggle_then_restores() {
    let gate = gate_path("exit-pending");
    let (_guard, data_dir) = EnvGuard::acquire_with(
        "exit-pending",
        "snapshot",
        "ok",
        Some(gate.to_string_lossy().into_owned()),
        false,
        false,
        true,
    );
    let mut app = start();
    app.wait_for_within("ui=false", Duration::from_secs(10))
        .expect("首帧");

    app.press("text:请求退出").expect("请求退出");
    app.wait_for("kernel=confirmed").unwrap();
    assert!(app.shows("proxy=waiting"), "在途开关期间代理项保持等待");
    assert!(app.shows("exec=0"), "等待落定期间不得执行退出");
    assert!(app.shows("restores=0"), "开关未落定前不得开始恢复");

    std::fs::write(&gate, b"settled").expect("放行在途开关");
    app.wait_for_within("proxy=restored", Duration::from_secs(10))
        .expect("落定后照常还原");
    app.wait_for_within("exec=1", Duration::from_secs(10))
        .expect("两项确认后退出");
    app.wait_for_within("marker=false", Duration::from_secs(10))
        .expect("标记已清除");
    assert!(app.shows("restores=1"));

    let _ = std::fs::remove_dir_all(data_dir);
    let _ = std::fs::remove_file(gate);
}
