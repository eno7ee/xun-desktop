pub mod accent;
mod buttons;
mod choices;
pub(crate) use choices::{accent_choice, section_tab, segmented_choice};
pub use choices::{radio_chip, segment_chip, toggle_chip};
pub(crate) mod dot_matrix;
mod error_records;
mod export;
mod fields;
pub(crate) mod fonts;
pub mod icons;
pub mod latency;
pub(crate) mod motion;
pub mod node_row;
pub mod sparkline;
pub(crate) mod surface;
pub mod toast;
mod typography;

#[cfg(test)]
mod theme_contrast;

pub(crate) use buttons::{
    add_button, compact_icon_button, detail_button, disclosure_button, quiet_button, small_action,
};
pub use buttons::{
    compact_button, default_button, default_button_dynamic, destructive_button, primary_button,
    primary_button_dynamic, section_button, static_button,
};
pub(crate) use export::save_private;
pub use fields::text_field;
pub(crate) use fields::{category_picker, clear_search, no_matching_nodes, tech_input};
pub use icons::{IconName, icon, icon_dynamic};
pub use latency::{LatencyCell, latency_column};
pub use sparkline::{RateHistory, RateSample};
pub use toast::{Toasts, copy_with_toast};

use nsh_base::{MenuElement, button, dialog, switch, theme};
use nsh_core::canvas::{Drawing, LineCap, LineJoin};
use nsh_core::element::StyleRefinement;
use nsh_core::prelude::*;
use xrz_model::{Node, Security};

pub use fonts::mono_family;
pub use motion::{MOTION_BASE, MOTION_FAST, SWITCH_PRESS_SCALE, motion_ms};
pub use typography::TYPE_MICRO;
pub(crate) use typography::Typography;
pub(crate) use typography::download_bytes;

pub(crate) fn compact_height() -> bool {
    window().height.0 < 660.0
}

pub fn apply_scrollbar_theme() {
    use nsh_base::{
        ScrollbarEntrance, ScrollbarLook, ScrollbarMode, ScrollbarMotion, ScrollbarTheme,
        set_scrollbar_theme,
    };
    let mut motion = ScrollbarMotion::default();
    motion.idle = 1200.0;
    motion.enter = f64::from(motion::feedback());
    motion.exit = f64::from(motion::settle());
    motion.entrance = ScrollbarEntrance::Fade;
    motion.thumb_hover_entrance = ScrollbarEntrance::Fade;

    let mut vertical = ScrollbarLook::default();
    vertical.class = Some("absolute inset-y-0 right-0 w-3 p-1".into());
    vertical.thumb_class =
        Some("w-full rounded-full bg-foreground/30 group-hover:bg-foreground/50".into());

    let mut horizontal = ScrollbarLook::default();
    horizontal.class = Some("absolute inset-x-0 bottom-0 h-3 p-1".into());
    horizontal.thumb_class =
        Some("h-full rounded-full bg-foreground/30 group-hover:bg-foreground/50".into());

    let mut theme = ScrollbarTheme::default();
    theme.mode = ScrollbarMode::Scrolling;
    theme.motion = motion;
    theme.min_thumb_length = px(48.0);
    theme.vertical = Some(vertical);
    theme.horizontal = Some(horizontal);
    set_scrollbar_theme(Some(theme));
}

pub fn download_progress(value: impl Fn() -> f32 + 'static) -> impl IntoElement {
    let percentage = computed(value);
    nsh_base::progress()
        .accessibility_label(Some("内核下载进度".into()))
        .value(move || percentage.get())
        .child(dot_matrix::ruler(
            16,
            5.0,
            move || percentage.get() / 100.0,
            accent::accent_primary,
        ))
}

pub fn radius_card() -> f32 {
    theme().number("radius-card").unwrap_or(14.0)
}

pub fn radius_control() -> f32 {
    theme().number("radius").unwrap_or(8.0)
}

pub fn radius_tile() -> f32 {
    theme().number("radius-tile").unwrap_or(6.0)
}

pub(crate) const WORKSPACE_INSET: f32 = 24.0;

pub const LIST_INSET: f32 = 8.0;

