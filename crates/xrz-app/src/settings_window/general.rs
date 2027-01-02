use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::settings::AppearanceMode;

use crate::data::{DataStore, Preference};
use crate::login_item::LoginItemService;
use crate::ui::{Toasts, Typography, preference_switch};

use super::shared::{setting_group, setting_row, setting_row_dynamic_hint};

pub fn general_section() -> impl IntoElement {
    super::shared::section_scroll(vec![
        startup().into_element(),
        appearance().into_element(),
        notifications().into_element(),
        fonts().into_element(),
    ])
}

pub(super) fn startup() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let login_item =
        use_context::<LoginItemService>().expect("LoginItemService context 由 App 提供");
    effect(move || login_item.refresh());

    setting_group(
        "启动与窗口",
        "",
        vec![
            setting_row_dynamic_hint(
                "打开应用时启动内核",
                auto_connect_switch(data.clone(), toasts.clone()),
                {
                    let data = data.clone();
                    when(
                        move || data.display_preferences().auto_connect,
                        || {
                            text("使用上次节点 · 系统代理单独开启")
                                .ui_hint()
                                .text_color(|| theme().muted_foreground)
                        },
                    )
                    .into_element()
                },
            )
            .min_h(|| px((20.0 + 18.0) * font_scale() + 4.0))
            .content_center()
            .into_element(),
            crate::ui::hairline().into_element(),
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            setting_row(
                "启动方式",
                start_minimized_switch(data.clone(), toasts.clone()),
                "",
            )
            .into_element(),
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            crate::ui::hairline().into_element(),
            setting_row_dynamic_hint(
                "关闭主窗口",
                close_to_tray_switch(data.clone(), toasts.clone()),
                close_to_tray_hint(data.clone()),
            )
            .into_element(),
            crate::ui::hairline().into_element(),
            setting_row_dynamic_hint(
                "登录时启动",
                login_at_startup_switch(login_item, toasts.clone()),
                login_at_startup_hint(login_item),
            )
            .into_element(),
        ],
    )
}

pub(super) fn appearance() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let toasts = use_context::<Toasts>().expect("Toasts");
    setting_group(
        "外观",
        "",
        vec![
            setting_row(
                "外观模式",
                appearance_choices(data.clone(), toasts.clone()),
                "",
            )
            .into_element(),
            crate::ui::hairline().into_element(),
            setting_row("主题色", accent_choices(data.clone(), toasts.clone()), "").into_element(),
        ],
    )
}

pub(super) fn notifications() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let toasts = use_context::<Toasts>().expect("Toasts");
    setting_group(
        "通知",
        "",
        vec![
            setting_row(
                "后台异常通知",
                background_alert_switch(data.clone(), toasts.clone()),
                "",
            )
            .into_element(),
        ],
    )
}

pub(super) fn fonts() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let toasts = use_context::<Toasts>().expect("Toasts");
    setting_group(
        "字体与排版",
        "",
        vec![super::fonts::choices(data, toasts).into_element()],
    )
}

fn bool_pref_switch(
    label: &'static str,
    checked: impl Fn() -> bool + 'static,
    set: impl Fn(bool) + 'static,
) -> impl IntoElement {
    preference_switch(label, checked, || true, set)
}

fn auto_connect_switch(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let for_value = data.clone();
    bool_pref_switch(
        "打开应用时启动内核",
        move || for_value.display_preferences().auto_connect,
        move |enabled| data.request_preference(Preference::AutoConnect(enabled), &toasts),
    )
}

fn background_alert_switch(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let read = data.clone();
    bool_pref_switch(
        "后台异常通知",
        move || read.display_preferences().background_alerts,
        move |enabled| data.request_preference(Preference::BackgroundAlerts(enabled), &toasts),
    )
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn start_minimized_switch(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let for_value = data.clone();
    crate::ui::segmented_choice(
        "启动方式",
        [(false, "正常", "正常"), (true, "最小化", "最小化")],
        move || for_value.display_preferences().start_minimized,
        || true,
        move |enabled| data.request_preference(Preference::StartMinimized(enabled), &toasts),
    )
}

fn close_to_tray_switch(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let read = data.clone();
    crate::ui::segmented_choice(
        "关闭主窗口",
        [
            (false, "退出应用", "退出应用"),
            (true, "隐藏到托盘", "隐藏到托盘"),
        ],
        move || crate::can_hide_main_window() && read.display_preferences().close_to_tray,
        crate::can_hide_main_window,
        move |enabled| data.request_preference(Preference::CloseToTray(enabled), &toasts),
    )
}

fn close_to_tray_hint(data: DataStore) -> AnyElement {
    dynamic(move || {
        let message = if !crate::can_hide_main_window() {
            "不支持托盘隐藏 · 关闭主窗口将退出应用"
        } else if data.display_preferences().close_to_tray {
            "从托盘恢复"
        } else {
            return view().hidden().into_element();
        };
        text(message)
            .ui_hint()
            .text_color(move || theme().muted_foreground)
            .into_element()
    })
    .into_element()
}

fn login_at_startup_switch(login_item: LoginItemService, toasts: Toasts) -> impl IntoElement {
    preference_switch(
        "登录时启动",
        move || login_item.state().checked,
        move || login_item.state().enabled(),
        move |enabled| login_item.toggle(enabled, &toasts),
    )
}

fn login_at_startup_hint(login_item: LoginItemService) -> AnyElement {
    dynamic(move || {
        let Some((hint, prominent)) = login_item.state().hint() else {
            return view().hidden().into_element();
        };
        text(hint)
            .ui_hint()
            .text_color(move || {
                if prominent {
                    theme().foreground
                } else {
                    theme().muted_foreground
                }
            })
            .into_element()
    })
    .into_element()
}

fn appearance_choices(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let source = data.clone();
    let saved = computed(move || source.display_preferences().appearance);
    super::shared::choice_group(
        "外观模式",
        [
            (AppearanceMode::System, "跟随系统"),
            (AppearanceMode::Light, "浅色"),
            (AppearanceMode::Dark, "深色"),
        ],
        move || saved.get(),
        move |mode| data.request_preference(Preference::Appearance(mode), &toasts),
    )
}

fn accent_choices(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let choices = crate::ui::accent::Accent::ALL;
    crate::ui::radio_group(
        "主题色",
        choices,
        computed(crate::ui::accent::current_accent),
        || true,
        move |accent| data.request_preference(Preference::Accent(accent.id().into()), &toasts),
    )
    .flex_wrap()
    .w(px(super::shared::CHOICE_WIDTH))
    .max_w(relative(1.0))
    .justify_between()
    .children(
        choices.into_iter().enumerate().map(|(index, accent)| {
            super::shared::choice_cell(crate::ui::accent_choice(index, accent))
        }),
    )
}
