use super::super::shared::inline_error;
use super::{
    RuleSeed, SNIFFING_DETAILS, SNIFFING_SCOPE, advanced, fixed_node_missing, node_picker,
};
use crate::data::DataStore;
use crate::ui::{
    Typography, compact_button, destructive_color, detail_button, micro_label_zh,
    primary_button_dynamic, radio_chip, warning_color,
};
use nsh_base::{radio_group, theme};
use nsh_core::prelude::*;
use std::rc::Rc;
use xrz_model::routing::{DomainMatch, parse_domain_list};
use xrz_model::{
    RoutingMode, RoutingPrefs, RuleAction, RuleConditions, RuleKind, RuleNetwork, RuleProtocol,
};

pub(super) struct RuleDialogState {
    pub(super) dialog: RuleDialog,
    pub(super) open_rule: Rc<dyn Fn(RuleSeed)>,
    pub(super) submit_rule: Rc<dyn Fn()>,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct ConditionText {
    domains: String,
    ips: String,
    ports: String,
    source_ports: String,
    inbound_tags: String,
}

impl ConditionText {
    fn from_conditions(conditions: &RuleConditions) -> Self {
        Self {
            domains: conditions.domains.join("; "),
            ips: conditions.ips.join("; "),
            ports: conditions.ports.join("; "),
            source_ports: conditions.source_ports.join("; "),
            inbound_tags: conditions.inbound_tags.join("; "),
        }
    }
}

fn merge_primary_conditions(
    kind: RuleKind,
    pattern: &str,
    mut conditions: RuleConditions,
) -> RuleConditions {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return conditions;
    }
    match kind {
        RuleKind::Domain => {
            let mut items = parse_domain_list(trimmed);
            items.append(&mut conditions.domains);
            conditions.domains = items;
        }
        RuleKind::Ip => {
            let mut items = parse_domain_list(trimmed);
            items.append(&mut conditions.ips);
            conditions.ips = items;
        }
        RuleKind::Port => {
            conditions.ports.insert(0, trimmed.to_owned());
        }
    }
    conditions
}

