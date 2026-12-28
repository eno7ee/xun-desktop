use crate::ui::{
    IconName, Toasts, compact_button, copy_with_toast, icon_dynamic, menu_popup, menu_text,
    save_private,
};
use nsh_base::{menu, theme};
use nsh_core::prelude::*;
use serde_json::{Value, json};
use xrz_core::{ExplainCertainty, ExplainReport};
use xrz_model::{DomainStrategy, HTTP_INBOUND_TAG, RoutingMode, RoutingPrefs, SOCKS_INBOUND_TAG};

pub(super) fn snapshot(report: &ExplainReport, route: Option<(&RoutingPrefs, &[usize])>) -> Value {
    let dns = &report.premises.dns;
    let evidence = super::evidence::DnsEvidence::from_parts(
        &dns.mode,
        dns.resolved.as_deref(),
        dns.error.as_deref(),
    );
    let counts = dns.resolved.as_ref().map(|ips| {
        let v4 = ips.iter().filter(|ip| ip.is_ipv4()).count();
        json!({"ipv4":v4, "ipv6":ips.len() - v4})
    });
    let mut result = json!({
        "schema_version":"1.0",
        "kind": if route.is_some() { "routing" } else { "dns" },
        "evidence":"draft_replay",
        "connectivity_verified":false,
        "live_traffic_verified":false,
        "upstream_contact_verified":false,
        "dns":{
            "allowed":evidence.allowed,
            "queried":evidence.queried,
            "error":dns.error.is_some(),
            "address_counts":counts,
        }
    });
    if let Some((prefs, rows)) = route {
        let mode = prefs.mode;
        let input = &report.input;
        let sniff = &report.premises.sniffing;
        let trace = report.rules.iter().map(|rule| {
            let row = if mode == RoutingMode::Rules { rows.get(rule.index).map(|n| n + 1) } else { None };
            json!({
                "draft_row":row, "evaluated":rule.evaluated, "matched":rule.matched,
                "dimensions":rule.dimensions.iter().map(|s|super::explain::dimension_label(s)).collect::<Vec<_>>(),
                "first_miss":rule.first_miss_dimension.as_deref().map(super::explain::dimension_label),
            })
        }).collect::<Vec<_>>();
        result["routing"] = json!({
            "mode":mode,
            "default_outbound":match mode {
                RoutingMode::Direct => "direct", RoutingMode::Global => "proxy",
                RoutingMode::Rules if prefs.default_outbound == xrz_model::DefaultOutbound::Direct => "direct",
                RoutingMode::Rules => "proxy",
            },
            "source_missing_for_rule": mode == RoutingMode::Rules && input.source.is_none() && prefs.active_rules().any(|r| !r.conditions.source_ports.is_empty()),
            "combined_match_warning":mode == RoutingMode::Rules && prefs.active_rules().any(|r| prefs.domain_strategy.combination_warning(&r.resolved_conditions()).is_some()),
            "strategy":DomainStrategy::from_config_str(&report.premises.domain_strategy),
            "inbound":match input.inbound.as_str() {
                HTTP_INBOUND_TAG => "http", SOCKS_INBOUND_TAG => "socks", _ => "unknown",
            },
            "network":match input.network.as_str() {
                "tcp" => "tcp", "udp" => "udp", _ => "unknown",
            },
            "source_supplied":input.source.is_some(),
            "sniff_domain_supplied":input.sniff_domain.is_some(),
            "sniffing":{"enabled":sniff.enabled, "assumed_domain":sniff.assumed_domain.is_some(), "assumed_protocol":sniff.assumed_protocol.is_some(), "assumed_no_hit":sniff.assumed_no_hit},
            "protocol":match input.protocol.as_deref() {
                Some("tls") => "tls", Some("http") => "http", None => "none", _ => "unknown",
            },
            "outbound":match report.decision.outbound.as_str() {
                "proxy" => "proxy", "direct" => "direct", "block" => "block",
                tag if tag.starts_with("fixed-") => "fixed", _ => "unknown",
            },
            "assumptions":report.certainty == ExplainCertainty::Assumption || sniff.assumed_no_hit || sniff.assumed_domain.is_some() || sniff.assumed_protocol.is_some(),
            "trace":trace,
        });
    }
    result
}

