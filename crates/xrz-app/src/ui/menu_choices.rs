use nsh_base::theme;
use nsh_core::prelude::*;

use super::{IconName, icon_dynamic};

fn dropdown_radio_item(
    value: impl Into<SharedString>,
    icon: Option<IconName>,
    label: &'static str,
) -> nsh_ui::DropdownMenuRadioItemElement {
    let row = super::menu_item_surface(nsh_ui::dropdown_menu_radio_item().value(value))
        .gap_2()
        .indicator_style(|s| s.size(px(14.)).text_color(super::accent::accent_primary))
        .label_style(|s| s.text_sm().text_color(|| theme().foreground));
    let row = match icon {
        Some(name) => {
            row.child(icon_dynamic(name, 16.0, || theme().muted_foreground).flex_shrink_0())
        }
        None => row,
    };
    row.child(label)
}

pub(crate) fn dropdown_radio_options<V: Copy + PartialEq + 'static, const N: usize>(
    entries: [(V, Option<IconName>, &'static str); N],
    selected: impl Fn() -> V + 'static,
    on_change: impl Fn(V) + 'static,
) -> nsh_ui::DropdownMenuRadioGroupElement {
    let values = entries.map(|(value, _, _)| value);
    nsh_ui::dropdown_menu_radio_group()
        .value(move || {
            let current = selected();
            values
                .iter()
                .position(|value| *value == current)
                .map(|index| SharedString::from(index.to_string()))
        })
        .on_change(move |id: &SharedString| {
            if let Ok(index) = id.parse::<usize>()
                && let Some(value) = values.get(index)
            {
                on_change(*value);
            }
        })
        .children(
            entries
                .into_iter()
                .enumerate()
                .map(|(index, (_, icon, label))| {
                    dropdown_radio_item(index.to_string(), icon, label)
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{assert_no_focus_decoration, desktop, observe_style};
    use nsh_core::Checked;
    use std::time::Duration;

    #[component]
    fn RadioMenuFixture() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        let mode = signal(SharedString::from("fast"));
        view()
            .items_start()
            .child(
                super::super::dropdown_menu(Align::End, Some(200.0))
                    .trigger(super::super::menu_trigger("更多", IconName::Ellipsis))
                    .child(
                        nsh_ui::dropdown_menu_radio_group()
                            .value(move || Some(mode.get()))
                            .on_change(move |value: &SharedString| mode.set(value.clone()))
                            .child(dropdown_radio_item(
                                "fast",
                                Some(IconName::Overview),
                                "快速",
                            ))
                            .child(dropdown_radio_item(
                                "thorough",
                                Some(IconName::Panels),
                                "完整",
                            ))
                            .child(dropdown_radio_item("off", None, "关闭").disabled(true)),
                    ),
            )
            .child(text(move || mode.get().to_string()))
    }

    #[test]
    fn radio_menu_keeps_role_checked_icons_keyboard_and_focus_fill() -> Result<(), String> {
        let mut app = desktop::<RadioMenuFixture>();
        let fast = "role:menuitemradio[快速]";
        let thorough = "role:menuitemradio[完整]";
        let off = "role:menuitemradio[关闭]";

        app.press_key("tab")?;
        app.press_key("ArrowDown")?;
        app.wait_for(fast).map_err(|e| format!("方向键打开: {e}"))?;
        assert_eq!(
            app.screen().accessibility_state(fast)?.checked,
            Some(Checked::True)
        );
        assert_eq!(
            app.screen().accessibility_state(thorough)?.checked,
            Some(Checked::False)
        );
        assert!(!app.screen().enabled(off)?);

        let thorough_id = app.screen().id(thorough)?;
        let focused_style = observe_style(&mut app, thorough_id);
        let fast_id = app.screen().id(fast)?;
        let rest_style = app.screen().view_style(thorough)?.unwrap();

        app.press_key("ArrowDown")?;
        let focused = app.screen().view_style(thorough)?.unwrap();
        assert_eq!(focused.border_widths, [px(0.); 4]);
        assert_no_focus_decoration(focused_style());
        assert_ne!(
            focused.background_color, rest_style.background_color,
            "键盘焦点使用焦点底色"
        );
        let fast_row_style = observe_style(&mut app, fast_id);
        app.press_key("ArrowDown")?;
        assert_no_focus_decoration(fast_row_style());
        assert_eq!(
            app.screen().view_style(fast)?.unwrap().background_color,
            focused.background_color,
            "禁用的菜单项不接收焦点"
        );

        app.press_key("ArrowUp")?;
        app.press_key("enter")?;
        app.wait_for("text:thorough")?;
        app.wait_for_gone(thorough, Duration::from_secs(2))?;

        app.run_for(Duration::from_millis(60))?;
        app.press_key("enter")?;
        app.wait_for(thorough)
            .map_err(|e| format!("选择后重开: {e}"))?;
        assert_eq!(
            app.screen().accessibility_state(thorough)?.checked,
            Some(Checked::True)
        );
        assert_eq!(
            app.screen().accessibility_state(fast)?.checked,
            Some(Checked::False)
        );
        Ok(())
    }

    #[component]
    fn OptionsMenuFixture() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        let mode = signal(2_u8);
        view()
            .items_start()
            .child(
                super::super::dropdown_menu(Align::End, Some(160.0))
                    .trigger(super::super::menu_trigger("更多", IconName::Ellipsis))
                    .child(dropdown_radio_options(
                        [
                            (0_u8, None, "全部"),
                            (1_u8, None, "按名称"),
                            (2_u8, None, "仅未检测"),
                        ],
                        move || mode.get(),
                        move |value| mode.set(value),
                    )),
            )
            .child(text(move || mode.get().to_string()))
    }

    #[test]
    fn options_helper_selects_and_reports_checked_value() -> Result<(), String> {
        let mut app = desktop::<OptionsMenuFixture>();
        let all = "role:menuitemradio[全部]";
        let by_name = "role:menuitemradio[按名称]";
        let untested = "role:menuitemradio[仅未检测]";
        app.press_key("tab")?;
        app.press_key("ArrowDown")?;
        app.wait_for(all).map_err(|e| format!("方向键打开: {e}"))?;
        assert_eq!(
            app.screen().accessibility_state(untested)?.checked,
            Some(Checked::True)
        );
        assert_eq!(
            app.screen().accessibility_state(all)?.checked,
            Some(Checked::False)
        );
        app.press(by_name)?;
        app.wait_for("text:1")?;
        app.wait_for_gone(by_name, Duration::from_secs(2))?;
        app.run_for(Duration::from_millis(60))?;
        app.press_key("enter")?;
        app.wait_for(by_name)
            .map_err(|e| format!("选择后重开: {e}"))?;
        assert_eq!(
            app.screen().accessibility_state(by_name)?.checked,
            Some(Checked::True)
        );
        Ok(())
    }
}