pub(crate) const COMPACT_CONTROL_HEIGHT: f32 = 32.0;
pub const CONTENT_INSET: f32 = 16.0;

pub fn radius_row() -> f32 {
    (radius_card() - LIST_INSET).max(radius_tile())
}

pub(crate) fn hover_tooltip(content: impl Fn() -> String + 'static) -> nsh_base::TooltipElement {
    nsh_base::tooltip()
        .placement(Placement::Bottom)
        .offset(px(10.0))
        .margin(px(8.0))
        .child(
            view()
                .max_w(px(280.0))
                .px_2()
                .py_1()
                .rounded(|| px(radius_tile()))
                .bg(|| theme().foreground)
                .whitespace_normal()
                .child(
                    text(content)
                        .text_xs()
                        .whitespace_normal()
                        .text_color(|| theme().background),
                ),
        )
}

pub(crate) fn reading_tooltip(description: String) -> nsh_base::TooltipElement {
    hover_tooltip(move || description.clone())
}

pub fn focus_fill() -> AdaptiveColor {
    theme().color("focus-fill").unwrap_or(theme().accent)
}

pub fn primary_focus() -> AdaptiveColor {
    theme()
        .color("primary-focus")
        .unwrap_or(primary_hover_color())
}

pub fn keyboard_focus(s: StyleRefinement) -> StyleRefinement {
    s.bg(focus_fill)
}

pub fn keyboard_focus_primary(s: StyleRefinement) -> StyleRefinement {
    s.bg(primary_focus)
}

pub const SWITCH_GROUP: &str = "nsh-switch";

pub(crate) fn stroke_width() -> Points {
    round_to_nearest_pixel(px(1.0))
}

pub fn divider_color() -> AdaptiveColor {
    theme().border.opacity(0.5)
}

pub fn switch_track_color() -> AdaptiveColor {
    theme().color("switch-track").unwrap_or(theme().muted)
}

pub fn switch_track_hover_color() -> AdaptiveColor {
    theme().color("switch-track-hover").unwrap_or(theme().input)
}

pub fn switch_track_focus_color() -> AdaptiveColor {
    theme()
        .color("switch-track-focus")
        .unwrap_or_else(switch_track_hover_color)
}

pub fn switch_thumb_color() -> AdaptiveColor {
    theme().color("switch-thumb").unwrap_or(theme().background)
}

pub fn switch_thumb_unavailable_color() -> AdaptiveColor {
    theme().muted_foreground.opacity(0.35)
}

pub fn success_color() -> AdaptiveColor {
    theme()
        .color("success")
        .unwrap_or(AdaptiveColor::TRANSPARENT)
}

pub fn warning_color() -> AdaptiveColor {
    theme()
        .color("warning")
        .unwrap_or(AdaptiveColor::TRANSPARENT)
}

pub fn destructive_color() -> AdaptiveColor {
    theme().destructive
}

pub fn primary_hover_color() -> AdaptiveColor {
    accent::accent_primary_hover()
}

