use std::rc::Rc;

use nsh_base::{alert_dialog, checkbox, menu, menu_item, theme};
use nsh_core::prelude::*;

mod qr;
pub(crate) use qr::{QrShare, share_qr_dialog};

use crate::data::DataStore;
use crate::import_dialog::EditSession;
use crate::nav::Nav;
use crate::probes::{NodeProbe, ProbeService, ProbeState, ReadingAge, probe_summary};
use crate::session::{KernelSession, Phase};
use crate::switch;
use crate::switch::SwitchFlow;
use crate::ui::{
    IconName, Toasts, Typography, VisualRole, accent, copy_with_toast, destructive_color,
    focus_fill, hover_tooltip, icon_button, icons::favorite_star, list_row, menu_item_surface,
    menu_popup, menu_separator, menu_text, primary_focus, save_private, success_color,
    warning_color,
};
use xrz_model::Node;

const NODE_ROW_H: f32 = 68.0;
const SELECTION_WIDTH: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListMode {
    All,
    ByName,
    Untested,
    Favorites,
}

#[derive(Clone, Copy)]
pub(crate) struct BatchSelection {
    active: Signal<bool>,
    selected: Signal<Vec<String>>,
}

impl BatchSelection {
    pub(crate) fn new() -> Self {
        Self {
            active: signal(false),
            selected: signal(Vec::new()),
        }
    }

    pub(crate) fn count(self) -> usize {
        self.selected.with(Vec::len)
    }

    pub(crate) fn selected_ids(self) -> Vec<String> {
        self.selected.get_untracked()
    }

    pub(crate) fn is_active(self) -> bool {
        self.active.get()
    }

    pub(crate) fn start(self) {
        self.selected.set(Vec::new());
        self.active.set(true);
    }

    pub(crate) fn exit(self) {
        self.selected.set(Vec::new());
        self.active.set(false);
    }

    pub(crate) fn is_selected(self, id: &str) -> bool {
        self.selected
            .with(|ids| ids.iter().any(|entry| entry == id))
    }

    pub(crate) fn set_selected(self, id: &str, selected: bool) {
        let mut next = self.selected.get();
        let index = next.iter().position(|entry| entry.as_str() == id);
        match (selected, index) {
            (true, None) => next.push(id.to_owned()),
            (false, Some(index)) => {
                next.remove(index);
            }
            _ => {}
        }
        self.selected.set(next);
    }

    pub(crate) fn toggle(self, id: &str) {
        let selected = self.is_selected(id);
        self.set_selected(id, !selected);
    }

    pub(crate) fn all_selected(self, rows: &[Node]) -> bool {
        self.selected.with(|ids| {
            if rows.is_empty() || ids.len() < rows.len() {
                return false;
            }
            let selected: std::collections::HashSet<_> = ids.iter().collect();
            rows.iter().all(|node| selected.contains(&node.id))
        })
    }

    pub(crate) fn toggle_all(self, rows: &[Node]) {
        if rows.is_empty() || !self.is_active() {
            return;
        }
        self.selected.set(if self.all_selected(rows) {
            Vec::new()
        } else {
            rows.iter().map(|node| node.id.clone()).collect()
        });
    }