pub(super) fn rule_dialog_state(
    rules: Signal<RoutingPrefs>,
    data: DataStore,
    jump: super::navigator::Jump,
) -> RuleDialogState {
    let rule_open = signal(false);
    let rule_editing = signal(None::<String>);
    let rule_copying = signal(false);
    let rule_kind = signal(RuleKind::Domain);
    let rule_pattern = signal(String::new());
    let rule_action = signal(RuleAction::Proxy);
    let rule_error = signal(None::<String>);
    let rule_advanced_open = signal(false);
    let rule_domains = signal(String::new());
    let rule_ips = signal(String::new());
    let rule_ports = signal(String::new());
    let rule_source_ports = signal(String::new());
    let rule_inbound_tags = signal(String::new());
    let rule_network = signal(RuleNetwork::Any);
    let rule_protocol = signal(None::<RuleProtocol>);
    let rule_sniffing_consent = signal(false);
    let rule_fixed_node = signal(None::<String>);
    let rule_loaded_conditions = signal(RuleConditions::default());
    let rule_initial_text = signal(ConditionText::default());
    let dialog = RuleDialog {
        open: rule_open,
        editing: rule_editing,
        copying: rule_copying,
        kind: rule_kind,
        matcher: signal(DomainMatch::Suffix),
        extra_matcher: signal(DomainMatch::Suffix),
        pattern: rule_pattern,
        action: rule_action,
        error: rule_error,
        advanced_open: rule_advanced_open,
        domains: rule_domains,
        ips: rule_ips,
        ports: rule_ports,
        source_ports: rule_source_ports,
        inbound_tags: rule_inbound_tags,
        network: rule_network,
        protocol: rule_protocol,
        sniffing_consent: rule_sniffing_consent,
        fixed_node: rule_fixed_node,
        rules,
        loaded_conditions: rule_loaded_conditions,
        initial_text: rule_initial_text,
    };

    let open_rule = Rc::new(move |seed: RuleSeed| {
        let (editing, copying, kind, pattern, action, conditions, fixed_node) = match seed {
            RuleSeed::New => (
                None,
                false,
                RuleKind::Domain,
                String::new(),
                RuleAction::Proxy,
                RuleConditions::default(),
                None,
            ),
            RuleSeed::Edit(rule) => {
                let action = rule.action;
                let fixed = if action == RuleAction::Proxy {
                    rule.fixed_node_id
                } else {
                    None
                };
                (
                    Some(rule.id),
                    false,
                    rule.kind,
                    rule.pattern,
                    action,
                    rule.conditions,
                    fixed,
                )
            }
            RuleSeed::Copy(rule) => {
                let action = rule.action;
                let fixed = if action == RuleAction::Proxy {
                    rule.fixed_node_id
                } else {
                    None
                };
                (
                    None,
                    true,
                    rule.kind,
                    rule.pattern,
                    action,
                    rule.conditions,
                    fixed,
                )
            }
            RuleSeed::PrefillProxy(node_id) => (
                None,
                false,
                RuleKind::Domain,
                String::new(),
                RuleAction::Proxy,
                RuleConditions::default(),
                Some(node_id),
            ),
        };
        dialog.matcher.set(if editing.is_some() || copying {
            DomainMatch::Raw
        } else {
            DomainMatch::Suffix
        });
        dialog.extra_matcher.set(dialog.matcher.get_untracked());
        rule_editing.set(editing);
        rule_copying.set(copying);
        rule_kind.set(kind);
        rule_pattern.set(pattern);
        rule_action.set(action);
        let text = ConditionText::from_conditions(&conditions);
        rule_network.set(conditions.network);
        rule_protocol.set(conditions.protocol);
        rule_sniffing_consent.set(false);
        rule_fixed_node.set(fixed_node);
        rule_loaded_conditions.set(conditions);
        rule_domains.set(text.domains.clone());
        rule_ips.set(text.ips.clone());
        rule_ports.set(text.ports.clone());
        rule_source_ports.set(text.source_ports.clone());
        rule_inbound_tags.set(text.inbound_tags.clone());
        rule_initial_text.set(text);
        rule_advanced_open.set(false);
        rule_error.set(None);
        rule_open.set(true);
    }) as Rc<dyn Fn(RuleSeed)>;

    let submit_rule = Rc::new(move || {
        let kind = rule_kind.get();
        let pattern = dialog.expression();
        let action = rule_action.get();
        let editing = rule_editing.get();
        let conditions = dialog.conditions();
        let uses_protocol = conditions.protocol.is_some();
        let sniffing_consent = rule_sniffing_consent.get();
        let fixed_node = if action == RuleAction::Proxy {
            rule_fixed_node.get()
        } else {
            None
        };
        if let Some(id) = fixed_node.as_deref()
            && fixed_node_missing(&data.nodes(), id)
        {
            rule_error.set(Some(
                "固定节点已不存在，请重新选择或改为跟随当前节点".to_owned(),
            ));
            return;
        }
        let mut draft = rules.get();
        let result = match editing {
            Some(id) => {
                match draft.replace_rule_with_conditions(&id, kind, pattern, conditions, action) {
                    Ok(()) => {
                        set_rule_fixed_node(&mut draft, &id, fixed_node);
                        Ok(id)
                    }
                    Err(reason) => Err(reason),
                }
            }
            None => {
                match draft.add_rule_with_conditions(
                    merge_primary_conditions(kind, &pattern, conditions),
                    action,
                ) {
                    Ok(id) => {
                        set_rule_fixed_node(&mut draft, &id, fixed_node);
                        Ok(id)
                    }
                    Err(reason) => Err(reason),
                }
            }
        };
        match result {
            Ok(id) => {
                if sniffing_consent && uses_protocol {
                    draft.sniffing = true;
                }
                rules.set(draft);
                rule_error.set(None);
                rule_open.set(false);
                jump.locate(id);
            }
            Err(reason) => rule_error.set(Some(reason)),
        }
    }) as Rc<dyn Fn()>;

    RuleDialogState {
        dialog,
        open_rule,
        submit_rule,
    }
}

fn set_rule_fixed_node(draft: &mut RoutingPrefs, id: &str, fixed: Option<String>) {
    if let Some(rule) = draft.rules.iter_mut().find(|rule| rule.id == id) {
        rule.fixed_node_id = fixed;
    }
}

