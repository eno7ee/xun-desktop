use nsh_base::theme;
use nsh_core::prelude::*;

use super::{IconName, Typography, mono_family, radius_control};

fn field_style<E: Styled>(field: E) -> E {
    field
        .style_when(true, |s| s.placeholder_color(|| theme().muted_foreground))
        .px_3()
        .text_sm()
        .rounded(|| px(radius_control()))
        .border(super::stroke_width)
        .border_color(|| theme().input)
}

pub(crate) fn manual_field(
    value: Signal<String>,
    placeholder: &'static str,
    label: &'static str,
) -> Input {
    field_style(nsh_base::input())
        .label(label)
        .auto_correct(false)
        .value(move || value.get())
        .on_change(move |text: &str| value.set(text.to_owned()))
        .placeholder(placeholder)
        .focus(|s| s.bg(|| theme().accent))
        .flex_1()
}

fn field(value: Signal<String>, label: &'static str) -> nsh_ui::InputElement {
    field_style(nsh_ui::input())
        .variant(nsh_ui::InputVariant::Unstyled)
        .accessibility_label(label)
        .auto_correct(false)
        .value(move || Some(value.get().into()))
        .h_9()
        .focus(|s| s.bg(|| theme().accent))
}

pub fn text_field(
    value: Signal<String>,
    placeholder: &'static str,
    label: &'static str,
) -> nsh_ui::InputElement {
    field(value, label)
        .on_change(move |text: &String| value.set(text.clone()))
        .placeholder(placeholder)
        .flex_1()
}

pub(crate) fn text_area(
    value: Signal<String>,
    placeholder: &'static str,
    label: &'static str,
    on_change: impl Fn(String) + 'static,
) -> nsh_ui::TextareaElement {
    field_style(nsh_ui::textarea())
        .variant(nsh_ui::InputVariant::Unstyled)
        .accessibility_label(label)
        .auto_correct(false)
        .value(move || Some(value.get().into()))
        .on_change(move |text: &String| on_change(text.clone()))
        .placeholder(placeholder)
        .focus(|s| s.bg(|| theme().accent))
        .py_2()
        .ui_data()
}

pub(crate) fn tech_input(
    value: Signal<String>,
    label: &'static str,
    on_change: impl Fn(&str) + 'static,
) -> nsh_ui::InputElement {
    field(value, label)
        .on_change(move |text: &String| on_change(text))
        .font_family(mono_family)
}

pub(crate) fn compact_select(label: &'static str, id: &'static str) -> nsh_ui::SelectElement {
    nsh_ui::select()
        .accessibility_label(label)
        .trigger_test_id(id)
        .cover(Some(false))
        .variant(nsh_ui::InputVariant::Unstyled)
        .trigger_class(Some(
            "h-8 px-2 rounded-(--radius-tile) hover:bg-accent active:bg-action-hover focus-visible:bg-focus-fill".into(),
        ))
        .value_class(Some("text-sm font-medium".into()))
        .icon_class(Some("text-muted-foreground size-3.5".into()))
        .item_class(Some(
            "selected:bg-selection-fill focus:bg-focus-fill".into(),
        ))
}

pub(crate) fn settings_select(
    label: &'static str,
    id: &'static str,
    options: &'static [&'static str],
    value: Signal<&'static str>,
    error: Memo<Option<String>>,
) -> impl IntoElement {
    let select = compact_select(label, id)
        .w_full()
        .items(
            options
                .iter()
                .map(|&item| nsh_ui::SelectItem::new(item, item))
                .collect::<Vec<_>>(),
        )
        .value(move || nsh_ui::SelectValue::from(value.get()))
        .on_change(move |choice: &Option<SharedString>| {
            if let Some(&item) = options
                .iter()
                .find(|&&item| Some(item) == choice.as_deref())
            {
                value.set(item);
            }
        })
        .render_value(move |entry: &nsh_ui::SelectEntry| {
            view()
                .flex_1()
                .min_w_0()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(label)
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(entry.title.clone())
                        .ui_data()
                        .truncate()
                        .min_w_0()
                        .flex_1()
                        .text_color(|| theme().foreground),
                )
        });
    nsh_ui::field()
        .invalid(move || error.get().is_some())
        .child(select)
        .child(
            nsh_ui::field_error()
                .errors(move || error.get().into_iter().collect::<nsh_ui::FieldErrors>()),
        )
}

