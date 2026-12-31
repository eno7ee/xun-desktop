use nsh_base::theme;
use nsh_core::element::StyleRefinement;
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

fn button_focus(s: StyleRefinement) -> StyleRefinement {
    keyboard_focus(s).expanded(keyboard_focus).ring(px(0.0))
}

fn primary_button_focus(s: StyleRefinement) -> StyleRefinement {
    keyboard_focus_primary(s)
        .expanded(keyboard_focus_primary)
        .ring(px(0.0))
}

pub(crate) fn button_shell() -> nsh_ui::ButtonElement {
    nsh_ui::button()
        .variant(nsh_ui::ButtonVariant::Ghost)
        .size(nsh_ui::Size::Sm)
        .h(auto())
        .rounded(|| px(radius_control()))
        .focus_visible(button_focus)
        .transition()
        .duration(motion::feedback)
}

fn action_button(
    label: impl IntoReactive<SharedString>,
    variant: Variant,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    let enabled = computed(enabled);
    let base = button_shell()
        .disabled(move || !enabled.get())
        .on_press(move |_: &nsh_ui::PressEvent| on_press())
        .px_3()
        .ease_out()
        .active(move |s| {
            motion::press_action(match variant {
                Variant::Primary => s.bg(primary_hover_color),
                Variant::Default | Variant::Destructive => s.bg(surface::action_hover),
            })
        });
    let base = match variant {
        Variant::Primary => base
            .bg(accent::accent_primary)
            .hover(|s| s.bg(primary_hover_color))
            .focus_visible(primary_button_focus)
            .disabled_style(|s| s.bg(|| theme().muted).opacity(1.0)),
        Variant::Default | Variant::Destructive => {
            Styled::expanded(base, |s| s.bg(surface::action_fill))
                .bg(surface::action_fill)
                .hover(|s| {
                    s.bg(surface::action_hover)
                        .expanded(|s| s.bg(surface::action_hover))
                })
                .disabled_style(|s| s.bg(surface::action_fill).opacity(0.5))
        }
    };
    base.child(text(label).ui_label().text_color(move || match variant {
        Variant::Primary if !enabled.get() => theme().muted_foreground,
        Variant::Primary => accent::accent_primary_foreground(),
        Variant::Default => theme().foreground,
        Variant::Destructive => destructive_color(),
    }))
}

pub(crate) fn small_action(on_press: impl Fn() + 'static) -> nsh_ui::ButtonElement {
    button_shell()
        .on_press(move |_: &nsh_ui::PressEvent| on_press())
        .px_2()
        .py_1()
        .rounded(|| px(super::radius_tile()))
        .bg(surface::action_fill)
        .hover(|s| s.bg(surface::action_hover))
        .active(motion::press_compact)
}

