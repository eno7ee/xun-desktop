use crate::data::DataStore;
use crate::nav::Nav;
use crate::probes::ProbeService;
use crate::session::{KernelSession, Phase};
use crate::switch::{self, RUNTIME_SWITCH_COST, SwitchFlow};
use crate::ui::{
    IconName, Toasts, Typography, app_dialog_named, clear_search, compact_button, dialog_surface,
    hover_tooltip, icon_dynamic, icons::favorite_star, keycap, micro_label_zh, motion,
    no_matching_nodes, shortcut_hint, status_label, warning_color,
};
use nsh_base::{CommandApi, CommandEntry, CommandItem, command, theme};
use nsh_core::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;
use xrz_model::Node;

pub const SEARCH_TEST_ID: &str = "quick-switch";

#[derive(Clone, Debug, PartialEq, JsObject)]
pub struct Shortcuts {
    pub can_switch: bool,
    pub searching: bool,
}

pub(crate) fn register(registry: &mut Registry) {
    registry
        .register::<SelectShortcut>()
        .register::<SwitchShortcut>()
        .register::<EscapeShortcut>();
}

fn key(glyph: IconName) -> nsh_ui::KbdElement {
    keycap(icon_dynamic(glyph, 12.0, || theme().foreground))
}

#[component]
pub fn SelectShortcut() -> impl IntoElement {
    selection_hint()
}

fn selection_hint() -> View {
    shortcut_hint(
        "上下键选择节点",
        "选择",
        [key(IconName::ArrowUp), key(IconName::ArrowDown)],
    )
}

#[component]
pub fn SwitchShortcut() -> impl IntoElement {
    enter_hint()
}

fn enter_hint() -> View {
    shortcut_hint("Enter 切换", "切换", [key(IconName::Enter)])
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct EscapeShortcutProps {
    pub searching: Prop<bool>,
}

#[component]
pub fn EscapeShortcut(props: EscapeShortcutProps) -> impl IntoElement {
    dynamic(move || escape_hint(props.searching.get()).into_element())
}

fn escape_hint(searching: bool) -> View {
    let (label, action) = if searching {
        ("Esc 清空搜索", "清空")
    } else {
        ("Esc 关闭", "关闭")
    };
    let esc = keycap(text("Esc").text_xs().text_color(|| theme().foreground));
    shortcut_hint(label, action, [esc])
}

pub fn hub(open_import: Rc<dyn Fn()>) -> impl IntoElement {
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let open = signal(false);
    let entry_data = data.clone();
    effect(move || {
        if nav.take_quick_switch() {
            if entry_data.nodes().is_empty() {
                open_import();
            } else {
                open.set(true);
            }
        }
    });
    app_dialog_named(
        open,
        || "切换节点".to_owned(),
        move || {
            view()
                .size_full()
                .pt(px(if cfg!(target_os = "windows") {
                    40.0
                } else {
                    0.0
                }))
                .items_center()
                .justify_center()
                .child(picker(
                    open,
                    signal(String::new()),
                    (window().width.0 - 32.0).clamp(0.0, 560.0),
                ))
                .into_element()
        },
    )
}

pub fn anchored(trigger: impl IntoElement) -> impl IntoElement {
    let open = signal(false);
    let query = signal(String::new());
    nsh_base::popover()
        .open(move || Some(open.get()))
        .offset(px(4.0))
        .margin(px(8.0))
        .popup_style(|s| s.transition_opacity().duration(motion::feedback))
        .popup_starting_class("opacity-0")
        .close_on_escape(move || query.get().is_empty())
        .on_cancel(move || query.set(String::new()))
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
            picker(open, query, window().width.0.min(480.0) - 32.0).into_element()
        }))
}

