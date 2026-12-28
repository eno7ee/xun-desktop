use crate::common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nsh_base::button;
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use xrz_app::data::DataStore;
use xrz_app::proxy::{ProxyInspection, ProxyService, RestoreOutcome, RestorePoll, RestoreStart};
use xrz_app::session::{KernelSession, PUMP_INTERVAL};
use xrz_app::ui::Toasts;
use xrz_sysproxy::{ProxyConfig, ProxyConflict, ProxySnapshot, SysProxy, SysProxyError};

struct BackendState {
    current: ProxySnapshot,
    conflicts: Vec<ProxyConflict>,
    fail_restore: bool,
}

struct GuardBackend {
    state: Mutex<BackendState>,
    fail_read: bool,
    apply_calls: AtomicUsize,
    clear_calls: AtomicUsize,
    restore_calls: AtomicUsize,
}

impl GuardBackend {
    fn new(current: ProxySnapshot, conflicts: Vec<ProxyConflict>, fail_restore: bool) -> Self {
        Self {
            state: Mutex::new(BackendState {
                current,
                conflicts,
                fail_restore,
            }),
            fail_read: false,
            apply_calls: AtomicUsize::new(0),
            clear_calls: AtomicUsize::new(0),
            restore_calls: AtomicUsize::new(0),
        }
    }

    fn counts(&self) -> (usize, usize, usize) {
        (
            self.apply_calls.load(Ordering::SeqCst),
            self.clear_calls.load(Ordering::SeqCst),
            self.restore_calls.load(Ordering::SeqCst),
        )
    }
}

impl SysProxy for GuardBackend {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        if self.fail_read {
            return Err(SysProxyError::Backend("注入读取失败".into()));
        }
        Ok(self.state.lock().expect("状态锁").current.clone())
    }

    fn apply(&self, _config: &ProxyConfig) -> Result<(), SysProxyError> {
        self.apply_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        self.clear_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        self.restore_calls.fetch_add(1, Ordering::SeqCst);
        let mut state = self.state.lock().expect("状态锁");
        if state.fail_restore {
            return Err(SysProxyError::Backend("注入 restore 失败".into()));
        }
        state.current = snapshot.clone();
        Ok(())
    }

    fn conflicts(&self) -> Result<Vec<ProxyConflict>, SysProxyError> {
        Ok(self.state.lock().expect("状态锁").conflicts.clone())
    }
}

fn original_snapshot() -> ProxySnapshot {
    ProxySnapshot::MacOs {
        enabled: true,
        state_raw: "Wi-Fi\thttp\t1\t10.0.0.1\t3128\n".to_string(),
    }
}

fn applied_snapshot() -> ProxySnapshot {
    ProxySnapshot::MacOs {
        enabled: true,
        state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10809\n".to_string(),
    }
}

fn conflict_snapshot() -> ProxySnapshot {
    ProxySnapshot::MacOs {
        enabled: true,
        state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10809\nWi-Fi\tAUTOPROXY\t1\n".to_string(),
    }
}

