use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use nsh_core::prelude::*;
use nsh_engine::Root;
use nsh_testing::Headless;

use xrz_app::data::DataStore;
use xrz_app::proxy::ProxyService;
use xrz_app::session::{KernelSession, PUMP_INTERVAL, Phase, connect_current};
use xrz_app::ui::{Toasts, preference_switch};
use xrz_sysproxy::{ProxyConfig, ProxySnapshot, SysProxy, SysProxyError};

use crate::common::EnvGuard;
use crate::common::exit_fake::{applied_snapshot, sample_snapshot};

static WRITES: AtomicUsize = AtomicUsize::new(0);
const PROXY_SCOPE: &str = "text:开启后，仅遵循系统代理且未绕过的流量会交给本机内核。";

struct TestProxy {
    fail_apply: bool,
    applied: AtomicBool,
}

impl SysProxy for TestProxy {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        Ok(if self.applied.load(Ordering::SeqCst) {
            applied_snapshot()
        } else {
            sample_snapshot()
        })
    }

    fn apply(&self, _config: &ProxyConfig) -> Result<(), SysProxyError> {
        WRITES.fetch_add(1, Ordering::SeqCst);
        if self.fail_apply {
            return Err(SysProxyError::Backend("注入代理写入失败".into()));
        }
        self.applied.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        WRITES.fetch_add(1, Ordering::SeqCst);
        panic!("有原始快照时不应直接清除代理")
    }

    fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        WRITES.fetch_add(1, Ordering::SeqCst);
        assert_eq!(snapshot, &sample_snapshot());
        self.applied.store(false, Ordering::SeqCst);
        Ok(())
    }
}

#[component]
fn ProxyFixture() -> impl IntoElement {
    nsh_core::element::desktop::window()
        .id("main")
        .content(|| build_proxy_view(true))
}

#[component]
fn WorkingProxyFixture() -> impl IntoElement {
    nsh_core::element::desktop::window()
        .id("main")
        .content(|| build_proxy_view(false))
}

fn build_proxy_view(fail_apply: bool) -> impl IntoElement {
    let data = DataStore::open();
    let session = KernelSession::start();
    let toasts = Toasts::new();
    let proxy = ProxyService::with_backend(
        &data,
        Arc::new(TestProxy {
            fail_apply,
            applied: AtomicBool::new(false),
        }),
    );
    provide_context(session.clone());
    provide_context(data.clone());
    provide_context(proxy.clone());
    provide_context(toasts.clone());
    provide_context(xrz_app::switch::SwitchFlow::new());

    let pump_session = session.clone();
    let pump_data = data.clone();
    let pump_toasts = toasts.clone();
    set_interval(PUMP_INTERVAL, move || {
        pump_session.pump();
        proxy.poll(&pump_data, &pump_toasts);
    });

    let status = session.clone();
    let running = session.clone();
    view()
        .h_full()
        .flex_col()
        .child(text(move || status.phase().label()))
        .child(preference_switch(
            "本地内核",
            move || running.phase() == Phase::Running,
            || true,
            move |checked| {
                if checked {
                    connect_current(&session, &data);
                } else {
                    session.stop_kernel();
                }
            },
        ))
        .child(xrz_app::console::sysproxy_choice())
        .child(toasts.mount())
}

fn check_scope_disclosure(app: &mut Headless) {
    let writes = WRITES.load(Ordering::SeqCst);
    app.wait_for_gone(PROXY_SCOPE, Duration::from_secs(5))
        .unwrap();
    let switch = |app: &Headless| {
        app.screen()
            .layout("role:switch[系统代理]")
            .unwrap()
            .unwrap()
            .bounds
    };
    let before = switch(app);
    app.press("role:button[适用范围]").unwrap();
    app.wait_for(PROXY_SCOPE).unwrap();
    assert_eq!(switch(app), before);
    assert_eq!(WRITES.load(Ordering::SeqCst), writes);
    app.press("role:button[适用范围]").unwrap();
    app.wait_for_gone(PROXY_SCOPE, Duration::from_secs(5))
        .unwrap();
    assert_eq!(switch(app), before);
    assert_eq!(WRITES.load(Ordering::SeqCst), writes);
}

#[test]
fn sysproxy_toggle_before_connect_guides_user() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _socks_port) = common::preset_data_dir("sysproxy-idle", &["香港 01"]);

    let mut app = Headless::start(common::desktop_config(Root::of::<ProxyFixture>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("系统代理", Duration::from_secs(10))
        .unwrap();
    app.press_key("tab").unwrap();
    app.press_key("tab").unwrap();
    app.press_key("space").unwrap();
    app.wait_for(PROXY_SCOPE).unwrap();
    app.press_key("escape").unwrap();
    check_scope_disclosure(&mut app);

    let error = app
        .press("role:switch[系统代理]")
        .expect_err("未连接时开关应禁用，按下应被拒绝");
    assert!(
        error.contains("disabled"),
        "按下禁用开关应报 disabled，实际 {error}"
    );
    let _ = app.settle();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn system_proxy_hint_follows_the_active_routing_mode() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核，跳过三档代理说明");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };
    use xrz_model::RoutingMode;
    for (mode, expected) in [
        (RoutingMode::Direct, "直连"),
        (RoutingMode::Global, "经当前节点"),
        (RoutingMode::Rules, "按规则分流"),
    ] {
        let (dir, _) = common::preset_data_dir("proxy-hint", &["本机测试"]);
        let store = xrz_model::Store::new(&dir);
        let mut settings = store.load_settings();
        settings.routing.mode = mode;
        store.save_settings(&settings).unwrap();
        let mut app =
            Headless::start(common::desktop_config(Root::of::<WorkingProxyFixture>())).unwrap();
        app.wait_for_within("已停止", Duration::from_secs(10))
            .unwrap();
        app.press("role:switch[本地内核]").unwrap();
        let off = format!("text:未开启 · 开启后{expected}");
        app.wait_for_within(&off, Duration::from_secs(15)).unwrap();
        check_scope_disclosure(&mut app);
        let writes = WRITES.load(Ordering::SeqCst);
        app.press("role:switch[系统代理]").unwrap();
        app.wait_for_within(
            &format!("text:已开启 · {expected}"),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(WRITES.load(Ordering::SeqCst), writes + 1);
        check_scope_disclosure(&mut app);
        app.press("role:switch[系统代理]").unwrap();
        app.wait_for_within(&off, Duration::from_secs(10)).unwrap();
        assert_eq!(WRITES.load(Ordering::SeqCst), writes + 2);
        app.press("role:switch[本地内核]").unwrap();
        app.wait_for_within("已停止", Duration::from_secs(15))
            .unwrap();
        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn sysproxy_toggle_on_running_kernel_reports_apply_failure_and_rollback() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过系统代理写入失败路径");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };

    let (data_dir, _socks_port) = common::preset_data_dir("sysproxy-run", &["香港 01"]);

    let mut app = Headless::start(common::desktop_config(Root::of::<ProxyFixture>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", Duration::from_secs(20))
        .unwrap();

    app.press("role:switch[系统代理]").unwrap();
    app.wait_for_within("系统代理开启失败（已还原原设置）", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/未开启 · 开启后/", Duration::from_secs(10))
        .unwrap();

    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", Duration::from_secs(15))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}
