use super::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use xrz_sysproxy::SysProxyError;

#[derive(Default)]
struct ConflictBackend {
    reads: AtomicUsize,
    writes: AtomicUsize,
    disabled_only: bool,
}

impl SysProxy for ConflictBackend {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        if self.reads.fetch_add(1, Ordering::SeqCst) == 3 && !self.disabled_only {
            return Err(SysProxyError::Backend("读取失败".into()));
        }
        Ok(ProxySnapshot::MacOs {
            enabled: false,
            state_raw: "Wi-Fi\thttp\t0\t127.0.0.1\t10809\n".into(),
        })
    }

    fn conflicts(&self) -> Result<Vec<ProxyConflict>, SysProxyError> {
        Ok(match self.reads.load(Ordering::SeqCst) {
            1 if !self.disabled_only => vec![ProxyConflict::PacScript],
            3 if !self.disabled_only => vec![ProxyConflict::AutoDiscovery],
            _ => Vec::new(),
        })
    }

    fn apply(&self, _: &ProxyConfig) -> Result<(), SysProxyError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn restore(&self, _: &ProxySnapshot) -> Result<(), SysProxyError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[component]
fn ConflictRestartFixture() -> impl IntoElement {
    restart_exit_view("conflict", false)
}

#[component]
fn LocalMarkerFixture() -> impl IntoElement {
    restart_exit_view("local-marker", true)
}

fn restart_exit_view(tag: &str, fail_marker: bool) -> impl IntoElement {
    let dir = directory().with_extension(tag);
    let data = DataStore::open_in(&dir);
    data.set_sysproxy_enabled(true).unwrap();
    let backend = Arc::new(ConflictBackend {
        disabled_only: fail_marker,
        ..Default::default()
    });
    if fail_marker {
        std::fs::rename(dir.join("settings.json"), dir.join("original.json")).unwrap();
        std::fs::create_dir(dir.join("settings.json")).unwrap();
    }
    let proxy = ProxyService::with_backend(&data, backend.clone());
    let session = KernelSession::start();
    let toasts = Toasts::new();
    provide_context(data.clone());
    provide_context(session.clone());
    provide_context(crate::switch::SwitchFlow::new());
    provide_context(toasts.clone());
    let exited = signal(false);
    let flow = crate::exit::ExitFlow::with_executor(std::rc::Rc::new(move || exited.set(true)));
    let reads = signal(0);
    let writes = signal(0);
    {
        let (proxy, session, data, toasts, flow) = (
            proxy.clone(),
            session.clone(),
            data.clone(),
            toasts.clone(),
            flow.clone(),
        );
        set_interval(crate::session::PUMP_INTERVAL, move || {
            session.pump();
            proxy.poll(&data, &toasts);
            flow.pump(&session, &proxy, &data);
            if proxy.pending().is_none() && !proxy.readonly_checking() {
                reads.set(backend.reads.load(Ordering::SeqCst));
                writes.set(backend.writes.load(Ordering::SeqCst));
            }
        });
    }
    let check = proxy.clone();
    let status = proxy.clone();
    let dialog = crate::exit_ui::exit_dialog(&flow, &session, &proxy, &data).into_element();
    view()
        .flex_col()
        .child(crate::console::leftover_banner(proxy.clone()))
        .child(crate::ui::default_button(
            "只读核对",
            || true,
            move || check.readonly_check(&toasts),
        ))
        .child(crate::ui::default_button(
            "请求退出",
            || true,
            move || flow.begin(&session, &proxy, &data),
        ))
        .child(text(move || {
            format!(
                "读={} 写={} 退出={}",
                reads.get(),
                writes.get(),
                exited.get()
            )
        }))
        .child(text(move || format!("核对={:?}", status.readonly_result())))
        .child(dialog)
}

