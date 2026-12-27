use std::rc::Rc;

use nsh_core::keymap::When;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::probes::{self, ProbeService};
use crate::session::KernelSession;
use crate::switch::SwitchFlow;
use crate::ui::node_row::{BatchSelection, ListMode, QrShare, share_qr_dialog};
use crate::ui::{
    LIST_INSET, Toasts, Typography, card, clear_search, compact_button, empty_state,
    primary_button, save_private, text_field,
};
use nsh_base::{menu, theme};
use xrz_model::{Node, filter_nodes};

mod batch_delete;

const MAX_PROGRESS_DOTS: usize = 8;
const SEARCH_THRESHOLD: usize = 6;

#[derive(Clone, Copy)]
pub(crate) struct PanelState {
    pub(crate) batch: BatchSelection,
    pub(crate) expanded: Signal<bool>,
}

impl PanelState {
    pub(crate) fn new() -> Self {
        Self {
            batch: BatchSelection::new(),
            expanded: signal(false),
        }
    }
}

pub(crate) fn add_node_button(open: Rc<dyn Fn()>) -> View {
    crate::ui::icon_button(crate::ui::IconName::Plus)
        .role(AccessibilityRole::Button)
        .label("添加节点")
        .test_id("console-add-node")
        .tooltip(nsh_base::tooltip().child(text("添加节点").text_sm()))
        .on_press(move || open())
}

pub fn panel(open_import: Rc<dyn Fn()>) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let probe_service = use_context::<ProbeService>().expect("ProbeService context 由 App 提供");
    let memory = use_context::<crate::ui::node_row::ListMemory>().expect("ListMemory");
    let state = use_context::<PanelState>().expect("PanelState");
    let query = memory.query;
    let mode = memory.mode;
    let size_data = data.clone();
    let probe_data = data.clone();
    let total = computed(move || size_data.nodes().len());
    let large = computed(move || total.get() >= SEARCH_THRESHOLD);
    let batch = state.batch;
    provide_context(batch);
    let expanded = state.expanded;
    let qr = QrShare::new();
    provide_context(qr);
    let for_filter = data.clone();
    let filtered = computed(move || {
        let preferences = for_filter.node_prefs();
        let nodes = for_filter.nodes();
        let mut rows = query.with(|text| {
            if text.trim().is_empty() {
                nodes
            } else {
                Rc::new(filter_nodes(&nodes, text))
            }
        });
        match mode.get() {
            ListMode::All => {}
            ListMode::ByName => {
                Rc::make_mut(&mut rows).sort_by_cached_key(|node| node.name.to_lowercase())
            }
            ListMode::Untested => probe_service.untested_nodes(Rc::make_mut(&mut rows)),
            ListMode::Favorites => {
                Rc::make_mut(&mut rows).retain(|node| preferences.favorites.contains(&node.id));
            }
        }
        let mut ordered = (*rows).clone();
        ordered.sort_by_key(|node| !preferences.pinned.contains(&node.id));
        Rc::new(ordered)
    });
    let empty_open = open_import.clone();
    let editor = use_context::<crate::import_dialog::EditSession>().expect("EditSession");
    let show_tools = computed(move || total.get() > 0);
    let search_visible = computed(move || large.get() || expanded.get() || !query.get().is_empty());
    let focus = crate::ui::node_row::RowFocus::new(filtered, editor, show_tools, search_visible);
    provide_context(focus);
    card()
        .test_id("console-panel")
        .flex_1()
        .min_h_0()
        .flex_col()
        .p(move || px(LIST_INSET))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .py_2()
                .flex_shrink_0()
                .child(dynamic(move || {
                    let total = total.get();
                    let count = filtered.with(|f| f.len());
                    let label = if count == total {
                        format!("节点 · {count}")
                    } else {
                        format!("节点 · {count}/{total}")
                    };
                    text(label)
                        .pl_3()
                        .ui_section()
                        .tabular_nums()
                        .text_color(|| nsh_base::theme().foreground)
                }))
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(when(
                            move || show_tools.get(),
                            move || {
                                let open = open_import.clone();
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(when(
                                        move || !large.get(),
                                        move || {
                                            crate::ui::search_button(move || search_visible.get())
                                                .role(AccessibilityRole::Button)
                                                .element_ref(&focus.search_toggle)
                                                .label(move || {
                                                    if search_visible.get() {
                                                        "收起并清空搜索"
                                                    } else {
                                                        "搜索节点"
                                                    }
                                                })
                                                .test_id("toggle-search")
                                                .on_press(move || {
                                                    if search_visible.get_untracked() {
                                                        query.set(String::new());
                                                        expanded.set(false);
                                                    } else {
                                                        expanded.set(true);
                                                        after_answer(move || focus.search.focus());
                                                    }
                                                })
                                        },
                                    ))
                                    .child(add_node_button(open))
                                    .child(
                                        compact_button(
                                            move || {
                                                if batch.is_active() {
                                                    "完成".to_owned()
                                                } else {
                                                    "批量".to_owned()
                                                }
                                            },
                                            || true,
                                            move || {
                                                if batch.is_active() {
                                                    batch.exit();
                                                } else {
                                                    batch.start();
                                                }
                                            },
                                        )
                                        .test_id("batch-mode"),
                                    )
                            },
                        ))
                        .child(when(
                            move || total.get() > 1 || probe_service.batch_progress().is_some(),
                            move || batch_button(probe_service, probe_data.clone(), total),
                        )),
                ),
        )
        .child(when(
            move || show_tools.get() && batch.is_active(),
            move || batch_bar(data.clone(), filtered, batch),
        ))
        .child(when(
            move || show_tools.get() && (search_visible.get() || mode.get() != ListMode::All),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .pb_2()
                    .gap_2()
                    .child(view().flex_1().min_w_0().child(when(
                        move || search_visible.get(),
                        move || panel_search(query, focus.search),
                    )))
                    .child(list_menu(mode))
            },
        ))
        .child(dynamic(move || {
            let empty_open = empty_open.clone();
            if !show_tools.get() {
                empty_state(
                    None,
                    "添加第一个节点",
                    "",
                    view()
                        .test_id("console-panel-import")
                        .child(
                            primary_button("导入节点…", || true, move || empty_open())
                                .element_ref(&focus.import),
                        )
                        .into_element(),
                )
                .into_element()
            } else {
                crate::ui::node_row::node_list(filtered, memory, query.get().trim().to_owned())
                    .into_element()
            }
        }))
        .child(share_qr_dialog(qr))
}

