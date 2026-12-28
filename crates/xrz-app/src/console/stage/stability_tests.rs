use super::*;
use crate::console::{PANEL_GROW, SPLIT_MIN_W, STAGE_GROW, privacy};
use crate::session::{KernelEvent, StartStep, TrafficTime, TrafficTotals};
use crate::ui::WORKSPACE_INSET;
use crate::updater::{InstalledKernel, Updater};
use nsh_engine::{Clock, EngineConfig, Root};
use nsh_testing::Headless;
use std::time::Duration;
use xrz_sysproxy::{ProxyConfig, ProxySnapshot, SysProxy, SysProxyError};

struct NoProxy;

impl SysProxy for NoProxy {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        unreachable!()
    }
    fn apply(&self, _: &ProxyConfig) -> Result<(), SysProxyError> {
        unreachable!()
    }
    fn clear(&self) -> Result<(), SysProxyError> {
        unreachable!()
    }
    fn restore(&self, _: &ProxySnapshot) -> Result<(), SysProxyError> {
        unreachable!()
    }
}

#[component]
fn StageFixture() -> impl IntoElement {
    nsh_core::element::desktop::window().id("main").content(|| {
        let dir = std::env::temp_dir().join(xrz_model::Node::new_id());
        let data = DataStore::open_in(&dir);
        crate::ui::accent::mount_theme(data.clone());
        cleanup(move || {
            let _ = std::fs::remove_dir_all(dir);
        });
        let node = xrz_model::Node::from(
            xrz_share::parse("vless://00000000-0000-4000-8000-000000000000@127.0.0.1:443#Local")
                .unwrap(),
        );
        data.add_node_selecting_first(node).unwrap();
        let width = window().width.0;
        let advanced = width >= SPLIT_MIN_W;
        if advanced {
            data.set_console_view(xrz_model::ConsoleView::Advanced)
                .unwrap();
        }
        let session = KernelSession::start();
        provide_context(Updater::with_initial(
            session.exit_gate(),
            InstalledKernel::Found {
                path: "xun".into(),
                version: xrz_core::update::Version::parse("0.7.0").unwrap(),
            },
        ));
        provide_context(session.clone());
        provide_context(crate::proxy::ProxyService::with_backend(
            &data,
            std::sync::Arc::new(NoProxy),
        ));
        provide_context(data);
        provide_context(SwitchFlow::new());
        provide_context(Nav::new());
        provide_context(Toasts::new());
        provide_context(crate::import_dialog::EditSession::new());
        provide_context(crate::probes::ProbeService::new());
        provide_context(crate::probes::RelativeTimeTick::new());
        provide_context(crate::events::Events::new());
        let private = signal(false);
        let controls = controls(session, private);
        let width = if advanced {
            (width - 3.0 * WORKSPACE_INSET) * STAGE_GROW / (STAGE_GROW + PANEL_GROW)
        } else {
            width - 2.0 * WORKSPACE_INSET
        };
        view().flex_1().items_center().child(controls).child(
            view().flex_1().min_h_0().w(px(width)).child(
                when(move || private.get(), privacy::workspace).otherwise(move || {
                    stage(Rc::new(|| {}), signal(None), computed(move || advanced))
                }),
            ),
        )
    })
}