fn picker(open: Signal<bool>, query: Signal<String>, width: f32) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let probes = use_context::<ProbeService>().expect("ProbeService context 由 App 提供");

    let search = component_ref::<nsh_base::Command>();
    let focus_search = move || {
        if let Some(api) = search.api::<CommandApi>() {
            api.focus();
        }
    };
    let unfiltered_height = signal(0.0_f32);
    let has_match = signal(true);
    let favorites_only = signal(false);
    let searching = computed(move || !query.with(String::is_empty));
    let filter_data = data.clone();
    let filtered_nodes = computed(move || {
        let preferences = filter_data.node_prefs();
        let nodes = filter_data.nodes();
        let only_favorites = favorites_only.get();
        let mut indices: Vec<usize> = (0..nodes.len())
            .filter(|&i| !only_favorites || preferences.favorites.contains(&nodes[i].id))
            .collect();
        if !preferences.pinned.is_empty() {
            indices.sort_by_key(|&i| !preferences.pinned.contains(&nodes[i].id));
        }
        (nodes, indices)
    });
    let node_index = data
        .nodes()
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id.clone(), index))
        .collect::<HashMap<_, _>>();
    let previous = flow.return_target(&session);
    let items_data = data.clone();
    let items_previous = previous.clone();
    let blocker = {
        let (flow, session) = (flow.clone(), session.clone());
        computed(move || flow.switch_blocker(&session))
    };
    let items = computed(move || {
        let disabled = blocker.get().is_some();
        let current = items_data.current_node().map(|node| node.id);
        let (nodes, indices) = filtered_nodes.get();
        let mut items: Vec<CommandItem> = indices
            .iter()
            .map(|&i| {
                let node = &nodes[i];
                let is_current = current.as_deref() == Some(node.id.as_str());
                let label = if items_previous.as_deref() == Some(&node.id) {
                    format!("切回 · {}", node.name)
                } else {
                    node.name.clone()
                };
                CommandItem::new(node.id.clone(), label)
                    .keywords([node.endpoint()])
                    .checked(is_current)
                    .disabled(disabled)
            })
            .collect();
        if let Some(id) = &items_previous
            && let Some(index) = indices.iter().position(|&i| &nodes[i].id == id)
        {
            items[..=index].rotate_right(1);
        }
        items
    });
    let rows_for = {
        let (data, session, flow) = (data.clone(), session.clone(), flow.clone());
        Rc::new(move |entry: &CommandEntry| {
            let nodes = data.nodes();
            let id = entry.id.as_ref();
            let node = node_index
                .get(id)
                .and_then(|&i| nodes.get(i))
                .filter(|node| node.id == id)
                .or_else(|| nodes.iter().find(|node| node.id == id))
                .cloned();
            switch_row(entry, node, &data, &probes, &session, &flow)
        }) as Rc<dyn Fn(&CommandEntry) -> AnyElement>
    };
    let card = crate::window_chrome::overlay_glass(dialog_surface())
        .flex_col()
        .w(px(width))
        .min_h(move || {
            px(if searching.get() || favorites_only.get() {
                unfiltered_height.get().min(crate::ui::dialog_max_height())
            } else {
                0.0
            })
        })
        .on_layout(move |frame: &Bounds<Points>| {
            if !favorites_only.get_untracked() && query.with_untracked(String::is_empty) {
                unfiltered_height.set(frame.size.height.0);
            }
        })
        .p(px(8.0))
        .child(
            view()
                .px_3()
                .py_2()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || {
                        let count = filtered_nodes.with(|(_, indices)| indices.len());
                        format!("切换节点 · {count}")
                    })
                    .ui_section(),
                )
                .child(
                    compact_button(
                        move || {
                            if favorites_only.get() {
                                "显示全部"
                            } else {
                                "仅收藏"
                            }
                        },
                        || true,
                        move || {
                            favorites_only.set(!favorites_only.get_untracked());
                            focus_search();
                        },
                    )
                    .test_id("quick-favorites")
                    .min_w(|| px(24.0 + 56.0 * font_scale().max(1.0))),
                ),
        );
    let picker = command()
        .component_ref(&search)
        .flex_grow(1.0)
        .flex_shrink(1.0)
        .min_h_0()
        .test_id(SEARCH_TEST_ID)
        .auto_focus(true)
        .query(move || Some(SharedString::from(query.get())))
        .placeholder(Some("名称、地址或端口".into()))
        .search_accessibility_label(Some("搜索节点名称、地址或端口".into()))
        .accessibility_label(Some("切换节点".into()))
        .search_bar_class(Some(
            "pl-3 pr-0.5 h-8 flex-row items-center focus-within:bg-accent".into(),
        ))
        .search_bar_style(|s| {
            s.mb_2()
                .rounded(move || theme().radius)
                .border(crate::ui::stroke_width)
                .border_color(move || theme().input)
        })
        .search_class(Some("flex-1 min-w-0".into()))
        .search_suffix(clear_search(query, focus_search))
        .item_class(Some(
            "rounded-md hover:bg-accent focus:bg-focus-fill active:bg-muted".into(),
        ))
        .items(move || items.get())
        .render_item(move |entry: &CommandEntry| rows_for(entry))
        .list_style(|s| s.max_h(px(300.0)))
        .empty(dynamic(move || {
            if favorites_only.get() && filtered_nodes.with(|(_, indices)| indices.is_empty()) {
                text("还没有收藏的节点")
                    .ui_section()
                    .px_3()
                    .py_2()
                    .text_color(|| theme().foreground)
                    .into_element()
            } else {
                no_matching_nodes().into_element()
            }
        }))
        .on_highlight_change(move |id: &Option<SharedString>| has_match.set(id.is_some()))
        .on_query_change(move |text: &SharedString| {
            query.set(text.to_string());
        })
        .footer(switch_footer(searching, has_match, blocker, session.clone()).flex_shrink_0())
        .on_select({
            let (data, session, flow, toasts) =
                (data.clone(), session.clone(), flow.clone(), toasts.clone());
            move |id: &SharedString| {
                if flow.switch_blocker(&session).is_some() {
                    return;
                }
                open.set(false);
                if previous.as_deref() != Some(id.as_ref())
                    || flow.return_target(&session) == previous
                {
                    switch::execute_switch(&data, &session, &flow, &toasts, id.to_string());
                }
            }
        })
        .on_cancel(move || open.set(false));
    card.child(picker)
}