    pub(crate) fn retain(self, existing: &[Node]) {
        let mut ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let existing: std::collections::HashSet<_> = existing.iter().map(|node| &node.id).collect();
        ids.retain(|id| existing.contains(id));
        self.selected.set(ids);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ListMemory {
    pub query: Signal<String>,
    pub mode: Signal<ListMode>,
    all: Signal<Option<String>>,
    results: Signal<Option<(String, String)>>,
}

impl ListMemory {
    pub(crate) fn new() -> Self {
        Self {
            query: signal(String::new()),
            mode: signal(ListMode::All),
            all: signal(None),
            results: signal(None),
        }
    }

    fn first(self, query: &str) -> Option<String> {
        if query.is_empty() {
            self.all.get_untracked()
        } else {
            self.results
                .get_untracked()
                .filter(|(key, _)| key == query)
                .map(|(_, id)| id)
        }
    }

    fn remember(self, query: &str, id: String) {
        if query.is_empty() {
            self.all.set(Some(id));
        } else {
            self.results.set(Some((query.to_owned(), id)));
        }
    }
}

#[derive(Clone, PartialEq)]
enum FocusTarget {
    Row(String),
    Fallback,
}

#[derive(Clone, Copy)]
pub(crate) struct RowFocus {
    rows: Memo<Rc<Vec<Node>>>,
    target: Signal<Option<FocusTarget>>,
    pub search: ElementRef,
    pub search_toggle: ElementRef,
    pub import: ElementRef,
}

impl RowFocus {
    pub(crate) fn new(
        rows: Memo<Rc<Vec<Node>>>,
        editor: EditSession,
        has_nodes: Memo<bool>,
        search_visible: Memo<bool>,
    ) -> Self {
        let focus = Self {
            rows,
            target: signal(None),
            search: element_ref(),
            search_toggle: element_ref(),
            import: element_ref(),
        };
        let editing = signal(None);
        effect(move || {
            if let Some(id) = editor.active_edit() {
                editing.set(Some(id));
            } else if let Some(id) = editing.get_untracked() {
                editing.set(None);
                focus.restore(Some(id));
            }
        });
        effect(move || {
            if let Some(request) = focus.target.get() {
                after_answer(move || {
                    if focus.target.get_untracked().as_ref() == Some(&request) {
                        focus.target.set(None);
                        if !has_nodes.get_untracked() {
                            focus.import.focus();
                        } else if search_visible.get_untracked() {
                            focus.search.focus();
                        } else {
                            focus.search_toggle.focus();
                        }
                    }
                });
            }
        });
        focus
    }

    fn neighbor(self, id: &str) -> Option<String> {
        self.rows.with_untracked(|rows| {
            let index = rows.iter().position(|n| n.id == id)?;
            rows.get(index + 1)
                .or_else(|| index.checked_sub(1).and_then(|i| rows.get(i)))
                .map(|n| n.id.clone())
        })
    }

    fn restore(self, id: Option<String>) {
        self.target
            .set(Some(id.map_or(FocusTarget::Fallback, FocusTarget::Row)));
    }

    fn bind(self, node: Memo<Option<Node>>) -> ElementRef {
        let row = element_ref();
        effect(move || {
            if let Some(FocusTarget::Row(id)) = self.target.get()
                && node.with(|n| n.as_ref().is_some_and(|n| n.id == id))
            {
                self.target.set(None);
                after_answer(move || row.focus());
            }
        });
        row
    }
}

pub(crate) fn node_list(
    filtered: Memo<Rc<Vec<Node>>>,
    memory: ListMemory,
    query: String,
) -> impl IntoElement {
    let mode = memory.mode.get();
    let empty_label = match mode {
        ListMode::Favorites if query.is_empty() => Some("暂无收藏节点"),
        ListMode::Untested => Some("没有符合条件的未检测节点"),
        _ => None,
    };
    let first = (mode == ListMode::All)
        .then(|| memory.first(&query))
        .flatten()
        .and_then(|id| filtered.with_untracked(|rows| rows.iter().position(|n| n.id == id)))
        .unwrap_or(0);
    let list_ref = element_ref();
    if first > 0 {
        after_answer(move || {
            list_ref.scroll_to_index(first as u32, percentage(0.0), px(0.0), false)
        });
    }
    list(
        move || filtered.with(|f| f.len()),
        move |at| {
            let node = computed(move || filtered.with(|f| f.get(at.index()).cloned()));
            node_row(node)
        },
    )
    .test_id("node-list")
    .element_ref(&list_ref)
    .initial_scroll_index(first)
    .viewability(Viewability {
        item_visible_threshold: Some(percentage(0.5)),
        ..Default::default()
    })
    .on_viewable_items_change(move |visible: &ViewableItems| {
        if let Some((index, _)) = visible.viewable
            && mode == ListMode::All
            && memory.mode.get_untracked() == mode
            && memory.query.with_untracked(|q| q.trim() == query)
            && let Some(id) = filtered.with_untracked(|rows| rows.get(index).map(|n| n.id.clone()))
        {
            memory.remember(&query, id);
        }
    })
    .keys(move || filtered.with(|f| f.iter().map(|n| n.id.clone()).collect::<Vec<_>>()))
    .estimated_item_size(px(NODE_ROW_H))
    .empty(if let Some(label) = empty_label {
        text(label)
            .ui_hint()
            .px_3()
            .py_2()
            .text_color(|| theme().muted_foreground)
            .into_element()
    } else {
        crate::ui::no_matching_nodes().into_element()
    })
    .flex_1()
    .min_h_0()
}

pub(crate) fn node_row(node: Memo<Option<Node>>) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let probe_service = use_context::<ProbeService>().expect("ProbeService context 由 App 提供");
    let batch = use_context::<BatchSelection>();
    let is_favorite = {
        let data = data.clone();
        computed(move || node.get().is_some_and(|n| data.is_favorite(&n.id)))
    };
    let is_pinned = {
        let data = data.clone();
        computed(move || node.get().is_some_and(|n| data.is_pinned(&n.id)))
    };
    let tick = use_context::<crate::probes::RelativeTimeTick>()
        .expect("RelativeTimeTick context 由 App 提供");

    let editor = use_context::<EditSession>().expect("EditSession");
    let change = computed(move || node.with(|n| n.as_ref().and_then(|n| editor.receipt(&n.id))));
    let is_current = {
        let data = data.clone();
        computed(move || match node.get() {
            Some(n) => data.current_node().is_some_and(|c| c.id == n.id),
            None => false,
        })
    };
    let is_switching = {
        let flow = flow.clone();
        computed(move || match node.get() {
            Some(n) => flow.is_switching_to(&n.id),
            None => false,
        })
    };
    let second_line = dynamic(move || {
        let _beat = tick.nonce();
        let Some(n) = node.get() else {
            return view().into_element();
        };
        let address = address_line(&n);
        let mut line = view().flex_row().items_center().gap_2().min_w_0().child(
            text(address)
                .flex_1()
                .ui_data()
                .number_of_lines(1u32)
                .text_overflow(nsh_core::EllipsizeMode::Middle)
                .min_w_0()
                .text_color(move || theme().muted_foreground),
        );
        if let Some(probe) = probe_service.state_of(&n.id)
            && let Some(at) = probe.at
            && !matches!(probe.state, ProbeState::Running(_))
            && probe.age() == crate::probes::ReadingAge::Recent
        {
            line = line.child(
                text(format!("· {}", crate::probes::relative_label(at)))
                    .text_xs()
                    .flex_shrink_0()
                    .text_color(move || theme().muted_foreground),
            );
        }
        line.into_element()
    });

    let reading = computed(move || node.get().and_then(|n| probe_service.state_of(&n.id)));
    let status = computed(move || {
        tick.nonce();
        reading.with(|probe| node_status(probe.as_ref()))
    });

    let blocker = {
        let (flow, session) = (flow.clone(), session.clone());
        computed(move || {
            if batch.is_some_and(BatchSelection::is_active) {
                None
            } else {
                flow.switch_blocker(&session)
            }
        })
    };
    let action_hint = {
        let session = session.clone();
        computed(move || {
            if batch.is_some_and(BatchSelection::is_active) {
                Some("切换选择".to_owned())
            } else if let Some(reason) = blocker.get() {
                Some(reason.to_owned())
            } else if !is_current.get() && session.phase() == Phase::Running {
                Some(switch::RUNTIME_SWITCH_COST.to_owned())
            } else {
                None
            }
        })
    };
    let row_tooltip = {
        hover_tooltip(move || {
            let Some(n) = node.get() else {
                return String::new();
            };
            let address = format!("{}\n{}", n.name, address_line(&n));
            let probe = reading.get();
            let base = match &probe {
                Some(probe) => {
                    let mut base =
                        format!("{address}\n{}", super::latency::probe_target(probe.mode));
                    if let Some(at) = probe.recorded_at() {
                        base.push_str(&format!("\n{at}"));
                    }
                    if let ProbeState::Done(report) = &probe.state {
                        base.push_str(&format!("\n{}", crate::probes::details(report)));
                    }
                    if let ProbeState::Failed(reason) = &probe.state {
                        base.push_str(&format!("\n检测失败：{reason}"));
                    }
                    base
                }
                None => address,
            };
            if let Some(hint) = action_hint.get() {
                format!("{base}\n{hint}")
            } else {
                base
            }
        })
    };
    let row_focus = use_context::<RowFocus>().expect("RowFocus").bind(node);
    let row_description = move || {
        let (label, _) = status.get();
        let mut description = if is_current.get() {
            format!("当前节点 · {label}")
        } else {
            label.to_owned()
        };
        if let Some(hint) = action_hint.get() {
            description.push_str(" · ");
            description.push_str(&hint);
        }
        Some(description)
    };

    view()
        .relative()
        .my(px(2.0))
        .rounded(move || px(crate::ui::radius_row()))
        .bg(move || {
            if change.get().is_some() {
                crate::ui::accent::accent_primary().opacity(0.16)
            } else {
                super::surface::selection_fill(is_current.get())
            }
        })
        .transition_colors()
        .duration(crate::ui::motion::feedback)
        .flex_row()
        .items_center()
        .gap_1()
        .pr_1()
        .tooltip(row_tooltip)
        .child(when(
            move || batch.is_some_and(BatchSelection::is_active),
            move || {
                let batch = batch.expect("checked above");
                let checked =
                    computed(move || node.get().is_some_and(|n| batch.is_selected(&n.id)));
                checkbox()
                    .group()
                    .test_id("node-select")
                    .checked(move || checked.get())
                    .on_change(move |next: &bool| {
                        if let Some(n) = node.get() {
                            batch.set_selected(&n.id, *next);
                        }
                    })
                    .accessibility_label(move || {
                        Some(SharedString::from(match node.get() {
                            Some(n) => format!("选择 {}", n.name),
                            None => "选择节点".to_owned(),
                        }))
                    })
                    .flex_shrink_0()
                    .ml_2()
                    .size(px(20.0))
                    .items_center()
                    .justify_center()
                    .indicator_style(move |s| {
                        s.size(px(16.0))
                            .rounded(px(4.0))
                            .border_1()
                            .items_center()
                            .justify_center()
                            .bg(move || {
                                if checked.get() {
                                    accent::accent_primary()
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .group_focus_visible(move |s| {
                                s.bg(move || {
                                    if checked.get() {
                                        primary_focus()
                                    } else {
                                        focus_fill()
                                    }
                                })
                            })
                    })
                    .indicator_class("border-input")
                    .indicator(
                        text("\u{2713}")
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().primary_foreground)
                            .style_when(move || !checked.get(), |s| s.opacity(0.0)),
                    )
            },
        ))
        .child(
            view().flex_1().min_w_0().child(
                list_row(
                    move || is_current.get(),
                    move || blocker.get().is_none(),
                    {
                        let data = data.clone();
                        let session = session.clone();
                        let flow = flow.clone();
                        let toasts = toasts.clone();
                        move || {
                            if let Some(batch) = batch.filter(|batch| batch.is_active()) {
                                if let Some(n) = node.get() {
                                    batch.toggle(&n.id);
                                }
                                return;
                            }
                            if let Some(n) = node.get() {
                                switch::execute_switch(&data, &session, &flow, &toasts, n.id);
                            }
                        }
                    },
                    row_description,
                    view()
                        .flex_1()
                        .min_w_0()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(node_status_dot(is_current, status))
                        .child(
                            view()
                                .flex_1()
                                .min_w_0()
                                .flex_col()
                                .gap(px(2.0))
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
                                                    text(move || {
                                                        node.get()
                                                            .map(|n| n.name.clone())
                                                            .unwrap_or_default()
                                                    })
                                                    .test_id("node-row-name")
                                                    .flex_shrink(1.0)
                                                    .ui_label()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(move || theme().foreground),
                                                )
                                                .child(
                                                    favorite_star(move || is_favorite.get())
                                                        .test_id("node-favorite"),
                                                ),
                                        )
                                        .child(when(
                                            move || is_pinned.get(),
                                            || {
                                                text("置顶")
                                                    .test_id("node-pinned")
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .text_color(warning_color)
                                            },
                                        ))
                                        .child(badges(is_switching, change)),
                                )
                                .child(second_line),
                        )
                        .child(super::latency::probe_column(move || reading.get())),
                )
                .min_h(px(NODE_ROW_H - 4.0))
                .element_ref(&row_focus),
            ),
        )
        .child(dynamic(move || row_menu(node).into_element()))
}

