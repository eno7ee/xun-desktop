use std::collections::HashSet;
use std::rc::Rc;

use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::Node;

use crate::data::DataStore;
use crate::nav::Nav;
use crate::probes::ProbeService;
use crate::session::KernelSession;
use crate::switch::SwitchFlow;
use crate::ui::node_row::BatchSelection;
use crate::ui::{
    Toasts, Typography, app_dialog_named, default_button, destructive_button, dialog_card,
    dialog_max_height,
};

struct BatchDelete {
    data: DataStore,
    session: KernelSession,
    flow: SwitchFlow,
    probes: ProbeService,
    toasts: Toasts,
    batch: BatchSelection,
    filtered: Memo<Rc<Vec<Node>>>,
    nav: Option<Nav>,
}

#[derive(PartialEq)]
struct Entry {
    node: Node,
    current: bool,
    hidden: bool,
    reason: Option<String>,
}

impl BatchDelete {
    fn preview(&self) -> Vec<Entry> {
        let ids: HashSet<_> = self.batch.selected_ids().into_iter().collect();
        let current = self.data.settings().current_node;
        let held = self.session.holds_selection();
        let rows = self.filtered.get();
        let visible: HashSet<_> = rows.iter().map(|node| &node.id).collect();
        self.data
            .nodes()
            .iter()
            .filter(|node| ids.contains(&node.id))
            .map(|node| Entry {
                node: node.clone(),
                current: current.as_ref() == Some(&node.id),
                hidden: !visible.contains(&node.id),
                reason: self.data.batch_delete_reason(
                    &node.id,
                    held,
                    self.flow.protects_node(&self.session, &node.id),
                ),
            })
            .collect()
    }

    fn execute(&self, preview: &[Entry]) {
        let ids = self.batch.selected_ids();
        if ids.len() != preview.len() || self.preview() != preview {
            self.batch.retain(&self.data.nodes());
            self.toasts.info("节点或删除范围已变化，未删除。请重新核对");
            return;
        }
        let protected = ids
            .iter()
            .filter(|id| self.flow.protects_node(&self.session, id))
            .cloned()
            .collect::<Vec<_>>();
        match self
            .data
            .delete_nodes(&ids, self.session.holds_selection(), &protected)
        {
            Ok(report) => {
                for id in &report.deleted {
                    self.probes.forget_target(id);
                }
                self.batch.retain(&self.data.nodes());
                let deleted = report.deleted.len();
                let kept = report.skipped.len();
                let message = if kept == 0 {
                    format!("已删除 {deleted} 个节点")
                } else {
                    format!("已删除 {deleted} 个节点，已保留 {kept} 个节点")
                };
                self.toasts.info(message);
                if let Some(error) = report.pref_error {
                    self.toasts.failure("节点已删除，但后续清理失败", error);
                }
            }
            Err(message) => self.toasts.failure("批量删除失败", message),
        }
    }
}

#[derive(Clone, Debug, PartialEq, JsObject)]
pub struct DeleteSummary {
    pub counts: String,
    pub consequence: String,
}

pub(super) fn dialog(
    open: Signal<bool>,
    data: DataStore,
    filtered: Memo<Rc<Vec<Node>>>,
    batch: BatchSelection,
    toasts: Toasts,
    render: Option<Renderer<DeleteSummary>>,
) -> impl IntoElement {
    let request = Rc::new(BatchDelete {
        data,
        filtered,
        batch,
        toasts,
        session: use_context().expect("KernelSession"),
        flow: use_context().expect("SwitchFlow"),
        probes: use_context().expect("ProbeService"),
        nav: use_context(),
    });
    app_dialog_named(
        open,
        || "批量删除节点".to_owned(),
        move || {
            let request = request.clone();
            let preview = untracked(|| request.preview());
            let total = preview.len();
            let hidden = preview.iter().filter(|row| row.hidden).count();
            let kept = preview.iter().filter(|row| row.reason.is_some()).count();
            let deleted = total - kept;
            let effect = if preview
                .iter()
                .any(|row| row.current && row.reason.is_none())
            {
                "删除后将清空当前选择，不会自动切换到其他节点。"
            } else {
                "当前选择不变。"
            };
            let rows = view().flex_col().gap_3().children(
                preview
                    .iter()
                    .enumerate()
                    .map(|(index, row)| entry(index, row, request.nav)),
            );
            let summary = format!(
                "已选 {total} 个（筛选外 {hidden} 个） · 将删除 {deleted} 个 · 保留 {kept} 个"
            );
            let confirm = destructive_button(
                format!("删除 {deleted} 个节点"),
                move || deleted > 0,
                move || {
                    if open.get_untracked() && deleted > 0 {
                        open.set(false);
                        request.execute(&preview);
                    }
                },
            );
            let card = dialog_card()
                .test_id("batch-delete-card")
                .w(|| px((window().width.0 - 32.0).clamp(0.0, 520.0)))
                .h(move || px(dialog_max_height().min(216.0 + total as f32 * 72.0)));
            let card = match &render {
                Some(render) => card.child(
                    render
                        .render(
                            "summary",
                            DeleteSummary {
                                counts: summary,
                                consequence: effect.into(),
                            },
                        )
                        .flex_shrink_0(),
                ),
                None => card
                    .child(
                        text("批量删除节点")
                            .ui_title()
                            .text_color(|| theme().foreground),
                    )
                    .child(text(summary).ui_label().text_color(|| theme().foreground))
                    .child(
                        text(effect)
                            .ui_hint()
                            .text_color(|| theme().muted_foreground),
                    ),
            };
            let card = card
                .child(
                    scroll()
                        .test_id("batch-delete-list")
                        .flex_1()
                        .min_h_0()
                        .child(rows),
                )
                .child(
                    crate::ui::dialog_actions()
                        .child(default_button("取消", || true, move || open.set(false)))
                        .child(confirm),
                );
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .child(card)
                .into_element()
        },
    )
}

