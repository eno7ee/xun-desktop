use nsh_base::{menu_item, theme};
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::events::{EventKind, Events};
use crate::nav::Nav;
use crate::session::KernelSession;
use crate::ui::toast::clipboard_feedback;
use crate::ui::{
    IconName, Typography, WORKSPACE_INSET, card, compact_button, dropdown_menu, icon_dynamic,
    menu_item_surface, motion,
};

use super::{stage, traffic_tape};

const CONTENT_MAX_W: f32 = stage::STAGE_MAIN_W + WORKSPACE_INSET * 2.0;

#[derive(Clone, Copy)]
enum CopyKind {
    Summary,
    Address,
    Link,
}

fn identity(data: &DataStore) -> String {
    let Some(id) = data.settings().current_node else {
        return "未选择节点".into();
    };
    data.nodes()
        .iter()
        .position(|n| n.id == id)
        .map(|i| format!("节点 {:02}", i + 1))
        .unwrap_or_else(|| "未选择节点".into())
}

fn diagnostics(session: &KernelSession, events: Events) -> String {
    let failures = events
        .list()
        .with(|list| list.iter().filter(|e| e.kind == EventKind::Failure).count());
    format!(
        "日志 {} 行 · 最近事件中有 {failures} 条异常",
        session.log_lines().len()
    )
}

fn copy_controls(data: DataStore, session: KernelSession, events: Events) -> impl IntoElement {
    let notice = motion::Receipt::new();
    let revision = signal(0_u64);
    let available = data.clone();
    let copy = move |kind| {
        let (value, message) = match kind {
            CopyKind::Summary => (
                format!(
                    "XUN Desktop · {}\n{}\n{}",
                    session.phase().label(),
                    identity(&data),
                    diagnostics(&session, events)
                ),
                "已复制脱敏摘要",
            ),
            CopyKind::Address | CopyKind::Link => {
                let Some(node) = data.current_node() else {
                    return;
                };
                if matches!(kind, CopyKind::Address) {
                    (node.endpoint(), "已复制完整地址")
                } else {
                    (node.share_link(), "已复制完整分享链接")
                }
            }
        };
        let next = revision.get_untracked() + 1;
        revision.set(next);
        spawn(async move {
            let outcome = set_clipboard_text(value).await;
            if revision.get_untracked() != next {
                return;
            }
            let message = clipboard_feedback(outcome, message);
            notice.show(message);
            announce_for_accessibility(message);
        });
    };
    let summary = copy.clone();
    let address = copy.clone();
    let raw = dropdown_menu(Align::End, Some(180.0))
        .trigger(compact_button(
            "复制原文…",
            move || available.current_node().is_some(),
            || {},
        ))
        .child(
            menu_item_surface(menu_item())
                .child(text("复制完整地址").ui_label())
                .on_select(move || address(CopyKind::Address)),
        )
        .child(
            menu_item_surface(menu_item())
                .child(text("复制完整分享链接").ui_label())
                .on_select(move || copy(CopyKind::Link)),
        );
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(move || notice.with(|v| v.copied().unwrap_or("")))
                .flex_1()
                .ui_hint()
                .text_color(|| theme().muted_foreground),
        )
        .child(compact_button(
            "复制脱敏摘要",
            || true,
            move || summary(CopyKind::Summary),
        ))
        .child(raw)
}

pub(super) fn workspace() -> impl IntoElement {
    frame(
        content()
            .child(header())
            .child(
                connection_card()
                    .child(connection_status())
                    .child(hidden_identity())
                    .child(traffic_tape::panel())
                    .child(view().h_3()),
            )
            .child(
                summary_card()
                    .child(summary_text())
                    .child(crate::ui::hairline())
                    .child(copy_controls(
                        use_context().expect("DataStore"),
                        use_context().expect("KernelSession"),
                        use_context().expect("Events"),
                    )),
            )
            .child(warning()),
    )
}

pub(super) fn register(registry: &mut Registry) {
    registry
        .register::<PrivateHeader>()
        .register::<PrivateConnection>()
        .register::<PrivateStatus>()
        .register::<PrivateIdentity>()
        .register::<PrivateSummary>()
        .register::<PrivateDetails>()
        .register::<PrivateCopy>()
        .register::<PrivateWarning>();
}