fn node_status(probe: Option<&NodeProbe>) -> (&'static str, VisualRole) {
    let Some(probe) = probe else {
        return ("未检测", VisualRole::Muted);
    };
    let age = probe.age();
    if age != ReadingAge::Recent {
        return (age.label(), VisualRole::Muted);
    }
    match &probe.state {
        ProbeState::Running(_) => ("检测中", VisualRole::Active),
        ProbeState::Failed(_) => ("检测失败", VisualRole::Destructive),
        ProbeState::Done(report) => probe_summary(report),
    }
}

fn node_status_dot(
    current: Memo<bool>,
    status: Memo<(&'static str, VisualRole)>,
) -> impl IntoElement {
    let tint = move || super::role_color(status.get().1);
    view()
        .relative()
        .size(px(SELECTION_WIDTH))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .pointer_events(PointerEvents::None)
        .child(when(
            move || current.get(),
            move || {
                let halo = view()
                    .test_id("node-selected")
                    .absolute()
                    .size(px(SELECTION_WIDTH))
                    .rounded_full()
                    .bg(move || tint().opacity(0.2))
                    .transition_colors()
                    .duration(super::motion::feedback);
                if reduce_motion() {
                    halo
                } else {
                    halo.bind_motion(&motion().entering(super::motion::notice_entry()))
                }
            },
        ))
        .child(
            view()
                .test_id("node-status-dot")
                .size(px(8.0))
                .rounded_full()
                .bg(tint)
                .transition_colors()
                .duration(super::motion::feedback),
        )
}

pub(crate) fn address_line(node: &Node) -> String {
    format!(
        "{}{}",
        node.endpoint(),
        crate::ui::security_suffix(&node.security)
    )
}

fn badges(is_switching: Memo<bool>, change: Memo<Option<&'static str>>) -> impl IntoElement {
    when(
        move || is_switching.get() || change.get().is_some(),
        move || {
            text(move || {
                if is_switching.get() {
                    "切换中"
                } else {
                    change.get().unwrap_or_default()
                }
            })
            .flex_shrink_0()
            .text_xs()
            .text_color(move || {
                if is_switching.get() {
                    warning_color()
                } else {
                    success_color()
                }
            })
        },
    )
}

fn row_menu(node: Memo<Option<Node>>) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let probes = use_context::<ProbeService>().expect("ProbeService context 由 App 提供");
    let edit_session = use_context::<EditSession>().expect("EditSession context 由控制台提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let qr_share = use_context::<QrShare>();
    let nav = use_context::<Nav>();
    let menu_test_id = node
        .get()
        .map(|n| format!("row-menu-{}", n.id))
        .unwrap_or_default();

    let copy_item = {
        let toasts = toasts.clone();
        menu_text("复制分享链接").on_select(move || {
            if let Some(n) = node.get() {
                copy_with_toast(&toasts, n.share_link(), "已复制分享链接");
            }
        })
    };
    let qr_item = qr_share.map(|qr| {
        menu_text("分享二维码…")
            .test_id("row-menu-qr")
            .on_select(move || {
                if let Some(n) = node.get() {
                    qr.open(n);
                }
            })
    });
    let export_item = {
        let toasts = toasts.clone();
        menu_text("导出分享链接…").on_select(move || {
            if let Some(n) = node.get() {
                export_share_link(&toasts, &n);
            }
        })
    };
    let favorite_item = {
        let label_data = data.clone();
        let action_data = data.clone();
        let toasts = toasts.clone();
        menu_item_surface(menu_item())
            .test_id("row-menu-favorite")
            .child(
                text(move || {
                    if node.get().is_some_and(|n| label_data.is_favorite(&n.id)) {
                        "取消收藏"
                    } else {
                        "收藏节点"
                    }
                })
                .text_sm()
                .text_color(|| theme().foreground),
            )
            .on_select(move || {
                let Some(n) = node.get() else {
                    return;
                };
                let next = !action_data.is_favorite(&n.id);
                if let Err(message) = action_data.set_favorite(&n.id, next) {
                    toasts.failure("收藏失败", message);
                }
            })
    };
    let pinned_item = {
        let label_data = data.clone();
        let action_data = data.clone();
        let toasts = toasts.clone();
        menu_item_surface(menu_item())
            .test_id("row-menu-pin")
            .child(
                text(move || {
                    if node.get().is_some_and(|n| label_data.is_pinned(&n.id)) {
                        "取消置顶"
                    } else {
                        "置顶节点"
                    }
                })
                .text_sm()
                .text_color(|| theme().foreground),
            )
            .on_select(move || {
                let Some(n) = node.get() else {
                    return;
                };
                let next = !action_data.is_pinned(&n.id);
                if let Err(message) = action_data.set_pinned(&n.id, next) {
                    toasts.failure("置顶失败", message);
                }
            })
    };
    let probe_item = {
        let (session, flow, toasts, data) =
            (session.clone(), flow.clone(), toasts.clone(), data.clone());
        menu_text("检测连通")
            .test_id("row-menu-probe")
            .on_select(move || {
                if let Some(n) = node.get() {
                    let switching = flow.pending().is_some();
                    crate::probes::request(&probes, &n, &session, &data, &toasts, switching);
                }
            })
    };
    let add_rule_item = menu_text("为此节点添加规则…")
        .test_id("row-menu-add-rule")
        .disabled(move || nav.is_none_or(Nav::sharing))
        .on_select(move || {
            let Some(n) = node.get() else {
                return;
            };
            if let Some(nav) = nav {
                nav.rule_for_node(n.id);
            }
        });
    let edit_item = {
        menu_text("编辑…").on_select(move || {
            let Some(n) = node.get() else {
                return;
            };
            edit_session.begin(&n);
        })
    };
    let delete_item = {
        let check_data = data.clone();
        let check_session = session.clone();
        let check_flow = flow.clone();
        let label_data = data.clone();
        menu_item_surface(menu_item())
            .child(
                text(move || {
                    if node
                        .get()
                        .is_some_and(|n| label_data.rule_reference_reason(&n.id).is_some())
                    {
                        "删除节点…（被规则使用）"
                    } else {
                        "删除节点…"
                    }
                })
                .text_sm()
                .text_color(destructive_color()),
            )
            .test_id("row-menu-delete")
            .disabled(move || {
                node.get().is_some_and(|n| {
                    check_flow.protects_node(&check_session, &n.id)
                        || check_data
                            .deletion_blocked_reason(&n.id, check_session.holds_selection())
                            .is_some()
                        || check_data.rule_reference_reason(&n.id).is_some()
                })
            })
            .on_select(move || {
                if let Some(n) = node.get() {
                    confirm_delete(&data, &toasts, &n, &session);
                }
            })
    };

    let mut m = menu_popup(menu().offset(px(4.0)).align(Align::End), None);
    m = m
        .trigger(
            icon_button(IconName::Ellipsis)
                .label(move || {
                    node.get()
                        .map(|n| format!("{} 的更多操作", n.name))
                        .unwrap_or_else(|| "节点的更多操作".to_owned())
                })
                .test_id(&menu_test_id),
        )
        .child(copy_item);
    if let Some(qr_item) = qr_item {
        m = m.child(qr_item);
    }
    m.child(export_item)
        .child(probe_item)
        .child(add_rule_item)
        .child(menu_separator())
        .child(favorite_item)
        .child(pinned_item)
        .child(menu_separator())
        .child(edit_item)
        .child(delete_item)
}

fn export_share_link(toasts: &Toasts, node: &Node) {
    let link = node.share_link();
    let file_name = suggested_export_name(&node.name);
    let toasts = toasts.clone();
    spawn(async move {
        save_private(
            &toasts,
            file_dialog()
                .title("导出分享链接（包含完整连接凭据）")
                .file_name(file_name)
                .button_label("导出"),
            link.into_bytes(),
            "导出失败",
            |_| "已导出分享链接".to_owned(),
        )
        .await;
    });
}

fn suggested_export_name(name: &str) -> String {
    const MAX_CHARS: usize = 60;
    const FALLBACK: &str = "xun-desktop-node.txt";
    let mut sanitized = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '.' | '_') {
            sanitized.push(ch);
        } else {
            sanitized.push('_');
        }
    }
    let stem = sanitized.trim();
    let stem: String = stem.chars().take(MAX_CHARS).collect();
    let stem = stem.trim();
    if stem.is_empty() || stem.chars().all(|ch| ch == '_') {
        FALLBACK.to_owned()
    } else {
        format!("{stem}.txt")
    }
}

