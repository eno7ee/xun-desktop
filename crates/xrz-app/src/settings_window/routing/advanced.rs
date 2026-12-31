use nsh_base::{radio_group, theme};
use nsh_core::prelude::*;
use xrz_model::{
    DefaultOutbound, DomainStrategy, RoutingMode, RoutingPrefs, RuleConditions, RuleNetwork,
    RuleProtocol,
};

use crate::ui::{
    Typography, compact_button, detail_button, micro_label_zh, preference_switch_dynamic,
    radio_chip, warning_color,
};

pub(super) fn strategy_controls(rules: Signal<RoutingPrefs>) -> impl IntoElement {
    let expanded = signal(false);
    let needs_enable = move || {
        rules.with(|prefs| {
            !prefs.sniffing
                && prefs
                    .rules
                    .iter()
                    .any(|r| r.enabled && r.conditions.protocol.is_some())
        })
    };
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
                        .child(micro_label_zh("默认出口"))
                        .child(
                            radio_group().flex_row().items_center().gap_1().children(
                                [DefaultOutbound::Proxy, DefaultOutbound::Direct]
                                    .into_iter()
                                    .map(|option| {
                                        radio_chip(
                                            match option {
                                                DefaultOutbound::Proxy => "代理 · 跟随当前节点",
                                                DefaultOutbound::Direct => "直连",
                                            },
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
                )
                .child(view().flex_1())
                .child(when(
                    move || {
                        !expanded.get()
                            && rules
                                .with(|p| p.sniffing || p.domain_strategy != DomainStrategy::AsIs)
                    },
                    move || {
                        text(move || {
                            rules.with(|p| match (p.domain_strategy, p.sniffing) {
                                (DomainStrategy::AsIs, true) => "嗅探开启".to_owned(),
                                (strategy, true) => format!("{} · 嗅探开启", strategy.label()),
                                (strategy, false) => strategy.label().to_owned(),
                            })
                        })
                        .ui_hint()
                        .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(
                    compact_button(
                        "高级策略",
                        || true,
                        move || expanded.update(|open| *open = !*open),
                    )
                    .test_id("strategy-toggle")
                    .expandable(true)
                    .expanded(move || expanded.get())
                    .child(dynamic(move || {
                        crate::ui::icon_dynamic(
                            if expanded.get() {
                                crate::ui::IconName::ChevronUp
                            } else {
                                crate::ui::IconName::ChevronDown
                            },
                            14.0,
                            || theme().foreground,
                        )
                    })),
                ),
        )
        .child(when(
            move || expanded.get(),
            move || {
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
                                        move || rules.with(|prefs| prefs.domain_strategy == option),
                                        move || {
                                            rules.update(|prefs| prefs.domain_strategy = option);
                                        },
                                    )
                                }),
                            ),
                    )
            },
        ))
        .child(when(
            move || expanded.get() || rules.with(|p| p.domain_strategy != DomainStrategy::AsIs),
            move || {
                text(move || {
                    let prefs = rules.get();
                    let effective = prefs.default_outbound_for_mode();
                    let strategy = prefs.domain_strategy;
                    let hint = if prefs.mode == RoutingMode::Rules {
                        strategy.detail().to_string()
                    } else {
                        format!("固定{} · 不解析域名匹配规则", effective.label())
                    };
                    let risk = "IP 匹配可能查询 DNS，未必命中";
                    if strategy == DomainStrategy::AsIs {
                        hint
                    } else if prefs.mode == RoutingMode::Rules {
                        format!("{hint}；{risk}")
                    } else {
                        format!("{hint} · 草稿：{}，{risk}", strategy.label())
                    }
                })
                .ui_hint()
                .test_id("routing-strategy-hint")
                .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            move || expanded.get(),
            move || sniffing_control(rules),
        ))
        .child(when(
            move || !expanded.get() && needs_enable(),
            || {
                text("协议条件需要嗅探，请在高级策略中开启或停用相关规则。")
                    .ui_hint()
                    .text_color(warning_color)
            },
        ))
        .child(when(
            move || !expanded.get() && rules.with(|p| p.sniffing),
            move || {
                text(move || {
                    rules.with(|p| {
                        if p.mode == RoutingMode::Rules {
                            "嗅探仅用于 TCP 分流，调试日志可能含域名"
                        } else {
                            "当前档位不启用嗅探"
                        }
                    })
                })
                .ui_hint()
                .text_color(warning_color)
            },
        ))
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
            text("SOCKS TCP / HTTP CONNECT · 调试日志可能含域名")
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
            || {
                view()
                    .gap_1()
                    .child(micro_label_zh(super::SNIFFING_SCOPE))
                    .child(micro_label_zh(super::SNIFFING_DETAILS))
            },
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