fn guard_view(
    proxy: ProxyService,
    data: DataStore,
    session: KernelSession,
    toasts: Toasts,
    backend: Arc<GuardBackend>,
) -> impl IntoElement {
    provide_context(data.clone());
    provide_context(session.clone());
    provide_context(proxy.clone());
    provide_context(toasts.clone());
    provide_context(xrz_app::switch::SwitchFlow::new());
    let pump_proxy = proxy.clone();
    let pump_data = data.clone();
    let pump_toasts = toasts.clone();
    let tick = signal(0_u64);
    set_interval(PUMP_INTERVAL, move || {
        pump_proxy.poll(&pump_data, &pump_toasts);
        tick.update(|value| *value += 1);
    });
    let note = proxy.clone();
    let check = proxy.clone();
    let check_toasts = toasts.clone();
    let off_proxy = proxy.clone();
    let off_session = session.clone();
    let off_data = data.clone();
    let off_toasts = toasts.clone();
    let status_proxy = proxy.clone();
    let status_session = session.clone();
    let state_proxy = proxy.clone();
    let readonly_proxy = proxy.clone();
    let readback_proxy = proxy.clone();
    let calls_backend = backend.clone();
    view()
        .flex_col()
        .gap_2()
        .child(xrz_app::console::sysproxy_choice())
        .child(
            button()
                .test_id("note-change")
                .on_press(move || note.note_network_change())
                .child(text("标记网络变化").px_2().py_1()),
        )
        .child(
            button()
                .test_id("readonly-check")
                .on_press(move || check.readonly_check(&check_toasts))
                .child(text("只读核对").px_2().py_1()),
        )
        .child(
            button()
                .test_id("turn-off")
                .on_press(move || off_proxy.turn_off(&off_session, &off_data, &off_toasts))
                .child(text("关闭系统代理").px_2().py_1()),
        )
        .child(
            text(move || status_proxy.status_detail_for_test(&status_session))
                .test_id("guard-status"),
        )
        .child(
            text(move || {
                format!(
                    "active={} conflicts={} unconfirmed={}",
                    state_proxy.active(),
                    state_proxy.conflicts_for_test().len(),
                    state_proxy.takeover_unconfirmed()
                )
            })
            .test_id("guard-state"),
        )
        .child(
            text(move || match readonly_proxy.readonly_result_for_test() {
                Some(result) => format!("readonly={}", result.label()),
                None => "readonly=none".to_owned(),
            })
            .test_id("guard-readonly"),
        )
        .child(
            text(move || match readback_proxy.last_readback_for_test() {
                Some(result) => format!("readback={}", result.label()),
                None => "readback=none".to_owned(),
            })
            .test_id("guard-readback"),
        )
        .child(
            text(move || {
                let _ = tick.get();
                let (apply, clear, restore) = calls_backend.counts();
                format!("apply={apply} clear={clear} restore={restore}")
            })
            .test_id("guard-calls"),
        )
        .child(toasts.mount())
}

#[component]
fn ConflictFixture() -> impl IntoElement {
    let data = DataStore::open();
    let session = KernelSession::start();
    let toasts = Toasts::new();
    let _ = data.set_sysproxy_enabled(true);
    let backend = Arc::new(GuardBackend::new(
        conflict_snapshot(),
        vec![ProxyConflict::PacScript],
        false,
    ));
    let proxy = ProxyService::with_backend(&data, backend.clone());
    proxy.seed_state_for_test(Some(original_snapshot()), Some(applied_snapshot()), true);
    guard_view(proxy, data, session, toasts, backend)
}

#[component]
fn DisabledFixture() -> impl IntoElement {
    disabled_proxy_view(false)
}

#[component]
fn DisabledDuringTakeoverFixture() -> impl IntoElement {
    disabled_proxy_view(true)
}

fn disabled_proxy_view(active: bool) -> impl IntoElement {
    let data = DataStore::open();
    let session = KernelSession::start();
    let toasts = Toasts::new();
    let backend = Arc::new(GuardBackend::new(
        ProxySnapshot::MacOs {
            enabled: false,
            state_raw: "Wi-Fi\thttp\t0\t127.0.0.1\t10809\n".into(),
        },
        Vec::new(),
        false,
    ));
    let proxy = ProxyService::with_backend(&data, backend.clone());
    if active {
        proxy.seed_state_for_test(Some(original_snapshot()), Some(applied_snapshot()), true);
    }
    guard_view(proxy, data, session, toasts, backend)
}

#[component]
fn ReadonlyFixture() -> impl IntoElement {
    let data = DataStore::open();
    let session = KernelSession::start();
    let toasts = Toasts::new();
    let backend = Arc::new(GuardBackend::new(applied_snapshot(), Vec::new(), false));
    let proxy = ProxyService::with_backend(&data, backend.clone());
    let _ = data.set_sysproxy_enabled(true);
    proxy.seed_state_for_test(Some(original_snapshot()), Some(applied_snapshot()), true);
    guard_view(proxy, data, session, toasts, backend)
}

#[component]
fn UnreadableFixture() -> impl IntoElement {
    let data = DataStore::open();
    let backend = Arc::new(GuardBackend {
        fail_read: true,
        ..GuardBackend::new(applied_snapshot(), Vec::new(), false)
    });
    let proxy = ProxyService::with_backend(&data, backend.clone());
    data.set_sysproxy_enabled(true).unwrap();
    proxy.seed_state_for_test(Some(original_snapshot()), Some(applied_snapshot()), true);
    guard_view(proxy, data, KernelSession::start(), Toasts::new(), backend)
}

