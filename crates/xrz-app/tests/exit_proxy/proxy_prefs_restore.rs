use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use nsh_base::button;
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_app::data::DataStore;
use xrz_app::proxy::ProxyService;
use xrz_app::session::{KernelSession, PUMP_INTERVAL};
use xrz_app::ui::Toasts;
use xrz_sysproxy::{ProxyConfig, ProxySnapshot, SysProxy, SysProxyError};

use crate::common::exit_fake::{applied_snapshot, sample_snapshot};

struct UpdatedBackend {
    current: std::sync::Mutex<ProxySnapshot>,
    restore_calls: AtomicUsize,
}

impl UpdatedBackend {
    fn new(current: ProxySnapshot) -> Self {
        Self {
            current: std::sync::Mutex::new(current),
            restore_calls: AtomicUsize::new(0),
        }
    }

    fn restore_calls(&self) -> usize {
        self.restore_calls.load(Ordering::SeqCst)
    }
}

impl SysProxy for UpdatedBackend {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        Ok(self.current.lock().unwrap().clone())
    }

    fn apply(&self, _config: &ProxyConfig) -> Result<(), SysProxyError> {
        Ok(())
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        Ok(())
    }

    fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        assert_eq!(snapshot, &sample_snapshot());
        *self.current.lock().unwrap() = snapshot.clone();
        self.restore_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn updated_snapshot() -> ProxySnapshot {
    ProxySnapshot::MacOs {
        enabled: true,
        state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t7890\n".to_string(),
    }
}

#[component]
fn PrefsRestore() -> impl IntoElement {
    let data = DataStore::open();
    let toasts = Toasts::new();
    let backend = Arc::new(UpdatedBackend::new(updated_snapshot()));
    let proxy = ProxyService::with_backend(&data, backend.clone());
    let seeded = stored(false);
    if !seeded.get() {
        let _ = data.set_sysproxy_enabled(true);
        proxy.seed_state_for_test(Some(sample_snapshot()), Some(applied_snapshot()), true);
        proxy.settle_prefs_applied_for_test(Some(updated_snapshot()));
        seeded.replace(true);
    }

    let session = KernelSession::start();
    let tick = signal(0_u64);
    let pump_proxy = proxy.clone();
    let pump_data = data.clone();
    let pump_toasts = toasts.clone();
    set_interval(PUMP_INTERVAL, move || {
        pump_proxy.poll(&pump_data, &pump_toasts);
        tick.update(|count| *count += 1);
    });

    let press_proxy = proxy.clone();
    let press_session = session.clone();
    let press_data = data.clone();
    let press_toasts = toasts.clone();
    let state_proxy = proxy.clone();
    let state_backend = backend.clone();
    view()
        .flex_col()
        .child(
            button()
                .test_id("off")
                .on_press(move || press_proxy.turn_off(&press_session, &press_data, &press_toasts))
                .child(text("关闭系统代理").px_2().py_1()),
        )
        .child(
            text(move || {
                let _ = tick.get();
                format!(
                    "active={} restore={}",
                    state_proxy.active(),
                    state_backend.restore_calls()
                )
            })
            .test_id("state"),
        )
        .child(toasts.mount())
}

#[test]
fn changing_preferences_then_turning_off_restores_the_original_snapshot() {
    let _guard = common::DataDirGuard::acquire("proxy-prefs-restore");
    let mut app = Headless::start(EngineConfig::new(Root::of::<PrefsRestore>())).unwrap();
    app.wait_for_within("id:off", Duration::from_secs(10))
        .unwrap();

    app.press("id:off").unwrap();
    app.wait_for_within("text:/active=false restore=1/", Duration::from_secs(10))
        .expect("偏好更新后关闭系统代理必须真正写回原快照，而不是被判为已被接管");

    let _ = app.settle();
}