pub(crate) fn small_link(on_press: impl Fn() + 'static) -> nsh_ui::ButtonElement {
    small_action(on_press).role(Some(AccessibilityRole::Link))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn default_link(label: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    action_button(label, Variant::Default, || true, on_press)
        .py_2()
        .role(Some(AccessibilityRole::Link))
}

pub fn section_button(padding: impl Fn() -> f32 + 'static) -> nsh_ui::ButtonElement {
    button_shell()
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
        .transition_colors()
        .duration(motion::feedback)
}

pub fn primary_button(
    label: impl Into<String>,
    enabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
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
) -> nsh_ui::ButtonElement {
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
) -> nsh_ui::ButtonElement {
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
) -> nsh_ui::ButtonElement {
    quiet_button(label, move || expanded.update(|value| *value = !*value))
        .expandable(true)
        .expanded(move || expanded.get())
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

fn icon_control(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    let label = label.into_reactive();
    button_shell()
        .icon_only(true)
        .w(px(28.0))
        .h(px(28.0))
        .rounded(|| px(super::radius_tile()))
        .tooltip(super::action_tooltip(label.clone()))
        .accessibility_label(move || Some(label.get()))
        .hover(|s| s.bg(|| theme().accent))
        .active(motion::press_compact)
        .on_press(move |_: &nsh_ui::PressEvent| on_press())
}

pub(crate) fn icon_button(
    label: &'static str,
    glyph: super::IconName,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    let icon = match glyph {
        super::IconName::Plus => super::icons::add_icon(|| theme().muted_foreground),
        _ => super::icon_dynamic(glyph, 16.0, || theme().muted_foreground),
    };
    icon_control(label, on_press)
        .group_named(super::icons::ICON_GROUP)
        .child(icon)
}

pub(crate) fn search_button(
    open: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    icon_control(
        move || {
            if open() {
                "收起并清空搜索"
            } else {
                "搜索节点"
            }
        },
        on_press,
    )
    .expandable(true)
    .expanded(open)
    .child(super::icons::search_indicator(open))
}

pub(crate) fn reorder_button(
    glyph: super::IconName,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    icon_control(label, on_press)
        .w(px(26.0))
        .h(px(26.0))
        .rounded_full()
        .disabled_style(|s| s.bg(AdaptiveColor::TRANSPARENT).opacity(0.35))
        .child(super::icon_dynamic(glyph, 14.0, || {
            theme().muted_foreground
        }))
}

pub(crate) fn small_icon_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    icon_control(label, on_press)
        .bg(surface::action_fill)
        .hover(|s| s.bg(surface::action_hover))
}

pub(crate) fn detail_button(
    expanded: Signal<bool>,
    show: &'static str,
    hide: &'static str,
) -> nsh_ui::ButtonElement {
    let label = move || if expanded.get() { hide } else { show };
    let button = small_icon_button(label, move || expanded.update(|value| *value = !*value))
        .expandable(true)
        .expanded(move || expanded.get());
    Styled::expanded(button, |s| s.bg(surface::action_fill))
        .hover(|s| s.expanded(|s| s.bg(surface::action_hover)))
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

pub(crate) fn add_button(
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    compact_button(label, || true, on_press)
        .group_named(super::icons::ICON_GROUP)
        .flex_row_reverse()
        .child(super::icons::add_icon(accent::accent_primary))
}

pub(crate) fn quiet_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    button_shell()
        .on_press(move |_: &nsh_ui::PressEvent| on_press())
        .px_2()
        .min_h(px(super::COMPACT_CONTROL_HEIGHT))
        .items_center()
        .justify_center()
        .rounded(|| px(super::radius_tile()))
        .hover(|s| s.bg(|| theme().accent))
        .active(motion::press_compact)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{
        IconName,
        tests::{assert_no_focus_decoration, observe_style},
    };
    use nsh_core::{
        TransformKind,
        platform::{ColorScheme, Os},
        tailwind::state,
    };
    use nsh_engine::{Clock, EngineConfig};
    use nsh_testing::{Headless, windowed_root};
    use std::time::{Duration, SystemTime};

    #[component]
    fn IconActions() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        let expanded = signal(false);
        let presses = signal(0);
        view()
            .p_12()
            .gap_2()
            .items_start()
            .child(icon_button("添加节点", IconName::Plus, move || {
                presses.update(|n| *n += 1)
            }))
            .child(detail_button(expanded, "查看详情", "收起详情").test_id("info"))
            .child(
                reorder_button(IconName::ChevronUp, "上移", || panic!("禁用操作被触发"))
                    .disabled(true),
            )
            .child(text(move || format!("次数 {}", presses.get())))
    }

    #[component]
    fn Actions() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        let saved = signal(false);
        let expanded = signal(false);
        view()
            .items_start()
            .child(primary_button_dynamic(
                move || if saved.get() { "已保存" } else { "保存" },
                move || !saved.get(),
                move || saved.set(true),
            ))
            .child(disclosure_button("选项", expanded))
            .child(
                compact_button("详情", || true, move || expanded.set(false))
                    .expandable(true)
                    .expanded(move || expanded.get()),
            )
            .child(destructive_button(
                "删除",
                || false,
                || panic!("禁用操作被触发"),
            ))
    }

    fn start<C: Component<Props = ()>>(
        os: Os,
        scheme: ColorScheme,
        reduce_motion: bool,
    ) -> Headless {
        let mut config = EngineConfig::new(windowed_root::<C>());
        config.environment.os = os;
        config.environment.color_scheme = scheme;
        config.environment.reduce_motion = reduce_motion;
        config.clock = Clock::manual(SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).unwrap();
        app.first_render().unwrap();
        app
    }

    fn detail_fill(app: &Headless) -> Option<u32> {
        app.screen()
            .view_style("id:info")
            .unwrap()
            .unwrap()
            .background_color
    }

    #[test]
    fn actions_update_labels_and_keep_focus_inside_the_button() -> Result<(), String> {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let mut app = start::<Actions>(Os::Linux, scheme, true);
            let save = "role:button[保存]";
            let id = app.screen().id(save)?;
            let rest = app.screen().view_style(save)?.unwrap().background_color;
            let style = observe_style(&mut app, id);
            app.press_key("tab")?;
            let focused = app.screen().view_style(save)?.unwrap();
            assert_ne!(focused.background_color, rest);
            assert_eq!(focused.border_widths, [px(0.0); 4]);
            assert_no_focus_decoration(style());
            app.press_key("enter")?;
            let done = "role:button[已保存]";
            app.wait_for(done)?;
            assert_eq!(app.screen().id(done)?, id);
            assert!(!app.screen().enabled(done)?);
            assert!(app.press("role:button[删除]").is_err());
            let options = "role:button[选项]";
            let details = "role:button[详情]";
            let idle = app.screen().view_style(details)?.unwrap().background_color;
            app.press_key("tab")?;
            let fill = app.screen().view_style(options)?.unwrap().background_color;
            assert_eq!(
                app.screen().accessibility_state(options)?.expanded,
                Some(false)
            );
            app.press_key("space")?;
            assert_eq!(
                app.screen().accessibility_state(options)?.expanded,
                Some(true)
            );
            assert_eq!(
                app.screen().view_style(options)?.unwrap().background_color,
                fill
            );
            assert_eq!(
                app.screen().view_style(details)?.unwrap().background_color,
                idle
            );
            app.press_key("tab")?;
            assert_eq!(
                app.screen().view_style(details)?.unwrap().background_color,
                fill
            );
        }
        Ok(())
    }

    #[test]
    fn icon_actions_keep_keyboard_focus_and_accessible_state() -> Result<(), String> {
        for os in [Os::Linux, Os::Windows, Os::MacOs] {
            for scheme in [ColorScheme::Light, ColorScheme::Dark] {
                let mut app = start::<IconActions>(os, scheme, true);
                let add = "role:button[添加节点]";
                let bounds = app.screen().layout(add)?.unwrap().bounds;
                assert_eq!(bounds.size, size(px(28.), px(28.)));
                let rest = app.screen().view_style(add)?.unwrap().background_color;
                let target = app.screen().id(add)?;
                let style = observe_style(&mut app, target);
                app.press_key("tab")?;
                assert_no_focus_decoration(style());
                let focused = app.screen().view_style(add)?.unwrap();
                assert_ne!(focused.background_color, rest, "{os:?} {scheme:?}");
                assert_eq!(focused.border_widths, [px(0.); 4]);
                assert_eq!(
                    app.screen().count("text:添加节点")?,
                    usize::from(os != Os::MacOs)
                );
                app.press_key("enter")?;
                app.wait_for("text:次数 1")?;
                app.press_key("tab")?;
                assert_eq!(
                    app.screen().view_style(add)?.unwrap().background_color,
                    rest
                );
                assert_eq!(app.screen().layout(add)?.unwrap().bounds, bounds);
                assert_eq!(detail_fill(&app), focused.background_color);
                assert_eq!(
                    app.screen().accessibility_state("id:info")?.expanded,
                    Some(false)
                );
                app.press_key("space")?;
                app.wait_for("role:button[收起详情]")?;
                assert_eq!(detail_fill(&app), focused.background_color);
                assert_eq!(
                    app.screen().accessibility_state("id:info")?.expanded,
                    Some(true)
                );
                let disabled = "role:button[上移]";
                assert_eq!(
                    app.screen().layout(disabled)?.unwrap().bounds.size,
                    size(px(26.), px(26.))
                );
                assert!(!app.screen().enabled(disabled)?);
                assert_eq!(app.screen().view_style(disabled)?.unwrap().opacity, 0.35);
                assert!(app.press(disabled).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn icon_press_respects_reduced_motion() -> Result<(), String> {
        for reduced in [false, true] {
            let mut app = start::<IconActions>(Os::Windows, ColorScheme::Dark, reduced);
            let target = app.screen().id("id:info")?;
            let style = observe_style(&mut app, target);
            app.engine().control().set_states(target, state::PRESSED);
            app.run_for(Duration::from_millis(250))?;
            let scale = style()
                .transform
                .ops()
                .iter()
                .find(|op| op.kind == TransformKind::Scale)
                .map_or(1.0, |op| op.value);
            let expected = if reduced {
                1.0
            } else {
                motion::SWITCH_PRESS_SCALE
            };
            assert_eq!(scale, expected);
            assert_eq!(
                app.screen().view_style("id:info")?.unwrap().opacity,
                if reduced { 0.8 } else { 1.0 }
            );
        }
        Ok(())
    }

    #[test]
    fn icon_tooltip_follows_the_action_and_does_not_intercept_presses() -> Result<(), String> {
        let mut app = start::<IconActions>(Os::Linux, ColorScheme::Light, false);
        let idle = detail_fill(&app);
        app.hover("id:info")?;
        app.run_for(Duration::from_millis(250))?;
        assert_eq!(app.screen().count("text:查看详情")?, 0);
        app.run_for(Duration::from_millis(500))?;
        assert_eq!(app.screen().count("text:查看详情")?, 1);
        let hovered = detail_fill(&app);
        assert_ne!(idle, hovered);
        app.press("id:info")?;
        app.wait_for("role:button[收起详情]")?;
        app.hover("text:次数 0")?;
        app.run_for(Duration::from_millis(350))?;
        assert_eq!(app.screen().count("text:收起详情")?, 0);
        assert_eq!(detail_fill(&app), idle);
        app.hover("id:info")?;
        app.run_for(Duration::from_millis(750))?;
        assert_eq!(detail_fill(&app), hovered);
        assert_eq!(app.screen().count("text:收起详情")?, 1);
        assert_eq!(app.screen().count("text:查看详情")?, 0);
        app.press("id:info")?;
        app.wait_for("role:button[查看详情]")?;
        Ok(())
    }
}