pub fn status_label(
    label: &'static str,
    tint: impl Fn() -> AdaptiveColor + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(view().size(px(6.0)).rounded_full().bg(tint))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

pub fn preference_switch(
    label: &'static str,
    checked: impl Fn() -> bool + 'static,
    enabled: impl Fn() -> bool + 'static,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    preference_switch_dynamic(move || label.to_owned(), checked, enabled, on_change)
}

pub fn preference_switch_dynamic(
    label: impl Fn() -> String + 'static,
    checked: impl Fn() -> bool + 'static,
    enabled: impl Fn() -> bool + 'static,
    on_change: impl Fn(bool) + 'static,
) -> nsh_base::SwitchElement {
    let checked = std::rc::Rc::new(checked);
    let enabled = std::rc::Rc::new(enabled);
    let for_state = checked.clone();
    let for_track = checked.clone();
    let for_hover = checked.clone();
    let for_track_focus = checked.clone();
    let for_thumb_bg = checked.clone();
    let for_thumb_x = checked;
    let for_disabled = enabled.clone();
    let for_track_enabled = enabled.clone();
    let for_thumb_enabled = enabled;
    switch()
        .checked(move || for_state())
        .disabled(move || !for_disabled())
        .transition_transform()
        .duration(motion::feedback)
        .active(motion::press_compact)
        .accessibility_label(move || Some(label().into()))
        .on_change(move |next: &bool| on_change(*next))
        .track_style(|s| {
            s.w(px(44.0))
                .p(px(2.0))
                .rounded_full()
                .bg(move || {
                    if for_track() {
                        accent::accent_primary()
                    } else {
                        switch_track_color()
                    }
                })
                .group_hover_named(SWITCH_GROUP, |s| {
                    s.bg(move || {
                        if for_hover() {
                            accent::accent_primary_hover()
                        } else {
                            switch_track_hover_color()
                        }
                    })
                })
                .group_focus_visible_named(SWITCH_GROUP, move |s| {
                    s.bg(move || {
                        if !for_track_enabled() {
                            if for_track_focus() {
                                accent::accent_primary()
                            } else {
                                switch_track_color()
                            }
                        } else if for_track_focus() {
                            primary_focus()
                        } else {
                            switch_track_focus_color()
                        }
                    })
                })
                .transition_colors()
                .duration(motion::settle)
        })
        .thumb_style(|s| {
            s.size(px(20.0))
                .rounded_full()
                .bg(move || {
                    if !for_thumb_enabled() {
                        switch_thumb_unavailable_color()
                    } else if for_thumb_bg() {
                        accent::accent_primary_foreground()
                    } else {
                        switch_thumb_color()
                    }
                })
                .translate_x(move || if for_thumb_x() { px(20.0) } else { px(0.0) })
                .transition_transform()
                .duration(motion::settle)
        })
}

pub fn semantic_chip(
    label: impl Fn() -> String + 'static,
    tint: impl Fn() -> AdaptiveColor + 'static,
) -> impl IntoElement {
    text(label)
        .text_xs()
        .px_2()
        .py_1()
        .rounded(move || px(radius_tile()))
        .bg(move || theme().muted)
        .text_color(tint)
}

pub fn icon_button(glyph: IconName) -> View {
    let icon = match glyph {
        IconName::Plus => icons::add_icon(|| theme().muted_foreground),
        _ => icon_dynamic(glyph, 16.0, || theme().muted_foreground),
    };
    icon_trigger().child(icon)
}

pub(crate) fn search_button(open: impl Fn() -> bool + Copy + 'static) -> View {
    icon_trigger().child(icons::search_indicator(open))
}

fn icon_trigger() -> View {
    view()
        .group_named(icons::ICON_GROUP)
        .w(px(28.0))
        .h(px(28.0))
        .px_0()
        .py_0()
        .flex_row()
        .items_center()
        .justify_center()
        .rounded(move || px(radius_tile()))
        .focus_visible(keyboard_focus)
        .hover(|s| s.bg(move || theme().accent))
        .active(motion::press_compact)
        .transition()
        .duration(motion::feedback)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn notice_dot() -> impl IntoElement {
    let halo = view()
        .absolute()
        .size(px(16.0))
        .rounded_full()
        .bg(|| accent::accent_primary().opacity(0.18));
    let halo = if reduce_motion() {
        halo
    } else {
        halo.bind_motion(&motion().entering(motion::notice_entry()))
    };
    view()
        .absolute()
        .top(px(-1.0))
        .right(px(-1.0))
        .size(px(16.0))
        .items_center()
        .justify_center()
        .child(halo)
        .child(
            view()
                .size(px(6.0))
                .rounded_full()
                .bg(accent::accent_primary),
        )
}

pub(crate) fn menu_trigger(glyph: IconName) -> View {
    view()
        .w(px(32.0))
        .h(px(32.0))
        .flex_row()
        .items_center()
        .justify_center()
        .rounded(move || px(radius_control()))
        .relative()
        .bg(surface::action_fill)
        .focus_visible(keyboard_focus)
        .hover(|s| s.bg(surface::action_hover))
        .transition()
        .duration(motion::feedback)
        .active(motion::press_compact)
        .child(icon_dynamic(glyph, 16.0, || theme().foreground))
}

pub(crate) fn brand_mark(size: f32) -> impl IntoElement {
    let mark = icon_dynamic(IconName::Brand, size, accent::accent_primary);
    if reduce_motion() {
        mark
    } else {
        mark.bind_motion(&motion().entering(motion::brand_entry()))
    }
}

pub(crate) fn settings_select(
    label: &'static str,
    id: &'static str,
    options: &'static [&'static str],
    value: Signal<&'static str>,
    error: Memo<Option<String>>,
) -> impl IntoElement {
    use nsh_base::{SelectEntry, SelectItem, select};

    select()
        .w_full()
        .items(
            options
                .iter()
                .map(|&item| SelectItem::new(item, item))
                .collect::<Vec<_>>(),
        )
        .value(move || nsh_base::SelectValue::from(value.get()))
        .on_change(move |choice: &Option<SharedString>| {
            if let Some(choice) = choice
                && let Some(&item) = options.iter().find(|&&item| item == choice.as_ref())
            {
                value.set(item);
            }
        })
        .accessibility_label(label)
        .cover(false)
        .offset(px(4.0))
        .trigger(
            view()
                .test_id(id)
                .w_full()
                .h_8()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .rounded(move || px(radius_tile()))
                .focus_visible(keyboard_focus)
                .hover(|s| s.bg(move || theme().accent))
                .optional_accessibility_description(move || error.get().map(Into::into))
                .accessibility_state(move || nsh_core::AccessibilityState {
                    invalid: error.get().is_some(),
                    ..Default::default()
                })
                .child(
                    text(label)
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(move || value.get())
                        .ui_data()
                        .truncate()
                        .min_w_0()
                        .flex_1()
                        .text_color(|| theme().foreground),
                )
                .child(icon_dynamic(IconName::ChevronDown, 14.0, || {
                    theme().muted_foreground
                })),
        )
        .popup_style(|s| {
            s.p_1()
                .rounded(move || theme().radius)
                .border(stroke_width)
                .border_color(|| theme().border)
                .bg(|| theme().popover)
                .shadow_md()
        })
        .item_class("rounded-sm focus:bg-focus-fill")
        .render_item(move |entry: &SelectEntry| {
            let item = entry.value.clone();
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .child(view().w_4().flex_shrink_0().child(when(
                    move || item.as_ref() == value.get(),
                    || icon_dynamic(IconName::Check, 14.0, accent::accent_primary),
                )))
                .child(
                    text(entry.title.clone())
                        .text_sm()
                        .text_color(|| theme().popover_foreground),
                )
        })
}

pub(crate) fn metadata_chip(label: &'static str, value: &str) -> View {
    view()
        .flex_row()
        .items_center()
        .max_w(relative(1.0))
        .gap_1()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(|| px(radius_tile()))
        .bg(|| theme().foreground.opacity(0.06))
        .child(
            text(label)
                .ui_hint()
                .flex_shrink_0()
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(value.to_owned())
                .ui_hint()
                .flex_shrink(1.0)
                .min_w_0()
                .truncate()
                .text_color(|| theme().foreground),
        )
}

pub fn tint_chip(
    label: impl Fn() -> &'static str + 'static,
    tint: impl Fn() -> AdaptiveColor + Clone + 'static,
) -> impl IntoElement {
    tint_chip_pad(label, tint, Points(4.0))
}

pub fn tint_chip_compact(
    label: impl Fn() -> &'static str + 'static,
    tint: impl Fn() -> AdaptiveColor + Clone + 'static,
) -> impl IntoElement {
    tint_chip_pad(label, tint, Points(2.0))
}

fn tint_chip_pad(
    label: impl Fn() -> &'static str + 'static,
    tint: impl Fn() -> AdaptiveColor + Clone + 'static,
    pad_y: Points,
) -> impl IntoElement {
    let tint_bg = tint.clone();
    let tint_text = tint;
    view()
        .flex_shrink_0()
        .px_2()
        .py(pad_y)
        .rounded(move || px(radius_tile()))
        .bg(move || tint_bg().opacity(0.12))
        .child(text(label).text_xs().text_color(tint_text))
}

pub(crate) fn list_row(
    selected: impl Fn() -> bool + 'static,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
    description: impl Fn() -> Option<String> + 'static,
    content: impl IntoElement,
) -> View {
    let selected = std::rc::Rc::new(selected);
    let selected_focus = selected.clone();
    let selected_hover = selected;
    view()
        .group()
        .role(AccessibilityRole::Button)
        .disabled(move || !enabled())
        .on_press(on_press)
        .optional_accessibility_description(move || description().map(Into::into))
        .w_full()
        .min_h(px(44.0))
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(move || px(radius_row()))
        .focus_visible(move |s| s.bg(move || surface::selection_focus(selected_focus())))
        .hover(move |s| s.bg(move || surface::selection_hover(selected_hover())))
        .active(|s| s.bg(move || theme().muted))
        .transition_colors()
        .duration(motion::feedback)
        .child(content)
}

pub fn menu_popup(m: MenuElement, min_w: Option<f32>) -> MenuElement {
    menu_popup_styled(m, move |s| match min_w {
        Some(min_w) => s.min_w(px(min_w)),
        None => s,
    })
}

pub fn menu_popup_matched(m: MenuElement, width: impl Fn() -> f32 + 'static) -> MenuElement {
    menu_popup_styled(m, move |s| {
        let w = px(width());
        s.min_w(w).max_w(w)
    })
}

fn menu_popup_styled(
    m: MenuElement,
    apply_width: impl Fn(StyleRefinement) -> StyleRefinement + 'static,
) -> MenuElement {
    m.popup_style(move |s| {
        apply_width(s)
            .p(px(6.0))
            .rounded(move || px(radius_card()))
            .bg(move || theme().popover)
            .border(stroke_width)
            .border_color(move || theme().border)
            .shadow_md()
            .transition_opacity()
            .ease_out()
            .duration(motion::settle)
    })
    .popup_starting_class("opacity-0")
    .popup_ending_class("opacity-0")
    .popup_ending_style(|s| s.duration(motion::feedback))
}

pub fn app_dialog(
    open: Signal<bool>,
    content: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    app_dialog_named(open, || "对话框".to_owned(), content)
}

pub fn app_dialog_named(
    open: Signal<bool>,
    label: impl Fn() -> String + Clone + 'static,
    content: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    app_dialog_named_on_cancel(open, label, move || open.set(false), content)
}

pub fn app_dialog_on_cancel(
    open: Signal<bool>,
    on_cancel: impl Fn() + 'static,
    content: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    app_dialog_named_on_cancel(open, || "对话框".to_owned(), on_cancel, content)
}

fn app_dialog_named_on_cancel(
    open: Signal<bool>,
    label: impl Fn() -> String + Clone + 'static,
    on_cancel: impl Fn() + 'static,
    content: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let label = std::rc::Rc::new(label);
    let on_cancel: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(on_cancel);
    when(
        move || open.get(),
        move || {
            let on_cancel = std::rc::Rc::clone(&on_cancel);
            let label = std::rc::Rc::clone(&label);
            dialog()
                .label(move || SharedString::from(label()))
                .animation(motion::dialog_animation)
                .close_on_escape(true)
                .on_cancel(move || on_cancel())
                .flex_1()
                .bg(|| {
                    theme()
                        .color("overlay-scrim")
                        .unwrap_or(theme().foreground.opacity(0.45))
                })
                .child(content())
        },
    )
}

pub fn hairline() -> impl IntoElement {
    view().w_full().h(stroke_width).bg(divider_color)
}

pub fn divider() -> impl IntoElement {
    view()
        .self_stretch()
        .h(stroke_width)
        .mx(move || px(CONTENT_INSET))
        .bg(divider_color)
}

pub(crate) fn menu_text(label: &'static str) -> nsh_base::MenuItemElement {
    menu_item_surface(nsh_base::menu_item())
        .child(text(label).text_sm().text_color(move || theme().foreground))
}

pub(crate) fn menu_separator() -> nsh_base::MenuSeparatorElement {
    nsh_base::menu_separator()
        .h(stroke_width)
        .my_1()
        .bg(move || theme().border)
}

pub(crate) fn menu_action(name: IconName, label: &'static str) -> nsh_base::MenuItemElement {
    menu_item_surface(nsh_base::menu_item())
        .flex_row()
        .items_center()
        .gap_2()
        .child(icon_dynamic(name, 16.0, || theme().muted_foreground).flex_shrink_0())
        .child(
            text(label)
                .flex_1()
                .text_sm()
                .text_color(|| theme().foreground),
        )
}

pub(crate) fn menu_action_choice(
    name: IconName,
    label: &'static str,
    selected: impl Fn() -> bool + 'static,
) -> nsh_base::MenuItemElement {
    let checked = computed(selected);
    menu_action(name, label)
        .role(Some(AccessibilityRole::MenuItemRadio))
        .checked(move || Some(checked.get()))
        .child(when(
            move || checked.get(),
            || icon_dynamic(IconName::Check, 14.0, accent::accent_primary),
        ))
}

pub(crate) fn menu_choice(
    label: &'static str,
    selected: impl Fn() -> bool + 'static,
) -> nsh_base::MenuItemElement {
    let checked = computed(selected);
    menu_item_surface(nsh_base::menu_item())
        .role(Some(AccessibilityRole::MenuItemRadio))
        .checked(move || Some(checked.get()))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(view().w_4().child(when(
                    move || checked.get(),
                    || icon_dynamic(IconName::Check, 14.0, accent::accent_primary),
                )))
                .child(text(label).text_sm().text_color(|| theme().foreground)),
        )
}