#[derive(Clone, Copy)]
pub(super) struct RuleDialog {
    pub(super) open: Signal<bool>,
    editing: Signal<Option<String>>,
    copying: Signal<bool>,
    kind: Signal<RuleKind>,
    matcher: Signal<DomainMatch>,
    extra_matcher: Signal<DomainMatch>,
    pattern: Signal<String>,
    action: Signal<RuleAction>,
    error: Signal<Option<String>>,
    advanced_open: Signal<bool>,
    domains: Signal<String>,
    ips: Signal<String>,
    ports: Signal<String>,
    source_ports: Signal<String>,
    inbound_tags: Signal<String>,
    network: Signal<RuleNetwork>,
    protocol: Signal<Option<RuleProtocol>>,
    sniffing_consent: Signal<bool>,
    fixed_node: Signal<Option<String>>,
    rules: Signal<RoutingPrefs>,
    loaded_conditions: Signal<RuleConditions>,
    initial_text: Signal<ConditionText>,
}

impl RuleDialog {
    fn expression(self) -> String {
        let pattern = self.pattern.get();
        if self.kind.get() == RuleKind::Domain {
            self.matcher.get().expression(&pattern)
        } else {
            pattern
        }
    }

    fn conditions(self) -> RuleConditions {
        let loaded = self.loaded_conditions.get();
        let initial = self.initial_text.get();
        let values = |value: Signal<String>, original: String, saved: Vec<String>| {
            value.with(|s| {
                if *s == original {
                    saved
                } else {
                    parse_domain_list(s)
                }
            })
        };
        RuleConditions {
            domains: if self.extra_matcher.get() != DomainMatch::Raw {
                parse_domain_list(&self.extra_matcher.get().expression(&self.domains.get()))
            } else {
                values(self.domains, initial.domains, loaded.domains)
            },
            ips: values(self.ips, initial.ips, loaded.ips),
            ports: values(self.ports, initial.ports, loaded.ports),
            source_ports: values(self.source_ports, initial.source_ports, loaded.source_ports),
            inbound_tags: values(self.inbound_tags, initial.inbound_tags, loaded.inbound_tags),
            network: self.network.get(),
            protocol: self.protocol.get(),
        }
    }
}

fn domain_picker(dialog: RuleDialog, primary: bool) -> impl IntoElement {
    let (matcher, input) = if primary {
        (dialog.matcher, dialog.pattern)
    } else {
        (dialog.extra_matcher, dialog.domains)
    };
    nsh_base::select()
        .items(|| {
            DomainMatch::ALL
                .map(|m| nsh_base::SelectItem::new(m.label(), m.label()))
                .to_vec()
        })
        .value(move || nsh_base::SelectValue::from(matcher.get().label()))
        .on_change(move |choice: &Option<SharedString>| {
            if let Some(mode) = DomainMatch::ALL
                .into_iter()
                .find(|m| choice.as_deref() == Some(m.label()))
            {
                match matcher.get().switch_input(mode, &input.get()) {
                    Ok(next) => input.set(next),
                    Err(message) => {
                        dialog.error.set(Some(message.into()));
                        return;
                    }
                }
                matcher.set(mode);
                dialog.error.set(None);
            }
        })
        .accessibility_label("域名匹配方式")
        .cover(false)
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_1()
                .rounded(|| theme().radius)
                .border(crate::ui::stroke_width)
                .border_color(|| theme().border)
                .bg(|| theme().popover)
                .shadow_md()
        })
        .item_class("rounded-sm focus:bg-focus-fill")
        .render_item(move |entry: &nsh_base::SelectEntry| {
            let item = entry.value.clone();
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .child(view().w_4().child(when(
                    move || item.as_ref() == matcher.get().label(),
                    || {
                        crate::ui::icon_dynamic(
                            crate::ui::IconName::Check,
                            14.0,
                            crate::ui::success_color,
                        )
                    },
                )))
                .child(
                    text(entry.title.clone())
                        .text_sm()
                        .text_color(|| theme().popover_foreground),
                )
        })
        .trigger(
            view()
                .test_id(if primary {
                    "rule-domain-mode"
                } else {
                    "rule-extra-domain-mode"
                })
                .flex_row()
                .gap_2()
                .items_center()
                .justify_between()
                .min_w(px(144.0))
                .px_2()
                .h_8()
                .rounded(move || px(crate::ui::radius_tile()))
                .focus_visible(crate::ui::keyboard_focus)
                .hover(|s| s.bg(|| theme().accent))
                .child(
                    text(move || matcher.get().label())
                        .ui_label()
                        .text_color(|| theme().foreground),
                )
                .child(crate::ui::icon_dynamic(
                    crate::ui::IconName::ChevronDown,
                    14.0,
                    || theme().muted_foreground,
                )),
        )
}

