use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_ui::{
    EmptyMediaVariant, empty, empty_content, empty_description, empty_header, empty_media,
    empty_title,
};

use super::{IconName, Typography, icon};

pub fn empty_state(
    glyph: Option<IconName>,
    title: &'static str,
    description: &'static str,
    action: impl Into<Option<AnyElement>>,
) -> impl IntoElement {
    let header = empty_header()
        .gap_2()
        .when_some(glyph, |header, name| {
            header.child(
                empty_media()
                    .variant(EmptyMediaVariant::Default)
                    .mb_2()
                    .child(icon(name, 48.0, theme().muted_foreground)),
            )
        })
        .child(
            empty_title()
                .ui_heading()
                .text_color(move || theme().foreground)
                .child(title),
        )
        .when(!description.is_empty(), |v| {
            v.child(
                empty_description()
                    .text_sm()
                    .text_center()
                    .text_color(move || theme().muted_foreground)
                    .child(description),
            )
        });
    empty()
        .flex_1()
        .p_0()
        .gap_2()
        .child(header.max_w(px(360.0)))
        .when_some(action.into(), |root, action| {
            root.child(empty_content().max_w(px(360.0)).child(action))
        })
}

pub(crate) fn keycap(content: impl IntoElement) -> nsh_ui::KbdElement {
    nsh_ui::kbd()
        .min_w(px(20.0))
        .min_h(px(20.0))
        .px_1()
        .rounded_sm()
        .border(super::stroke_width)
        .border_color(|| theme().muted_foreground.opacity(0.35))
        .bg(|| theme().muted)
        .child(content)
}

pub(crate) fn shortcut_hint(
    label: &'static str,
    action: &'static str,
    keys: impl IntoIterator<Item = nsh_ui::KbdElement>,
) -> View {
    let group = nsh_ui::kbd_group().children(keys);
    view()
        .accessible(true)
        .label(label)
        .flex_row()
        .items_center()
        .gap_1()
        .child(view().accessibility_elements_hidden(true).child(group))
        .child(super::micro_label_zh(action))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::desktop;

    #[component]
    fn EmptyFixture() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        let pressed = signal(false);
        view()
            .test_id("area")
            .size(px(600.0))
            .h(px(400.0))
            .child(
                view().test_id("empty").size_full().child(
                    empty_state(
                        Some(IconName::File),
                        "暂无日志",
                        "调整筛选后再试",
                        view()
                            .test_id("action")
                            .child(crate::ui::compact_button(
                                "清空筛选",
                                || true,
                                move || pressed.set(true),
                            ))
                            .into_element(),
                    )
                    .into_element(),
                ),
            )
            .child(text(move || {
                if pressed.get() {
                    "已清空"
                } else {
                    "未清空"
                }
            }))
    }

    #[test]
    fn empty_state_keeps_heading_glyph_action_and_runs_action() -> Result<(), String> {
        let mut app = desktop::<EmptyFixture>();
        let screen = app.screen();
        assert!(screen.matches("role:header[暂无日志]")?);
        assert!(screen.matches("text:调整筛选后再试")?);
        assert!(screen.matches("role:button[清空筛选]")?);
        assert!(screen.layout("id:empty")?.is_some());
        assert!(screen.layout("id:action")?.is_some());
        assert!(screen.layout_nodes().iter().any(|node| {
            node.bounds.size.width == px(48.0) && node.bounds.size.height == px(48.0)
        }));
        app.press("role:button[清空筛选]")?;
        app.wait_for("已清空")?;
        Ok(())
    }

    #[component]
    fn EmptyWithoutDescription() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        empty_state(None, "添加第一个节点", "", None)
    }

    #[test]
    fn empty_state_skips_empty_description_and_missing_glyph() -> Result<(), String> {
        let app = desktop::<EmptyWithoutDescription>();
        let screen = app.screen();
        assert!(screen.matches("role:header[添加第一个节点]")?);
        assert_eq!(screen.texts(), ["添加第一个节点"]);
        assert_eq!(screen.count("role:button")?, 0);
        Ok(())
    }

    #[component]
    fn KeyHintFixture() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        let key = |glyph| keycap(crate::ui::icon_dynamic(glyph, 12.0, || theme().foreground));
        let esc = keycap(text("Esc").text_xs().text_color(|| theme().foreground));
        view()
            .items_start()
            .child(shortcut_hint(
                "上下键选择节点",
                "选择",
                [key(IconName::ArrowUp), key(IconName::ArrowDown)],
            ))
            .child(shortcut_hint("Enter 切换", "切换", [key(IconName::Enter)]))
            .child(shortcut_hint("Esc 关闭", "关闭", [esc]))
    }

    #[test]
    fn key_hints_keep_chinese_labels_and_hide_caps_from_announcement() -> Result<(), String> {
        let app = desktop::<KeyHintFixture>();
        let screen = app.screen();
        assert!(screen.matches("label:上下键选择节点")?);
        assert!(screen.matches("label:Enter 切换")?);
        assert!(screen.matches("label:Esc 关闭")?);
        assert!(screen.matches("text:选择")?);
        assert!(screen.matches("text:切换")?);
        assert!(screen.matches("text:关闭")?);
        let tree = screen.accessibility(None)?.unwrap();
        let mut names = Vec::new();
        let mut pending = vec![&tree];
        while let Some(node) = pending.pop() {
            names.push(node.name.clone());
            pending.extend(&node.children);
        }
        for label in ["上下键选择节点", "Enter 切换", "Esc 关闭"] {
            assert_eq!(names.iter().filter(|name| *name == label).count(), 1);
        }
        assert!(!names.iter().any(|name| name == "Esc"));
        assert!(screen.layout_nodes().iter().any(|node| {
            node.bounds.size.height == px(20.0) && node.bounds.size.width >= px(20.0)
        }));
        Ok(())
    }
}
