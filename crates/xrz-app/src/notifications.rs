use std::cell::{Cell, RefCell};
use std::time::Duration;

use nsh_core::notifications::{Notification, NotificationPermission};
use nsh_core::platform::Lifecycle;
use nsh_core::prelude::*;
use nsh_core::time::{Instant, now};

use crate::AppServices;
use crate::session::{FailureOrigin, Phase};

const ALERT_ID: &str = "xun-desktop.connection";
const COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alert {
    Kernel,
    StopUnconfirmed,
    Proxy,
}

impl Alert {
    fn for_kernel(phase: &Phase) -> Option<Self> {
        match phase {
            Phase::Failed(FailureOrigin::Runtime, _) => Some(Self::Kernel),
            Phase::StopUnconfirmed(_) => Some(Self::StopUnconfirmed),
            _ => None,
        }
    }

    fn notification(self) -> Notification {
        let (title, body) = match self {
            Self::Kernel => ("本地内核意外停止", "代理连接已中断，请检查内核状态。"),
            Self::StopUnconfirmed => ("内核停止未确认", "内核可能仍在运行，请打开应用重试停止。"),
            Self::Proxy => ("系统代理需要恢复", "请打开应用检查系统代理设置并重试还原。"),
        };
        Notification::new(ALERT_ID, title, body).silent(true)
    }
}

#[derive(Default)]
struct Policy {
    kernel_failed: bool,
    recovery: bool,
    last_kernel: Option<Instant>,
    last_proxy: Option<Instant>,
}

impl Policy {
    fn transition(
        &mut self,
        kernel: Option<Alert>,
        recovery: bool,
        eligible: bool,
        at: Instant,
    ) -> Option<Alert> {
        let new_failure = kernel.is_some() && !self.kernel_failed;
        let new_recovery = recovery && !self.recovery;
        self.kernel_failed = kernel.is_some();
        self.recovery = recovery;
        if !eligible {
            return None;
        }
        let (alert, last) = if new_recovery {
            (Alert::Proxy, &mut self.last_proxy)
        } else if new_failure && !recovery {
            (kernel?, &mut self.last_kernel)
        } else {
            return None;
        };
        if last.is_some_and(|time| at.duration_since(time) < COOLDOWN) {
            return None;
        }
        *last = Some(at);
        Some(alert)
    }
}

pub(crate) fn observe(services: &AppServices) {
    if !is_desktop() {
        return;
    }
    let services = services.clone();
    let pending = Cell::new(None::<(Alert, Spawned<()>)>);
    let policy = RefCell::new(Policy::default());
    effect(move || {
        let kernel = Alert::for_kernel(&services.session.phase());
        let recovery = services.proxy.needs_recovery();
        let eligible = services.data.settings().background_alerts
            && !services.nav.sharing()
            && !services.session.is_exiting()
            && lifecycle() != Lifecycle::Active;
        let next = policy
            .borrow_mut()
            .transition(kernel, recovery, eligible, now());
        if let Some((active, task)) = pending.take() {
            let current = match active {
                Alert::Kernel | Alert::StopUnconfirmed => kernel == Some(active) && !recovery,
                Alert::Proxy => recovery,
            };
            if eligible && current {
                pending.set(Some((active, task)));
            } else {
                task.cancel();
                close_notification(ALERT_ID);
            }
        }
        if let Some(alert) = next {
            pending.set(Some((alert, spawn(deliver(alert)))));
        }
    });
    spawn(async {
        loop {
            let id = next_notification_press().await;
            if id == ALERT_ID {
                crate::focus_main_window();
            }
        }
    });
}

async fn deliver(alert: Alert) {
    let permission = match notification_permission().await {
        NotificationPermission::Default => request_notification_permission().await,
        permission => permission,
    };
    if permission == NotificationPermission::Granted {
        show_notification(alert.notification()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_reclaim_is_not_an_exit_notification() {
        let mut policy = Policy::default();
        let kernel = Alert::for_kernel(&Phase::StopUnconfirmed("private error".into()));
        assert_eq!(
            policy.transition(kernel, false, true, now()),
            Some(Alert::StopUnconfirmed)
        );
        assert_eq!(Alert::for_kernel(&Phase::Stopping), None);
        assert_eq!(Alert::for_kernel(&Phase::Stopped), None);
    }

    #[test]
    fn foreground_failures_are_not_replayed_and_recovery_takes_priority() {
        let mut policy = Policy::default();
        let at = now();
        let kernel = Some(Alert::Kernel);
        assert_eq!(policy.transition(kernel, false, false, at), None);
        assert_eq!(policy.transition(kernel, false, true, at), None);
        policy.transition(None, false, true, at);
        assert_eq!(
            policy.transition(kernel, true, true, at),
            Some(Alert::Proxy)
        );
        assert_eq!(policy.transition(kernel, true, true, at), None);
        assert_eq!(policy.transition(kernel, false, true, at), None);
    }

    #[test]
    fn repeated_failures_are_rate_limited_independently() {
        let mut policy = Policy::default();
        let at = now();
        let kernel = Some(Alert::Kernel);
        assert_eq!(policy.transition(kernel, false, true, at), kernel);
        policy.transition(None, false, true, at);
        assert_eq!(policy.transition(kernel, false, true, at), None);
        assert_eq!(
            policy.transition(kernel, true, true, at),
            Some(Alert::Proxy)
        );
        policy.transition(None, false, true, at);
        assert_eq!(
            policy.transition(kernel, false, true, at + COOLDOWN),
            kernel
        );
    }
}
