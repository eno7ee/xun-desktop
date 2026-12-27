use nsh_base::menu;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::nav::Nav;
use crate::ui::{
    IconName, Toasts, menu_action as item, menu_action_choice, menu_popup, menu_separator,
    menu_trigger,
};
use xrz_model::ConsoleView;

pub fn more_menu(data: DataStore, nav: Nav) -> impl IntoElement {
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let trigger = menu_trigger(IconName::Ellipsis)
        .test_id("console-menu")
        .label("更多操作");
    #[cfg(not(target_arch = "wasm32"))]
    let updater = use_context::<crate::updater::Updater>().expect("Updater context 由 App 提供");
    #[cfg(not(target_arch = "wasm32"))]
    let available = {
        let updater = updater.clone();
        computed(move || {
            matches!(
                updater.phase(),
                crate::updater::UpdatePhase::Available { .. }
            )
        })
    };
    #[cfg(not(target_arch = "wasm32"))]
    let trigger = trigger
        .optional_accessibility_description(move || {
            available.get().then(|| "有可用内核更新".into())
        })
        .child(when(move || available.get(), crate::ui::notice_dot));
    let mut m = menu_popup(menu().offset(px(4.0)).align(Align::End), Some(200.0)).trigger(trigger);

    let settings_nav = nav;
    m = m.child(item(IconName::Settings, "设置…").on_select(move || settings_nav.open_settings()));
    m = m.child(menu_separator());
    for view_mode in [ConsoleView::Default, ConsoleView::Advanced] {
        let data = data.clone();
        let toasts = toasts.clone();
        let current = data.clone();
        m = m.child(
            menu_action_choice(
                match view_mode {
                    ConsoleView::Default => IconName::Overview,
                    ConsoleView::Advanced => IconName::Panels,
                },
                view_mode.label(),
                move || current.console_view() == view_mode,
            )
            .on_select(move || data.request_console_view(view_mode, &toasts)),
        );
    }
    m = m.child(menu_separator());
    m = m.child(
        item(
            IconName::Privacy,
            if nav.settings_open().get() {
                "关闭设置后可开启隐私显示"
            } else {
                "隐私显示"
            },
        )
        .test_id("share-view")
        .disabled(move || nav.settings_open().get())
        .on_select(move || nav.set_sharing(true)),
    );
    let records = toasts.clone();
    let records_visible = toasts;
    m = m.child(when(
        move || records_visible.has_records(),
        move || {
            let records = records.clone();
            item(IconName::ErrorRecord, "错误记录…")
                .test_id("console-error-records")
                .on_select(move || records.open_records())
        },
    ));
    #[cfg(not(target_arch = "wasm32"))]
    {
        let check_data = data.clone();
        let session = use_context::<crate::session::KernelSession>().expect("KernelSession");
        let can_view = {
            let session = session.clone();
            let flow = use_context::<crate::switch::SwitchFlow>().expect("SwitchFlow");
            move || available.get() && !flow.configuration_busy(&session) && !nav.sharing()
        };
        m = m.child(when(
            move || available.get(),
            move || {
                let enabled = can_view.clone();
                let pressed = can_view.clone();
                item(IconName::Kernel, "查看内核更新…")
                    .disabled(move || !enabled())
                    .on_select(move || {
                        if pressed() {
                            nav.open_settings_at(crate::nav::SettingsSection::Kernel);
                        }
                    })
            },
        ));
        let eligibility = updater.clone();
        let exit_state = session.clone();
        m = m.child(
            item(IconName::Refresh, "检查内核更新")
                .disabled(move || exit_state.is_exiting() || !eligibility.can_check())
                .on_select(move || updater.check(&check_data)),
        );
        let exit = use_context::<crate::exit::ExitFlow>().expect("ExitFlow context 由 App 提供");
        let proxy = use_context::<crate::proxy::ProxyService>().expect("ProxyService");
        m = m.child(menu_separator());
        m = m.child(crate::ui::menu_text("退出应用").on_select(move || {
            crate::focus_main_window();
            exit.begin(&session, &proxy, &data);
        }));
    }
    m
}
