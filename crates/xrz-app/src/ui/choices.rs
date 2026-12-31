use nsh_base::{radio, theme};
use nsh_core::prelude::*;

use super::surface::ChoiceSurface;
use super::{
    IconName, Typography, accent, icon, icon_dynamic, motion, radius_control, radius_tile, surface,
};

fn chip(
    control: impl ComponentBuilder + Styled + ParentElement,
    label: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let content = view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(view().w(px(12.0)).child(when(selected, move || {
            icon_dynamic(IconName::Check, 12.0, accent::accent_primary).into_element()
        })))
        .child(
            text(label)
                .ui_hint()
                .text_color(move || surface::selection_ink(selected())),
        )
        .child(view().w(px(12.0)));
    control
        .disabled_style(|s| s.opacity(0.5))
        .px_2()
        .min_h(px(super::COMPACT_CONTROL_HEIGHT))
        .items_center()
        .justify_center()
        .rounded(|| px(radius_tile()))
        .choice_surface(selected)
        .active(motion::press_action)
        .child(content)
}

pub fn segment_chip(
    label: &'static str,
    enabled: impl Fn() -> bool + 'static,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let current = computed(selected);
    let selected = move || current.get();
    let control = super::button_shell()
        .accessibility_label(label)
        .disabled(move || !enabled())
        .on_press(move |_: &nsh_ui::PressEvent| on_press())
        .selected(selected);
    chip(control, label, selected)
}

pub fn toggle_chip(
    label: &'static str,
    enabled: impl Fn() -> bool + 'static,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let current = computed(selected);
    let selected = move || current.get();
    let control = nsh_ui::checkbox()
        .checked(selected)
        .disabled(move || !enabled())
        .on_change(move |_: &bool| on_press())
        .accessibility_label(label)
        .indicator_style(|s| s.hidden())
        .gap_0();
    chip(control, label, selected)
}

pub fn radio_chip(
    label: &'static str,
    group_label: &'static str,
    enabled: impl Fn() -> bool + 'static,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let current = computed(selected);
    let selected = move || current.get();
    let control = radio()
        .accessibility_label(format!("{group_label}：{label}"))
        .checked(selected)
        .disabled(move || !enabled())
        .on_change(move |_: &bool| on_press());
    chip(control, label, selected)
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
    select: impl Fn(T) + 'static,
) -> impl IntoElement {
    let current = computed(value);
    nsh_ui::radio_group()
        .accessibility_label(group)
        .disabled(move || !enabled())
        .value(move || {
            let value = current.get();
            options
                .iter()
                .position(|(item, _, _)| *item == value)
                .map(|index| SharedString::from(index.to_string()))
        })
        .on_change(move |key: &SharedString| {
            if let Ok(index) = key.parse::<usize>()
                && let Some((item, _, _)) = options.get(index)
            {
                select(*item);
            }
        })
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(|| px(radius_control()))
        .bg(|| theme().muted)
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (item, label, description))| {
                    let selected = move || current.get() == item;
                    nsh_ui::radio_group_item()
                        .value(index.to_string())
                        .accessibility_label(format!("{group}：{description}"))
                        .disabled_style(|s| s.opacity(0.65))
                        .indicator_style(|s| s.hidden())
                        .gap_0()
                        .min_w(px(48.0))
                        .min_h(px(super::COMPACT_CONTROL_HEIGHT))
                        .px_2()
                        .py_1()
                        .items_center()
                        .justify_center()
                        .rounded(|| px(radius_tile()))
                        .choice_surface(selected)
                        .active(motion::press_compact)
                        .child(surface::choice_label(label, selected))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::desktop;
    use nsh_core::Checked;

    #[component]
    fn ChoiceCase() -> impl IntoElement {
        let mode = signal(1_u8);
        let rules = signal(true);
        let toggled = signal(false);
        view()
            .p_4()
            .gap_3()
            .child(segmented_choice(
                "分流",
                [
                    (0, "全局", "全局代理"),
                    (1, "规则", "规则模式"),
                    (2, "直连", "直连"),
                ],
                move || mode.get(),
                || true,
                move |next| mode.set(next),
            ))
            .child(segmented_choice(
                "模式",
                [(false, "关闭", "关闭"), (true, "开启", "开启")],
                move || rules.get(),
                || false,
                move |next| rules.set(next),
            ))
            .child(toggle_chip(
                "独立选择",
                || true,
                move || toggled.get(),
                move || toggled.update(|value| *value = !*value),
            ))
            .child(text(move || {
                format!("mode={} rules={}", mode.get(), rules.get())
            }))
    }

    #[test]
    fn segmented_choice_keeps_group_item_names_and_arrows() -> Result<(), String> {
        let mut app = desktop::<ChoiceCase>();
        let screen = app.screen();
        assert!(screen.matches("role:radiogroup[分流]")?);
        let state = screen.accessibility_state("role:radio[分流：规则模式]")?;
        assert_eq!(state.checked, Some(Checked::True));
        assert_eq!(
            screen
                .accessibility_state("role:radio[分流：直连]")?
                .checked,
            Some(Checked::False)
        );
        app.press_key("Tab")?;
        app.press_key("ArrowRight")?;
        app.wait_for("text:mode=2 rules=true")?;
        app.press_key("ArrowRight")?;
        app.wait_for("text:mode=0 rules=true")?;
        assert!(!app.screen().enabled("role:radio[模式：开启]")?);
        assert_eq!(
            app.screen()
                .view_style("role:radio[模式：开启]")?
                .unwrap()
                .opacity,
            0.65
        );
        app.press_key("Tab")?;
        app.press_key("space")?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:checkbox[独立选择]")?
                .checked,
            Some(Checked::True)
        );
        Ok(())
    }
}
