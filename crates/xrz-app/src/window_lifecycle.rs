use std::cell::Cell;

use nsh_core::element::desktop::WindowRef;
use nsh_core::platform::Os;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::exit::ExitFlow;
use crate::nav::Nav;
use crate::proxy::ProxyService;
use crate::session::KernelSession;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct TrayBinding(bool);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MainCloseDecision {
    Hide,
    Exit,
}

fn hide_capability(os: Option<Os>, tray_bound: bool) -> bool {
    tray_bound && matches!(os, Some(Os::Windows | Os::MacOs))
}

pub(crate) fn can_hide_main_window() -> bool {
    let bound = try_global::<TrayBinding>().is_some_and(|binding| binding.get().0);
    hide_capability(try_os(), bound)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn set_tray_bound(bound: bool) {
    if let Some(binding) = try_global::<TrayBinding>() {
        binding.set(TrayBinding(bound));
    }
}

fn main_close_decision(
    capability: bool,
    close_to_tray: bool,
    exit_active: bool,
) -> MainCloseDecision {
    if capability && close_to_tray && !exit_active {
        MainCloseDecision::Hide
    } else {
        MainCloseDecision::Exit
    }
}

fn hide_main_window(window: &WindowRef, nav: Option<Nav>) {
    window.hide();
    if let Some(nav) = nav
        && nav.settings_open().get_untracked()
    {
        nav.close_settings();
    }
}

pub(super) fn setup_lifecycle(
    session: &KernelSession,
    data: &DataStore,
    proxy: &ProxyService,
    exit: &ExitFlow,
) {
    let (session, data, proxy, exit) = (session.clone(), data.clone(), proxy.clone(), exit.clone());
    let nav = use_context::<Nav>();
    let done = Cell::new(false);
    effect(move || {
        if done.get() {
            return;
        }
        let Some(window) = crate::main_window_slot().get() else {
            return;
        };
        done.set(true);
        let close_window = window.clone();
        let (e, s, p, d) = (exit.clone(), session.clone(), proxy.clone(), data.clone());
        window.on_close_press(move |_reason| {
            let active = e.request_in_progress() || s.is_exiting();
            if main_close_decision(
                can_hide_main_window(),
                d.display_preferences().close_to_tray,
                active,
            ) == MainCloseDecision::Hide
            {
                hide_main_window(&close_window, nav);
            } else {
                crate::focus_main_window();
                e.begin(&s, &p, &d);
            }
        });
        let (e, s, p, d) = (exit.clone(), session.clone(), proxy.clone(), data.clone());
        nsh_core::element::desktop::on_quit_request(move || {
            crate::focus_main_window();
            e.begin(&s, &p, &d);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_requires_supported_os_and_effective_tray_binding() {
        assert!(hide_capability(Some(Os::Windows), true));
        assert!(hide_capability(Some(Os::MacOs), true));
        assert!(!hide_capability(Some(Os::Windows), false));
        assert!(!hide_capability(Some(Os::MacOs), false));
        for os in [Os::Linux, Os::Ios, Os::Android, Os::Web] {
            assert!(!hide_capability(Some(os), true));
        }
        assert!(!hide_capability(None, true));
    }

    #[test]
    fn close_hides_only_when_capable_preferred_and_exit_is_idle() {
        for (capability, close_to_tray, exit_active, expected) in [
            (false, false, false, MainCloseDecision::Exit),
            (false, false, true, MainCloseDecision::Exit),
            (false, true, false, MainCloseDecision::Exit),
            (false, true, true, MainCloseDecision::Exit),
            (true, false, false, MainCloseDecision::Exit),
            (true, false, true, MainCloseDecision::Exit),
            (true, true, false, MainCloseDecision::Hide),
            (true, true, true, MainCloseDecision::Exit),
        ] {
            assert_eq!(
                main_close_decision(capability, close_to_tray, exit_active),
                expected,
                "capability={capability} close_to_tray={close_to_tray} exit_active={exit_active}"
            );
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn capability_queries_and_tray_state_are_safe_without_engine() {
        assert!(!can_hide_main_window());
        set_tray_bound(true);
        assert!(!can_hide_main_window());
        set_tray_bound(false);
        assert!(!can_hide_main_window());
    }
}
