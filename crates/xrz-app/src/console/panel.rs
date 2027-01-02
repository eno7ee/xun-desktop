use std::rc::Rc;

use nsh_core::keymap::When;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::import_dialog::EditSession;
use crate::probes::{self, ProbeService};
use crate::session::KernelSession;
use crate::switch::SwitchFlow;
use crate::ui::node_row::{BatchSelection, ListMemory, ListMode, QrShare, RowFocus};
use crate::ui::{
    LIST_INSET, Toasts, Typography, card, clear_search, compact_button, empty_state,
    primary_button, save_private, text_field,
};
use nsh_base::theme;
use xrz_model::{Node, filter_nodes};

mod batch_bar;
mod batch_delete;
use batch_bar::batch_bar;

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

pub(crate) fn add_node_button(open: Rc<dyn Fn()>) -> impl IntoElement {
    crate::ui::icon_button("添加节点", crate::ui::IconName::Plus, move || open())
        .test_id("console-add-node")
}

pub(super) fn register(registry: &mut Registry) {
    registry
        .register::<NodePanelCount>()
        .register::<NodePanelActions>()
        .register::<NodeSearchToggle>()
        .register::<NodeBatchToggle>()
        .register::<NodeProbeAll>()
        .register::<NodePanelFilter>()
        .register::<NodeBatchBar>()
        .register::<NodeListBody>()
        .register::<NodeShareDialog>();
    crate::ui::node_row::register_qr(registry);
}

#[derive(Clone, Copy)]
struct PanelBody {
    memory: ListMemory,
    total: Memo<usize>,
    large: Memo<bool>,
    batch: BatchSelection,
    expanded: Signal<bool>,
    filtered: Memo<Rc<Vec<Node>>>,
    show_tools: Memo<bool>,
    search_visible: Memo<bool>,
    focus: RowFocus,
}

pub(super) fn mount() {
    let data = use_context::<DataStore>().expect("DataStore");
    let probe_service = use_context::<ProbeService>().expect("ProbeService context 由 App 提供");
    let memory = use_context::<ListMemory>().expect("ListMemory");
    let state = use_context::<PanelState>().expect("PanelState");
    let editor = use_context::<EditSession>().expect("EditSession");
    let query = memory.query;
    let mode = memory.mode;
    let size_data = data.clone();
    let total = computed(move || size_data.nodes().len());
    let large = computed(move || total.get() >= SEARCH_THRESHOLD);
    let batch = state.batch;
    provide_context(batch);
    let expanded = state.expanded;
    let qr = QrShare::new();
    provide_context(qr);
    let for_filter = data;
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
    let show_tools = computed(move || total.get() > 0);
    let search_visible = computed(move || large.get() || expanded.get() || !query.get().is_empty());
    let focus = RowFocus::new(filtered, editor, show_tools, search_visible);
    provide_context(focus);
    provide_context(PanelBody {
        memory,
        total,
        large,
        batch,
        expanded,
        filtered,
        show_tools,
        search_visible,
        focus,
    });
}

pub(super) fn surface() -> View {
    card()
        .test_id("console-panel")
        .flex_1()
        .min_h_0()
        .flex_col()
        .p(move || px(LIST_INSET))
}

pub fn panel() -> impl IntoElement {
    mount();
    surface()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .py_2()
                .flex_shrink_0()
                .child(count())
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(actions(None))
                        .child(probe_all()),
                ),
        )
        .child(selection(None))
        .child(filter())
        .child(rows(super::desktop::open_import()))
        .child(share(None))
}

#[component]
pub fn NodePanelCount() -> impl IntoElement {
    count()
}
#[component]
pub fn NodePanelActions(props: super::desktop::ContentProps) -> impl IntoElement {
    actions(Some(props.children.get()))
}
#[component]
pub fn NodeSearchToggle() -> impl IntoElement {
    search_toggle()
}
#[component]
pub fn NodeBatchToggle() -> impl IntoElement {
    batch_toggle()
}
#[component]
pub fn NodeProbeAll() -> impl IntoElement {
    probe_all()
}
#[component]
pub fn NodePanelFilter() -> impl IntoElement {
    filter()
}
#[derive(Clone, Debug, PartialEq, Props)]
pub struct BatchProps {
    pub render_summary: Prop<Option<Renderer<batch_delete::DeleteSummary>>>,
}
#[component]
pub fn NodeBatchBar(props: BatchProps) -> impl IntoElement {
    selection(props.render_summary.get())
}
#[component]
pub fn NodeListBody() -> impl IntoElement {
    rows(super::desktop::open_import())
}
#[component]
pub fn NodeShareDialog(props: super::desktop::ContentProps) -> impl IntoElement {
    share(Some(props.children.get()))
}