fn summary(snapshot: &Value) -> String {
    let dns = &snapshot["dns"];
    let query = match dns["queried"].as_bool() {
        Some(true) => "已查询",
        Some(false) => "未查询",
        None => "查询情况未知",
    };
    let mut lines = vec!["XUN Desktop · 草稿重放 · 未验证实际连接".to_owned()];
    if let Some(route) = snapshot.get("routing") {
        let path = route["trace"]
            .as_array()
            .and_then(|rules| rules.iter().find(|r| r["matched"] == true))
            .map(|r| {
                r["draft_row"].as_u64().map_or_else(
                    || "命中内置或未编号规则".into(),
                    |n| format!("命中规则 #{n}"),
                )
            })
            .unwrap_or_else(|| "默认出口".into());
        let outbound = match route["outbound"].as_str() {
            Some("proxy") => "代理",
            Some("fixed") => "固定代理",
            Some("direct") => "直连",
            Some("block") => "拦截",
            _ => "未知",
        };
        lines.push(format!("{path} → {outbound}"));
        for (field, note) in [
            ("assumptions", "含假设前提"),
            ("source_missing_for_rule", "缺少来源端口"),
            ("combined_match_warning", "检查域名与 IP 组合条件"),
        ] {
            if route[field] == true {
                lines.push(note.to_owned());
            }
        }
    } else {
        let scope = &dns["scope"];
        lines.push(match scope["kind"].as_str() {
            Some("single") => format!(
                "仅服务器 #{}",
                scope["draft_server"].as_u64().unwrap_or_default()
            ),
            Some("hosts_only") => "仅 Hosts".into(),
            _ => "全部服务器".into(),
        });
        if dns["hosts_match"] == true {
            lines.push("命中 Hosts".into());
        }
    }
    lines.push(format!("DNS {query} · 未验证上游访问"));
    if dns["error"] == true {
        lines.push("解析出错".into());
    }
    if let Some(counts) = dns["address_counts"].as_object() {
        lines.push(format!(
            "IPv4 {} 个 · IPv6 {} 个",
            counts["ipv4"].as_u64().unwrap_or_default(),
            counts["ipv6"].as_u64().unwrap_or_default()
        ));
    }
    lines.join("\n")
}

pub(super) fn actions(snapshot: Value, toasts: Toasts) -> impl IntoElement {
    let brief = stored(summary(&snapshot));
    let json = stored(snapshot.to_string());
    let summary_toasts = toasts.clone();
    let ai_toasts = toasts.clone();
    let json_toasts = toasts.clone();
    let save = move || {
        let toasts = toasts.clone();
        let contents = json.get().into_bytes();
        spawn(async move {
            save_private(
                &toasts,
                file_dialog()
                    .title("导出脱敏分析报告")
                    .file_name("xun-replay.json")
                    .button_label("导出"),
                contents,
                "报告导出失败",
                |_| "已导出脱敏分析报告".to_owned(),
            )
            .await;
        });
    };
    view()
        .flex_row()
        .gap_1()
        .items_center()
        .child(
            compact_button(
                "复制脱敏摘要",
                || true,
                move || {
                    copy_with_toast(&summary_toasts, brief.get(), "已复制脱敏分析摘要");
                },
            )
            .flex_row_reverse()
            .child(icon_dynamic(IconName::Copy, 14.0, || theme().foreground)),
        )
        .child(
            menu_popup(menu().align(Align::End).offset(px(4.0)), None)
                .trigger(
                    crate::ui::small_action(|| {})
                        .h_8()
                        .justify_center()
                        .accessibility_label("更多脱敏报告操作")
                        .tooltip(nsh_base::tooltip().child(text("更多脱敏报告操作").text_xs()))
                        .child(icon_dynamic(IconName::ChevronDown, 14.0, || {
                            theme().foreground
                        })),
                )
                .child(menu_text("复制给 AI").on_select(move || {
                    let text = format!(
                        "{}\n请根据以下脱敏数据分析结果和未验证的前提：\n{}",
                        brief.get(),
                        json.get()
                    );
                    copy_with_toast(&ai_toasts, text, "已复制脱敏分析报告");
                }))
                .child(menu_text("复制 JSON").on_select(move || {
                    copy_with_toast(&json_toasts, json.get(), "已复制脱敏 JSON")
                }))
                .child(menu_text("导出报告…").on_select(save)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_text_never_enters_shared_output() {
        let raw = json!({
            "input":{"inbound":"private","network":"private","to":"private","source":"private","protocol":"private","sniff_domain":"private"},
            "premises":{"domain_strategy":"private","dns":{"mode":"private","error":"private","resolved":["192.0.2.1","2001:db8::1"]},"sniffing":{"enabled":false,"route_only":false}},
            "rules":[{"index":0,"target":"private","summary":"private","dimensions":["private"],"first_miss_dimension":"private","matched":false,"evaluated":true}],
            "notes":["private","https://user:token@private.test/dns-query","00000000-0000-4000-8000-000000000000"],"decision":{"outbound":"fixed-private"},"certainty":"assumption"
        });
        let report = serde_json::from_value(raw).unwrap();
        let prefs = RoutingPrefs::default();
        for route in [None, Some((&prefs, &[4][..]))] {
            let shared = snapshot(&report, route);
            let brief = summary(&shared);
            assert!(brief.contains("IPv4 1 个 · IPv6 1 个"));
            assert!(brief.contains("未验证实际连接"));
            assert_eq!(shared["dns"]["address_counts"], json!({"ipv4":1,"ipv6":1}));
            assert_eq!(shared["dns"]["queried"], true);
            assert!(shared["dns"]["allowed"].is_null());
            for secret in [
                "private",
                "192.0.2.1",
                "2001:db8::1",
                "user:token",
                "00000000-0000",
            ] {
                assert!(!shared.to_string().contains(secret));
                assert!(!brief.contains(secret));
            }
            if route.is_some() {
                assert_eq!(shared["routing"]["trace"][0]["draft_row"], 5);
                assert_eq!(shared["routing"]["outbound"], "fixed");
            } else {
                assert!(shared.get("routing").is_none());
            }
        }
        let prefs = RoutingPrefs {
            mode: RoutingMode::Direct,
            ..Default::default()
        };
        let builtin = snapshot(&report, Some((&prefs, &[4])));
        assert!(builtin["routing"]["trace"][0]["draft_row"].is_null());
    }
}