#[component]
fn FailedRestoreFixture() -> impl IntoElement {
    let data = DataStore::open();
    let session = KernelSession::start();
    let toasts = Toasts::new();
    let backend = Arc::new(GuardBackend::new(applied_snapshot(), Vec::new(), true));
    let proxy = ProxyService::with_backend(&data, backend.clone());
    let _ = data.set_sysproxy_enabled(true);
    proxy.seed_state_for_test(Some(original_snapshot()), Some(applied_snapshot()), true);
    guard_view(proxy, data, session, toasts, backend)
}

fn wait_text(app: &mut Headless, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if app
            .screen()
            .texts()
            .iter()
            .any(|text| text.contains(needle))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "未出现文本 {needle}：{:?}",
            app.screen().texts()
        );
        app.wait(Duration::from_millis(50)).expect("推进界面");
    }
}

fn assert_no_text(app: &Headless, needle: &str) {
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains(needle)),
        "不应出现文本 {needle}：{:?}",
        app.screen().texts()
    );
}

#[test]
fn auto_restore_records_pac_without_writing_or_clearing_the_marker() {
    let _guard = common::DataDirGuard::acquire("auto-pac");
    let runtime = nsh_core::element::reactive::Runtime::default();
    let _entered = runtime.enter();
    Owner::detached().run(|| {
        let data = DataStore::open();
        let backend = Arc::new(GuardBackend::new(conflict_snapshot(), vec![], false));
        let proxy = ProxyService::with_backend(&data, backend.clone());
        proxy.seed_state_for_test(Some(original_snapshot()), Some(applied_snapshot()), true);
        data.set_sysproxy_enabled(true).unwrap();
        let toasts = Toasts::new();
        proxy.auto_restore(&data, &toasts);
        let deadline = Instant::now() + Duration::from_secs(5);
        while proxy.pending().is_some() {
            assert!(Instant::now() < deadline);
            proxy.poll(&data, &toasts);
            std::thread::yield_now();
        }
        let pac = vec![ProxyConflict::PacScript];
        assert_eq!(proxy.conflicts_for_test(), pac);
        assert_eq!(
            proxy.last_readback_for_test(),
            Some(ProxyInspection::Conflicted(pac))
        );
        assert!(proxy.active() && data.settings().sysproxy.enabled);
        assert_eq!(backend.counts(), (0, 0, 0));
    });
}

#[test]
fn exit_restore_rechecks_pac_on_failure_and_unchanged_retry() {
    let _guard = common::DataDirGuard::acquire("exit-pac-retry");
    let runtime = nsh_core::element::reactive::Runtime::default();
    let _entered = runtime.enter();
    Owner::detached().run(|| {
        let data = DataStore::open();
        let backend = Arc::new(GuardBackend::new(applied_snapshot(), vec![], false));
        let proxy = ProxyService::with_backend(&data, backend.clone());
        proxy.seed_state_for_test(Some(original_snapshot()), Some(applied_snapshot()), true);
        data.set_sysproxy_enabled(true).unwrap();
        let restore = || {
            let RestoreStart::Running(job) = proxy.start_exit_restore(&data) else {
                panic!("应保留恢复快照");
            };
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match job.poll() {
                    RestorePoll::Done(receipt) => break proxy.finish_restore(&data, receipt),
                    RestorePoll::Pending => {
                        assert!(Instant::now() < deadline);
                        std::thread::yield_now();
                    }
                }
            }
        };
        let pac = vec![ProxyConflict::PacScript];
        let toasts = Toasts::new();
        let check = || {
            proxy.readonly_check(&toasts);
            let deadline = Instant::now() + Duration::from_secs(5);
            while proxy.readonly_result_for_test().is_none() {
                assert!(Instant::now() < deadline);
                proxy.poll(&data, &toasts);
                std::thread::yield_now();
            }
        };
        check();
        assert_eq!(proxy.readonly_result_for_test(), Some(ProxyInspection::Owned));
        assert!(proxy.conflicts_for_test().is_empty());
        backend.state.lock().unwrap().conflicts = pac.clone();
        assert!(matches!(restore(), RestoreOutcome::Failed(reason) if reason.contains("回读：系统已启用 PAC")));
        assert_eq!(proxy.conflicts_for_test(), pac);
        assert_eq!(proxy.last_readback_for_test(), Some(ProxyInspection::Conflicted(pac.clone())));
        assert!(proxy.active() && data.settings().sysproxy.enabled);
        check();
        assert_eq!(proxy.readonly_result_for_test(), Some(ProxyInspection::Conflicted(pac)));
        {
            let mut state = backend.state.lock().unwrap();
            state.current = original_snapshot();
            state.conflicts.clear();
        }
        assert_eq!(restore(), RestoreOutcome::Unchanged { marker_error: None });
        assert_eq!(proxy.readonly_result_for_test(), None);
        assert!(proxy.conflicts_for_test().is_empty());
        assert_eq!(proxy.last_readback_for_test(), Some(ProxyInspection::Original));
        assert!(!proxy.active() && !data.settings().sysproxy.enabled);
        assert_eq!(backend.counts(), (0, 0, 0));
        proxy.settle_prefs_applied_for_test(Some(applied_snapshot()));
        assert_eq!(proxy.last_readback_for_test(), None);
    });
}

