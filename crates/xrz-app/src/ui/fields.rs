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
    nsh_base::combobox()
        .accessibility_label("搜索域名分类")
        .input_test_id("geo-search")
        .placeholder("搜索分类，如 GitHub、广告")
        .filterable(false)
        .query(move || Some(query.get()))
        .value(|| Some(Vec::<SharedString>::new()))
        .items(move || {
            matches(&query.get())
                .into_iter()
                .map(|name| nsh_base::SelectItem::new(name.clone(), format!("geosite:{name}")))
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
        .gap_2()
        .px_3()
        .rounded(|| px(radius_control()))
        .border(super::stroke_width)
        .border_color(|| theme().input)
        .input_class(
            "flex-1 text-sm text-foreground placeholder:text-muted-foreground focus:bg-accent",
        )
        .item_class("rounded-sm px-2 py-1.5 text-sm text-popover-foreground focus:bg-focus-fill")
        .popup_style(|s| {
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