fn count() -> impl IntoElement {
    let body = use_context::<PanelBody>().expect("PanelBody");
    dynamic(move || {
        let total = body.total.get();
        let count = body.filtered.with(|f| f.len());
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
    })
}

fn actions(children: Option<Children>) -> impl IntoElement {
    let body = use_context::<PanelBody>().expect("PanelBody");
    when(
        move || body.show_tools.get(),
        move || {
            let group = view().flex_row().items_center().gap_1();
            match children {
                Some(content) => group.child(content),
                None => group
                    .child(search_toggle())
                    .child(super::desktop::add_node())
                    .child(batch_toggle()),
            }
        },
    )
}

fn search_toggle() -> impl IntoElement {
    let body = use_context::<PanelBody>().expect("PanelBody");
    when(
        move || !body.large.get(),
        move || {
            crate::ui::search_button(
                move || body.search_visible.get(),
                move || {
                    if body.search_visible.get_untracked() {
                        body.memory.query.set(String::new());
                        body.expanded.set(false);
                    } else {
                        body.expanded.set(true);
                        after_answer(move || body.focus.search.focus());
                    }
                },
            )
            .element_ref(&body.focus.search_toggle)
            .test_id("toggle-search")
        },
    )
}

fn batch_toggle() -> impl IntoElement {
    let body = use_context::<PanelBody>().expect("PanelBody");
    compact_button(
        move || {
            if body.batch.is_active() {
                "完成".to_owned()
            } else {
                "批量".to_owned()
            }
        },
        || true,
        move || {
            if body.batch.is_active() {
                body.batch.exit();
            } else {
                body.batch.start();
            }
        },
    )
    .test_id("batch-mode")
}

fn probe_all() -> impl IntoElement {
    let body = use_context::<PanelBody>().expect("PanelBody");
    let probe_service = use_context::<ProbeService>().expect("ProbeService");
    let data = use_context::<DataStore>().expect("DataStore");
    when(
        move || body.total.get() > 1 || probe_service.batch_progress().is_some(),
        move || batch_button(probe_service, data.clone(), body.total),
    )
}

fn selection(render: Option<Renderer<batch_delete::DeleteSummary>>) -> impl IntoElement {
    let body = use_context::<PanelBody>().expect("PanelBody");
    let data = use_context::<DataStore>().expect("DataStore");
    when(
        move || body.show_tools.get() && body.batch.is_active(),
        move || batch_bar(data.clone(), body.filtered, body.batch, render.clone()),
    )
}

fn filter() -> impl IntoElement {
    let body = use_context::<PanelBody>().expect("PanelBody");
    when(
        move || {
            body.show_tools.get()
                && (body.search_visible.get() || body.memory.mode.get() != ListMode::All)
        },
        move || {
            view()
                .flex_row()
                .items_center()
                .pb_2()
                .gap_2()
                .child(view().flex_1().min_w_0().child(when(
                    move || body.search_visible.get(),
                    move || panel_search(body.memory.query, body.focus.search),
                )))
                .child(list_menu(body.memory.mode))
        },
    )
}

fn rows(empty_open: Rc<dyn Fn()>) -> impl IntoElement {
    let body = use_context::<PanelBody>().expect("PanelBody");
    dynamic(move || {
        let empty_open = empty_open.clone();
        if !body.show_tools.get() {
            empty_state(
                None,
                "添加第一个节点",
                "",
                view()
                    .test_id("console-panel-import")
                    .child(
                        primary_button("导入节点…", || true, move || empty_open())
                            .element_ref(&body.focus.import),
                    )
                    .into_element(),
            )
            .into_element()
        } else {
            crate::ui::node_row::node_list(
                body.filtered,
                body.memory,
                body.memory.query.get().trim().to_owned(),
            )
            .into_element()
        }
    })
}

fn share(children: Option<Children>) -> impl IntoElement {
    crate::ui::node_row::share_qr_dialog(use_context().expect("QrShare"), children)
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
    let menu = crate::ui::dropdown_menu(Align::End, Some(144.0)).trigger(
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
    let modes = [
        ListMode::All,
        ListMode::ByName,
        ListMode::Untested,
        ListMode::Favorites,
    ];
    nsh_ui::theme_scope()
        .tokens(
            nsh_ui::ScopeTokens::new()
                .set("menu-item-check-side", 1)
                .set("menu-item-check-size-md", 14),
        )
        .child(menu.child(crate::ui::menu_choices::dropdown_radio_options(
            modes.map(|value| (value, None, label(value))),
            move || mode.get(),
            move |value| mode.set(value),
        )))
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