pub fn menu_item_surface(m: nsh_base::MenuItemElement) -> nsh_base::MenuItemElement {
    m.px_3()
        .py_2()
        .rounded(move || px(radius_control()))
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(keyboard_focus)
        .active(|s| s.bg(move || theme().muted))
}

pub(crate) fn info_label(label: &'static str) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(label).ui_section().text_color(|| theme().foreground))
}

pub(crate) fn info_row(label: impl IntoElement, value: impl IntoElement) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_wrap()
        .content_center()
        .gap_2()
        .min_h(|| px(if compact_height() { 24.0 } else { 40.0 }))
        .child(label)
        .child(value)
}

pub fn section_row(title: &'static str, action: AnyElement) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            text(title)
                .ui_label()
                .text_color(move || theme().muted_foreground),
        )
        .child(action)
}

pub fn meta_text(content: impl Into<String>) -> impl IntoElement {
    text(content.into())
        .ui_hint()
        .text_color(move || theme().muted_foreground)
}

pub fn card() -> View {
    view()
        .rounded(move || px(radius_card()))
        .border(stroke_width)
        .border_color(move || theme().border)
        .bg(move || theme().card)
}

pub(crate) fn dialog_max_height() -> f32 {
    (window().height.0 - 64.0).clamp(0.0, 520.0)
}

