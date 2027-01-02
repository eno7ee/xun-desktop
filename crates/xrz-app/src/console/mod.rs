mod desktop;
mod menu;
mod panel;
mod privacy;
mod signal_strip;
mod stage;
mod system_proxy;
pub(crate) use desktop::register;
#[cfg(test)]
pub(crate) use system_proxy::leftover_banner;
pub use system_proxy::sysproxy_choice;
mod traffic_tape;

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::TITLE_BAR_HEIGHT;
use crate::data::DataStore;
use crate::import_dialog::EditSession;
use crate::nav::Nav;
use crate::ui::Toasts;

const SPLIT_MIN_W: f32 = 860.0;
const STAGE_GROW: f32 = 6.0;
const PANEL_GROW: f32 = 5.0;
const WORKSPACE_MAX_W: f32 = 1200.0;
const DEFAULT_WIDTH: f32 = crate::DEFAULT_WINDOW_SIZE.0 as f32;
const SINGLE_MAX_W: f32 = DEFAULT_WIDTH - 2.0 * crate::ui::WORKSPACE_INSET;

#[derive(Clone, Debug, PartialEq, JsObject)]
pub struct WorkspaceLayout {
    pub compact_height: f32,
    pub split_width: f32,
    pub default_width: f32,
    pub single_max: f32,
    pub stage_max: f32,
    pub workspace_max: f32,
    pub stage_grow: f32,
    pub panel_grow: f32,
}

pub(crate) const LAYOUT: WorkspaceLayout = WorkspaceLayout {
    compact_height: crate::ui::COMPACT_HEIGHT,
    split_width: SPLIT_MIN_W,
    default_width: DEFAULT_WIDTH,
    single_max: SINGLE_MAX_W,
    stage_max: stage::STAGE_MAIN_W,
    workspace_max: WORKSPACE_MAX_W,
    stage_grow: STAGE_GROW,
    panel_grow: PANEL_GROW,
};

#[derive(Clone, Copy)]
struct PortDisclosure(Signal<Option<bool>>);

pub(crate) fn console_root() -> impl IntoElement {
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    when(move || nav.sharing(), privacy::workspace).otherwise(normal_workspace)
}

pub(crate) fn mount() {
    let data = use_context::<DataStore>().expect("DataStore");
    let nav = use_context::<Nav>().expect("Nav");
    let edit_session = use_context::<EditSession>().expect("EditSession");
    provide_context(PortDisclosure(signal(None)));
    let memory = crate::ui::node_row::ListMemory::new();
    provide_context(memory);
    let panel_state = panel::PanelState::new();
    provide_context(panel_state);
    let state_data = data.clone();
    effect(move || {
        let nodes = state_data.nodes();
        if nodes.is_empty() {
            if panel_state.expanded.get_untracked() {
                panel_state.expanded.set(false);
            }
            if !memory.query.get_untracked().is_empty() {
                memory.query.set(String::new());
            }
            if memory.mode.get_untracked() != crate::ui::node_row::ListMode::All {
                memory.mode.set(crate::ui::node_row::ListMode::All);
            }
            if untracked(|| panel_state.batch.is_active() || panel_state.batch.count() > 0) {
                panel_state.batch.exit();
            }
        } else {
            panel_state.batch.retain(nodes.as_slice());
        }
    });
    let request =
        use_context::<crate::link_hub::ImportRequest>().expect("ImportRequest context 由 App 提供");
    let import_toasts = use_context::<Toasts>().expect("Toasts");
    effect(move || {
        if !nav.sharing()
            && let Some(links) = request.take()
        {
            edit_session.begin_with_links(links, &import_toasts);
        }
    });
}

fn edit_hint(edit_session: EditSession) -> Memo<Option<String>> {
    let data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<crate::session::KernelSession>().expect("KernelSession");
    computed(move || {
        let id = edit_session.editing_id()?;
        let current = data.current_node().is_some_and(|node| node.id == id);
        (current && session.phase() == crate::session::Phase::Running)
            .then(|| "保存后重新连接才会生效".to_owned())
    })
}

