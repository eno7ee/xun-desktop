use nsh_core::desktop::LaunchAtLoginError;
use nsh_core::element::desktop::{launch_at_login, set_launch_at_login};
use nsh_core::prelude::*;

use crate::io_copy;
use crate::ui::Toasts;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Initial,
    Reading,
    Writing,
    Ready,
    Manual,
    Denied,
    Unavailable,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LoginState {
    pub(crate) checked: bool,
    phase: Phase,
}

impl LoginState {
    pub(crate) fn enabled(self) -> bool {
        matches!(self.phase, Phase::Ready | Phase::Manual | Phase::Denied)
    }

    fn instruction(self) -> &'static str {
        if self.checked {
            "请在系统启动项中关闭登录时启动"
        } else {
            "请在系统启动项中批准登录时启动"
        }
    }

    pub(crate) fn hint(self) -> Option<(&'static str, bool)> {
        match self.phase {
            Phase::Initial | Phase::Reading => Some(("正在读取登录项…", false)),
            Phase::Unavailable => Some(("安装应用后可用", false)),
            Phase::Denied => Some(("系统拒绝更改，请在系统启动项中设置", false)),
            Phase::Manual => Some((self.instruction(), true)),
            Phase::Writing | Phase::Ready => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LoginItemService {
    owner: Owner,
    state: Signal<LoginState>,
}

impl LoginItemService {
    pub(crate) fn new() -> Self {
        Self {
            owner: Owner::current(),
            state: signal(LoginState {
                checked: false,
                phase: Phase::Initial,
            }),
        }
    }

    pub(crate) fn state(self) -> LoginState {
        self.state.get()
    }

    pub(crate) fn refresh(self) {
        let old = self.state.get_untracked();
        if matches!(old.phase, Phase::Reading | Phase::Writing) {
            return;
        }
        self.state.set(LoginState {
            phase: Phase::Reading,
            ..old
        });
        self.owner.run(|| {
            spawn(async move {
                let checked = launch_at_login().await;
                let phase = if checked != old.checked || old.phase == Phase::Initial {
                    Phase::Ready
                } else {
                    old.phase
                };
                self.state.set(LoginState { checked, phase });
            });
        });
    }

    pub(crate) fn toggle(self, next: bool, toasts: &Toasts) {
        let old = self.state.get_untracked();
        if !old.enabled() {
            return;
        }
        self.state.set(LoginState {
            phase: Phase::Writing,
            ..old
        });
        let toasts = toasts.clone();
        self.owner.run(|| {
            spawn(async move {
                let result = set_launch_at_login(next).await;
                let checked = launch_at_login().await;
                let phase = match result {
                    Ok(()) if checked == next => Phase::Ready,
                    Ok(()) => Phase::Manual,
                    Err(LaunchAtLoginError::Unavailable) => {
                        toasts.info("安装应用后才能设置登录时启动");
                        Phase::Unavailable
                    }
                    Err(LaunchAtLoginError::Denied) => {
                        toasts.failure("系统拒绝修改登录项", "请在系统启动项中手动设置");
                        Phase::Denied
                    }
                    Err(error) => system_failure(error, &toasts),
                };
                let state = LoginState { checked, phase };
                if phase == Phase::Manual {
                    toasts.info(state.instruction());
                }
                self.state.set(state);
            });
        });
    }
}

fn system_failure(error: LaunchAtLoginError, toasts: &Toasts) -> Phase {
    let (reason, phase) = match error {
        LaunchAtLoginError::System(error) => {
            let phase = if error.kind() == std::io::ErrorKind::PermissionDenied {
                Phase::Denied
            } else {
                Phase::Ready
            };
            (io_copy::reason(&error), phase)
        }
        _ => ("系统没有接受这次修改".into(), Phase::Ready),
    };
    toasts.failure(
        "无法修改登录时启动",
        format!("{reason}；请在系统的启动项设置里手动处理"),
    );
    phase
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::io;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[derive(Default)]
    struct FakeLoginItem {
        calls: Mutex<Vec<Option<bool>>>,
        enabled: Mutex<bool>,
        approval_required: bool,
        pending: Mutex<bool>,
        refuses: bool,
        sandboxed: bool,
    }

    impl nsh_core::desktop::LoginItemBackend for FakeLoginItem {
        fn status(&self) -> io::Result<nsh_core::desktop::LoginItemStatus> {
            use nsh_core::desktop::LoginItemStatus;
            self.calls.lock().unwrap().push(None);
            Ok(if self.sandboxed {
                LoginItemStatus::Unavailable
            } else if *self.enabled.lock().unwrap() {
                LoginItemStatus::Enabled
            } else if *self.pending.lock().unwrap() {
                LoginItemStatus::RequiresApproval
            } else {
                LoginItemStatus::Disabled
            })
        }

        fn set(&self, enabled: bool) -> io::Result<nsh_core::desktop::LoginItemStatus> {
            use nsh_core::desktop::LoginItemStatus;
            self.calls.lock().unwrap().push(Some(enabled));
            if self.refuses {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            if self.sandboxed {
                return Ok(LoginItemStatus::Unavailable);
            }
            if enabled && self.approval_required {
                *self.pending.lock().unwrap() = true;
                return Ok(LoginItemStatus::RequiresApproval);
            }
            *self.pending.lock().unwrap() = false;
            *self.enabled.lock().unwrap() = enabled;
            Ok(if enabled {
                LoginItemStatus::Enabled
            } else {
                LoginItemStatus::Disabled
            })
        }
    }

    #[component]
    fn LoginFixture() -> impl IntoElement {
        let toasts = Toasts::new();
        let login = LoginItemService::new();
        login.refresh();
        let refresh_toasts = toasts.clone();
        view()
            .flex_1()
            .child(
                nsh_base::button()
                    .accessibility_label("切换登录时启动")
                    .on_press(move || {
                        let (page, ()) = nsh_core::element::create_root(|| {
                            let next = !login.state().checked;
                            login.toggle(next, &toasts);
                            login.toggle(next, &toasts);
                            login.refresh();
                        });
                        page.dispose();
                    })
                    .child(text("切换登录时启动")),
            )
            .child(
                nsh_base::button()
                    .accessibility_label("刷新")
                    .on_press(move || {
                        let (page, ()) = nsh_core::element::create_root(|| {
                            login.refresh();
                            login.refresh();
                            login.toggle(!login.state().checked, &refresh_toasts);
                        });
                        page.dispose();
                    })
                    .child(text("刷新")),
            )
            .child(text(move || {
                let state = login.state();
                let hint = state.hint().map_or("无提示", |(message, _)| message);
                format!("{} {} {hint}", state.checked, state.enabled())
            }))
    }

    fn start(backend: Arc<FakeLoginItem>) -> Headless {
        let login_item: Arc<dyn nsh_core::desktop::LoginItemBackend> = backend;
        Headless::start(EngineConfig {
            login_item: Some(login_item),
            ..EngineConfig::new(Root::of::<LoginFixture>())
        })
        .expect("启动 headless")
    }

    fn wait_shows(app: &mut Headless, text: &str) -> Result<(), String> {
        app.wait_for_within(&format!("text:{text}"), Duration::from_secs(10))
    }

    #[test]
    fn writes_survive_page_disposal_and_exclude_reentry() -> Result<(), String> {
        let backend = Arc::new(FakeLoginItem {
            enabled: Mutex::new(true),
            ..FakeLoginItem::default()
        });
        let mut app = start(Arc::clone(&backend));
        wait_shows(&mut app, "true true 无提示")?;
        app.press("role:button[切换登录时启动]")?;
        wait_shows(&mut app, "false true 无提示")?;
        app.press("role:button[切换登录时启动]")?;
        wait_shows(&mut app, "true true 无提示")?;
        let calls = backend.calls.lock().unwrap().clone();
        assert_eq!(calls, [None, Some(false), None, Some(true), None]);
        Ok(())
    }

    #[test]
    fn refresh_after_external_approval_clears_the_hint_and_excludes_writes() -> Result<(), String> {
        let backend = Arc::new(FakeLoginItem {
            approval_required: true,
            ..FakeLoginItem::default()
        });
        let mut app = start(Arc::clone(&backend));
        wait_shows(&mut app, "false true 无提示")?;
        app.press("role:button[切换登录时启动]")?;
        wait_shows(&mut app, "false true 请在系统启动项中批准登录时启动")?;
        *backend.enabled.lock().unwrap() = true;
        app.press("role:button[刷新]")?;
        wait_shows(&mut app, "true true 无提示")?;
        assert_eq!(
            *backend.calls.lock().unwrap(),
            [None, Some(true), None, None]
        );
        Ok(())
    }

    #[test]
    fn a_refusal_keeps_the_old_state_and_a_sandbox_explains_itself() -> Result<(), String> {
        let refusing = Arc::new(FakeLoginItem {
            refuses: true,
            ..FakeLoginItem::default()
        });
        let mut app = start(Arc::clone(&refusing));
        wait_shows(&mut app, "false true 无提示")?;
        app.press("role:button[切换登录时启动]")?;
        wait_shows(&mut app, "false true 系统拒绝更改，请在系统启动项中设置")?;
        assert_eq!(*refusing.calls.lock().unwrap(), [None, Some(true), None]);
        drop(app);

        let sandboxed = Arc::new(FakeLoginItem {
            sandboxed: true,
            ..FakeLoginItem::default()
        });
        let mut app = start(Arc::clone(&sandboxed));
        wait_shows(&mut app, "false true 无提示")?;
        app.press("role:button[切换登录时启动]")?;
        wait_shows(&mut app, "false false 安装应用后可用")?;
        assert_eq!(*sandboxed.calls.lock().unwrap(), [None, Some(true), None]);
        Ok(())
    }
}