#[test]
fn disabled_at_restart_never_claims_a_restore_after_marker_failure() {
    let dir = directory().with_extension("local-marker");
    std::fs::create_dir(&dir).unwrap();
    let mut app = Headless::start(EngineConfig::new(Root::of::<LocalMarkerFixture>())).unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("重试保存标记", timeout).unwrap();
    app.press("请求退出").unwrap();
    app.wait_for_within("无需修改系统代理", timeout).unwrap();
    app.press("返回应用").unwrap();
    app.wait_for_gone("返回应用", timeout).unwrap();
    app.press("请求退出").unwrap();
    app.wait_for_within("无需修改系统代理", timeout).unwrap();
    assert!(!app.shows("已恢复原设置"));
    std::fs::remove_dir(dir.join("settings.json")).unwrap();
    std::fs::rename(dir.join("original.json"), dir.join("settings.json")).unwrap();
    app.press("text:重试").unwrap();
    app.wait_for_within("读=1 写=0 退出=true", timeout).unwrap();
    assert!(!xrz_model::Store::new(&dir).load_settings().sysproxy.enabled);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn conflict_recheck_requires_fresh_disabled_read_before_normal_exit() {
    let dir = directory().with_extension("conflict");
    std::fs::create_dir(&dir).unwrap();
    let store = xrz_model::Store::new(&dir);
    let mut app = Headless::start(EngineConfig::new(Root::of::<ConflictRestartFixture>())).unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("重新检查", timeout).unwrap();
    app.press("只读核对").unwrap();
    app.wait_for_within("核对=Some(Disabled)", timeout).unwrap();
    assert!(store.load_settings().sysproxy.enabled);
    app.press("请求退出").unwrap();
    app.wait_for_within("没有原始快照，未改动系统代理", timeout)
        .unwrap();
    app.press("返回应用").unwrap();
    app.wait_for_gone("返回应用", timeout).unwrap();
    for expected in ["读=3 写=0 退出=false", "读=4 写=0 退出=false"] {
        app.press("重新检查").unwrap();
        app.wait_for_within(expected, timeout).unwrap();
        assert!(store.load_settings().sysproxy.enabled);
        assert!(!app.shows("关闭当前系统代理"));
    }
    app.press("重新检查").unwrap();
    app.wait_for_within("读=5 写=0 退出=false", timeout)
        .unwrap();
    let prefs = store.load_settings().sysproxy;
    assert!(!prefs.enabled && !prefs.pending);
    app.wait_for_gone("重新检查", timeout).unwrap();
    app.press("请求退出").unwrap();
    app.wait_for_within("读=5 写=0 退出=true", timeout).unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[derive(Default)]
struct RestartBackend {
    external: AtomicBool,
    clears: AtomicUsize,
}

impl SysProxy for RestartBackend {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        Ok(ProxySnapshot::MacOs {
            enabled: self.clears.load(Ordering::SeqCst) < 2,
            state_raw: if self.external.load(Ordering::SeqCst) {
                "external"
            } else {
                "original"
            }
            .into(),
        })
    }
    fn apply(&self, _: &ProxyConfig) -> Result<(), SysProxyError> {
        panic!("不得在重开时接管")
    }
    fn restore(&self, _: &ProxySnapshot) -> Result<(), SysProxyError> {
        panic!("重开后没有原始快照")
    }
    fn clear(&self) -> Result<(), SysProxyError> {
        if self.clears.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(SysProxyError::Backend("拒绝写入".into()));
        }
        Ok(())
    }
}

fn directory() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("xun-restart-{}", std::process::id()))
}