fn batch_bar(
    data: DataStore,
    filtered: Memo<Rc<Vec<Node>>>,
    batch: BatchSelection,
) -> impl IntoElement {
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let count = computed(move || batch.count());
    let all_selected = computed(move || filtered.with(|rows| batch.all_selected(rows)));
    let export_data = data.clone();
    let export_toasts = toasts.clone();
    let confirm = signal(false);
    view()
        .test_id("batch-bar")
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .pb_2()
        .child(
            text(move || format!("已选 {} 个", count.get()))
                .ui_hint()
                .tabular_nums()
                .text_color(|| theme().muted_foreground),
        )
        .child(
            compact_button(
                move || {
                    if all_selected.get() {
                        "清空选择".to_owned()
                    } else {
                        "全选".to_owned()
                    }
                },
                move || filtered.with(|rows| !rows.is_empty()),
                move || filtered.with(|rows| batch.toggle_all(rows)),
            )
            .test_id("batch-select-all"),
        )
        .child(view().flex_1())
        .child(
            compact_button(
                move || "导出…".to_owned(),
                move || count.get() > 0,
                move || export_batch(&export_toasts, &export_data, &batch.selected_ids()),
            )
            .test_id("batch-export"),
        )
        .child(
            compact_button(
                move || "删除…".to_owned(),
                move || count.get() > 0,
                move || confirm.set(true),
            )
            .test_id("batch-delete"),
        )
        .child(batch_delete::dialog(confirm, data, filtered, batch, toasts))
}

fn export_batch(toasts: &Toasts, data: &DataStore, ids: &[String]) {
    let nodes = data.nodes();
    let selected: Vec<&Node> = ids
        .iter()
        .filter_map(|id| nodes.iter().find(|node| &node.id == id))
        .collect();
    if selected.is_empty() {
        toasts.info("请先选择要导出的节点");
        return;
    }
    let count = selected.len();
    let mut content = selected
        .iter()
        .map(|node| node.share_link())
        .collect::<Vec<_>>()
        .join("\n");
    content.push('\n');
    let toasts = toasts.clone();
    spawn(async move {
        save_private(
            &toasts,
            file_dialog()
                .title("批量导出分享链接（包含完整连接凭据）")
                .file_name(format!("xun-desktop-nodes-{count}.txt"))
                .button_label("导出"),
            content.into_bytes(),
            "导出失败",
            move |_| format!("已导出 {count} 个节点"),
        )
        .await;
    });
}