fn switch_footer(
    searching: Memo<bool>,
    has_match: Signal<bool>,
    blocker: Memo<Option<&'static str>>,
    session: KernelSession,
) -> View {
    let can_switch = computed(move || blocker.get().is_none() && has_match.get());
    let keys = if let Some(renderer) =
        use_context::<Prop<Option<Renderer<Shortcuts>>>>().and_then(|render| render.get())
    {
        dynamic(move || {
            renderer
                .render(
                    "shortcuts",
                    Shortcuts {
                        can_switch: can_switch.get(),
                        searching: searching.get(),
                    },
                )
                .into_element()
        })
        .into_element()
    } else {
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(when(can_switch, selection_hint))
            .child(when(can_switch, enter_hint))
            .child(dynamic(move || escape_hint(searching.get()).into_element()))
            .into_element()
    };
    view()
        .w_full()
        .px_3()
        .pt_2()
        .flex_grow(1.0)
        .justify_end()
        .child(
            view()
                .test_id("quick-switch-hints")
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(keys)
                .child(dynamic(move || {
                    if let Some(reason) = blocker.get() {
                        return micro_label_zh(reason).into_element();
                    }
                    if can_switch.get() && session.phase() == Phase::Running {
                        return view()
                            .accessible(true)
                            .label(RUNTIME_SWITCH_COST)
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(icon_dynamic(IconName::Refresh, 14.0, warning_color))
                            .child(micro_label_zh("内核重启，代理短暂中断"))
                            .into_element();
                    }
                    view().hidden().into_element()
                })),
        )
}

fn switch_row(
    entry: &CommandEntry,
    node: Option<Node>,
    data: &DataStore,
    probes: &ProbeService,
    session: &KernelSession,
    flow: &SwitchFlow,
) -> AnyElement {
    let Some(node) = node else {
        return text(entry.label.clone())
            .text_sm()
            .text_color(move || theme().foreground)
            .into_element();
    };
    let address = crate::ui::node_row::address_line(&node);
    let is_current = entry.checked;

    let probe = probes.state_of(&node.id);
    let target = probe
        .as_ref()
        .map(|p| crate::ui::latency::probe_target(p.mode));
    let recorded = probe
        .as_ref()
        .and_then(crate::probes::NodeProbe::recorded_at);

    let mut row = view()
        .flex_row()
        .items_center()
        .gap_2()
        .min_w_0()
        .px_3()
        .py_2();
    let is_switching = flow.is_switching_to(&node.id);
    let favorite_data = data.clone();
    let favorite_id = node.id.clone();
    row = row
        .child(
            view()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap_1()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            view()
                                .flex_shrink(1.0)
                                .min_w_0()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .child(
                                    text(entry.label.clone())
                                        .flex_shrink(1.0)
                                        .ui_label()
                                        .truncate()
                                        .min_w_0()
                                        .text_color(move || theme().foreground),
                                )
                                .child(favorite_star(move || {
                                    favorite_data.is_favorite(&favorite_id)
                                })),
                        )
                        .child(when(is_current, || {
                            crate::ui::icon_dynamic(
                                crate::ui::IconName::Check,
                                14.0,
                                crate::ui::accent::accent_primary,
                            )
                            .flex_shrink_0()
                        }))
                        .child(when(data.is_pinned(&node.id), || {
                            text("置顶")
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(warning_color)
                        })),
                )
                .child(
                    text(address.clone())
                        .text_xs()
                        .number_of_lines(1u32)
                        .text_overflow(nsh_core::EllipsizeMode::Middle)
                        .min_w_0()
                        .font_family(crate::ui::mono_family)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(when(is_switching, || {
            status_label("切换中…", warning_color)
        }));
    let tip_session = session.clone();
    let tip_flow = flow.clone();
    let tip = move || {
        let mut base = format!("{}\n{}", node.name, address);
        if let Some(target) = &target {
            base.push_str(&format!("\n{target}"));
        }
        if let Some(at) = &recorded {
            base.push_str(&format!("\n{at}"));
        }
        if let Some(reason) = tip_flow.switch_blocker(&tip_session) {
            base.push_str(&format!("\n{reason}"));
        } else if tip_session.phase() == Phase::Running && !is_current {
            base.push_str(&format!("\n{RUNTIME_SWITCH_COST}"));
        }
        base
    };
    row = row.tooltip(hover_tooltip(tip));
    row.child(crate::ui::latency::probe_column(move || probe.clone()))
        .into_element()
}