pub(crate) fn category_picker(
    matches: impl Fn(&str) -> Vec<String> + 'static,
    select: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let query = signal(SharedString::default());
    nsh_ui::combobox()
        .accessibility_label("搜索域名分类")
        .input_test_id("geo-search")
        .placeholder("搜索分类，如 GitHub、广告")
        .trigger_visible(false)
        .query(move || Some(query.get()))
        .value(|| Some(Vec::<SharedString>::new()))
        .items(move || {
            let search = query.get();
            matches(&search)
                .into_iter()
                .map(|name| {
                    nsh_ui::SelectItem::new(name.clone(), format!("geosite:{name}"))
                        .keywords([search.clone()])
                })
                .collect::<Vec<_>>()
        })
        .on_query_change(move |value: &SharedString| query.set(value.clone()))
        .on_change(move |values: &Vec<SharedString>| {
            if let Some(name) = values.first() {
                select(name);
                query.set(SharedString::default());
            }
        })
        .empty(super::meta_text("当前域名库没有匹配的分类"))
        .w_full()
        .h_9()
        .flex_row()
        .items_center()
        .rounded(|| px(radius_control()))
        .border(super::stroke_width)
        .border_color(|| theme().input)
        .bg(AdaptiveColor::TRANSPARENT)
        .shadow_none()
        .focus_within(|s| {
            s.ring(px(0.))
                .border_color(|| theme().input)
                .bg(|| theme().accent)
        })
        .input_class(
            "flex-1 text-sm text-foreground placeholder:text-muted-foreground focus:bg-accent",
        )
        .item_class("rounded-sm px-2 py-1.5 text-sm text-popover-foreground focus:bg-focus-fill")
        .content_style(|s| {
            s.p_1()
                .bg(|| theme().popover)
                .border(super::stroke_width)
                .border_color(|| theme().border)
                .rounded(|| theme().radius)
                .shadow_md()
        })
}

pub(crate) fn clear_search(
    query: Signal<String>,
    focus: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    when(
        move || query.with(|text| !text.is_empty()),
        move || {
            super::icon_button("清空搜索", IconName::Clear, move || {
                query.set(String::new());
                focus();
            })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{assert_no_focus_decoration, desktop, observe_style};

    #[component]
    fn Fields() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        let query = signal(String::new());
        let notes = signal(String::new());
        view()
            .child(
                tech_input(query, "查询", move |value| query.set(value.to_owned()))
                    .test_id("query"),
            )
            .child(
                text_area(notes, "每行一项", "列表", move |value| {
                    notes.set(value)
                })
                .test_id("notes")
                .h(px(88.)),
            )
            .child(category_picker(
                |search| {
                    if search == "广告" {
                        vec!["category-ads-all".to_owned()]
                    } else {
                        vec![]
                    }
                },
                move |name| query.set(name.to_owned()),
            ))
    }

    #[test]
    fn fields_keep_their_edges_and_accept_aliases_and_newlines() -> Result<(), String> {
        let mut app = desktop::<Fields>();
        let search = app.screen().id("id:geo-search")?;
        let frame = app
            .screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.id == search)
            .unwrap()
            .parent;
        for selector in [
            "id:query".to_owned(),
            "id:notes".to_owned(),
            format!("view:{frame}"),
        ] {
            let id = app.screen().id(&selector)?;
            let rest = app.screen().view_style(&selector)?.unwrap();
            let style = observe_style(&mut app, id);
            app.press_key("tab")?;
            let focused = app.screen().view_style(&selector)?.unwrap();
            assert_eq!(focused.border_widths, rest.border_widths, "{selector}");
            assert_eq!(focused.border_colors, rest.border_colors, "{selector}");
            assert_ne!(
                focused.background_color, rest.background_color,
                "{selector}"
            );
            assert_no_focus_decoration(style());
        }
        app.type_text("id:geo-search", "广告")?;
        app.press("text:geosite:category-ads-all")?;
        assert_eq!(
            app.screen().input_text("id:query")?,
            Some("category-ads-all")
        );
        app.type_text("id:notes", "甲\n乙")?;
        assert_eq!(app.screen().input_text("id:notes")?, Some("甲\n乙"));
        Ok(())
    }
}