#[test]
fn pac_conflict_blocks_restore_and_readonly_check_never_writes() {
    let _guard = common::DataDirGuard::acquire("proxy-guard-conflict");
    let dir =
        std::path::PathBuf::from(std::env::var_os("XUN_DESKTOP_DATA_DIR").expect("隔离数据目录"));
    let mut app = Headless::start(EngineConfig::new(Root::of::<ConflictFixture>())).unwrap();
    wait_text(&mut app, "检测到系统已启用 PAC 自动配置");
    wait_text(&mut app, "active=true conflicts=1");

    app.press("id:turn-off").unwrap();
    wait_text(&mut app, "readback=系统已启用 PAC 自动配置，本应用不会覆盖");
    wait_text(&mut app, "apply=0 clear=0 restore=0");
    wait_text(&mut app, "active=true conflicts=1");

    app.press("id:readonly-check").unwrap();
    wait_text(&mut app, "readonly=系统已启用 PAC 自动配置，本应用不会覆盖");
    wait_text(&mut app, "apply=0 clear=0 restore=0");
    let _ = app.settle();
    assert!(xrz_model::Store::new(&dir).load_settings().sysproxy.enabled);
}

#[test]
fn disabled_proxy_without_takeover_is_a_neutral_readonly_result() {
    let _guard = common::DataDirGuard::acquire("proxy-guard-disabled");
    let mut app = Headless::start(EngineConfig::new(Root::of::<DisabledFixture>())).unwrap();
    wait_text(&mut app, "active=false conflicts=0");
    app.press("id:note-change").unwrap();
    wait_text(&mut app, "网络已变化");
    app.press("id:readonly-check").unwrap();
    wait_text(&mut app, "只读核对：系统代理已关闭");
    wait_text(&mut app, "active=false conflicts=0 unconfirmed=false");
    assert!(app.screen().matches("role:switch[系统代理]").unwrap());
    wait_text(&mut app, "apply=0 clear=0 restore=0");
    assert_no_text(&app, "未确认本次接管");
    assert_no_text(&app, "网络已变化");
}

#[test]
fn disabled_proxy_during_takeover_still_warns_without_writing() {
    let _guard = common::DataDirGuard::acquire("proxy-guard-disabled-active");
    let mut app = Headless::start(EngineConfig::new(
        Root::of::<DisabledDuringTakeoverFixture>(),
    ))
    .unwrap();
    wait_text(&mut app, "active=true conflicts=0");
    app.press("id:readonly-check").unwrap();
    wait_text(&mut app, "只读核对未确认本次接管：系统代理已关闭");
    wait_text(&mut app, "active=true conflicts=0 unconfirmed=true");
    wait_text(&mut app, "apply=0 clear=0 restore=0");
    assert_no_text(&app, "系统代理由本应用接管");
    assert!(!app.screen().matches("role:switch[系统代理]").unwrap());
    app.press("role:button[核对并还原]").unwrap();
    wait_text(&mut app, "readback=系统代理已关闭");
    wait_text(&mut app, "系统代理已变化，本应用已让位，未写回原设置");
    wait_text(&mut app, "active=false conflicts=0 unconfirmed=false");
    wait_text(&mut app, "apply=0 clear=0 restore=0");
}