#[component]
pub fn PrivateHeader() -> impl IntoElement {
    header()
}

#[component]
pub fn PrivateConnection(props: super::desktop::ContentProps) -> impl IntoElement {
    connection_card().child(props.children)
}

#[component]
pub fn PrivateStatus() -> impl IntoElement {
    connection_status()
}

#[component]
pub fn PrivateIdentity() -> impl IntoElement {
    hidden_identity()
}

#[component]
pub fn PrivateSummary(props: super::desktop::ContentProps) -> impl IntoElement {
    summary_card().child(props.children)
}

#[component]
pub fn PrivateDetails() -> impl IntoElement {
    summary_text()
}

#[component]
pub fn PrivateCopy() -> impl IntoElement {
    copy_controls(
        use_context().expect("DataStore"),
        use_context().expect("KernelSession"),
        use_context().expect("Events"),
    )
}

#[component]
pub fn PrivateWarning() -> impl IntoElement {
    warning()
}

pub(super) fn content() -> View {
    view()
        .test_id("private-content")
        .w_full()
        .max_w(px(CONTENT_MAX_W))
        .px(px(WORKSPACE_INSET))
        .flex_col()
        .gap_3()
}

fn header() -> impl IntoElement {
    let nav = use_context::<Nav>().expect("Nav");
    let exit = element_ref();
    announce_for_accessibility("已开启隐私显示，节点详情和通知已隐藏");
    after_answer(move || exit.focus());
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(icon_dynamic(
            IconName::Privacy,
            18.0,
            crate::ui::accent::accent_primary,
        ))
        .child(text("隐私显示").ui_heading().flex_1())
        .child(
            compact_button("退出隐私显示", || true, move || nav.set_sharing(false))
                .element_ref(&exit)
                .test_id("leave-share-view"),
        )
}

fn connection_card() -> View {
    card().w_full().flex_col()
}

fn connection_status() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<KernelSession>().expect("KernelSession");
    view()
        .p_4()
        .rounded_t(|| px(crate::ui::radius_card() - 1.0))
        .bg(|| crate::ui::accent::accent_primary().opacity(0.10))
        .child(stage::private_state_block(session, data))
}

fn hidden_identity() -> impl IntoElement {
    let label = use_context::<DataStore>().expect("DataStore");
    view()
        .w_full()
        .p_4()
        .flex_col()
        .items_center()
        .gap_1()
        .child(
            text(move || identity(&label))
                .test_id("private-node-label")
                .ui_title()
                .text_center(),
        )
        .child(crate::ui::meta_text("节点名称、地址和连接参数已隐藏"))
}

fn summary_card() -> View {
    card().w_full().p_4().flex_col().gap_3()
}

fn summary_text() -> impl IntoElement {
    let logs = use_context::<KernelSession>().expect("KernelSession");
    let events = use_context::<Events>().expect("Events");
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(text("诊断摘要").ui_section())
        .child(
            text(move || diagnostics(&logs, events))
                .ui_hint()
                .tabular_nums()
                .text_color(|| theme().muted_foreground),
        )
}

fn warning() -> impl IntoElement {
    view()
        .test_id("private-warning")
        .w_full()
        .child(crate::ui::meta_text(
            "日志正文、通知和设置已隐藏。复制原文会将完整内容写入剪贴板。",
        ))
}

pub(super) fn frame(content: View) -> impl IntoElement {
    let viewport = signal(0.0_f32);
    view()
        .test_id("private-workspace")
        .flex_1()
        .min_h_0()
        .flex_col()
        .child(crate::window_chrome::title_bar(
            "XUN Desktop",
            "console-header",
        ))
        .child(
            scroll()
                .test_id("private-scroll")
                .flex_1()
                .min_h_0()
                .on_layout(move |frame: &Bounds<Points>| viewport.set(frame.size.height.0))
                .child(
                    view()
                        .w_full()
                        .min_h(move || px(viewport.get()))
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .py(px(WORKSPACE_INSET))
                        .child(content),
                ),
        )
}
