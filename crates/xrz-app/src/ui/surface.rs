use nsh_base::theme;
use nsh_core::prelude::*;

pub(crate) trait ChoiceSurface: ComponentBuilder + Styled {
    fn choice_surface(self, selected: impl Fn() -> bool + Copy + 'static) -> Self {
        self.bg(move || selection_fill(selected()))
            .hover(|s| s.bg(move || selection_hover(selected())))
            .focus_visible(move |s| s.bg(move || selection_focus(selected())))
            .transition()
            .duration(super::motion::feedback)
    }
}

impl<T: ComponentBuilder + Styled> ChoiceSurface for T {}

pub(crate) fn action_fill() -> AdaptiveColor {
    theme().color("action-fill").unwrap_or(theme().secondary)
}

pub(crate) fn action_hover() -> AdaptiveColor {
    theme().color("action-hover").unwrap_or(theme().accent)
}

pub(crate) fn selection_fill(selected: bool) -> AdaptiveColor {
    if selected {
        theme().color("selection-fill").unwrap_or(theme().secondary)
    } else {
        AdaptiveColor::TRANSPARENT
    }
}

pub(crate) fn selection_hover(selected: bool) -> AdaptiveColor {
    if selected {
        theme()
            .color("selection-hover")
            .unwrap_or(theme().secondary)
    } else {
        theme().accent
    }
}

pub(crate) fn selection_focus(selected: bool) -> AdaptiveColor {
    if selected {
        theme()
            .color("selection-focus")
            .unwrap_or_else(super::focus_fill)
    } else {
        super::focus_fill()
    }
}

pub(crate) fn selection_ink(selected: bool) -> AdaptiveColor {
    if selected {
        theme().foreground
    } else {
        theme().muted_foreground
    }
}

pub(crate) fn choice_label(
    label: &'static str,
    selected: impl Fn() -> bool + 'static,
) -> impl IntoElement {
    use super::Typography;
    dynamic(move || {
        let active = selected();
        text(label)
            .ui_label()
            .font_weight(if active {
                FontWeight(600)
            } else {
                FontWeight(400)
            })
            .text_color(move || selection_ink(active))
            .into_element()
    })
}