#[test]
fn network_change_prompts_readonly_check_without_mutating_system_or_marker() {
    let _guard = common::DataDirGuard::acquire("proxy-guard-readonly");
    let dir =
        std::path::PathBuf::from(std::env::var_os("XUN_DESKTOP_DATA_DIR").expect("隔离数据目录"));
    let mut app = Headless::start(EngineConfig::new(Root::of::<ReadonlyFixture>())).unwrap();
    wait_text(&mut app, "active=true conflicts=0");

    app.press("id:note-change").unwrap();
    wait_text(&mut app, "网络已变化 · 接管待确认");
    wait_text(&mut app, "readonly=none");
    wait_text(&mut app, "active=true conflicts=0 unconfirmed=true");
    assert!(app.screen().matches("role:button[核对并还原]").unwrap());
    assert!(!app.screen().matches("role:switch[系统代理]").unwrap());

    app.press("id:readonly-check").unwrap();
    wait_text(&mut app, "readonly=系统配置仍与本应用写入一致");
    wait_text(&mut app, "active=true conflicts=0 unconfirmed=false");
    assert!(app.screen().matches("role:switch[系统代理]").unwrap());
    wait_text(&mut app, "apply=0 clear=0 restore=0");
    let _ = app.settle();
    assert_no_text(&app, "网络已变化");
    assert!(xrz_model::Store::new(&dir).load_settings().sysproxy.enabled);
}

#[test]
fn unreadable_proxy_keeps_restore_available_but_does_not_write_without_ownership() {
    let _guard = common::DataDirGuard::acquire("proxy-guard-unreadable");
    let mut app = Headless::start(EngineConfig::new(Root::of::<UnreadableFixture>())).unwrap();
    wait_text(&mut app, "active=true conflicts=0 unconfirmed=false");
    app.press("id:readonly-check").unwrap();
    wait_text(&mut app, "只读核对未确认本次接管：无法读取系统代理");
    assert!(!app.screen().matches("role:switch[系统代理]").unwrap());
    app.press("role:button[核对并还原]").unwrap();
    wait_text(&mut app, "readback=无法读取系统代理");
    assert!(app.screen().matches("role:button[重试还原]").unwrap());
    wait_text(&mut app, "active=true conflicts=0 unconfirmed=true");
    wait_text(&mut app, "apply=0 clear=0 restore=0");
}

#[test]
fn marker_failure_does_not_prevent_restoring_a_verified_takeover() {
    let _guard = common::DataDirGuard::acquire("proxy-guard-restore-marker");
    let dir =
        std::path::PathBuf::from(std::env::var_os("XUN_DESKTOP_DATA_DIR").expect("隔离数据目录"));
    let mut app = Headless::start(EngineConfig::new(Root::of::<ReadonlyFixture>())).unwrap();
    wait_text(&mut app, "active=true conflicts=0 unconfirmed=false");
    common::exit_fake::block_marker_write(&dir);
    app.press("role:switch[系统代理]").unwrap();
    wait_text(&mut app, "apply=0 clear=0 restore=1");
    wait_text(&mut app, "系统代理已还原，但状态标记保存失败");
    wait_text(&mut app, "active=false conflicts=0 unconfirmed=false");
}

#[test]
fn failed_restore_reports_readback_state_and_keeps_recovery_marker() {
    let _guard = common::DataDirGuard::acquire("proxy-guard-readback");
    let dir =
        std::path::PathBuf::from(std::env::var_os("XUN_DESKTOP_DATA_DIR").expect("隔离数据目录"));
    let mut app = Headless::start(EngineConfig::new(Root::of::<FailedRestoreFixture>())).unwrap();
    wait_text(&mut app, "active=true conflicts=0");

    app.press("id:note-change").unwrap();
    wait_text(&mut app, "网络已变化");
    app.press("id:turn-off").unwrap();
    wait_text(&mut app, "restore=1");
    wait_text(&mut app, "active=true");
    wait_text(&mut app, "readback=系统配置仍与本应用写入一致");
    wait_text(&mut app, "最近回读：系统配置仍与本应用写入一致");
    assert_no_text(&app, "网络已变化");
    let _ = app.settle();
    assert!(xrz_model::Store::new(&dir).load_settings().sysproxy.enabled);
}