fn controls(session: KernelSession, private: Signal<bool>) -> impl IntoElement {
    let mut controls = view().flex_row().flex_wrap().h(px(76.0));
    for (id, phase) in [
        ("start", Phase::Starting),
        ("run", Phase::Running),
        ("stop", Phase::Stopping),
        ("idle", Phase::Stopped),
        (
            "failed",
            Phase::failed_start(if compact() {
                "启动配置不可用"
            } else {
                "启动配置不可用\n请检查入站端口"
            }),
        ),
        ("unknown", Phase::StopUnconfirmed("进程可能仍在运行".into())),
        (
            "long",
            Phase::failed_start("配置错误，检查本地入站端口。\n".repeat(24)),
        ),
    ] {
        let session = session.clone();
        controls = controls.child(compact_button(
            id,
            || true,
            move || session.apply(KernelEvent::StateChanged(phase.clone())),
        ));
    }
    let traffic = session.clone();
    let installing = session.clone();
    let prepare = session.clone();
    let conflict = session.clone();
    controls
        .child(compact_button(
            "bind",
            || true,
            move || {
                conflict.apply(KernelEvent::StateChanged(Phase::Starting));
                conflict.apply(KernelEvent::Logs {
                    lines: vec!["bind: address already in use".into()],
                    dropped_total: 0,
                });
                conflict.apply(KernelEvent::StartFailed("入站未就绪".into()));
            },
        ))
        .child(compact_button(
            "private",
            || true,
            move || private.set(true),
        ))
        .child(compact_button(
            "install",
            || true,
            move || {
                installing.apply(KernelEvent::Install(crate::install::InstallEvent::Stage(
                    crate::install::InstallStage::Probing,
                )));
            },
        ))
        .child(compact_button(
            "prepare",
            || true,
            move || {
                prepare.apply(KernelEvent::StateChanged(Phase::Starting));
                prepare.apply(KernelEvent::StartStep(StartStep::Prepare));
                let prepare = prepare.clone();
                set_timeout(Duration::from_secs(1), move || {
                    prepare.apply(KernelEvent::StartStep(StartStep::WaitReady));
                });
            },
        ))
        .child(compact_button(
            "data",
            || true,
            move || {
                for bytes in [0, 65_536] {
                    traffic.apply(KernelEvent::Traffic(
                        Some(TrafficTotals {
                            up_bytes: bytes,
                            down_bytes: bytes,
                        }),
                        TrafficTime::now(),
                    ));
                }
            },
        ))
        .child(compact_button(
            "wait",
            || true,
            move || {
                session.apply(KernelEvent::StartStep(StartStep::WaitReady));
            },
        ))
}

fn anchors(app: &Headless) -> Vec<(&'static str, f32)> {
    let nodes = app.screen().layout_nodes();
    let bounds = |id: &str| {
        nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("missing {id}"))
            .bounds
    };
    let mut result = vec![("switch-x", bounds("console-bigswitch").origin.x.0)];
    for id in [
        "console-bigswitch",
        "console-phase-word",
        "console-node-id",
        "console-probe-label",
        "console-traffic-tape",
        "console-traffic-label",
        "console-usage-day",
        "console-section-stats-head",
        "console-choices",
    ] {
        result.push((id, bounds(id).origin.y.0));
    }
    result
}

fn fixture(width: f32, height: f32, font_scale: f32) -> Result<Headless, String> {
    let mut config = EngineConfig::new(Root::of::<StageFixture>());
    config.clock = Clock::manual(std::time::SystemTime::now());
    config.environment.os = nsh_core::platform::Os::Windows;
    config.environment.pixel_ratio = 1.5;
    config.environment.font_scale = font_scale;
    config.viewport = Size::new(Points(width), Points(height));
    config.environment.reduce_motion = width == 560.;
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for_within("已停止", Duration::from_secs(5))?;
    app.settle();
    Ok(app)
}

#[test]
fn stage_anchors_stay_fixed_across_kernel_transitions() -> Result<(), String> {
    for (width, height) in [
        (960., 720.),
        (860., 660.),
        (860., 480.),
        (560., 720.),
        (560., 480.),
    ] {
        let mut app = fixture(width, height, 1.)?;
        let baseline = anchors(&app);
        assert_eq!(
            app.screen().matches("id:console-signal-strip")?,
            height >= 660.
        );
        let mut cancel = None;
        for (action, label) in [
            ("start", "启动中"),
            ("wait", "等待内核就绪"),
            ("idle", "已停止"),
            ("start", "启动中"),
            ("run", "运行中"),
            ("data", "64.0 KiB"),
            ("stop", "停止中"),
            ("start", "启动中"),
            ("run", "运行中"),
            ("stop", "停止中"),
            ("unknown", "停止未确认"),
            ("idle", "已停止"),
            ("bind", "检查入站端口…"),
            ("start", "启动中"),
            ("failed", "启动失败"),
        ] {
            app.press(action)?;
            app.wait_for_within(label, Duration::from_secs(5))?;
            app.settle();
            assert_eq!(anchors(&app), baseline, "{width}×{height}: {action}");
            if action == "bind" {
                assert!(app.screen().shows("绑定失败"));
                assert!(!app.screen().matches("id:edit-failed-port")?);
                assert!(!app.screen().shows("入站未就绪"));
                assert!(app.screen().enabled("role:button[查看诊断…]")?);
            }
            let button = app
                .screen()
                .layout_nodes()
                .into_iter()
                .find(|n| n.test_id.as_deref() == Some("cancel-kernel-start"))
                .map(|n| (n.id, n.bounds));
            assert_eq!(button.is_some(), matches!(action, "start" | "wait"));
            if action == "wait" {
                assert_eq!(button, cancel);
                assert!(app.screen().enabled("role:button[取消启动]")?);
                app.press("role:button[取消启动]")?;
                assert_eq!(anchors(&app), baseline);
            }
            cancel = button;
        }
        assert!(!app.screen().matches("text:/启动配置不可用/")?);
        assert!(!app.screen().matches("id:repair-port")?);
        assert_eq!(
            app.screen().matches("id:console-signal-strip")?,
            height >= 660.
        );
        assert!(app.screen().enabled("role:button[查看诊断…]")?);
    }
    Ok(())
}

