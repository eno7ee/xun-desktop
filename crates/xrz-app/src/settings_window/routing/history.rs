use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::DnsPrefs;

use crate::data::DataStore;
use crate::switch::SwitchFlow;
use crate::ui::{Toasts, compact_button, micro_label_zh};

use super::{RoutingDraft, routing_matches};

fn restore(flow: &SwitchFlow, draft: RoutingDraft, data: &DataStore, toasts: &Toasts) {
    let Some(snapshot) = flow.routing_history() else {
        return;
    };
    let saved = data.settings();
    if draft.changed(&saved) {
        toasts.failure(
            "未回退上次保存",
            "当前草稿有未保存改动，请先保存或放弃后再回退上次保存",
        );
        return;
    }
    let mut routing = snapshot.routing.clone();
    routing.mode = saved.routing.mode;
    let missing = routing.validate_node_refs(&data.nodes()).err();
    draft.rules.set(routing);
    draft.dns.set(snapshot.dns.clone());
    draft.save_error.set(None);
    if let Some(reason) = missing {
        toasts.failure("已回退到草稿，但固定节点引用已失效", reason);
    } else {
        toasts.info("已回退上次保存的路由与 DNS 到草稿");
    }
}

pub(super) fn restore_bar(
    flow: SwitchFlow,
    draft: RoutingDraft,
    data: DataStore,
    toasts: Toasts,
) -> impl IntoElement {
    dynamic(move || {
        let Some(snapshot) = flow.routing_history() else {
            return view().hidden().into_element();
        };
        let saved = data.settings();
        if routing_matches(&snapshot.routing, &saved.routing) && snapshot.dns == saved.dns {
            return view().hidden().into_element();
        }
        let summary = format!(
            "上次保存：{} 条规则 · DNS {}",
            snapshot.routing.rules.len(),
            dns_summary(&snapshot.dns)
        );
        let dirty_data = data.clone();
        let action_data = data.clone();
        let action_toasts = toasts.clone();
        let flow = flow.clone();
        view()
            .test_id("routing-history")
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                text(summary)
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            )
            .child(micro_label_zh("仅本次会话"))
            .child(when(
                move || draft.changed(&dirty_data.settings()),
                || {
                    text("草稿有未保存改动，先保存或放弃后再回退")
                        .test_id("routing-history-dirty")
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(
                compact_button(
                    "回退到上次保存",
                    || true,
                    move || restore(&flow, draft, &action_data, &action_toasts),
                )
                .test_id("routing-history-restore"),
            )
            .into_element()
    })
}

fn dns_summary(dns: &DnsPrefs) -> String {
    let mut parts = Vec::new();
    if dns.servers.is_empty() {
        if dns.hosts.is_empty() {
            parts.push("使用系统解析".to_owned());
        } else {
            parts.push(format!("仅 Hosts {} 条", dns.hosts.len()));
        }
    } else {
        parts.push(format!("{} 台", dns.servers.len()));
        if !dns.hosts.is_empty() {
            parts.push(format!("Hosts {} 条", dns.hosts.len()));
        }
    }
    if dns.disable_cache {
        parts.push("缓存已禁用".to_owned());
    }
    parts.join(" · ")
}
