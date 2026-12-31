use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::settings::AppearanceMode;

use crate::data::DataStore;
use crate::login_item::LoginItemService;
use crate::ui::{Toasts, Typography, preference_switch};

use super::shared::{setting_group, setting_row, setting_row_dynamic_hint};

pub fn general_section() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let login_item =
        use_context::<LoginItemService>().expect("LoginItemService context 由 App 提供");
    effect(move || login_item.refresh());

    super::shared::section_scroll(vec![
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
                            move || data.settings().auto_connect,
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
        .into_element(),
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
                setting_row("主题色", accent_choices(data.clone(), toasts.clone()), "")
                    .into_element(),
            ],
        )
        .into_element(),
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
        .into_element(),
        setting_group(
            "字体与排版",
            "",
            vec![super::fonts::choices(data, toasts).into_element()],
        )
        .into_element(),
    ])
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
    let for_set = (data, toasts);
    bool_pref_switch(
        "打开应用时启动内核",
        move || for_value.settings().auto_connect,
        move |enabled| {
            if let Err(message) = for_set.0.set_auto_connect(enabled) {
                for_set.1.failure("设置保存失败", message);
            }
        },
    )
}

fn background_alert_switch(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let read = data.clone();
    bool_pref_switch(
        "后台异常通知",
        move || read.settings().background_alerts,
        move |enabled| {
            if let Err(message) = data.set_background_alerts(enabled) {
                toasts.failure("设置保存失败", message);
            }
        },
    )
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn start_minimized_switch(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let for_value = data.clone();
    let for_set = (data, toasts);
    crate::ui::segmented_choice(
        "启动方式",
        [(false, "正常", "正常"), (true, "最小化", "最小化")],
        move || for_value.settings().start_minimized,
        || true,
        move |enabled| {
            if let Err(message) = for_set.0.set_start_minimized(enabled) {
                for_set.1.failure("设置保存失败", message);
            }
        },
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
        move || crate::can_hide_main_window() && read.settings().close_to_tray,
        crate::can_hide_main_window,
        move |enabled| {
            if let Err(message) = data.set_close_to_tray(enabled) {
                toasts.failure("设置保存失败", message);
            }
        },
    )
}

fn close_to_tray_hint(data: DataStore) -> AnyElement {
    dynamic(move || {
        let message = if !crate::can_hide_main_window() {
            "不支持托盘隐藏 · 关闭主窗口将退出应用"
        } else if data.settings().close_to_tray {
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
    let saved = computed(move || source.settings().appearance);
    let mut row = super::shared::choice_group();
    for (mode, label) in [
        (AppearanceMode::System, "跟随系统"),
        (AppearanceMode::Light, "浅色"),
        (AppearanceMode::Dark, "深色"),
    ] {
        let data = data.clone();
        let toasts = toasts.clone();
        row = row.child(super::shared::choice_cell(crate::ui::radio_chip(
            label,
            "外观模式",
            || true,
            move || saved.get() == mode,
            move || {
                if let Err(message) = data.set_appearance(mode) {
                    toasts.failure("外观模式保存失败", message);
                }
            },
        )));
    }
    row
}

fn accent_choices(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let mut row = super::shared::choice_group();
    for accent in crate::ui::accent::Accent::ALL {
        let data = data.clone();
        let toasts = toasts.clone();
        row = row.child(super::shared::choice_cell(crate::ui::accent_choice(
            accent,
            move || {
                if let Err(message) = data.set_accent(accent.id()) {
                    toasts.failure("设置保存失败", message);
                }
            },
        )));
    }
    row
}
