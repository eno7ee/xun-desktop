use nsh_base::{CommandApi, CommandEntry, CommandItem, command, theme};
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::nav::Nav;
use crate::ui::{
    IconName, Typography, clear_search, icon_dynamic, keyboard_focus, motion, no_matching_nodes,
    radius_tile, warning_color,
};

use super::outlet_labels;

const FOLLOW_ID: &str = "follow-current-node";
const NODE_ITEM_PREFIX: &str = "node:";

pub(super) fn fixed_node_picker(fixed: Signal<Option<String>>) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let nav = use_context::<Nav>();
    let open = signal(false);
    let query = signal(String::new());
    let search = component_ref::<nsh_base::Command>();

    let view_data = data.clone();
    let view_nav = nav;
    let node_view = computed(move || {
        let nodes = view_data.nodes();
        let private = view_nav.is_some_and(|nav| nav.sharing());
        let labels = outlet_labels(&nodes, private);
        (nodes, labels, private)
    });
    let label = computed(move || match fixed.get() {
        None => "跟随当前节点".to_owned(),
        Some(id) => node_view.with(|(nodes, labels, _)| {
            nodes
                .iter()
                .position(|node| node.id == id)
                .and_then(|index| labels.get(index).cloned())
                .unwrap_or_else(|| "节点已丢失".to_owned())
        }),
    });
    let missing = computed(move || {
        fixed.with(|id| {
            id.as_ref().is_some_and(|id| {
                node_view.with(|(nodes, _, _)| !nodes.iter().any(|node| node.id == id.as_str()))
            })
        })
    });
    let items = computed(move || {
        let (nodes, labels, private) = node_view.get();
        let mut items = Vec::with_capacity(nodes.len() + 1);
        items
            .push(CommandItem::new(FOLLOW_ID, "跟随当前节点").checked(fixed.with(Option::is_none)));
        for (node, label) in nodes.iter().zip(labels) {
            let command_id = format!("{NODE_ITEM_PREFIX}{}", node.id);
            let mut item = CommandItem::new(command_id, label);
            if !private {
                let name = node.name.trim();
                if !name.is_empty() {
                    item = item.keywords([name.to_owned()]);
                }
            }
            items.push(item.checked(fixed.with(|id| id.as_deref() == Some(node.id.as_str()))));
        }
        items
    });
    let empty_nodes = computed(move || node_view.with(|(nodes, _, _)| nodes.is_empty()));

    let trigger = view()
        .test_id("rule-fixed-node")
        .w_full()
        .h_8()
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .rounded(move || px(radius_tile()))
        .border(crate::ui::stroke_width)
        .border_color(move || theme().input)
        .focus_visible(keyboard_focus)
        .hover(|s| s.bg(move || theme().accent))
        .label("固定出口节点")
        .child(
            text("出口")
                .text_xs()
                .flex_shrink_0()
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(move || label.get())
                .ui_data()
                .truncate()
                .min_w_0()
                .flex_1()
                .text_color(move || {
                    if missing.get() {
                        warning_color()
                    } else {
                        theme().foreground
                    }
                }),
        )
        .child(icon_dynamic(IconName::ChevronDown, 14.0, || {
            theme().muted_foreground
        }));

    nsh_base::popover()
        .open(move || Some(open.get()))
        .offset(px(4.0))
        .margin(px(8.0))
        .popup_style(|s| {
            s.transition_opacity()
                .duration(motion::feedback)
                .p_1()
                .rounded(move || theme().radius)
                .border(crate::ui::stroke_width)
                .border_color(|| theme().border)
                .bg(|| theme().popover)
                .shadow_md()
        })
        .popup_starting_class("opacity-0")
        .close_on_escape(move || true)
        .on_cancel(move || {
            query.set(String::new());
            open.set(false);
        })
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(next, _) = event {
                if *next {
                    query.set(String::new());
                }
                open.set(*next);
            }
        })
        .trigger(trigger)
        .child(dynamic(move || {
            let body = command()
                .component_ref(&search)
                .test_id("rule-fixed-node-search")
                .w(px(268.0))
                .auto_focus(true)
                .query(move || Some(SharedString::from(query.get())))
                .placeholder(Some("搜索已保存节点".into()))
                .search_accessibility_label(Some("搜索已保存节点".into()))
                .accessibility_label(Some("选择固定出口节点".into()))
                .search_bar_class(Some(
                    "px-2 h-8 flex-row items-center focus-within:bg-accent".into(),
                ))
                .search_bar_style(|s| {
                    s.mb_1()
                        .rounded(move || theme().radius)
                        .border(crate::ui::stroke_width)
                        .border_color(move || theme().input)
                })
                .search_class(Some("flex-1 min-w-0".into()))
                .search_suffix(clear_search(query, move || {
                    if let Some(api) = search.api::<CommandApi>() {
                        api.focus();
                    }
                }))
                .item_class(Some(
                    "rounded-md hover:bg-accent focus:bg-focus-fill active:bg-muted".into(),
                ))
                .items(move || items.get())
                .on_query_change(move |text: &SharedString| {
                    query.set(text.to_string());
                })
                .render_item(move |entry: &CommandEntry| {
                    let checked = entry.checked;
                    let follow = entry.id.as_ref() == FOLLOW_ID;
                    view()
                        .test_id("rule-fixed-node-option")
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .child(view().w_4().flex_shrink_0().child(when(
                            move || checked,
                            || {
                                icon_dynamic(IconName::Check, 14.0, || {
                                    crate::ui::accent::accent_primary()
                                })
                            },
                        )))
                        .child(
                            text(entry.label.clone())
                                .text_sm()
                                .min_w_0()
                                .truncate()
                                .text_color(move || {
                                    if follow {
                                        theme().muted_foreground
                                    } else {
                                        theme().popover_foreground
                                    }
                                }),
                        )
                        .into_element()
                })
                .list_style(|s| s.max_h(px(220.0)))
                .empty(no_matching_nodes())
                .on_select(move |id: &SharedString| {
                    let selected = id.as_ref();
                    if selected == FOLLOW_ID {
                        fixed.set(None);
                    } else if let Some(node_id) = selected.strip_prefix(NODE_ITEM_PREFIX) {
                        fixed.set(Some(node_id.to_owned()));
                    }
                    query.set(String::new());
                    open.set(false);
                })
                .on_cancel(move || {
                    query.set(String::new());
                    open.set(false);
                });
            view()
                .flex_col()
                .gap_1()
                .child(when(
                    move || empty_nodes.get(),
                    || {
                        text("尚无已保存节点，只能跟随当前节点。")
                            .test_id("rule-fixed-node-empty")
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(body)
                .into_element()
        }))
}
