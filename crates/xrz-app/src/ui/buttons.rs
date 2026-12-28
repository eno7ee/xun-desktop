use nsh_base::{ButtonElement, button, theme};
use nsh_core::prelude::*;

use super::{
    Typography, accent, destructive_color, keyboard_focus, keyboard_focus_primary, motion,
    primary_hover_color, radius_control, surface,
};

#[derive(Clone, Copy)]
enum Variant {
    Default,
    Primary,
    Destructive,
}

fn action_button(
    label: impl IntoReactive<SharedString>,
    variant: Variant,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let enabled = computed(enabled);
    let base = button()
        .disabled(move || !enabled.get())
        .on_press(on_press)
        .px_3()
        .rounded(|| px(radius_control()))
        .transition()
        .duration(motion::feedback)
        .ease_out()
        .active(motion::press_action);
    let base = match variant {
        Variant::Primary => base
            .bg(accent::accent_primary)
            .hover(|s| s.bg(primary_hover_color))
            .focus_visible(keyboard_focus_primary)
            .disabled_style(|s| s.bg(|| theme().muted)),
        Variant::Default | Variant::Destructive => base
            .bg(surface::action_fill)
            .hover(|s| s.bg(surface::action_hover))
            .focus_visible(keyboard_focus)
            .disabled_style(|s| s.bg(surface::action_fill).opacity(0.5)),
    };
    base.child(text(label).ui_label().text_color(move || match variant {
        Variant::Primary if !enabled.get() => theme().muted_foreground,
        Variant::Primary => accent::accent_primary_foreground(),
        Variant::Default => theme().foreground,
        Variant::Destructive => destructive_color(),
    }))
}

pub(crate) fn small_action(on_press: impl Fn() + 'static) -> ButtonElement {
    button()
        .on_press(on_press)
        .px_2()
        .py_1()
        .rounded(|| px(super::radius_tile()))
        .bg(surface::action_fill)
        .hover(|s| s.bg(surface::action_hover))
        .focus_visible(keyboard_focus)
        .transition()
        .duration(motion::feedback)
        .active(motion::press_compact)
}

pub fn section_button(padding: impl Fn() -> f32 + 'static) -> nsh_base::ButtonElement {
    button()
        .self_stretch()
        .flex_row()
        .items_center()
        .gap_2()
        .mx(px(8.0))
        .px(px(8.0))
        .py(move || px(padding()))
        .rounded(move || px(radius_control()))
        .hover(|s| s.bg(move || theme().accent.opacity(0.6)))
        .active(|s| s.bg(move || theme().muted))
        .focus_visible(keyboard_focus)
        .transition_colors()
        .duration(motion::feedback)
}

pub fn primary_button(
    label: impl Into<String>,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    action_button(label.into(), Variant::Primary, enabled, on_press).py_2()
}

pub fn primary_button_dynamic<T: Into<SharedString> + 'static>(
    label: impl Fn() -> T + 'static,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    action_button(move || label().into(), Variant::Primary, enabled, on_press).py_2()
}

pub fn default_button(
    label: impl Into<String>,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    action_button(label.into(), Variant::Default, enabled, on_press).py_2()
}

pub fn default_button_dynamic(
    label: impl Fn() -> &'static str + 'static,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    action_button(
        move || label().to_owned(),
        Variant::Default,
        enabled,
        on_press,
    )
    .py_2()
}

pub fn destructive_button(
    label: impl Into<String>,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    action_button(label.into(), Variant::Destructive, enabled, on_press).py_2()
}

pub fn compact_button(
    label: impl IntoReactive<SharedString>,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    action_button(label, Variant::Default, enabled, on_press)
        .h_8()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1()
}

pub(crate) fn compact_icon_button(
    label: &'static str,
    icon: super::IconName,
    secondary: bool,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let action = if secondary {
        quiet_button(label, on_press)
    } else {
        compact_button(label, || true, on_press)
    };
    action
        .min_h(px(super::COMPACT_CONTROL_HEIGHT))
        .flex_row_reverse()
        .items_center()
        .gap_1()
        .accessibility_label(label)
        .child(super::icon_dynamic(icon, 16.0, || theme().muted_foreground))
}

pub(crate) fn disclosure_button(
    label: impl IntoReactive<SharedString>,
    expanded: Signal<bool>,
) -> ButtonElement {
    quiet_button(label, move || expanded.update(|value| *value = !*value))
        .expanded(move || Some(expanded.get()))
        .flex_row()
        .gap_2()
        .child(dynamic(move || {
            let glyph = if expanded.get() {
                super::IconName::ChevronUp
            } else {
                super::IconName::ChevronDown
            };
            super::icon_dynamic(glyph, 14.0, || theme().muted_foreground)
        }))
}

pub(crate) fn detail_button(
    expanded: Signal<bool>,
    show: &'static str,
    hide: &'static str,
) -> ButtonElement {
    let label = move || if expanded.get() { hide } else { show };
    small_action(move || expanded.update(|value| *value = !*value))
        .accessibility_label(move || Some(SharedString::from(label())))
        .expanded(move || Some(expanded.get()))
        .tooltip(nsh_base::tooltip().child(text(label).text_xs()))
        .min_h(px(28.0))
        .min_w(px(28.0))
        .justify_center()
        .child(super::icon_dynamic(
            super::IconName::Info,
            16.0,
            move || {
                if expanded.get() {
                    theme().foreground
                } else {
                    theme().muted_foreground
                }
            },
        ))
}

pub(crate) fn add_button(label: &'static str, on_press: impl Fn() + 'static) -> ButtonElement {
    compact_button(label, || true, on_press)
        .group_named(super::icons::ICON_GROUP)
        .flex_row_reverse()
        .child(super::icons::add_icon(accent::accent_primary))
}

pub(crate) fn quiet_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    button()
        .on_press(on_press)
        .px_2()
        .min_h(px(28.0))
        .items_center()
        .justify_center()
        .rounded(|| px(super::radius_tile()))
        .hover(|s| s.bg(|| theme().accent))
        .active(motion::press_compact)
        .focus_visible(keyboard_focus)
        .transition()
        .duration(motion::feedback)
        .child(
            text(label)
                .ui_hint()
                .font_weight(FontWeight(500))
                .text_color(|| theme().foreground),
        )
}

pub fn static_button(label: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    default_button(label, || true, on_press)
}