fn confirm_delete(data: &DataStore, toasts: &Toasts, node: &Node, session: &KernelSession) {
    let focus = use_context::<RowFocus>().expect("RowFocus");
    let probes = use_context::<ProbeService>().expect("ProbeService");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow");
    let node_id = node.id.clone();
    let node_name = node.name.clone();
    let data = data.clone();
    let toasts = toasts.clone();
    if let Some(reason) = data.deletion_blocked_reason(&node_id, session.holds_selection()) {
        toasts.info(reason);
        return;
    }
    if let Some(reason) = data.rule_reference_reason(&node_id) {
        toasts.info(reason);
        return;
    }
    let session = session.clone();
    let consequence = if data
        .current_node()
        .is_some_and(|current| current.id == node_id)
    {
        "删除后将清空当前选择，不会自动切换到其他节点。"
    } else {
        "仅从本机移除这个节点，当前选择不变。"
    };
    let description = format!("{}\n{consequence}", node.endpoint());
    spawn(async move {
        let answer = alert_dialog()
            .title(format!("删除“{node_name}”？"))
            .description(description)
            .cancel("cancel", "取消")
            .destructive("delete", "删除")
            .show()
            .await;
        if matches!(answer, Ok(result) if result.action.as_deref() == Some("delete")) {
            if flow.protects_node(&session, &node_id) {
                toasts.info(crate::data::DELETE_SWITCHING_NODE);
                return;
            }
            let next = focus.neighbor(&node_id);
            match data.delete_node(&node_id, session.holds_selection()) {
                Ok(()) => {
                    probes.forget_target(&node_id);
                    focus.restore(next);
                    toasts.info(format!("已删除 {node_name}"));
                }
                Err(message) if !data.nodes().iter().any(|node| node.id == node_id) => {
                    probes.forget_target(&node_id);
                    focus.restore(next);
                    toasts.failure("节点已删除，但后续清理失败", message);
                }
                Err(message) => toasts.failure("删除失败", message),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{NodeProbe, ProbeState, VisualRole, node_status, suggested_export_name};

    #[test]
    fn stale_select_all_with_no_matches_preserves_hidden_ids() {
        let runtime = nsh_core::element::reactive::Runtime::default();
        let _entered = runtime.enter();
        nsh_core::prelude::Owner::detached().run(|| {
            let batch = super::BatchSelection::new();
            batch.start();
            batch.set_selected("hidden", true);
            assert!(!batch.all_selected(&[]));
            batch.toggle_all(&[]);
            assert_eq!(batch.selected_ids(), ["hidden"]);
        });
    }

    #[test]
    fn status_distinguishes_link_health_from_tcp_speed_and_stale_readings() {
        use std::time::{Duration, SystemTime};
        use xrz_core::connectivity::{PingOutcome, ProbeReport, TcpOutcome, TunnelOutcome};

        let now = SystemTime::now();
        let mut probe = NodeProbe {
            mode: xrz_model::settings::ProbeMode::Quick,
            at: Some(now),
            state: ProbeState::Done(ProbeReport {
                tunnel_probes_exit: false,
                icmp: PingOutcome::Skipped,
                tcp: TcpOutcome::Connected {
                    rtt: Duration::from_millis(145),
                },
                tunnel: Some(TunnelOutcome::Connected {
                    rtt: Duration::from_millis(531),
                }),
            }),
        };
        assert_eq!(node_status(Some(&probe)).1, VisualRole::Success);
        probe.at = Some(now - crate::probes::STALE_AFTER);
        assert_eq!(node_status(Some(&probe)).1, VisualRole::Muted);
        probe.at = Some(now);
        if let ProbeState::Done(report) = &mut probe.state {
            report.tunnel = None;
            report.tcp = TcpOutcome::TimedOut;
        }
        assert_eq!(node_status(Some(&probe)).1, VisualRole::Destructive);
    }

    #[test]
    fn export_name_keeps_safe_characters() {
        assert_eq!(
            suggested_export_name("香港 IPLC 01_A.ipv4"),
            "香港 IPLC 01_A.ipv4.txt"
        );
    }

    #[test]
    fn export_name_replaces_separators_and_illegal_characters() {
        assert_eq!(
            suggested_export_name("a/b\\c:d*e?f\"g<h>i|j\x01k"),
            "a_b_c_d_e_f_g_h_i_j_k.txt"
        );
        assert_eq!(suggested_export_name("节点.\"x"), "节点._x.txt");
    }

    #[test]
    fn export_name_trims_and_falls_back_when_empty() {
        assert_eq!(suggested_export_name("  日本·东京  "), "日本_东京.txt");
        assert_eq!(suggested_export_name("///"), "xun-desktop-node.txt");
        assert_eq!(suggested_export_name(""), "xun-desktop-node.txt");
    }

    #[test]
    fn export_name_caps_length_by_characters() {
        let long = "节".repeat(61);
        let suggested = suggested_export_name(&long);
        let stem = suggested.strip_suffix(".txt").unwrap();
        assert_eq!(stem.chars().count(), 60);

        let long = format!("{} ", "a".repeat(60));
        let suggested = suggested_export_name(&long);
        let stem = suggested.strip_suffix(".txt").unwrap();
        assert_eq!(stem.chars().count(), 60);
        assert!(!stem.ends_with(' '), "截断后不应残留尾部空白");
    }
}
