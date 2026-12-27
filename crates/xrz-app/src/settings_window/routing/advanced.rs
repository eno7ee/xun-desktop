use nsh_base::{radio_group, theme};
use nsh_core::prelude::*;
use xrz_model::{
    DefaultOutbound, DomainStrategy, RoutingMode, RoutingPrefs, RuleConditions, RuleNetwork,
    RuleProtocol, RuleQualitySeverity,
};

use crate::ui::{
    Typography, compact_button, destructive_color, detail_button, micro_label_zh,
    preference_switch_dynamic, radio_chip, radius_tile, warning_color,
};

pub(super) fn strategy_controls(rules: Signal<RoutingPrefs>) -> impl IntoElement {
    view()
        .test_id("routing-strategy")
        .flex_col()
        .gap_1()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(micro_label_zh("域名策略"))
                        .child(
                            radio_group()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_1()
                                .children(
                                    [
                                        DomainStrategy::AsIs,
                                        DomainStrategy::IpIfNonMatch,
                                        DomainStrategy::IpOnDemand,
                                    ]
                                    .into_iter()
                                    .map(|option| {
                                        radio_chip(
                                            option.label(),
                                            "域名策略",
                                            || true,
                                            move || {
                                                rules.with(|prefs| prefs.domain_strategy == option)
                                            },
                                            move || {
                                                rules
                                                    .update(|prefs| prefs.domain_strategy = option);
                                            },
                                        )
                                    }),
                                ),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(micro_label_zh("默认出口"))
                        .child(
                            radio_group().flex_row().items_center().gap_1().children(
                                [DefaultOutbound::Proxy, DefaultOutbound::Direct]
                                    .into_iter()
                                    .map(|option| {
                                        radio_chip(
                                            option.label(),
                                            "默认出口",
                                            || true,
                                            move || {
                                                rules.with(|prefs| prefs.default_outbound == option)
                                            },
                                            move || {
                                                rules.update(|prefs| {
                                                    prefs.default_outbound = option
                                                });
                                            },
                                        )
                                    }),
                            ),
                        ),
                ),
        )
        .child(
            text(move || {
                let prefs = rules.get();
                let effective = prefs.default_outbound_for_mode();
                let strategy = prefs.domain_strategy;
                let hint = if prefs.mode == RoutingMode::Rules {
                    format!(
                        "{}；规则全未命中时走{}",
                        strategy.detail(),
                        effective.label()
                    )
                } else {
                    format!("当前档位固定走{}，不为匹配规则解析域名", effective.label())
                };
                let risk = "匹配 IP 规则时可能解析域名，依赖 DNS 且不保证命中";
                if strategy == DomainStrategy::AsIs {
                    hint
                } else if prefs.mode == RoutingMode::Rules {
                    format!("{hint}；{risk}")
                } else {
                    format!("{hint}。草稿选用「{}」，{risk}", strategy.label())
                }
            })
            .ui_hint()
            .test_id("routing-strategy-hint")
            .text_color(move || theme().muted_foreground),
        )
}