fn list_menu(mode: Signal<ListMode>) -> impl IntoElement {
    let label = |value| match value {
        ListMode::All => "全部",
        ListMode::ByName => "按名称",
        ListMode::Untested => "仅未检测",
        ListMode::Favorites => "仅收藏",
    };
    let mut menu = crate::ui::menu_popup(menu().align(Align::End).offset(px(4.0)), Some(144.0))
        .trigger(
            view()
                .role(AccessibilityRole::Button)
                .test_id("node-list-mode")
                .label(move || SharedString::from(format!("节点筛选与排序，{}", label(mode.get()))))
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .h_8()
                .rounded(|| px(crate::ui::radius_tile()))
                .focus_visible(crate::ui::keyboard_focus)
                .hover(|s| s.bg(|| theme().accent))
                .child(
                    text(move || label(mode.get()))
                        .text_sm()
                        .text_color(|| theme().foreground),
                )
                .child(crate::ui::icon_dynamic(
                    crate::ui::IconName::Select,
                    16.,
                    || theme().muted_foreground,
                )),
        );
    for value in [
        ListMode::All,
        ListMode::ByName,
        ListMode::Untested,
        ListMode::Favorites,
    ] {
        menu = menu.child(
            crate::ui::menu_choice(label(value), move || value == mode.get())
                .on_select(move || mode.set(value)),
        );
    }
    menu
}

fn panel_search(query: Signal<String>, field: ElementRef) -> impl IntoElement {
    let focused = signal(false);
    effect(move || {
        if focused.get() && query.with(|text| !text.is_empty()) {
            on_key_with(
                "escape",
                KeyOptions {
                    when: When::Always,
                    repeat: false,
                    ..Default::default()
                },
                move |_| query.set(String::new()),
            );
        }
    });
    view().flex_1().min_w_0().child(
        view()
            .relative()
            .child(
                text_field(query, "名称、地址或端口", "搜索节点名称、地址或端口")
                    .test_id("search")
                    .bg(|| nsh_base::theme().muted)
                    .border_color(|| nsh_base::theme().border)
                    .element_ref(&field)
                    .on_focus(move || focused.set(true))
                    .on_blur(move || focused.set(false))
                    .pr(move || {
                        px(if query.with(String::is_empty) {
                            12.0
                        } else {
                            32.0
                        })
                    })
                    .w_full()
                    .h_8(),
            )
            .child(
                view()
                    .absolute()
                    .right(px(2.0))
                    .top(px(2.0))
                    .child(clear_search(query, move || field.focus())),
            ),
    )
}

fn batch_button(
    probe_service: ProbeService,
    data: DataStore,
    total: Memo<usize>,
) -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let progress = computed(move || probe_service.batch_progress());
    compact_button(
        move || match progress.get() {
            Some((done, total)) if total > MAX_PROGRESS_DOTS => {
                format!("取消 · {done}/{total}")
            }
            Some(_) => "取消".to_owned(),
            None => "检测全部".to_owned(),
        },
        move || flow.pending().is_none() || probe_service.batch_progress().is_some(),
        move || {
            if probe_service.batch_progress().is_some() {
                probe_service.cancel_batch();
            } else {
                probes::request_all(&probe_service, &session, &data, &toasts);
            }
        },
    )
    .test_id("probe-all")
    .min_w(px(104.0))
    .flex_row_reverse()
    .gap_2()
    .accessibility_label(move || {
        Some(SharedString::from(match progress.get() {
            Some((done, total)) => {
                format!("取消检测，已完成 {done}/{total}")
            }
            None => {
                format!("检测全部 {} 个节点", total.get())
            }
        }))
    })
    .child(when(
        move || {
            progress
                .get()
                .is_none_or(|(_, total)| total <= MAX_PROGRESS_DOTS)
        },
        move || dynamic(move || batch_marks(progress.get())),
    ))
}

fn batch_marks(progress: Option<(usize, usize)>) -> AnyElement {
    if let Some((done, total)) = progress {
        return progress_dots(done, total.min(MAX_PROGRESS_DOTS)).into_element();
    }

    view()
        .flex_col()
        .gap(px(2.0))
        .pointer_events(PointerEvents::None)
        .child(progress_dots(3, 3))
        .child(progress_dots(3, 3))
        .into_element()
}

fn progress_dots(done: usize, total: usize) -> impl IntoElement {
    (0..total).fold(
        view()
            .flex_row()
            .gap(px(2.0))
            .pointer_events(PointerEvents::None),
        |row, index| {
            row.child(view().size(px(3.0)).rounded_full().bg(move || {
                if index < done {
                    crate::ui::accent::accent_primary()
                } else {
                    nsh_base::theme().muted_foreground.opacity(0.35)
                }
            }))
        },
    )
}