fn match_example(dialog: RuleDialog) -> String {
    if dialog.kind.get() != RuleKind::Domain {
        return dialog.kind.get().example().into();
    }
    let expression = dialog.expression();
    let values = parse_domain_list(&expression);
    let pattern = match values.as_slice() {
        [] => {
            return match dialog.matcher.get() {
                DomainMatch::Suffix => "example.com · *.example.com",
                DomainMatch::Exact => "仅 example.com",
                DomainMatch::Keyword => "包含关键词",
                DomainMatch::Regex => "多条正则用分号分隔",
                DomainMatch::Category => "geosite:cn",
                DomainMatch::Raw => "无前缀 → 包含关键词",
            }
            .to_owned();
        }
        [value] => value,
        many => return format!("{} 个表达式 · 任一匹配", many.len()),
    };
    if let Some(name) = pattern.strip_prefix("domain:") {
        format!("{name} · *.{name}")
    } else if let Some(name) = pattern.strip_prefix("full:") {
        format!("仅 {name}")
    } else if let Some(tag) = pattern.strip_prefix("geosite:") {
        format!("域名分类 · {tag}")
    } else if pattern.starts_with("regexp:") {
        "正则表达式 · 多条用分号分隔".into()
    } else {
        format!(
            "包含 {}",
            pattern.strip_prefix("keyword:").unwrap_or(pattern)
        )
    }
}

fn condition_preview(dialog: RuleDialog, conditions: Memo<RuleConditions>) -> impl IntoElement {
    dynamic(move || {
        let merged =
            merge_primary_conditions(dialog.kind.get(), &dialog.expression(), conditions.get());
        let warning = dialog
            .rules
            .with(|p| p.domain_strategy.combination_warning(&merged));
        let mut row = view()
            .test_id("rule-condition-preview")
            .flex_row()
            .flex_wrap()
            .gap_1()
            .items_center();
        if merged.is_empty() {
            return row.hidden();
        }
        let mut parts = Vec::new();
        for (label, values) in [
            ("域名", merged.domains),
            ("IP", merged.ips),
            ("端口", merged.ports),
            ("来源端口", merged.source_ports),
            ("入站", merged.inbound_tags),
        ] {
            if !values.is_empty() {
                let joined = values.join(" 或 ");
                let summary = if joined.chars().count() > 32 {
                    format!(
                        "{}…（{} 项）",
                        joined.chars().take(22).collect::<String>(),
                        values.len()
                    )
                } else {
                    joined
                };
                parts.push((label, summary));
            }
        }
        if !merged.network.is_any() {
            parts.push(("网络", merged.network.label().to_owned()));
        }
        if let Some(protocol) = merged.protocol {
            parts.push(("协议", advanced::protocol_label(protocol).to_owned()));
        }
        for (index, (name, value)) in parts.into_iter().enumerate() {
            if index > 0 {
                row = row.child(micro_label_zh("且"));
            }
            row = row.child(crate::ui::metadata_chip(name, &value));
        }
        let action = match dialog.action.get() {
            RuleAction::Proxy if dialog.fixed_node.with(Option::is_some) => "固定代理",
            action => action.label(),
        };
        row = row
            .child(super::route_arrow())
            .child(crate::ui::metadata_chip("动作", action));
        if let Some(warning) = warning {
            row = row.child(text(warning).ui_hint().text_color(warning_color));
        }
        row
    })
}

fn condition_field(
    label: &'static str,
    id: &'static str,
    example: &'static str,
    value: Signal<String>,
    items: impl Fn() -> Vec<String> + 'static,
    error: Signal<Option<String>>,
) -> impl IntoElement {
    let items = computed(items);
    view()
        .flex_col()
        .gap_1()
        .child(micro_label_zh(label))
        .child(
            crate::ui::tech_input(value, label, move |text: &str| {
                value.set(text.to_owned());
                error.set(None);
            })
            .test_id(id)
            .placeholder(example),
        )
        .child(dynamic(move || {
            let mut row = view().flex_row().flex_wrap().gap_1();
            let values = items.get();
            if values.len() < 2 || parse_domain_list(&values.join("; ")) != values {
                return row.hidden();
            }
            for (index, item) in values.iter().take(6).enumerate() {
                let label = format!("移除{label}第 {} 项：{item}", index + 1);
                let expected = item.clone();
                row = row.child(
                    crate::ui::small_action(move || {
                        let mut next = items.get_untracked();
                        if next.get(index) != Some(&expected) {
                            return;
                        }
                        next.remove(index);
                        value.set(next.join("; "));
                        error.set(None);
                    })
                    .accessibility_label(label)
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .min_h(px(28.0))
                    .max_w(relative(1.0))
                    .child(
                        text(item.clone())
                            .ui_data()
                            .min_w_0()
                            .truncate()
                            .text_color(|| theme().foreground),
                    )
                    .child(crate::ui::icon_dynamic(
                        crate::ui::IconName::Clear,
                        14.0,
                        || theme().muted_foreground,
                    )),
                );
            }
            if values.len() > 6 {
                row = row.child(micro_label_zh(format!("另有 {} 项", values.len() - 6)));
            }
            row
        }))
}