pub(crate) fn dialog_surface() -> View {
    card()
        .ui_font()
        .shadow_lg()
        .max_h(|| px(dialog_max_height()))
}

pub fn dialog_card() -> View {
    dialog_surface().flex_col().min_h_0().p_5().gap_3()
}

pub(crate) fn dialog_actions() -> View {
    view()
        .self_stretch()
        .flex_shrink_0()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .mt_2()
        .gap_2()
}

pub fn micro_label_zh(content: impl Into<String>) -> impl IntoElement {
    text(content.into())
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

pub(crate) fn keycap(content: impl IntoElement) -> View {
    view()
        .min_w(px(20.0))
        .min_h(px(20.0))
        .px_1()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border(stroke_width)
        .border_color(|| theme().muted_foreground.opacity(0.35))
        .bg(|| theme().muted)
        .accessibility_elements_hidden(true)
        .child(content)
}

pub fn footer_meta(content: impl Into<String>) -> impl IntoElement {
    text(content.into())
        .text_size(px(TYPE_MICRO))
        .font_family(mono_family)
        .text_color(move || theme().muted_foreground)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualRole {
    Active,
    Success,
    Warning,
    Destructive,
    Muted,
}

pub fn security_label(security: &Security) -> &'static str {
    match security {
        Security::None => "无加密",
        Security::Tls => "TLS",
        Security::Reality => "REALITY",
    }
}

pub fn security_suffix(security: &Security) -> &'static str {
    match security {
        Security::Reality => "",
        Security::Tls => " · TLS",
        Security::None => " · 无加密",
    }
}

