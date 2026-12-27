use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_app::data::DataStore;
use xrz_app::proxy::ProxyService;
use xrz_app::session::PUMP_INTERVAL;
use xrz_app::ui::Toasts;
use xrz_sysproxy::{ProxyConfig, ProxySnapshot, SysProxy, SysProxyError};

use crate::common::exit_fake::applied_snapshot;

struct ClearBackend {
    clear_calls: AtomicUsize,
    fail: AtomicBool,
}

impl ClearBackend {
    fn new(fail: bool) -> Self {
        Self {
            clear_calls: AtomicUsize::new(0),
            fail: AtomicBool::new(fail),
        }
    }
}

impl SysProxy for ClearBackend {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        Ok(applied_snapshot())
    }

    fn apply(&self, _config: &ProxyConfig) -> Result<(), SysProxyError> {
        Ok(())
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        self.clear_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            Err(SysProxyError::Backend("注入 clear 失败".into()))
        } else {
            Ok(())
        }
    }

    fn restore(&self, _snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        Ok(())
    }
}

fn fixture(fail: bool) -> impl IntoElement {
    let data = DataStore::open();
    let toasts = Toasts::new();
    let backend = Arc::new(ClearBackend::new(fail));
    let proxy = ProxyService::with_backend(&data, backend.clone());
    let _ = data.set_sysproxy_enabled(true);
    proxy.seed_state_for_test(None, None, true);

    let tick = signal(0_u64);
    let pump_proxy = proxy.clone();
    let pump_data = data.clone();
    let pump_toasts = toasts.clone();
    set_interval(PUMP_INTERVAL, move || {
        pump_proxy.poll(&pump_data, &pump_toasts);
        tick.update(|count| *count += 1);
    });

    provide_context(proxy.clone());
    provide_context(xrz_app::session::KernelSession::start());
    provide_context(data.clone());
    provide_context(toasts.clone());
    provide_context(xrz_app::switch::SwitchFlow::new());
    view()
        .flex_col()
        .child(xrz_app::console::sysproxy_choice())
        .child(
            text(move || {
                let _ = tick.get();
                if proxy.active() {
                    "开关：开".to_owned()
                } else {
                    "开关：关".to_owned()
                }
            })
            .test_id("state"),
        )
        .child(
            text(move || {
                let _ = tick.get();
                format!(
                    "clear={} 标记={}",
                    backend.clear_calls.load(Ordering::SeqCst),
                    data.settings().sysproxy.enabled
                )
            })
            .test_id("calls"),
        )
        .child(toasts.mount())
}

#[component]
fn Clearing() -> impl IntoElement {
    fixture(false)
}

#[component]
fn ClearingFails() -> impl IntoElement {
    fixture(true)
}

#[test]
fn explicit_off_without_snapshot_clears_and_says_it_cannot_restore() {
    let _guard = common::DataDirGuard::acquire("no-snapshot-off");
    let mut app = Headless::start(EngineConfig::new(Root::of::<Clearing>())).unwrap();
    app.wait_for_within("role:switch[系统代理]", Duration::from_secs(10))
        .unwrap();

    app.press("role:switch[系统代理]").unwrap();
    app.wait_for_within("text:/开关：关/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/clear=1 标记=false/", Duration::from_secs(10))
        .unwrap();
}

#[test]
fn failed_clear_keeps_the_switch_on_for_retry() {
    let _guard = common::DataDirGuard::acquire("no-snapshot-off-fail");
    let mut app = Headless::start(EngineConfig::new(Root::of::<ClearingFails>())).unwrap();
    app.wait_for_within("role:switch[系统代理]", Duration::from_secs(10))
        .unwrap();

    app.press("role:switch[系统代理]").unwrap();
    app.wait_for_within("text:/开关：开/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/clear=1 标记=true/", Duration::from_secs(10))
        .unwrap();

    let _ = app.settle();
}
