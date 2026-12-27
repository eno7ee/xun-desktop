use super::{IconName, icon_dynamic};
use crate::ui::{motion, success_color};
use nsh_base::theme;
use nsh_core::prelude::*;

pub(crate) const ICON_GROUP: &str = "icon-trigger";

pub(crate) fn navigation_icon(name: IconName, selected: impl Fn() -> bool + 'static) -> View {
    let glyph = icon_dynamic(name, 16.0, move || {
        if selected() {
            crate::ui::accent::accent_primary()
        } else {
            theme().muted_foreground
        }
    });
    if name != IconName::Settings {
        return glyph;
    }
    glyph
        .group_hover_named(ICON_GROUP, |s| {
            s.rotate(|| deg(if reduce_motion() { 0.0 } else { 30.0 }))
        })
        .transition_transform()
        .ease_out()
        .duration(motion::settle)
}

pub(crate) fn add_icon(tint: impl Fn() -> AdaptiveColor + 'static) -> View {
    icon_dynamic(IconName::Plus, 16.0, tint)
        .group_hover_named(ICON_GROUP, |s| {
            s.scale(|| if reduce_motion() { 1.0 } else { 1.10_f32 })
        })
        .transition_transform()
        .ease_out()
        .duration(motion::feedback)
}

fn favorite_color() -> AdaptiveColor {
    theme()
        .color("favorite")
        .unwrap_or(AdaptiveColor::TRANSPARENT)
}

pub(crate) fn favorite_star(favorite: impl Fn() -> bool + 'static) -> View {
    let favorite = computed(favorite);
    view()
        .role(move || {
            if favorite.get() {
                AccessibilityRole::Image
            } else {
                AccessibilityRole::None
            }
        })
        .optional_label(move || favorite.get().then(|| SharedString::from("已收藏")))
        .size(px(16.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .pointer_events(PointerEvents::None)
        .opacity(move || if favorite.get() { 1.0 } else { 0.0_f32 })
        .scale(move || {
            if favorite.get() || reduce_motion() {
                1.0
            } else {
                0.8_f32
            }
        })
        .transition()
        .ease_out()
        .duration(motion::feedback)
        .child(icon_dynamic(IconName::Star, 16.0, favorite_color))
}

fn swap(
    size: f32,
    initial: IconName,
    replacement: IconName,
    active: impl Fn() -> bool + Copy + 'static,
    tint: fn() -> AdaptiveColor,
) -> View {
    let layer = |name, visible, color: fn() -> AdaptiveColor| {
        let shown = move || active() == visible;
        icon_dynamic(name, size, color)
            .absolute()
            .left_0()
            .top_0()
            .opacity(move || if shown() { 1.0 } else { 0.0_f32 })
            .scale(move || {
                if shown() || reduce_motion() {
                    1.0
                } else {
                    0.8_f32
                }
            })
            .transition()
            .ease_out()
            .duration(motion::feedback)
    };
    view()
        .relative()
        .size(px(size))
        .pointer_events(PointerEvents::None)
        .child(layer(initial, false, || theme().muted_foreground))
        .child(layer(replacement, true, tint))
}

pub(crate) fn copy_indicator(copied: Signal<Option<ClipboardWrite>>) -> View {
    let requested = move || copied.get() == Some(ClipboardWrite::Requested);
    view()
        .size(px(12.0))
        .relative()
        .child(
            swap(
                12.0,
                IconName::Copy,
                IconName::Check,
                move || copied.get() == Some(ClipboardWrite::Written),
                success_color,
            )
            .opacity(move || if requested() { 0.0 } else { 1.0_f32 }),
        )
        .child(
            icon_dynamic(IconName::Ellipsis, 12.0, || theme().muted_foreground)
                .absolute()
                .top_0()
                .left_0()
                .opacity(move || if requested() { 1.0 } else { 0.0_f32 }),
        )
}

pub(crate) fn search_indicator(open: impl Fn() -> bool + Copy + 'static) -> View {
    swap(16.0, IconName::Search, IconName::Clear, open, || {
        theme().foreground
    })
}