#[test]
fn progress_keeps_keyboard_focus_and_installation_disallows_cancel() -> Result<(), String> {
    let mut app = fixture(560., 720., 1.)?;
    app.press("prepare")?;
    app.wait_for_within("正在准备配置", Duration::from_secs(1))?;
    let selector = "id:cancel-kernel-start";
    let background = |app: &Headless| {
        app.screen()
            .view_style(selector)
            .unwrap()
            .unwrap()
            .background_color
    };
    let idle = background(&app);
    for _ in 0..16 {
        app.press_key("tab")?;
        if background(&app) != idle {
            break;
        }
    }
    let focus = background(&app);
    assert_ne!(idle, focus);
    app.wait(Duration::from_secs(1))?;
    assert!(app.screen().shows("等待内核就绪"));
    assert_eq!(background(&app), focus);
    app.press_key("enter")?;
    assert!(app.screen().shows("启动中"));
    app.press("install")?;
    app.wait_for_gone(selector, Duration::from_secs(1))?;
    assert!(app.screen().shows("等待内核就绪"));
    Ok(())
}

#[test]
fn private_feedback_hides_reasons_and_keeps_stop_retry() -> Result<(), String> {
    let mut app = fixture(560., 720., 1.)?;
    app.press("private")?;
    app.wait_for_within("id:private-workspace", Duration::from_secs(1))?;
    for (action, label, reason) in [
        ("failed", "启动失败", "启动配置不可用"),
        ("bind", "启动失败", "入站未就绪"),
        ("unknown", "停止未确认", "进程可能仍在运行"),
    ] {
        app.press(action)?;
        app.wait_for_within(label, Duration::from_secs(1))?;
        assert!(!app.screen().matches(&format!("text:/{reason}/"))?);
        assert!(!app.screen().matches("id:console-failure-actions")?);
        assert!(!app.screen().matches("id:repair-port")?);
        assert!(!app.screen().matches("id:edit-failed-port")?);
        assert!(!app.screen().shows("查看诊断…"));
    }
    assert!(app.screen().enabled("id:retry-kernel-stop")?);
    Ok(())
}

#[test]
fn long_failure_keeps_all_anchors_and_scroll_access_at_large_type() -> Result<(), String> {
    for (height, scale) in [(720., 1.), (720., 1.4), (480., 1.), (480., 1.4)] {
        let mut app = fixture(960., height, scale)?;
        let baseline = anchors(&app);
        app.press("long")?;
        app.wait_for_within("id:console-failure-actions", Duration::from_secs(1))?;
        app.settle();
        assert_eq!(anchors(&app), baseline);
        assert!(!app.screen().matches("text:/配置错误/")?);
        assert!(app.screen().enabled("role:button[查看诊断…]")?);
        if height == 480. {
            app.press("id:console-section-stats-head")?;
            app.settle();
            app.scroll("id:console-stage-scroll", px(10000.0))?;
        }
        app.settle();
        let nodes = app.screen().layout_nodes();
        let bounds = |id: &str| {
            nodes
                .iter()
                .find(|n| n.test_id.as_deref() == Some(id))
                .unwrap()
                .bounds
        };
        assert!(
            bounds("console-section-stats-head")
                .is_contained_within(&bounds("console-stage-scroll"))
        );
        assert_eq!(anchors(&app).last(), baseline.last());
    }
    Ok(())
}