fn sniffing_guide(dialog: RuleDialog) -> impl IntoElement {
    let RuleDialog {
        rules,
        editing,
        sniffing_consent,
        ..
    } = dialog;
    let details = signal(false);
    let needs_consent = move || !rules.with(|prefs| prefs.sniffing) && !sniffing_consent.get();
    view()
        .flex_col()
        .gap_1()
        .child(when(
            move || rules.with(|prefs| prefs.sniffing),
            || micro_label_zh("当前草稿已开启协议嗅探。"),
        ))
        .child(when(needs_consent, || {
            text("未开启嗅探，协议条件不会命中。")
                .test_id("rule-sniffing-guide")
                .text_xs()
                .text_color(warning_color)
        }))
        .child(when(
            move || !rules.with(|prefs| prefs.sniffing) && sniffing_consent.get(),
            move || {
                text("嗅探开启 · 仅写入草稿")
                    .test_id("rule-sniffing-consent")
                    .text_xs()
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(
            text("整个规则档 · 调试日志可能含域名")
                .ui_hint()
                .text_color(warning_color),
        )
        .child(when(
            move || !rules.with(|prefs| prefs.sniffing && prefs.mode == RoutingMode::Rules),
            move || {
                text(move || {
                    if rules.with(|prefs| prefs.mode == RoutingMode::Rules) {
                        "保存后 · 内核下次启动生效"
                    } else {
                        "保存后 · 切回规则档生效"
                    }
                })
                .text_xs()
                .text_color(|| theme().muted_foreground)
            },
        ))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .child(when(needs_consent, move || {
                    compact_button(
                        move || {
                            if editing.get().is_some() {
                                "保存规则时一并开启嗅探"
                            } else {
                                "添加规则时一并开启嗅探"
                            }
                        },
                        || true,
                        move || sniffing_consent.set(true),
                    )
                    .test_id("rule-sniffing-enable")
                }))
                .child(detail_button(details, "查看嗅探详情", "收起嗅探详情")),
        )
        .child(when(
            move || details.get(),
            || {
                view()
                    .flex_col()
                    .gap_1()
                    .child(micro_label_zh(SNIFFING_SCOPE))
                    .child(micro_label_zh(SNIFFING_DETAILS))
            },
        ))
}

fn advanced_fields(
    dialog: RuleDialog,
    conditions: Memo<RuleConditions>,
    header: ElementRef,
    geo: Memo<Rc<xrz_model::GeoAssets>>,
) -> impl IntoElement {
    let RuleDialog {
        domains,
        ips,
        ports,
        source_ports,
        inbound_tags,
        network,
        protocol,
        error,
        ..
    } = dialog;
    let format_help = signal(false);
    let current = conditions.get_untracked();
    let show_domains = signal(!current.domains.is_empty());
    let show_ips = signal(!current.ips.is_empty());
    let show_ports = signal(!current.ports.is_empty());
    let show_source = signal(!current.source_ports.is_empty());
    let show_inbound = signal(!current.inbound_tags.is_empty());
    let show_protocol = signal(!current.network.is_any() || current.protocol.is_some());
    let available = move |kind, field: Signal<String>| {
        dialog.kind.get() != kind || !field.with(String::is_empty)
    };
    let toggle = move |label: &'static str, shown: Signal<bool>| {
        compact_button(
            label,
            || true,
            move || {
                shown.update(|v| *v = !*v);
                if shown.get_untracked() {
                    header.reveal(
                        nsh_core::RevealOptions::default()
                            .vertical(nsh_core::ScrollAlignment::Start)
                            .animated(false),
                    );
                }
            },
        )
        .expanded(move || Some(shown.get()))
        .child(dynamic(move || {
            crate::ui::icon(
                if shown.get() {
                    crate::ui::IconName::ChevronUp
                } else {
                    crate::ui::IconName::Plus
                },
                14.0,
                theme().muted_foreground,
            )
        }))
    };
    view()
        .test_id("rule-advanced")
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(when(move || available(RuleKind::Domain, domains), move || toggle("目标域名",show_domains)))
                .child(when(move || available(RuleKind::Ip, ips), move || toggle("目标 IP",show_ips)))
                .child(when(move || available(RuleKind::Port, ports), move || toggle("目标端口",show_ports)))
                .child(toggle("来源端口",show_source))
                .child(toggle("入站标签",show_inbound))
                .child(toggle("连接协议",show_protocol))
                .child(detail_button(format_help, "格式说明", "收起格式说明")),
        )
        .child(when(
            move || format_help.get(),
            || {
                view().gap_1()
                    .child(micro_label_zh("条件之间「且」 · 同一字段内「或」"))
                    .child(micro_label_zh("同类目标可在主输入中批量填写。多值用逗号或分号分隔，正则和关键词中的逗号会保留。"))
            },
        ))
        .child(when(
            move || show_domains.get() && available(RuleKind::Domain, domains),
            move || {
                view()
                    .gap_1()
                    .child(domain_picker(dialog, false))
                    .child(condition_field(
                        "目标域名",
                        "rule-domains",
                        "full:api.example.com;geosite:cn",
                        domains,
                        move || conditions.with(|c| c.domains.clone()),
                        error,
                    ))
                    .child(when(move || dialog.extra_matcher.get() == DomainMatch::Category,
                        move || super::category_search(geo, domains, error, true)))
            },
        ))
        .child(when(
            move || show_ips.get() && available(RuleKind::Ip, ips),
            move || {
                condition_field(
                    "目标 IP",
                    "rule-ips",
                    "192.0.2.0/24;2001:db8::/32",
                    ips,
                    move || conditions.with(|c| c.ips.clone()),
                    error,
                )
            },
        ))
        .child(when(
            move || show_ports.get() && available(RuleKind::Port, ports),
            move || {
                condition_field(
                    "目标端口",
                    "rule-ports",
                    "80,443,1000-2000",
                    ports,
                    move || conditions.with(|c| c.ports.clone()),
                    error,
                )
            },
        ))
        .child(when(show_source, move || condition_field(
            "来源端口",
            "rule-source-ports",
            "1000-2000",
            source_ports,
            move || conditions.with(|c| c.source_ports.clone()),
            error,
        )))
        .child(when(show_inbound, move || view().gap_1().child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(micro_label_zh("入站标签"))
                .children(
                    [
                        ("SOCKS", xrz_model::SOCKS_INBOUND_TAG),
                        ("HTTP", xrz_model::HTTP_INBOUND_TAG),
                    ]
                    .map(|(label, tag)| {
                        crate::ui::toggle_chip(
                            label,
                            || true,
                            move || {
                                conditions.with(|c| {
                                    c.inbound_tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
                                })
                            },
                            move || {
                                let mut tags = conditions.get().inbound_tags;
                                if tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                                    tags.retain(|t| !t.eq_ignore_ascii_case(tag));
                                } else {
                                    tags.push(tag.to_owned());
                                }
                                inbound_tags.set(tags.join("; "));
                                error.set(None);
                            },
                        )
                    }),
                )
                .child(micro_label_zh("未选时不限")),
        )
        .child(condition_field(
            "自定义入站标签",
            "rule-inbound-tags",
            "socks-in;http-in",
            inbound_tags,
            move || conditions.with(|c| c.inbound_tags.clone()),
            error,
        ))))
        .child(when(show_protocol, move || view().gap_2().child(
            view()
                .flex_col()
                .gap_1()
                .child(micro_label_zh("网络协议"))
                .child(
                    radio_group().flex_row().flex_wrap().gap_2().children(
                        [
                            RuleNetwork::Any,
                            RuleNetwork::Tcp,
                            RuleNetwork::Udp,
                            RuleNetwork::TcpUdp,
                        ]
                        .into_iter()
                        .map(|option| {
                            radio_chip(
                                option.label(),
                                "网络协议",
                                || true,
                                move || network.get() == option,
                                move || network.set(option),
                            )
                        }),
                    ),
                ),
        )
        .child(
            view()
                .flex_col()
                .gap_1()
                .child(micro_label_zh("协议条件"))
                .child(
                    radio_group()
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .child(radio_chip(
                            "不限",
                            "协议条件",
                            || true,
                            move || protocol.get().is_none(),
                            move || protocol.set(None),
                        ))
                        .child(radio_chip(
                            "HTTP",
                            "协议条件",
                            || true,
                            move || protocol.get() == Some(RuleProtocol::Http),
                            move || protocol.set(Some(RuleProtocol::Http)),
                        ))
                        .child(radio_chip(
                            "TLS",
                            "协议条件",
                            || true,
                            move || protocol.get() == Some(RuleProtocol::Tls),
                            move || protocol.set(Some(RuleProtocol::Tls)),
                        )),
                )
                .child(when(
                    move || {
                        protocol.get().is_some()
                            && matches!(network.get(), RuleNetwork::Udp | RuleNetwork::TcpUdp)
                    },
                    || {
                        text("协议条件只适用于 TCP，不能与 UDP 组合；请改为 TCP 或网络不限。")
                            .test_id("rule-protocol-udp-warning")
                            .text_xs()
                            .text_color(destructive_color())
                    },
                ))
                .child(when(
                    move || protocol.get().is_some(),
                    move || sniffing_guide(dialog),
                )),
        )))
}

