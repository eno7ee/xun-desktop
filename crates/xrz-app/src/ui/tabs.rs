use nsh_core::prelude::*;
use nsh_ui::{ScopeTokens, TabsVariant};

use super::{
    COMPACT_CONTROL_HEIGHT, radius_tile,
    surface::{self, ChoiceSurface},
};

pub(crate) fn section_tabs<T: Copy + PartialEq + 'static, const N: usize>(
    group: &'static str,
    active: Signal<T>,
    options: [(T, &'static str); N],
    gap: f32,
) -> impl IntoElement {
    let list = nsh_ui::tabs_list()
        .role(Some(AccessibilityRole::Radiogroup))
        .accessibility_label(group)
        .variant(TabsVariant::Outline)
        .h(auto())
        .w_full()
        .flex_wrap()
        .justify_start()
        .gap(px(gap))
        .children(options.map(|(value, label)| {
            let selected = move || active.get() == value;
            nsh_ui::tabs_trigger()
                .value(label)
                .accessibility_label(format!("{group}：{label}"))
                .h(auto())
                .min_h(px(COMPACT_CONTROL_HEIGHT))
                .px_2()
                .rounded(|| px(radius_tile()))
                .choice_surface(selected)
                .child(surface::choice_label(label, selected))
        }));
    let tabs = nsh_ui::tabs()
        .value(move || {
            let current = active.get();
            options
                .iter()
                .find(|(value, _)| *value == current)
                .map(|(_, label)| SharedString::from(*label))
        })
        .on_change(move |name: &SharedString| {
            if let Some((value, _)) = options.iter().find(|(_, label)| *label == name.as_str()) {
                active.set(*value);
            }
        })
        .child(list);
    nsh_ui::theme_scope()
        .tokens(
            ScopeTokens::new()
                .set("border-width", 0)
                .set("ring-width", 0),
        )
        .child(tabs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{assert_no_focus_decoration, desktop, observe_style};
    use nsh_core::Checked;

    #[component]
    fn Sections() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        view().w(px(60.)).child(section_tabs(
            "视图",
            signal(0),
            [(0, "概览"), (1, "详情")],
            12.,
        ))
    }

    #[test]
    fn wrapped_sections_keep_radio_navigation_and_focus_fill() -> Result<(), String> {
        let mut app = desktop::<Sections>();
        let first = "role:radio[视图：概览]";
        let second = "role:radio[视图：详情]";
        let first_bounds = app.screen().layout(first)?.unwrap().bounds;
        let second_bounds = app.screen().layout(second)?.unwrap().bounds;
        assert!(
            second_bounds.origin.y > first_bounds.origin.y,
            "{first_bounds:?} {second_bounds:?} {:?}",
            app.screen().layout("role:radiogroup[视图]")?
        );
        let rest = app.screen().view_style(first)?.unwrap();
        let id = app.screen().id(first)?;
        let style = observe_style(&mut app, id);
        app.hover(first)?;
        let hovered = app.screen().view_style(first)?.unwrap();
        assert_ne!(rest.background_color, hovered.background_color);
        app.press_key("tab")?;
        let focused = app.screen().view_style(first)?.unwrap();
        assert_ne!(rest.background_color, focused.background_color);
        assert_ne!(hovered.background_color, focused.background_color);
        app.hover(second)?;
        assert_eq!(
            app.screen().view_style(first)?.unwrap().background_color,
            focused.background_color
        );
        assert_eq!(focused.border_widths, [px(0.); 4]);
        assert_no_focus_decoration(style());
        app.press_key("ArrowRight")?;
        assert_eq!(
            app.screen().accessibility_state(first)?.checked,
            Some(Checked::False)
        );
        assert_eq!(
            app.screen().accessibility_state(second)?.checked,
            Some(Checked::True)
        );
        Ok(())
    }
}