pub(super) fn sniffing_control(rules: Signal<RoutingPrefs>) -> impl IntoElement {
    let refused = signal(false);
    let show_scope = signal(false);
    let needs_enable = computed(move || {
        rules.with(|prefs| {
            !prefs.sniffing
                && prefs
                    .rules
                    .iter()
                    .any(|rule| rule.enabled && rule.conditions.protocol.is_some())
        })
    });
    view()
        .test_id("routing-sniffing")
        .flex_col()
        .gap_1()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(preference_switch_dynamic(
                    move || "协议嗅探".to_owned(),
                    move || rules.with(|prefs| prefs.sniffing),
                    || true,
                    move |next| {
                        if !next
                            && rules.with(|prefs| {
                                prefs
                                    .rules
                                    .iter()
                                    .any(|rule| rule.enabled && rule.conditions.protocol.is_some())
                            })
                        {
                            refused.set(true);
                            return;
                        }
                        refused.set(false);
                        rules.update(|prefs| prefs.sniffing = next);
                    },
                ))
                .child(
                    text("协议嗅探")
                        .ui_label()
                        .text_color(move || theme().foreground),
                )
                .child(
                    detail_button(show_scope, "查看适用范围", "收起适用范围")
                        .test_id("routing-sniffing-scope-toggle"),
                ),
        )
        .child(
            text(super::SNIFFING_SCOPE)
                .test_id("routing-sniffing-hint")
                .ui_hint()
                .text_color(move || theme().muted_foreground),
        )
        .child(when(
            move || rules.with(|prefs| prefs.mode != RoutingMode::Rules),
            || micro_label_zh("当前档位不启用嗅探"),
        ))
        .child(when(
            move || show_scope.get(),
            || micro_label_zh(super::SNIFFING_DETAILS),
        ))
        .child(when(
            move || needs_enable.get(),
            move || {
                view()
                    .test_id("routing-sniffing-guide")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        text("有启用中的协议条件规则，嗅探关闭时不会命中协议条件。")
                            .text_xs()
                            .text_color(warning_color),
                    )
                    .child(
                        compact_button(
                            "开启协议嗅探",
                            || true,
                            move || {
                                refused.set(false);
                                rules.update(|prefs| prefs.sniffing = true);
                            },
                        )
                        .test_id("routing-sniffing-enable"),
                    )
            },
        ))
        .child(when(
            move || {
                refused.get()
                    && rules.with(|prefs| {
                        prefs
                            .rules
                            .iter()
                            .any(|rule| rule.enabled && rule.conditions.protocol.is_some())
                    })
            },
            move || {
                text("有启用中的协议条件规则，请先停用或移除后再关闭协议嗅探。")
                    .test_id("routing-sniffing-refused")
                    .text_xs()
                    .text_color(warning_color)
            },
        ))
}

pub(super) fn quality_summary(rules: Signal<RoutingPrefs>) -> impl IntoElement {
    let issues = computed(move || rules.with(|prefs| prefs.quality_issues()));
    when(
        move || !issues.get().is_empty(),
        move || {
            view()
                .test_id("routing-quality-issues")
                .flex_col()
                .gap_1()
                .p_3()
                .rounded(|| px(radius_tile()))
                .bg(|| theme().muted)
                .child(dynamic(move || {
                    let issues = issues.get();
                    let errors = issues
                        .iter()
                        .filter(|issue| issue.severity == RuleQualitySeverity::Error)
                        .count();
                    let warnings = issues.len().saturating_sub(errors);
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            text(format!("规则质量检查：{errors} 个错误，{warnings} 个警告"))
                                .text_xs()
                                .text_color(|| theme().foreground),
                        )
                        .children(issues.into_iter().map(|issue| {
                            let tint = match issue.severity {
                                RuleQualitySeverity::Error => destructive_color(),
                                RuleQualitySeverity::Warning => warning_color(),
                            };
                            text(format!("第 {} 条：{}", issue.index + 1, issue.message))
                                .text_xs()
                                .text_color(tint)
                                .into_element()
                        }))
                        .into_element()
                }))
        },
    )
}

pub(super) fn conditions_count(conditions: &RuleConditions) -> usize {
    conditions.domains.len()
        + conditions.ips.len()
        + conditions.ports.len()
        + conditions.source_ports.len()
        + usize::from(!conditions.network.is_any())
        + conditions.inbound_tags.len()
        + usize::from(conditions.protocol.is_some())
}

pub(super) fn protocol_label(protocol: RuleProtocol) -> &'static str {
    match protocol {
        RuleProtocol::Http => "HTTP",
        RuleProtocol::Tls => "TLS",
    }
}

pub(super) fn conditions_summary(conditions: &RuleConditions) -> String {
    let mut parts = Vec::new();
    if !conditions.domains.is_empty() {
        parts.push(format!("域名 {}", conditions.domains.join("、")));
    }
    if !conditions.ips.is_empty() {
        parts.push(format!("IP {}", conditions.ips.join("、")));
    }
    if !conditions.ports.is_empty() {
        parts.push(format!("端口 {}", conditions.ports.join("、")));
    }
    if !conditions.source_ports.is_empty() {
        parts.push(format!("来源端口 {}", conditions.source_ports.join("、")));
    }
    if let Some(protocol) = conditions.protocol {
        parts.push(format!("协议 {}", protocol_label(protocol)));
    }
    if !conditions.network.is_any() {
        parts.push(format!("网络 {}", network_label(conditions.network)));
    }
    if !conditions.inbound_tags.is_empty() {
        parts.push(format!("入站 {}", conditions.inbound_tags.join("、")));
    }
    parts.join(" · ")
}

fn network_label(network: RuleNetwork) -> &'static str {
    network.label()
}