pub(super) fn rule_dialog(
    dialog: RuleDialog,
    submit: Rc<dyn Fn()>,
    node_data: DataStore,
    geo: Memo<Rc<xrz_model::GeoAssets>>,
) -> impl IntoElement {
    let RuleDialog {
        open,
        editing,
        copying,
        kind,
        pattern,
        action,
        error,
        advanced_open,
        protocol,
        fixed_node,
        ..
    } = dialog;
    let picker_missing = computed(move || {
        let nodes = node_data.nodes();
        fixed_node.with(|id| id.as_ref().is_some_and(|id| fixed_node_missing(&nodes, id)))
    });
    let title = move || {
        if copying.get() {
            "复制为新规则"
        } else if editing.get().is_some() {
            "编辑规则"
        } else {
            "添加规则"
        }
    };
    let confirm_label = move || {
        if editing.get().is_some() {
            "更新草稿"
        } else {
            "加入草稿"
        }
    };
    let close = move || open.set(false);
    let confirm = submit;
    super::super::shared::form_dialog(open, title, 460.0, move || {
        let conditions = computed(move || dialog.conditions());
        let primary_input = element_ref();
        after_answer(move || primary_input.focus());
        let advanced_header = element_ref();
        let error_anchor = element_ref();
        effect(move || {
            if error.with(Option::is_some) {
                error_anchor.reveal(
                    nsh_core::RevealOptions::default()
                        .vertical(nsh_core::ScrollAlignment::End)
                        .animated(false),
                );
            }
        });
        let body = view()
            .w_full()
            .min_h(px(288.0))
            .flex_col()
            .gap_3()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(micro_label_zh("匹配目标"))
                    .child(
                        radio_group()
                            .flex_row()
                            .gap_2()
                            .child(radio_chip(
                                "域名",
                                "匹配目标",
                                || true,
                                move || kind.get() == RuleKind::Domain,
                                move || kind.set(RuleKind::Domain),
                            ))
                            .child(radio_chip(
                                "IP",
                                "匹配目标",
                                || true,
                                move || kind.get() == RuleKind::Ip,
                                move || kind.set(RuleKind::Ip),
                            ))
                            .child(radio_chip(
                                "端口",
                                "匹配目标",
                                || true,
                                move || kind.get() == RuleKind::Port,
                                move || kind.set(RuleKind::Port),
                            )),
                    ),
            )
            .child(
                view()
                    .gap_1()
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .child(when(
                                move || kind.get() == RuleKind::Domain,
                                move || domain_picker(dialog, true),
                            ))
                            .child(
                                view().flex_1().min_w_0().child(
                                    crate::ui::tech_input(
                                        pattern,
                                        "规则匹配内容",
                                        move |text: &str| {
                                            pattern.set(text.to_owned());
                                            error.set(None);
                                        },
                                    )
                                    .test_id("rule-pattern")
                                    .element_ref(&primary_input)
                                    .placeholder("输入匹配内容"),
                                ),
                            ),
                    )
                    .child(
                        text(move || match_example(dialog))
                            .test_id("rule-match-example")
                            .ui_hint()
                            .truncate()
                            .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(when(
                move || {
                    kind.get() == RuleKind::Domain && dialog.matcher.get() == DomainMatch::Category
                },
                move || super::category_search(geo, pattern, error, true),
            ))
            .child(when(
                move || protocol.get().is_some() && pattern.with(|text| text.trim().is_empty()),
                || {
                    text("只按协议匹配时，此处可留空。")
                        .test_id("rule-protocol-only-hint")
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(
                view()
                    .flex_col()
                    .gap_1()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(super::route_arrow())
                            .child(
                                radio_group()
                                    .flex_row()
                                    .gap_2()
                                    .child(radio_chip(
                                        "直连",
                                        "规则动作",
                                        || true,
                                        move || action.get() == RuleAction::Direct,
                                        move || action.set(RuleAction::Direct),
                                    ))
                                    .child(radio_chip(
                                        "代理",
                                        "规则动作",
                                        || true,
                                        move || action.get() == RuleAction::Proxy,
                                        move || action.set(RuleAction::Proxy),
                                    ))
                                    .child(radio_chip(
                                        "拦截",
                                        "规则动作",
                                        || true,
                                        move || action.get() == RuleAction::Block,
                                        move || action.set(RuleAction::Block),
                                    )),
                            ),
                    )
                    .child(when(
                        move || action.get() == RuleAction::Proxy,
                        move || {
                            view()
                                .test_id("rule-fixed-node-row")
                                .flex_col()
                                .gap_1()
                                .child(when(
                                    move || fixed_node.get().is_some(),
                                    || micro_label_zh("固定出口 · 不随当前节点切换"),
                                ))
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(180.0))
                                                .child(node_picker::fixed_node_picker(fixed_node)),
                                        )
                                        .child(when(
                                            move || fixed_node.get().is_some(),
                                            move || {
                                                compact_button(
                                                    "跟随当前节点",
                                                    || true,
                                                    move || fixed_node.set(None),
                                                )
                                                .test_id("rule-fixed-node-follow")
                                            },
                                        )),
                                )
                                .child(when(
                                    move || picker_missing.get(),
                                    || {
                                        text("固定节点已丢失，请重新选择或改为跟随当前节点")
                                            .test_id("rule-fixed-node-missing")
                                            .text_xs()
                                            .text_color(warning_color)
                                    },
                                ))
                        },
                    )),
            )
            .child(
                view()
                    .element_ref(&advanced_header)
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        compact_button(
                            "高级条件",
                            || true,
                            move || {
                                advanced_open.update(|open| *open = !*open);
                                if advanced_open.get_untracked() {
                                    advanced_header.reveal(
                                        nsh_core::RevealOptions::default()
                                            .vertical(nsh_core::ScrollAlignment::Start)
                                            .animated(false),
                                    );
                                }
                            },
                        )
                        .child(dynamic(move || {
                            let icon = if advanced_open.get() {
                                crate::ui::IconName::ChevronUp
                            } else {
                                crate::ui::IconName::ChevronDown
                            };
                            crate::ui::icon(icon, 14.0, theme().muted_foreground)
                        }))
                        .expanded(move || Some(advanced_open.get()))
                        .test_id("rule-advanced-toggle"),
                    )
                    .child(when(
                        move || {
                            !advanced_open.get()
                                && conditions.with(|conditions| !conditions.is_empty())
                        },
                        move || {
                            text(move || {
                                format!(
                                    "{} 项高级条件",
                                    conditions.with(advanced::conditions_count)
                                )
                            })
                            .ui_hint()
                            .text_color(|| theme().muted_foreground)
                        },
                    )),
            )
            .child(when(
                move || {
                    advanced_open.get()
                        || !pattern.get().is_empty()
                        || conditions.with(|c| !c.is_empty())
                },
                move || condition_preview(dialog, conditions),
            ))
            .child(when(
                move || advanced_open.get(),
                move || advanced_fields(dialog, conditions, advanced_header, geo),
            ))
            .child(when(
                move || copying.get(),
                || {
                    text("不能重复添加相同条件，请先修改匹配内容。")
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(view().element_ref(&error_anchor).child(inline_error(error)));
        let actions = super::super::shared::dialog_footer(
            close,
            primary_button_dynamic(confirm_label, || true, {
                let confirm = Rc::clone(&confirm);
                move || confirm()
            })
            .into_element(),
        );
        (body.into_element(), actions)
    })
}