fn normal_workspace() -> impl IntoElement {
    let stats_open = use_context::<PortDisclosure>().expect("PortDisclosure").0;
    let edit_session = use_context::<EditSession>().expect("EditSession");
    let toolbar_data = use_context::<DataStore>().expect("DataStore");
    let view_data = toolbar_data.clone();
    let show_add = computed(move || !toolbar_data.nodes().is_empty());
    let advanced = computed(move || view_data.console_view() == xrz_model::ConsoleView::Advanced);
    let laid_out_width = signal(SPLIT_MIN_W);
    let desktop = os().is_desktop();
    let width = computed(move || {
        nsh_core::element::desktop::window_state()
            .map(|state| state.content_bounds.size.width.0)
            .unwrap_or_else(|| laid_out_width.get())
    });
    let split = computed(move || advanced.get() && width.get() >= SPLIT_MIN_W);
    let narrow = computed(move || {
        let measured = width.get();
        advanced.get()
            && measured < SPLIT_MIN_W
            && (!desktop || (measured - DEFAULT_WIDTH).abs() > 1.0)
    });
    let nodes_open = signal(false);
    let panel_only = computed(move || narrow.get() && nodes_open.get());
    let panel_visible = computed(move || split.get() || panel_only.get());
    view()
        .test_id("console-root")
        .flex_1()
        .min_h_0()
        .flex_col()
        .on_layout(move |frame: &Bounds<Points>| laid_out_width.set(frame.size.width.0))
        .child(desktop::main_title())
        .child(
            view()
                .test_id("console-menu-row")
                .relative()
                .z_index(1)
                .w_full()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .px(px(crate::ui::WORKSPACE_INSET))
                .mt(|| {
                    px(if crate::ui::compact_height() {
                        4.0
                    } else {
                        12.0
                    })
                })
                .child(
                    view()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h(px(TITLE_BAR_HEIGHT))
                        .child(desktop::notifications()),
                )
                .child(desktop::record_entry())
                .child(when(
                    move || narrow.get(),
                    move || {
                        crate::ui::compact_button(
                            move || {
                                if nodes_open.get() {
                                    "返回控制台"
                                } else {
                                    "管理节点"
                                }
                            },
                            || true,
                            move || nodes_open.set(!nodes_open.get_untracked()),
                        )
                    },
                ))
                .child(when(
                    move || !panel_visible.get() && show_add.get(),
                    desktop::add_node,
                ))
                .child(desktop::more_menu()),
        )
        .child(
            view()
                .flex_1()
                .min_h_0()
                .flex_row()
                .min_w_0()
                .w_full()
                .max_w(px(WORKSPACE_MAX_W))
                .self_center()
                .px(px(crate::ui::WORKSPACE_INSET))
                .gap(px(crate::ui::WORKSPACE_INSET))
                .child(when(
                    move || !panel_only.get(),
                    move || {
                        view()
                            .basis(px(0.0))
                            .flex_grow(STAGE_GROW)
                            .min_w_0()
                            .min_h_0()
                            .style_with(move |style| {
                                if split.get() {
                                    style.max_w(px(stage::STAGE_MAIN_W))
                                } else if desktop && !narrow.get() {
                                    style.max_w(px(SINGLE_MAX_W))
                                } else {
                                    style
                                }
                            })
                            .child(stage::stage(stats_open, split))
                    },
                ))
                .child(when(
                    move || panel_visible.get(),
                    move || {
                        view()
                            .basis(px(0.0))
                            .flex_grow(PANEL_GROW)
                            .min_w_0()
                            .min_h_0()
                            .py(move || px(stage::stack_gap()))
                            .child(panel::panel())
                    },
                )),
        )
        .child(desktop::quick_switch())
        .child(crate::import_dialog::import_dialog(
            edit_session,
            edit_hint(edit_session),
        ))
}
