use nsh_base::{button, checkbox, radio, theme};
use nsh_core::prelude::*;

use super::surface::ChoiceSurface;
use super::{
    IconName, Typography, accent, icon, icon_dynamic, motion, radius_control, radius_tile, surface,
};

pub fn segment_chip(
    label: &'static str,
    enabled: impl Fn() -> bool + 'static,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    segment_chip_inner(label, enabled, selected, on_press, ChipRole::Segment)
}

pub fn toggle_chip(
    label: &'static str,
    enabled: impl Fn() -> bool + 'static,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    segment_chip_inner(label, enabled, selected, on_press, ChipRole::Toggle)
}

pub(crate) fn section_tab<T: Copy + PartialEq + 'static>(
    group: &'static str,
    label: &'static str,
    active: Signal<T>,
    value: T,
) -> impl IntoElement {
    let selected = move || active.get() == value;
    radio()
        .accessibility_label(format!("{group}：{label}"))
        .checked(selected)
        .on_change(move |_: &bool| active.set(value))
        .min_h(px(super::COMPACT_CONTROL_HEIGHT))
        .px_2()
        .items_center()
        .justify_center()
        .rounded(move || px(radius_tile()))
        .choice_surface(selected)
        .child(surface::choice_label(label, selected))
}

pub(crate) fn accent_choice(
    value: accent::Accent,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    let selected = move || accent::current_accent() == value;
    let palette = value.palette();
    let fill = palette.color("primary");
    let ink = palette.color("primary-foreground");
    radio()
        .accessibility_label(format!("主题色：{}", value.label()))
        .checked(selected)
        .on_change(move |_: &bool| on_select())
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .min_h(px(super::COMPACT_CONTROL_HEIGHT))
        .justify_center()
        .rounded(|| px(radius_control()))
        .choice_surface(selected)
        .active(motion::press_action)
        .child(
            view()
                .size(px(20.0))
                .rounded_full()
                .bg(fill)
                .items_center()
                .justify_center()
                .child(when(selected, move || icon(IconName::Check, 14.0, ink))),
        )
        .child(
            text(value.label())
                .ui_label()
                .text_color(|| theme().foreground),
        )
}

pub(crate) fn segmented_choice<T: Copy + PartialEq + 'static, const N: usize>(
    group: &'static str,
    options: [(T, &'static str, &'static str); N],
    value: impl Fn() -> T + 'static,
    enabled: impl Fn() -> bool + 'static,
    select: impl Fn(T) + Clone + 'static,
) -> impl IntoElement {
    let current = computed(value);
    let enabled = computed(enabled);
    nsh_base::radio_group()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(|| px(radius_control()))
        .bg(|| theme().muted)
        .children(options.map(|(item, label, description)| {
            let selected = move || current.get() == item;
            let select = select.clone();
            radio()
                .accessibility_label(format!("{group}：{description}"))
                .checked(selected)
                .disabled(move || !enabled.get())
                .disabled_style(|s| s.opacity(0.65))
                .on_change(move |_: &bool| select(item))
                .min_w(px(48.0))
                .min_h(px(30.0))
                .px_2()
                .py_1()
                .items_center()
                .justify_center()
                .rounded(|| px(radius_tile()))
                .choice_surface(selected)
                .active(motion::press_compact)
                .child(surface::choice_label(label, selected))
        }))
}

pub fn radio_chip(
    label: &'static str,
    group_label: &'static str,
    enabled: impl Fn() -> bool + 'static,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    segment_chip_inner(
        label,
        enabled,
        selected,
        on_press,
        ChipRole::Radio(group_label),
    )
}

enum ChipRole {
    Segment,
    Toggle,
    Radio(&'static str),
}

fn segment_chip_inner(
    label: &'static str,
    enabled: impl Fn() -> bool + 'static,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
    role: ChipRole,
) -> impl IntoElement {
    let current = computed(selected);
    let selected = move || current.get();
    macro_rules! styled_chip {
        ($control:expr) => {
            $control
                .disabled(move || !enabled())
                .disabled_style(|s| s.opacity(0.5))
                .px_2()
                .min_h(px(super::COMPACT_CONTROL_HEIGHT))
                .items_center()
                .justify_center()
                .rounded(move || px(radius_tile()))
                .choice_surface(selected)
                .active(motion::press_action)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(view().w(px(12.0)).child(when(selected, move || {
                            icon_dynamic(IconName::Check, 12.0, accent::accent_primary)
                                .into_element()
                        })))
                        .child(
                            text(label)
                                .ui_hint()
                                .text_color(move || surface::selection_ink(selected())),
                        )
                        .child(view().w(px(12.0))),
                )
                .into_element()
        };
    }
    match role {
        ChipRole::Radio(group_label) => styled_chip!(
            radio()
                .accessibility_label(format!("{group_label}：{label}"))
                .checked(selected)
                .on_change(move |_: &bool| on_press())
        ),
        ChipRole::Toggle => styled_chip!(
            checkbox()
                .checked(selected)
                .on_change(move |_: &bool| on_press())
        ),
        ChipRole::Segment => styled_chip!(button().selected(selected).on_press(on_press)),
    }
}