#[test]
fn verified_marker_survives_restart_and_blocks_a_changed_proxy() {
    let runtime = nsh_core::element::reactive::Runtime::default();
    let _entered = runtime.enter();
    Owner::detached().run(|| {
        let dir = directory().with_extension("fingerprint");
        let backend = Arc::new(RestartBackend::default());
        let data = DataStore::open_in(&dir);
        let proxy = ProxyService::with_backend(&data, backend.clone());
        let toasts = Toasts::new();
        data.set_sysproxy_pending(true).unwrap();
        let first = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "private-endpoint".into(),
        };
        proxy.settle_outcome(
            JobOutcome::OnApplied {
                snapshot: ProxySnapshot::MacOs {
                    enabled: false,
                    state_raw: "private-prior".into(),
                },
                applied: Some(first.clone()),
                config: ProxyConfig::single("127.0.0.1:10809"),
            },
            &data,
            &toasts,
        );
        let store = xrz_model::Store::new(&dir);
        assert_eq!(
            store.load_settings().sysproxy.applied_fingerprint,
            Some(first.fingerprint())
        );
        let saved = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        assert!(!saved.contains("private-endpoint") && !saved.contains("private-prior"));
        proxy.settle_outcome(
            JobOutcome::PrefsApplied {
                applied: Some(backend.snapshot().unwrap()),
            },
            &data,
            &toasts,
        );
        let reopened = DataStore::open_in(&dir);
        let matched = ProxyService::with_backend(&reopened, backend.clone());
        assert!(matched.matches_last_write() && !matched.active());
        backend.external.store(true, Ordering::SeqCst);
        let changed = ProxyService::with_backend(&reopened, backend.clone());
        assert!(changed.leftover_changed() && changed.needs_leftover_recheck());
        changed.restore_leftover(&toasts);
        assert_eq!(changed.pending(), None);
        assert_eq!(backend.clears.load(Ordering::SeqCst), 0);
        assert!(store.load_settings().sysproxy.enabled);
        backend.clears.store(2, Ordering::SeqCst);
        changed.settle_checked(&reopened, read_state(backend.as_ref()).unwrap(), None);
        let saved = store.load_settings().sysproxy;
        assert!(!saved.enabled && !saved.pending && saved.applied_fingerprint.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn dirty_takeover_retries_only_the_marker_and_still_requires_recovery() {
    let runtime = nsh_core::element::reactive::Runtime::default();
    let _entered = runtime.enter();
    Owner::detached().run(|| {
        let dir = directory().with_extension("dirty");
        let data = DataStore::open_in(&dir);
        let backend = Arc::new(ConflictBackend::default());
        let proxy = ProxyService::with_backend(&data, backend.clone());
        let toasts = Toasts::new();
        data.set_sysproxy_pending(true).unwrap();
        let path = dir.join("settings.json");
        std::fs::rename(&path, dir.join("original.json")).unwrap();
        std::fs::create_dir(&path).unwrap();
        proxy.settle_outcome(
            JobOutcome::OnFailedDirty {
                error: "写入失败".into(),
                snapshot: backend.snapshot().unwrap(),
                rollback_error: "回滚失败".into(),
                readback: Err("无法核对".into()),
            },
            &data,
            &toasts,
        );
        assert!(proxy.marker_failed() && data.settings().sysproxy.pending);
        assert!(proxy.retry_marker(&data).is_err());
        std::fs::remove_dir(path).unwrap();
        proxy.recheck(&data, &toasts);
        let saved = xrz_model::Store::new(&dir).load_settings().sysproxy;
        assert!(saved.enabled && !saved.pending && !proxy.marker_failed());
        assert!(proxy.active() && proxy.needs_recovery());
        assert_eq!(backend.writes.load(Ordering::SeqCst), 0);
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[component]
fn MarkerFailureFixture() -> impl IntoElement {
    let dir = directory().with_extension("marker");
    let data = DataStore::open_in(&dir);
    let proxy = ProxyService::with_backend(&data, Arc::new(RestartBackend::default()));
    let session = KernelSession::start();
    let config = xrz_model::AssembledConfig {
        json: Default::default(),
        socks_port: 10808,
        http_port: 10809,
        api_addr: String::new(),
        token: String::new(),
        log_level: xrz_model::LogLevel::Info,
    };
    session.stage_launch(&data, &config, &dir.join("kernel"));
    session.apply(crate::session::KernelEvent::StateChanged(Phase::Starting));
    session.apply(crate::session::KernelEvent::StateChanged(Phase::Running));
    assert_eq!(session.socks_port(), Some(config.socks_port));
    assert_eq!(session.http_port(), Some(config.http_port));
    let toasts = Toasts::new();
    let records = toasts.clone();
    provide_context(data.clone());
    provide_context(session);
    provide_context(proxy.clone());
    provide_context(crate::switch::SwitchFlow::new());
    provide_context(toasts.clone());
    view()
        .flex_1()
        .flex_col()
        .child(crate::console::sysproxy_choice())
        .child(text(move || {
            let prefs = data.settings().sysproxy;
            format!(
                "操作={:?} 接管={} 标记={} 后台任务={} 错误记录={}",
                proxy.pending(),
                proxy.active(),
                prefs.enabled || prefs.pending,
                proxy.job.with(|job| job.is_some()),
                records.has_records()
            )
        }))
        .child(toasts.record_entry())
        .child(toasts.record_panel())
        .child(toasts.mount())
}

#[test]
fn failed_marker_prevents_starting_a_takeover_job() {
    let dir = directory().with_extension("marker");
    std::fs::create_dir(&dir).unwrap();
    let mut app = Headless::start(EngineConfig::new(Root::of::<MarkerFailureFixture>())).unwrap();
    app.wait_for_within("role:switch[系统代理]", Duration::from_secs(10))
        .unwrap();
    assert!(app.screen().enabled("role:switch[系统代理]").unwrap());
    assert!(!app.screen().matches("role:button[错误记录…]").unwrap());
    let settings = dir.join("settings.json");
    if settings.is_file() {
        std::fs::rename(&settings, dir.join("saved.json")).unwrap();
    }
    std::fs::create_dir(settings).unwrap();
    app.press("role:switch[系统代理]").unwrap();
    app.wait_for_within(
        "text:/系统代理未开启。请检查数据目录写入权限和磁盘空间后重试/",
        Duration::from_secs(5),
    )
    .unwrap();
    assert!(
        app.screen()
            .matches("操作=None 接管=false 标记=false 后台任务=false 错误记录=true")
            .unwrap()
    );
    app.press("role:button[错误记录…]").unwrap();
    app.wait_for_within("role:button[查看详情]", Duration::from_secs(5))
        .unwrap();
    app.press("role:button[查看详情]").unwrap();
    app.wait_for_within("text:/保存设置失败：/", Duration::from_secs(5))
        .unwrap();
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[component]
fn RestartFixture() -> impl IntoElement {
    let data = DataStore::open_in(&directory());
    let backend = Arc::new(RestartBackend::default());
    let proxy = ProxyService::with_backend(&data, backend.clone());
    let toasts = Toasts::new();
    provide_context(data.clone());
    provide_context(KernelSession::start());
    provide_context(crate::switch::SwitchFlow::new());
    provide_context(toasts.clone());
    let banner = proxy.clone();
    let count = signal(0);
    let action = backend.clone();
    set_interval(crate::session::PUMP_INTERVAL, move || {
        proxy.poll(&data, &toasts);
        count.set(backend.clears.load(Ordering::SeqCst));
    });
    view()
        .flex_col()
        .child(crate::console::leftover_banner(banner))
        .child(crate::ui::default_button(
            "模拟其他程序接管",
            || true,
            move || action.external.store(true, Ordering::SeqCst),
        ))
        .child(text(move || format!("写入次数 {}", count.get())))
}

#[test]
fn restart_after_interrupted_write_rechecks_ownership_and_retains_marker_until_success() {
    let dir = directory();
    std::fs::create_dir(&dir).unwrap();
    let store = xrz_model::Store::new(&dir);
    let mut settings = xrz_model::Settings::default();
    settings.sysproxy.pending = true;
    store.save_settings(&settings).unwrap();
    let mut app = Headless::start(EngineConfig::new(Root::of::<RestartFixture>())).unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("关闭当前系统代理", timeout).unwrap();
    app.press("模拟其他程序接管").unwrap();
    app.press("关闭当前系统代理").unwrap();
    app.wait_for_within("重新检查", timeout).unwrap();
    assert!(app.screen().matches("写入次数 0").unwrap());
    assert!(store.load_settings().sysproxy.pending);
    app.press("重新检查").unwrap();
    app.wait_for_within("关闭当前系统代理", timeout).unwrap();
    app.press("关闭当前系统代理").unwrap();
    app.wait_for_within("写入次数 1", timeout).unwrap();
    app.wait_for_within("重新检查", timeout).unwrap();
    assert!(store.load_settings().sysproxy.pending);
    app.press("重新检查").unwrap();
    app.wait_for_within("关闭当前系统代理", timeout).unwrap();
    app.press("关闭当前系统代理").unwrap();
    app.wait_for_within("写入次数 2", timeout).unwrap();
    app.wait_for_gone("关闭当前系统代理", timeout).unwrap();
    let prefs = store.load_settings().sysproxy;
    assert!(!prefs.enabled && !prefs.pending);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}