pub fn protocol_summary(node: &Node) -> String {
    let network = format!("{:?}", node.network).to_uppercase();
    format!("VLESS · {} · {network}", security_label(&node.security))
}

pub fn role_color(role: VisualRole) -> AdaptiveColor {
    match role {
        VisualRole::Active => accent::accent_primary(),
        VisualRole::Success => success_color(),
        VisualRole::Warning => warning_color(),
        VisualRole::Destructive => destructive_color(),
        VisualRole::Muted => theme().muted_foreground,
    }
}

pub fn empty_state(
    glyph: Option<IconName>,
    title: &'static str,
    description: &'static str,
    action: AnyElement,
) -> impl IntoElement {
    let glyph_view = match glyph {
        Some(name) => view()
            .mb_2()
            .child(icon(name, 48.0, theme().muted_foreground)),
        None => view(),
    };
    view().flex_1().items_center().justify_center().child(
        view()
            .max_w(px(360.0))
            .flex_col()
            .items_center()
            .gap_2()
            .child(glyph_view)
            .child(
                text(title)
                    .ui_heading()
                    .text_color(move || theme().foreground),
            )
            .when(!description.is_empty(), |v| {
                v.child(
                    text(description)
                        .text_sm()
                        .text_center()
                        .text_color(move || theme().muted_foreground),
                )
            })
            .child(action),
    )
}