fn entry(index: usize, row: &Entry, nav: Option<Nav>) -> impl IntoElement {
    let identity = format!("{} · {}", row.node.name, row.node.endpoint());
    let mut status = if row.reason.is_some() {
        "保留"
    } else {
        "将删除"
    }
    .to_owned();
    if row.current {
        status.push_str(" · 当前节点");
    }
    if row.hidden {
        status.push_str(" · 筛选外");
    }
    let reason = row.reason.clone();
    view()
        .flex_col()
        .gap_1()
        .child(
            text(move || {
                if nav.is_some_and(Nav::sharing) {
                    format!("节点 {}", index + 1)
                } else {
                    identity.clone()
                }
            })
            .ui_label()
            .text_color(|| theme().foreground),
        )
        .child(
            text(move || match reason.as_deref() {
                None => status.clone(),
                Some(_) if nav.is_some_and(Nav::sharing) => format!("{status} · 节点受保护"),
                Some(reason) => format!("{status} · {reason}"),
            })
            .ui_hint()
            .text_color(|| theme().muted_foreground),
        )
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn batch_delete_rejects_changed_node_or_current_selection() {
    let dir = std::env::temp_dir().join(Node::new_id());
    let store = xrz_model::Store::new(&dir);
    let mut node = Node::from(
        xrz_share::parse(
            "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:443?encryption=none#A",
        )
        .unwrap(),
    );
    store.save_nodes(std::slice::from_ref(&node)).unwrap();
    let runtime = nsh_core::element::reactive::Runtime::default();
    let _entered = runtime.enter();
    Owner::detached().run(|| {
        let data = DataStore::open_in(&dir);
        let rows = data.clone();
        let batch = BatchSelection::new();
        batch.start();
        batch.toggle_all(&data.nodes());
        let request = BatchDelete {
            data: data.clone(),
            session: KernelSession::start(),
            flow: SwitchFlow::new(),
            probes: ProbeService::new(),
            batch,
            filtered: computed(move || rows.nodes()),
            toasts: Toasts::new(),
            nav: None,
        };
        data.set_current_node(None).unwrap();
        let preview = request.preview();
        assert_eq!(preview.len(), 1);
        data.set_current_node(Some(node.id.clone())).unwrap();
        request.execute(&preview);
        assert_eq!(store.load_nodes(), std::slice::from_ref(&node));
        let preview = request.preview();
        request
            .session
            .apply(crate::session::KernelEvent::StateChanged(
                crate::session::Phase::StopUnconfirmed("未退出".into()),
            ));
        assert!(request.preview()[0].reason.is_some());
        request.execute(&preview);
        assert_eq!(store.load_nodes(), std::slice::from_ref(&node));
        request
            .session
            .apply(crate::session::KernelEvent::StateChanged(
                crate::session::Phase::Stopped,
            ));
        node.port = 8443;
        data.update_node(&node.id, node.clone()).unwrap();
        request.execute(&preview);
        assert_eq!(store.load_nodes(), std::slice::from_ref(&node));
        assert_eq!(batch.selected_ids(), [node.id.clone()]);
        request.execute(&request.preview());
        assert!(store.load_nodes().is_empty());
    });
    std::fs::remove_dir_all(dir).unwrap();
}
