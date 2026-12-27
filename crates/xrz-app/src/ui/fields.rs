use nsh_base::{input, theme};
use nsh_core::prelude::*;

use super::{
    IconName, Typography, icon_dynamic, keyboard_focus, mono_family, motion, radius_control,
    radius_tile,
};

fn field(value: Signal<String>, label: &'static str, on_change: impl Fn(&str) + 'static) -> Input {
    input()
        .label(label)
        .auto_correct(false)
        .value(move || value.get())
        .on_change(move |text: &str| on_change(text))
        .placeholder_color(|| color(theme().muted_foreground))
        .h_9()
        .px_3()
        .text_sm()
        .rounded(|| px(radius_control()))
        .border(super::stroke_width)
        .border_color(|| theme().input)
        .focus(|s| s.bg(|| theme().accent))
}

pub fn text_field(value: Signal<String>, placeholder: &'static str, label: &'static str) -> Input {
    field(value, label, move |text| value.set(text.to_owned()))
        .placeholder(placeholder)
        .flex_1()
}

pub(crate) fn tech_input(
    value: Signal<String>,
    label: &'static str,
    on_change: impl Fn(&str) + 'static,
) -> Input {
    field(value, label, on_change).font_family(mono_family)
}

pub(crate) fn clear_search(
    query: Signal<String>,
    focus: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    when(
        move || query.with(|text| !text.is_empty()),
        move || {
            nsh_base::button()
                .accessibility_label("清空搜索")
                .size(px(28.0))
                .flex_shrink_0()
                .rounded(|| px(radius_tile()))
                .items_center()
                .justify_center()
                .focus_visible(keyboard_focus)
                .hover(|s| s.bg(|| theme().accent))
                .active(motion::press_compact)
                .on_press(move || {
                    query.set(String::new());
                    focus();
                })
                .child(icon_dynamic(IconName::Clear, 16.0, || {
                    theme().muted_foreground
                }))
        },
    )
}

pub(crate) fn no_matching_nodes() -> impl IntoElement {
    view().px_3().py_2().child(
        text("没有匹配的节点")
            .ui_section()
            .text_color(|| theme().foreground),
    )
}