pub fn text_action(label: impl Into<String>, on_press: impl Fn() + 'static) -> impl IntoElement {
    let label = label.into();
    button()
        .accessibility_label(label.clone())
        .on_press(on_press)
        .px_2()
        .py_1()
        .rounded(move || px(radius_tile()))
        .focus_visible(keyboard_focus)
        .hover(|s| s.bg(move || theme().accent))
        .transition_colors()
        .duration(motion::feedback)
        .child(
            text(label)
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
}

pub fn tunnel_scene() -> impl IntoElement {
    let width = signal(0.0_f32);
    let for_width = width;
    canvas(move || tunnel_scene_painting(theme().muted_foreground, for_width.get()))
        .w_full()
        .h(px(140.0))
        .on_layout(move |frame: &Bounds<Points>| for_width.set(frame.size.width.0))
}

pub fn tunnel_scene_painting(line_color: AdaptiveColor, width: f32) -> Drawing {
    if width < 272.0 {
        return Painter::new().finish();
    }
    let line = color(line_color);
    let left = ((width - 300.0) / 2.0).max(0.0);
    let stroke = |painter: Painter| {
        painter
            .stroke_color(line)
            .line_width(1.5)
            .line_cap(LineCap::Round)
            .line_join(LineJoin::Round)
            .stroke()
    };
    let mut p = Painter::new().begin_path();
    p = rounded_rect_path(p, left + 28.0, 60.0, 74.0, 46.0, 5.0);
    p = rounded_rect_path(p, left + 20.0, 110.0, 90.0, 8.0, 4.0);
    p = rounded_rect_path(p, left + 198.0, 60.0, 74.0, 46.0, 5.0);
    for y in [74.0, 83.0, 92.0] {
        p = p
            .move_to(px(left + 208.0), px(y))
            .line_to(px(left + 262.0), px(y));
    }
    p = stroke(p);
    p = p
        .begin_path()
        .move_to(px(left + 104.0), px(84.0))
        .quadratic_curve_to(
            point(px(left + 150.0), px(26.0)),
            point(px(left + 196.0), px(84.0)),
        )
        .stroke_color(line)
        .line_width(1.5)
        .line_cap(LineCap::Round)
        .stroke();
    p = p
        .begin_path()
        .move_to(px(left + 145.0), px(44.0))
        .arc(
            px(left + 150.0),
            px(44.0),
            px(5.0),
            Radians(std::f32::consts::PI),
            Radians(std::f32::consts::TAU),
        )
        .stroke_color(line)
        .line_width(1.5)
        .line_cap(LineCap::Round)
        .stroke();
    p = rounded_rect_path(p, left + 143.0, 44.0, 14.0, 12.0, 3.0);
    p = stroke(p);
    p.finish()
}

fn rounded_rect_path(p: Painter, x: f32, y: f32, w: f32, h: f32, r: f32) -> Painter {
    let (right, bottom) = (x + w, y + h);
    let quarter = std::f32::consts::FRAC_PI_2;
    p.move_to(px(x + r), px(y))
        .line_to(px(right - r), px(y))
        .arc(
            px(right - r),
            px(y + r),
            px(r),
            Radians(-quarter),
            Radians(0.0),
        )
        .line_to(px(right), px(bottom - r))
        .arc(
            px(right - r),
            px(bottom - r),
            px(r),
            Radians(0.0),
            Radians(quarter),
        )
        .line_to(px(x + r), px(bottom))
        .arc(
            px(x + r),
            px(bottom - r),
            px(r),
            Radians(quarter),
            Radians(2.0 * quarter),
        )
        .line_to(px(x), px(y + r))
        .arc(
            px(x + r),
            px(y + r),
            px(r),
            Radians(2.0 * quarter),
            Radians(3.0 * quarter),
        )
        .line_to(px(x + r), px(y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::Checked;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::time::Duration;
    use xrz_model::Security;

    #[component]
    fn ProgressFixture() -> impl IntoElement {
        download_progress(|| 25.0)
    }

    #[test]
    fn download_progress_has_accessible_name_and_role() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ProgressFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:progressbar[内核下载进度]", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn security_labels_are_accurate_per_variant() {
        assert_eq!(security_label(&Security::None), "无加密");
        assert_eq!(security_label(&Security::Tls), "TLS");
        assert_eq!(security_label(&Security::Reality), "REALITY");
        assert_eq!(security_suffix(&Security::Reality), "");
        assert_eq!(security_suffix(&Security::Tls), " · TLS");
        assert_eq!(security_suffix(&Security::None), " · 无加密");
    }

    #[component]
    fn ChoiceFixture() -> impl IntoElement {
        let checked = signal(false);
        let choice = signal(false);
        view()
            .child(toggle_chip(
                "独立选择",
                || true,
                move || checked.get(),
                move || checked.update(|value| *value = !*value),
            ))
            .child(toggle_chip("不可用", || false, || true, || {}))
            .child(segment_chip(
                "互斥选择",
                || true,
                move || choice.get(),
                move || choice.set(true),
            ))
    }

    #[component]
    fn TextActionFixture() -> impl IntoElement {
        let activated = signal(false);
        view()
            .child(text_action("执行动作", move || activated.set(true)))
            .child(text(move || {
                if activated.get() {
                    "已执行"
                } else {
                    "未执行"
                }
            }))
    }

    #[test]
    fn text_action_is_a_button_and_runs_the_command() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<TextActionFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[执行动作]", Duration::from_secs(10))?;
        app.press("role:button[执行动作]")?;
        app.wait_for_within("已执行", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn choice_chips_expose_controlled_state() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ChoiceFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:checkbox[独立选择]", Duration::from_secs(10))?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:checkbox[独立选择]")?
                .checked,
            Some(Checked::False)
        );
        assert!(!app.screen().enabled("role:checkbox[不可用]")?);
        assert_eq!(
            app.screen()
                .accessibility_state("role:checkbox[不可用]")?
                .checked,
            Some(Checked::True)
        );
        assert!(!app.screen().selected("role:button[互斥选择]")?);

        app.press("role:checkbox[独立选择]")?;
        app.wait_until(
            "独立选择已选中",
            std::time::Duration::from_secs(10),
            |screen| {
                screen
                    .accessibility_state("role:checkbox[独立选择]")
                    .is_ok_and(|state| state.checked == Some(Checked::True))
            },
        )?;
        app.press("role:checkbox[独立选择]")?;
        app.wait_until(
            "独立选择已取消",
            std::time::Duration::from_secs(10),
            |screen| {
                screen
                    .accessibility_state("role:checkbox[独立选择]")
                    .is_ok_and(|state| state.checked == Some(Checked::False))
            },
        )?;
        app.press("role:button[互斥选择]")?;
        app.wait_until(
            "互斥选择已选中",
            std::time::Duration::from_secs(10),
            |screen| screen.selected("role:button[互斥选择]").unwrap_or(false),
        )?;
        Ok(())
    }
}
