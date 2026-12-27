mod advanced;
mod dns_diag;
mod dns_settings;
mod evidence;
mod explain;
mod history;
mod node_picker;
mod rule_io;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use nsh_base::{button, menu, menu_item, radio_group, theme, tooltip};
use nsh_core::prelude::*;
use xrz_model::routing::parse_domain_list;
use xrz_model::{
    DnsPrefs, DnsServer, GeoAssets, GeoFile, KernelConfigValues, QueryStrategy, RULE_PRESETS,
    RoutingMode, RoutingPrefs, RoutingRule, RuleAction, RuleConditions, RuleKind, RuleNetwork,
    RulePreset, RuleProtocol,
};

use crate::data::DataStore;
use crate::nav::{Nav, SettingsSection};
use crate::session::KernelSession;
use crate::switch::{self, ConfigApply, SwitchFlow};
use crate::ui::{
    IconName, Toasts, Typography, compact_button, default_button, destructive_color, detail_button,
    icon, keyboard_focus, menu_item_surface, menu_popup, micro_label_zh, mono_family,
    preference_switch, preference_switch_dynamic, primary_button_dynamic, radio_chip, radius_tile,
    success_color, warning_color,
};

use super::shared::{SaveError, inline_error, save_bar, setting_card};

type EditDns = Rc<dyn Fn(Option<(usize, DnsServer)>)>;

const TAB_RULES: &str = "规则";
const TAB_EXPLAIN: &str = "解释器";
const TAB_DNS: &str = "DNS";

const SNIFFING_SCOPE: &str = "仅在本机 SOCKS TCP 和 HTTP CONNECT 隧道中识别 HTTP/TLS 供分流，不解密载荷，调试日志可能含域名。";
const SNIFFING_DETAILS: &str = "整个规则档共用此设置。UDP 和普通 HTTP 代理请求不走嗅探。内核只读取连接开始时的 HTTP 或 TLS 元数据，不记录载荷，不改写拨号目标（routeOnly: true）。";

const DNS_SCOPE_NOTE: &str = "这里的 DNS 用于路由匹配，不改变系统 DNS。即使最终走代理，匹配 IP 规则时也可能先在本机解析域名。直连拨号仍由系统解析。改动随内核重启生效。";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Rules,
    Explain,
    Dns,
}

enum RuleSeed {
    New,
    Edit(RoutingRule),
    Copy(RoutingRule),
    PrefillProxy(String),
}

fn outlet_display_name(node: &xrz_model::Node) -> &str {
    node.name.trim()
}

fn format_outlet(index: usize, node: &xrz_model::Node, private: bool, duplicated: bool) -> String {
    if private {
        return format!("节点 {:02}", index + 1);
    }
    let name = outlet_display_name(node);
    if name.is_empty() {
        return format!("节点 {:02}", index + 1);
    }
    if duplicated {
        format!("{name} · 节点 {:02}", index + 1)
    } else {
        name.to_owned()
    }
}

pub(super) fn outlet_label(nodes: &[xrz_model::Node], id: &str, private: bool) -> String {
    let Some((index, node)) = nodes.iter().enumerate().find(|(_, node)| node.id == id) else {
        return "节点已丢失".to_owned();
    };
    let name = outlet_display_name(node);
    let duplicated = !private
        && !name.is_empty()
        && nodes
            .iter()
            .filter(|other| outlet_display_name(other) == name)
            .count()
            > 1;
    format_outlet(index, node, private, duplicated)
}

pub(super) fn outlet_labels(nodes: &[xrz_model::Node], private: bool) -> Vec<String> {
    if private {
        return nodes
            .iter()
            .enumerate()
            .map(|(index, node)| format_outlet(index, node, true, false))
            .collect();
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for node in nodes {
        let name = outlet_display_name(node);
        if !name.is_empty() {
            *counts.entry(name).or_insert(0) += 1;
        }
    }
    nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let name = outlet_display_name(node);
            let duplicated = !name.is_empty() && counts.get(name).copied().unwrap_or(0) > 1;
            format_outlet(index, node, false, duplicated)
        })
        .collect()
}

fn fixed_node_missing(nodes: &[xrz_model::Node], id: &str) -> bool {
    !nodes.iter().any(|node| node.id == id)
}

fn rule_title(rule: &RoutingRule) -> String {
    if !rule.pattern.trim().is_empty() {
        return rule.pattern.clone();
    }
    match rule.conditions.protocol {
        Some(protocol) => format!("仅协议 · {}", advanced::protocol_label(protocol)),
        None => "无匹配内容".to_owned(),
    }
}

#[derive(Clone, Copy)]
pub(super) struct RoutingDraft {
    rules: Signal<RoutingPrefs>,
    dns: Signal<DnsPrefs>,
    tab: Signal<Tab>,
    save_error: Signal<Option<String>>,
    explain: explain::Panel,
    dns_diag: dns_diag::Panel,
    transfer: rule_io::TransferState,
}

pub(super) fn routing_matches(draft: &RoutingPrefs, saved: &RoutingPrefs) -> bool {
    if draft.mode == saved.mode {
        return draft == saved;
    }
    let mut normalized = draft.clone();
    normalized.mode = saved.mode;
    normalized == *saved
}

impl RoutingDraft {
    pub(super) fn changed(self, settings: &xrz_model::Settings) -> bool {
        !self
            .rules
            .with(|rules| routing_matches(rules, &settings.routing))
            || self.dns.with(|dns| dns != &settings.dns)
    }

    pub(super) fn new() -> Self {
        let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
        let saved = untracked(|| data.settings());
        let rules = signal(saved.routing);
        let dns = signal(saved.dns);
        let explain = explain::Panel::new(rules, dns, data.clone());
        let dns_diag = dns_diag::Panel::new(rules, dns, data.clone());
        let transfer = rule_io::TransferState::new(rules);
        effect(move || {
            let mode = data.settings().routing.mode;
            if rules.get_untracked().mode != mode {
                rules.update(|prefs| prefs.mode = mode);
            }
        });
        Self {
            rules,
            dns,
            explain,
            dns_diag,
            transfer,
            tab: signal(Tab::Rules),
            save_error: signal(None),
        }
    }
}

pub fn routing_section(draft: RoutingDraft) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");

    let RoutingDraft {
        rules,
        dns,
        tab,
        explain,
        transfer,
        save_error,
        ..
    } = draft;

    transfer.watch_import(nav, tab);
    let rule_state = rule_dialog_state(rules, data.clone());
    let dns_state = dns_dialog_state(dns);
    let host_state = dns_settings::host_dialog_state(dns);
    let (enabled, label, save, dirty) = save_actions(&data, &session, &flow, &toasts, draft);
    {
        let open_rule = rule_state.open_rule.clone();
        let dialog_open = rule_state.dialog.open;
        let prefill_data = data.clone();
        let prefill_toasts = toasts.clone();
        effect(move || {
            let Some(node_id) = nav.take_rule_node() else {
                return;
            };
            tab.set(Tab::Rules);
            if dialog_open.get_untracked() {
                prefill_toasts.failure(
                    "未打开新增规则",
                    "当前规则对话框正在编辑，请先关闭后再从节点入口新建规则",
                );
                return;
            }
            if !prefill_data.nodes().iter().any(|node| node.id == node_id) {
                prefill_toasts.failure("未打开新增规则", "指定节点已不存在，草稿未改变");
                return;
            }
            open_rule(RuleSeed::PrefillProxy(node_id));
        });
    }

    let geo = {
        let geo_manager = use_context::<crate::geo_manager::GeoManager>()
            .expect("GeoManager context 由 App 提供");
        let refresh_data = data.clone();
        let assets = computed(move || {
            let updated = matches!(
                geo_manager.phase(),
                crate::geo_manager::GeoPhase::Done { .. }
                    | crate::geo_manager::GeoPhase::Partial { .. }
            );
            (refresh_data.geo_asset_dir(), updated)
        });
        computed(move || {
            Rc::new(
                assets
                    .get()
                    .0
                    .map(|dir| GeoAssets::load(&dir))
                    .unwrap_or_default(),
            )
        })
    };
    let tab_toasts = toasts.clone();
    let panel_data = data.clone();

    view()
        .flex_1()
        .min_h_0()
        .flex_col()
        .gap_3()
        .child(view().w_full().child(tab_row(tab)))
        .child(view().flex_1().min_h_0().flex_col().child(dynamic(move || {
            match tab.get() {
                Tab::Rules => super::shared::group_surface()
                    .p(px(crate::ui::CONTENT_INSET))
                    .flex_1()
                    .min_h_0()
                    .flex_col()
                    .gap_3()
                    .child(mode_banner(panel_data.clone()))
                    .child(rules_panel(
                        rules,
                        panel_data.clone(),
                        geo,
                        rule_state.open_rule.clone(),
                        tab_toasts.clone(),
                        nav,
                        RulesPanelAux {
                            session: session.clone(),
                            transfer,
                        },
                    ))
                    .into_element(),
                Tab::Explain => scroll()
                    .flex_1()
                    .min_h_0()
                    .child(
                        super::shared::group_surface()
                            .p(px(crate::ui::CONTENT_INSET))
                            .child(explain.panel(panel_data.clone(), nav, tab_toasts.clone())),
                    )
                    .into_element(),
                Tab::Dns => scroll()
                    .flex_1()
                    .min_h_0()
                    .child(
                        super::shared::group_surface()
                            .p(px(crate::ui::CONTENT_INSET))
                            .child(dns_panel(
                                draft,
                                dns_state.open_dns.clone(),
                                host_state.open_host.clone(),
                                panel_data.clone(),
                                session.clone(),
                                nav,
                                tab_toasts.clone(),
                            )),
                    )
                    .into_element(),
            }
        })))
        .child(history::restore_bar(
            flow,
            draft,
            data.clone(),
            toasts.clone(),
        ))
        .child(crate::ui::hairline())
        .child(save_bar(
            enabled,
            label,
            save,
            SaveError::AboveActions(save_error),
            dirty,
            ("设置", move |data: &DataStore| {
                transfer.invalidate_import();
                let saved = data.settings();
                rules.set(saved.routing);
                dns.set(saved.dns);
            }),
        ))
        .child(rule_dialog(
            rule_state.dialog,
            rule_state.submit_rule,
            data.clone(),
        ))
        .child(dns_dialog(dns_state.dialog, dns_state.submit_dns))
        .child(dns_settings::host_dialog(
            host_state.dialog,
            host_state.submit_host,
        ))
        .child(rule_io::import_dialog(transfer, toasts.clone()))
        .child(rule_io::export_dialog(transfer, toasts.clone()))
}

fn save_actions(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    toasts: &Toasts,
    draft: RoutingDraft,
) -> (
    impl Fn() -> bool + 'static,
    impl Fn() -> &'static str + 'static,
    impl Fn(super::shared::SaveReceipt) + 'static,
    impl Fn() -> bool + 'static,
) {
    let RoutingDraft {
        rules,
        dns,
        save_error,
        ..
    } = draft;
    let dirty = {
        let data = data.clone();
        move || draft.changed(&data.settings())
    };
    let checking = signal(false);
    let enabled = move || !checking.get();
    let label = {
        let data = data.clone();
        let session = session.clone();
        let flow = flow.clone();
        move || {
            if checking.get() {
                "正在校验…"
            } else {
                let (previous, values) = routing_save_values(&data, rules, dns);
                let plan = if rules_only_without_restart(&previous, &values) {
                    ConfigApply::SaveOnly
                } else {
                    switch::plan_config_apply(&session.phase(), flow.pending().is_some())
                };
                match plan {
                    ConfigApply::SaveAndRestart => "保存并重启内核",
                    ConfigApply::SaveOnly => "保存",
                }
            }
        }
    };
    let save = {
        let (data, session, flow, toasts) =
            (data.clone(), session.clone(), flow.clone(), toasts.clone());
        move |receipt: super::shared::SaveReceipt| {
            let (previous, values) = routing_save_values(&data, rules, dns);
            if checking.get() || flow.configuration_busy(&session) {
                return;
            }
            if let Err(reason) = values.routing.validate_node_refs(&data.nodes()) {
                save_error.set(Some(reason.clone()));
                toasts.failure("规则未保存", reason);
                return;
            }
            checking.set(true);
            save_error.set(None);
            let (data, session, flow, toasts) =
                (data.clone(), session.clone(), flow.clone(), toasts.clone());
            spawn(async move {
                let result = switch::verify_candidate(&data, &session, &flow, &values).await;
                checking.set(false);
                if !routing_matches(&rules.get(), &values.routing) || dns.get() != values.dns {
                    save_error.set(Some("草稿已变化，请重新保存".into()));
                    return;
                }
                let label = match (
                    previous.routing != values.routing,
                    previous.dns != values.dns,
                ) {
                    (true, false) => "分流规则",
                    (false, true) => "DNS",
                    _ => "设置",
                };
                let result = result.and_then(|verified| {
                    if data.kernel_config() != previous {
                        return Err("配置已变化，请重新确认后再保存".into());
                    }
                    if !verified || rules_only_without_restart(&previous, &values) {
                        data.set_kernel_config(&values)?;
                        flow.record_config_change(&previous, &values);
                        toasts.info(if verified {
                            "规则草稿已保存 · 切回规则档位后生效"
                        } else {
                            "设置已保存 · 缺少节点或内核，尚未校验"
                        });
                        Ok(switch::ConfigSave::Saved)
                    } else {
                        switch::apply_kernel_config(&data, &session, &flow, &toasts, values)
                    }
                });
                match result {
                    Ok(result) => receipt.complete(label, result),
                    Err(message) => {
                        save_error.set(Some(message.clone()));
                        toasts.failure("内核设置未生效", message);
                    }
                }
            });
        }
    };
    (enabled, label, save, dirty)
}

fn routing_save_values(
    data: &DataStore,
    rules: Signal<RoutingPrefs>,
    dns: Signal<DnsPrefs>,
) -> (KernelConfigValues, KernelConfigValues) {
    let previous = data.kernel_config();
    let mut values = KernelConfigValues {
        routing: rules.get(),
        dns: dns.get(),
        geo_asset_dir: previous.geo_asset_dir.clone(),
        ..previous
    };
    values.routing.mode = previous.routing.mode;
    (previous, values)
}

fn rules_only_without_restart(previous: &KernelConfigValues, values: &KernelConfigValues) -> bool {
    previous.routing.mode != RoutingMode::Rules
        && values.routing != previous.routing
        && values.dns == previous.dns
}

struct RuleDialogState {
    dialog: RuleDialog,
    open_rule: Rc<dyn Fn(RuleSeed)>,
    submit_rule: Rc<dyn Fn()>,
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

fn rule_dialog_state(rules: Signal<RoutingPrefs>, data: DataStore) -> RuleDialogState {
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
        let pattern = rule_pattern.get();
        let action = rule_action.get();
        let editing = rule_editing.get();
        let loaded = rule_loaded_conditions.get();
        let initial = rule_initial_text.get();
        let domains_text = rule_domains.get();
        let ips_text = rule_ips.get();
        let ports_text = rule_ports.get();
        let source_ports_text = rule_source_ports.get();
        let inbound_tags_text = rule_inbound_tags.get();
        let conditions = RuleConditions {
            domains: if domains_text == initial.domains {
                loaded.domains
            } else {
                parse_domain_list(&domains_text)
            },
            ips: if ips_text == initial.ips {
                loaded.ips
            } else {
                parse_domain_list(&ips_text)
            },
            ports: if ports_text == initial.ports {
                loaded.ports
            } else {
                parse_domain_list(&ports_text)
            },
            source_ports: if source_ports_text == initial.source_ports {
                loaded.source_ports
            } else {
                parse_domain_list(&source_ports_text)
            },
            network: rule_network.get(),
            inbound_tags: if inbound_tags_text == initial.inbound_tags {
                loaded.inbound_tags
            } else {
                parse_domain_list(&inbound_tags_text)
            },
            protocol: rule_protocol.get(),
        };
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
                        Ok(())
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
                        Ok(())
                    }
                    Err(reason) => Err(reason),
                }
            }
        };
        match result {
            Ok(()) => {
                if sniffing_consent && uses_protocol {
                    draft.sniffing = true;
                }
                rules.set(draft);
                rule_error.set(None);
                rule_open.set(false);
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

struct DnsDialogState {
    dialog: DnsDialog,
    open_dns: EditDns,
    submit_dns: Rc<dyn Fn()>,
}

fn dns_dialog_state(dns: Signal<DnsPrefs>) -> DnsDialogState {
    let dns_open = signal(false);
    let dns_editing = signal(None::<usize>);
    let dns_address = signal(String::new());
    let dns_domains = signal(String::new());
    let dns_skip_fallback = signal(false);
    let dns_error = signal(None::<String>);
    let dialog = DnsDialog {
        open: dns_open,
        editing: dns_editing,
        address: dns_address,
        domains: dns_domains,
        skip_fallback: dns_skip_fallback,
        error: dns_error,
    };

    let open_dns = Rc::new(move |existing: Option<(usize, DnsServer)>| {
        match existing {
            Some((index, server)) => {
                dns_editing.set(Some(index));
                dns_address.set(server.address);
                dns_domains.set(server.domains.join(";"));
                dns_skip_fallback.set(server.skip_fallback);
            }
            None => {
                dns_editing.set(None);
                dns_address.set(String::new());
                dns_domains.set(String::new());
                dns_skip_fallback.set(false);
            }
        }
        dns_error.set(None);
        dns_open.set(true);
    }) as Rc<dyn Fn(Option<(usize, DnsServer)>)>;

    let submit_dns = Rc::new(move || {
        let address = dns_address.get();
        let domains = parse_domain_list(&dns_domains.get());
        let editing = dns_editing.get();
        let mut draft = dns.get();
        let result = match editing {
            Some(index) => draft.replace_server(index, address, domains, dns_skip_fallback.get()),
            None => draft.add_server(address, domains, dns_skip_fallback.get()),
        };
        match result {
            Ok(()) => {
                dns.set(draft);
                dns_error.set(None);
                dns_open.set(false);
            }
            Err(reason) => dns_error.set(Some(reason)),
        }
    }) as Rc<dyn Fn()>;

    DnsDialogState {
        dialog,
        open_dns,
        submit_dns,
    }
}

fn mode_banner(data: DataStore) -> impl IntoElement {
    let banner_data = data.clone();
    when(
        move || data.settings().routing.mode != xrz_model::RoutingMode::Rules,
        move || {
            let data = banner_data.clone();
            view()
                .w_full()
                .px_3()
                .py_2()
                .rounded(move || px(radius_tile()))
                .border(crate::ui::stroke_width)
                .border_color(move || theme().border)
                .bg(move || theme().muted.opacity(0.35))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(move || {
                        format!(
                            "当前为{}档，分流规则保存后切回规则档才生效。",
                            data.settings().routing.mode.label()
                        )
                    })
                    .text_xs()
                    .text_color(move || theme().foreground),
                )
        },
    )
}

fn tab_row(tab: Signal<Tab>) -> impl IntoElement {
    const TABS: [(Tab, &str); 3] = [
        (Tab::Rules, TAB_RULES),
        (Tab::Explain, TAB_EXPLAIN),
        (Tab::Dns, TAB_DNS),
    ];
    radio_group()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_3()
        .children(TABS.map(|(item, label)| crate::ui::section_tab("分流分区", label, tab, item)))
}

struct RulesPanelAux {
    session: KernelSession,
    transfer: rule_io::TransferState,
}

fn rules_panel(
    rules: Signal<RoutingPrefs>,
    data: DataStore,
    geo: Memo<Rc<GeoAssets>>,
    open_rule: Rc<dyn Fn(RuleSeed)>,
    toasts: Toasts,
    nav: Nav,
    aux: RulesPanelAux,
) -> impl IntoElement {
    let RulesPanelAux { session, transfer } = aux;
    let add = {
        let open_rule = open_rule.clone();
        move || open_rule(RuleSeed::New)
    };
    let list_ref = element_ref();
    let count = computed(move || rules.with(|prefs| prefs.rules.len()));
    let markers = {
        let marker_data = data.clone();
        computed(move || {
            let draft = rules.get();
            let saved = marker_data.settings().routing;
            rule_markers(&draft.rules, &saved.rules)
        })
    };

    let list = {
        let row_data = data.clone();
        list(
            move || rules.with(|prefs| prefs.rules.len()),
            move |at| rule_row(at, rules, markers, open_rule.clone(), row_data.clone(), nav),
        )
        .keys(move || {
            rules.with(|prefs| {
                prefs
                    .rules
                    .iter()
                    .map(|rule| rule.id.clone())
                    .collect::<Vec<_>>()
            })
        })
        .test_id("routing-rule-list")
        .element_ref(&list_ref)
        .estimated_item_size(px(48.0))
        .separator(crate::ui::hairline)
        .empty(
            view().py_3().child(
                text(move || {
                    format!(
                        "尚无规则，默认走{}。",
                        rules.with(|prefs| prefs.default_outbound_for_mode().label())
                    )
                })
                .ui_hint()
                .text_color(move || theme().muted_foreground),
            ),
        )
        .footer(preset_block(rules, geo, toasts, nav, list_ref))
        .flex_1()
        .min_h_0()
    };

    view()
        .flex_1()
        .min_h_0()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(148.0))
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("匹配规则")
                                        .ui_heading()
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    text(move || {
                                        rules.with(|prefs| {
                                            let enabled = prefs
                                                .rules
                                                .iter()
                                                .filter(|rule| rule.enabled)
                                                .count();
                                            format!("已启用 {enabled}/{}", prefs.rules.len())
                                        })
                                    })
                                    .ui_hint()
                                    .tabular_nums()
                                    .text_color(|| theme().muted_foreground),
                                )
                                .child(when(
                                    move || count.get() > 5,
                                    move || {
                                        compact_button(
                                            "跳到预设",
                                            || true,
                                            move || list_ref.scroll_to_end(false),
                                        )
                                    },
                                )),
                        )
                        .child(crate::ui::meta_text(
                            "从上到下匹配，以首条启用且命中的规则为准。",
                        ))
                        .child(when(
                            {
                                let condition_session = session.clone();
                                move || evidence::running_rules_fact(&condition_session).is_some()
                            },
                            {
                                let text_session = session.clone();
                                move || {
                                    let session = text_session.clone();
                                    text(move || {
                                        evidence::running_rules_fact(&session).unwrap_or_default()
                                    })
                                    .text_xs()
                                    .font_family(mono_family)
                                    .test_id("routing-running-fact")
                                    .text_color(move || theme().muted_foreground)
                                }
                            },
                        )),
                )
                .child(
                    view()
                        .test_id("routing-header-actions")
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(transfer.actions())
                        .child(crate::ui::add_button("添加规则", add)),
                ),
        )
        .child(advanced::strategy_controls(rules))
        .child(advanced::sniffing_control(rules))
        .child(advanced::quality_summary(rules))
        .child(crate::ui::hairline())
        .child(list)
}

fn preset_block(
    rules: Signal<RoutingPrefs>,
    geo: Memo<Rc<GeoAssets>>,
    toasts: Toasts,
    nav: Nav,
    list_ref: ElementRef,
) -> impl IntoElement {
    let geo_manager =
        use_context::<crate::geo_manager::GeoManager>().expect("GeoManager context 由 App 提供");
    let data_for_geo = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let kernel_draft = use_context::<super::SettingsDrafts>()
        .expect("SettingsDrafts")
        .kernel;
    let expanded = signal(false);
    dynamic(move || {
        let assets = geo.get();
        let mut missing: Vec<(String, Vec<String>)> = Vec::new();
        let mut unknown = false;
        let mut buttons: Vec<AnyElement> = Vec::new();
        for preset in RULE_PRESETS {
            let gaps = preset_missing(preset, &assets);
            unknown |= preset_unknown(preset, &assets);
            let blocked = !gaps.is_empty();
            if blocked {
                missing.push((preset.name.to_owned(), gaps));
            }
            let toasts = toasts.clone();
            buttons.push(
                view()
                    .accessibility_description(preset.summary)
                    .tooltip(tooltip().child(text(preset.summary).text_xs()))
                    .child(compact_button(
                        preset.name,
                        move || !blocked,
                        move || {
                            let mut draft = rules.get();
                            let (added, skipped) = draft.add_preset(preset);
                            rules.set(draft);
                            if added > 0 {
                                after_answer(move || {
                                    list_ref.scroll_to_index(0, percentage(0.0), px(0.0), false)
                                });
                                toasts.info(format!(
                                    "已添加 {} {added} 条规则{}",
                                    preset.name,
                                    if skipped > 0 {
                                        "（部分已存在）"
                                    } else {
                                        ""
                                    }
                                ));
                            } else {
                                toasts.info(format!("{} 已在列表中", preset.name));
                            }
                        },
                    ))
                    .into_element(),
            );
        }

        let block = view()
            .test_id("routing-presets")
            .gap_3()
            .pt_3()
            .pb_4()
            .child(crate::ui::hairline())
            .child(
                view()
                    .gap_1()
                    .child(
                        text("快速添加预设")
                            .ui_section()
                            .text_color(|| theme().foreground),
                    )
                    .child(crate::ui::meta_text("添加到顶部，跳过重复规则")),
            )
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .justify_between()
                    .children(buttons),
            )
            .child(micro_label_zh(
                "屏蔽广告会拒绝匹配的连接，可能影响部分应用。",
            ));
        if missing.is_empty() && !unknown {
            return block.into_element();
        }
        let status = if unknown && !missing.is_empty() {
            format!("{} 个预设缺少分类，其他分类尚未全部核验。", missing.len())
        } else if missing.is_empty() {
            "无法读取 geo 分类，保存时将由内核校验。".to_owned()
        } else {
            format!("缺少 geo 分类，{} 个预设暂不可用。", missing.len())
        };
        let blocked = !missing.is_empty();
        let when_geo_manager = geo_manager.clone();
        let when_data = data_for_geo.clone();
        let when_toasts = toasts.clone();
        block
            .child(
                view()
                    .gap_2()
                    .p_3()
                    .rounded(|| px(radius_tile()))
                    .bg(|| theme().muted)
                    .child(
                        crate::ui::section_button(|| 2.0)
                            .mx_0()
                            .px_0()
                            .test_id("routing-geo-toggle")
                            .on_press(move || expanded.set(!expanded.get_untracked()))
                            .child(text(status).text_sm().flex_1().min_w_0().text_color(
                                move || {
                                    if blocked {
                                        warning_color()
                                    } else {
                                        theme().muted_foreground
                                    }
                                },
                            ))
                            .child(
                                text(move || {
                                    if expanded.get() {
                                        "收起"
                                    } else {
                                        "管理 geo 资产"
                                    }
                                })
                                .ui_label()
                                .text_color(|| theme().foreground),
                            )
                            .child(dynamic(move || {
                                icon(
                                    if expanded.get() {
                                        IconName::ChevronUp
                                    } else {
                                        IconName::ChevronDown
                                    },
                                    14.0,
                                    theme().muted_foreground,
                                )
                            })),
                    )
                    .child(when(expanded, move || {
                        let geo = when_geo_manager.clone();
                        let download = super::shared::request_geo_download(
                            &when_geo_manager,
                            &when_data,
                            &when_toasts,
                            kernel_draft,
                        );
                        view()
                            .gap_2()
                            .children(
                                missing
                                    .iter()
                                    .map(|(name, gaps)| {
                                        text(format!(
                                            "{name}：当前 geo 资产缺少 {}",
                                            gaps.join("、")
                                        ))
                                        .text_xs()
                                        .text_color(warning_color)
                                    })
                                    .collect::<Vec<_>>(),
                            )
                            .when(unknown && blocked, |v| {
                                v.child(crate::ui::meta_text(
                                    "无法读取的分类将在保存时由内核校验。",
                                ))
                            })
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(compact_button(
                                        "设置 geo 目录",
                                        || true,
                                        move || nav.open_settings_at(SettingsSection::Kernel),
                                    ))
                                    .child(compact_button(
                                        "下载 geo 资产",
                                        move || !geo.downloading(),
                                        download,
                                    )),
                            )
                    })),
            )
            .into_element()
    })
}

fn preset_missing(preset: &RulePreset, geo: &GeoAssets) -> Vec<String> {
    preset
        .rules
        .iter()
        .filter_map(|rule| geo_tag(rule.pattern))
        .filter(|(file, tag)| geo.contains(*file, tag) == Some(false))
        .map(|(file, tag)| format!("{}:{tag}", file_prefix(file)))
        .collect()
}

fn preset_unknown(preset: &RulePreset, geo: &GeoAssets) -> bool {
    preset
        .rules
        .iter()
        .filter_map(|rule| geo_tag(rule.pattern))
        .any(|(file, tag)| geo.contains(file, tag).is_none())
}

fn geo_tag(pattern: &str) -> Option<(GeoFile, &str)> {
    if let Some(tag) = pattern.strip_prefix("geosite:") {
        return Some((GeoFile::GeoSite, tag));
    }
    if let Some(tag) = pattern.strip_prefix("geoip:") {
        return (tag != "private").then_some((GeoFile::GeoIp, tag));
    }
    None
}

fn file_prefix(file: GeoFile) -> &'static str {
    match file {
        GeoFile::GeoSite => "geosite",
        GeoFile::GeoIp => "geoip",
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct RowMarkers {
    is_new: bool,
    modified: bool,
    moved: bool,
    pending: bool,
}

fn rule_markers(draft: &[RoutingRule], saved: &[RoutingRule]) -> Vec<RowMarkers> {
    if draft.is_empty() {
        return Vec::new();
    }
    let draft_ids: HashSet<&str> = draft.iter().map(|rule| rule.id.as_str()).collect();
    let saved_ids: HashSet<&str> = saved.iter().map(|rule| rule.id.as_str()).collect();
    let saved_by_id: HashMap<&str, &RoutingRule> =
        saved.iter().map(|rule| (rule.id.as_str(), rule)).collect();
    let mut saved_rank: HashMap<&str, usize> = HashMap::with_capacity(saved.len());
    for rule in saved
        .iter()
        .filter(|rule| draft_ids.contains(rule.id.as_str()))
    {
        let rank = saved_rank.len();
        saved_rank.insert(rule.id.as_str(), rank);
    }
    let mut draft_rank: HashMap<&str, usize> = HashMap::with_capacity(draft.len());
    for rule in draft
        .iter()
        .filter(|rule| saved_ids.contains(rule.id.as_str()))
    {
        let rank = draft_rank.len();
        draft_rank.insert(rule.id.as_str(), rank);
    }
    draft
        .iter()
        .map(|rule| {
            let id = rule.id.as_str();
            let saved_rule = saved_by_id.get(id).copied();
            let is_new = saved_rule.is_none();
            let modified = saved_rule.is_some_and(|saved_rule| saved_rule != rule);
            let moved = saved_rule.is_some() && saved_rank.get(id) != draft_rank.get(id);
            RowMarkers {
                is_new,
                modified,
                moved,
                pending: is_new || modified || moved,
            }
        })
        .collect()
}

fn rule_row(
    at: Position,
    rules: Signal<RoutingPrefs>,
    markers: Memo<Vec<RowMarkers>>,
    open_rule: Rc<dyn Fn(RuleSeed)>,
    data: DataStore,
    nav: Nav,
) -> impl IntoElement {
    let rule = computed(move || rules.with(|prefs| prefs.rules.get(at.index()).cloned()));
    let outlet = computed(move || {
        let current = rule.get()?;
        if current.action != RuleAction::Proxy {
            return None;
        }
        let nodes = data.nodes();
        let private = nav.sharing();
        match current.fixed_node_id.as_deref() {
            None => Some(("出口：跟随当前节点".to_owned(), false)),
            Some(id) => {
                let missing = fixed_node_missing(&nodes, id);
                let label = outlet_label(&nodes, id, private);
                Some((format!("固定出口：{label}"), missing))
            }
        }
    });

    let move_up = move || {
        if let Some(rule) = rule.get() {
            rules.update(|prefs| {
                prefs.move_rule(&rule.id, -1);
            });
        }
    };
    let move_down = move || {
        if let Some(rule) = rule.get() {
            rules.update(|prefs| {
                prefs.move_rule(&rule.id, 1);
            });
        }
    };

    view()
        .test_id("routing-rule-row")
        .flex_row()
        .items_center()
        .gap_2()
        .py_2()
        .child(preference_switch_dynamic(
            move || {
                rule.with(|rule| {
                    rule.as_ref()
                        .map(|rule| format!("启用规则 {}", rule_title(rule)))
                })
                .unwrap_or_else(|| "启用规则".to_owned())
            },
            move || rule.with(|rule| rule.as_ref().is_some_and(|rule| rule.enabled)),
            || true,
            move |enabled| {
                if let Some(rule) = rule.get() {
                    rules.update(|prefs| {
                        prefs.set_rule_enabled(&rule.id, enabled);
                    });
                }
            },
        ))
        .child(
            text(move || {
                rule.with(|rule| {
                    rule.as_ref()
                        .map(|rule| rule.kind.label())
                        .unwrap_or_default()
                })
            })
            .text_xs()
            .min_w(px(28.0))
            .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    text(move || {
                        rule.with(|rule| rule.as_ref().map(rule_title).unwrap_or_default())
                    })
                    .font_family(mono_family)
                    .text_sm()
                    .truncate()
                    .text_color(move || theme().foreground),
                )
                .child(when(
                    move || {
                        rule.with(|rule| {
                            rule.as_ref()
                                .is_some_and(|rule| !rule.conditions.is_empty())
                        })
                    },
                    move || {
                        text(move || {
                            rule.with(|rule| {
                                rule.as_ref()
                                    .map(|rule| advanced::conditions_summary(&rule.conditions))
                                    .unwrap_or_default()
                            })
                        })
                        .test_id("routing-rule-conditions")
                        .text_xs()
                        .truncate()
                        .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(when(
                    move || outlet.get().is_some(),
                    move || {
                        text(move || outlet.get().map(|(label, _)| label).unwrap_or_default())
                            .test_id("routing-rule-outlet")
                            .text_xs()
                            .truncate()
                            .text_color(move || {
                                if outlet.get().is_some_and(|(_, missing)| missing) {
                                    warning_color()
                                } else {
                                    theme().muted_foreground
                                }
                            })
                    },
                )),
        )
        .child(
            view()
                .test_id("routing-rule-pending")
                .min_w(px(52.0))
                .flex_shrink_0()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_1()
                .child(when(
                    move || markers.with(|all| all.get(at.index()).is_some_and(|item| item.is_new)),
                    || micro_label_zh("新增"),
                ))
                .child(when(
                    move || {
                        markers.with(|all| all.get(at.index()).is_some_and(|item| item.modified))
                    },
                    || micro_label_zh("已修改"),
                ))
                .child(when(
                    move || markers.with(|all| all.get(at.index()).is_some_and(|item| item.moved)),
                    || micro_label_zh("已移动"),
                ))
                .child(when(
                    move || {
                        markers.with(|all| all.get(at.index()).is_some_and(|item| item.pending))
                    },
                    || micro_label_zh("尚未生效"),
                )),
        )
        .child(action_badge(rule))
        .child(reorder_controls(
            move || at.index(),
            move || rules.with(|prefs| prefs.rules.len()),
            ("上移规则", "下移规则"),
            move_up,
            move_down,
        ))
        .child(rule_menu(rule, rules, open_rule))
}

fn action_badge(rule: Memo<Option<RoutingRule>>) -> impl IntoElement {
    let action = move || rule.with(|rule| rule.as_ref().map(|rule| rule.action));
    crate::ui::semantic_chip(
        move || {
            action()
                .map(RuleAction::label)
                .unwrap_or_default()
                .to_owned()
        },
        move || match action() {
            Some(RuleAction::Direct) => success_color(),
            Some(RuleAction::Block) => destructive_color(),
            Some(RuleAction::Proxy) | None => theme().foreground,
        },
    )
}

fn row_menu_item(
    label: &'static str,
    tint: impl IntoReactive<AdaptiveColor>,
) -> nsh_base::MenuItemElement {
    menu_item_surface(menu_item()).child(text(label).text_sm().text_color(tint))
}

fn row_menu_trigger() -> impl IntoElement {
    view()
        .label("更多操作")
        .w(px(26.0))
        .h(px(26.0))
        .px_0()
        .py_0()
        .flex_row()
        .items_center()
        .justify_center()
        .rounded_full()
        .focus_visible(keyboard_focus)
        .hover(|s| s.bg(move || theme().accent))
        .child(icon(IconName::Ellipsis, 14.0, theme().muted_foreground))
}

fn rule_menu(
    rule: Memo<Option<RoutingRule>>,
    rules: Signal<RoutingPrefs>,
    open_rule: Rc<dyn Fn(RuleSeed)>,
) -> impl IntoElement {
    let edit = {
        let open_rule = open_rule.clone();
        row_menu_item("编辑规则…", || theme().foreground).on_select(move || {
            if let Some(rule) = rule.get() {
                open_rule(RuleSeed::Edit(rule));
            }
        })
    };
    let copy = {
        let open_rule = open_rule.clone();
        row_menu_item("复制为新规则…", || theme().foreground).on_select(move || {
            if let Some(rule) = rule.get() {
                open_rule(RuleSeed::Copy(rule));
            }
        })
    };
    let remove = row_menu_item("删除规则", destructive_color()).on_select(move || {
        if let Some(rule) = rule.get() {
            rules.update(|prefs| {
                prefs.remove_rule(&rule.id);
            });
        }
    });

    let m = menu_popup(menu().offset(px(4.0)), None);
    m.trigger(row_menu_trigger())
        .child(edit)
        .child(copy)
        .child(crate::ui::menu_separator())
        .child(remove)
}

#[derive(Clone, Copy)]
struct RuleDialog {
    open: Signal<bool>,
    editing: Signal<Option<String>>,
    copying: Signal<bool>,
    kind: Signal<RuleKind>,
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
}

fn condition_field(
    label: &'static str,
    id: &'static str,
    example: &'static str,
    value: Signal<String>,
    error: Signal<Option<String>>,
) -> impl IntoElement {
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
                text(move || {
                    if editing.get().is_some() {
                        "保存规则时，嗅探设置仅写入草稿。"
                    } else {
                        "添加规则时，嗅探设置仅写入草稿。"
                    }
                })
                .test_id("rule-sniffing-consent")
                .text_xs()
                .text_color(|| theme().muted_foreground)
            },
        ))
        .child(micro_label_zh(SNIFFING_SCOPE))
        .child(when(
            move || !rules.with(|prefs| prefs.sniffing && prefs.mode == RoutingMode::Rules),
            move || {
                text(move || {
                    if rules.with(|prefs| prefs.mode == RoutingMode::Rules) {
                        "保存分流设置后，内核下次启动时生效。"
                    } else {
                        "保存分流设置并切回规则档后生效。"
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
            || micro_label_zh(SNIFFING_DETAILS),
        ))
}

fn advanced_fields(dialog: RuleDialog) -> impl IntoElement {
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
    view()
        .test_id("rule-advanced")
        .flex_col()
        .gap_2()
        .child(micro_label_zh(
            "已填条件须全部满足。同一字段匹配任一值即可。",
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(text("目标").ui_label().text_color(|| theme().foreground))
                .child(micro_label_zh("含上方同类目标，匹配任一值"))
                .child(detail_button(format_help, "格式说明", "收起格式说明")),
        )
        .child(when(
            move || format_help.get(),
            || {
                micro_label_zh(
                    "多值用逗号或分号分隔。regexp: 正则和 keyword: 关键词中的逗号会保留。",
                )
            },
        ))
        .child(condition_field(
            "目标域名",
            "rule-domains",
            "full:api.example.com;geosite:cn",
            domains,
            error,
        ))
        .child(condition_field(
            "目标 IP",
            "rule-ips",
            "192.0.2.0/24;2001:db8::/32",
            ips,
            error,
        ))
        .child(condition_field(
            "目标端口",
            "rule-ports",
            "80,443,1000-2000",
            ports,
            error,
        ))
        .child(
            text("来源与入站")
                .ui_label()
                .text_color(|| theme().foreground),
        )
        .child(condition_field(
            "来源端口",
            "rule-source-ports",
            "1000-2000",
            source_ports,
            error,
        ))
        .child(condition_field(
            "入站标签",
            "rule-inbound-tags",
            "socks-in;http-in",
            inbound_tags,
            error,
        ))
        .child(
            text("连接协议")
                .ui_label()
                .text_color(|| theme().foreground),
        )
        .child(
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
        )
}

fn rule_dialog(dialog: RuleDialog, submit: Rc<dyn Fn()>, node_data: DataStore) -> impl IntoElement {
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
        loaded_conditions,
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
            "保存"
        } else {
            "添加"
        }
    };
    let close = move || open.set(false);
    let confirm = submit;
    super::shared::form_dialog(open, title, 460.0, move || {
        let body = view()
            .w_full()
            .flex_col()
            .gap_3()
            .child(
                view()
                    .flex_col()
                    .gap_1()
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
                    )
                    .child(
                        text(move || kind.get().example())
                            .text_xs()
                            .font_family(mono_family)
                            .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(
                crate::ui::tech_input(pattern, "规则匹配内容", move |text: &str| {
                    pattern.set(text.to_owned());
                    error.set(None);
                })
                .test_id("rule-pattern")
                .placeholder("输入匹配内容"),
            )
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
                    .child(micro_label_zh("动作"))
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
                    )
                    .child(when(
                        move || action.get() == RuleAction::Proxy,
                        move || {
                            view()
                                .test_id("rule-fixed-node-row")
                                .flex_col()
                                .gap_1()
                                .child(micro_label_zh("代理出口"))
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
                                .child(
                                    text("指定节点后，切换当前节点不会改变这条规则的出口。")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                        },
                    )),
            )
            .child(
                view()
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
                            },
                        )
                        .test_id("rule-advanced-toggle"),
                    )
                    .child(when(
                        move || {
                            !advanced_open.get()
                                && loaded_conditions.with(|conditions| !conditions.is_empty())
                        },
                        move || {
                            let count = loaded_conditions.with(advanced::conditions_count);
                            micro_label_zh(format!("原有 {count} 项高级条件"))
                        },
                    )),
            )
            .child(when(
                move || advanced_open.get(),
                move || advanced_fields(dialog),
            ))
            .child(when(
                move || copying.get(),
                || {
                    text("不能重复添加相同条件，请先修改匹配内容。")
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(inline_error(error));
        let actions = super::shared::dialog_footer(
            close,
            primary_button_dynamic(confirm_label, || true, {
                let confirm = Rc::clone(&confirm);
                move || confirm()
            })
            .into_element(),
        );
        (body.into_element(), actions.into_element())
    })
}

fn dns_panel(
    draft: RoutingDraft,
    open_edit: EditDns,
    open_host: dns_settings::EditHost,
    data: DataStore,
    session: KernelSession,
    nav: Nav,
    toasts: Toasts,
) -> impl IntoElement {
    let RoutingDraft { dns, dns_diag, .. } = draft;
    let add = {
        let open_edit = open_edit.clone();
        move || open_edit(None)
    };
    let strategy = radio_group().flex_row().flex_wrap().gap_2().children(
        [
            QueryStrategy::UseIp,
            QueryStrategy::UseIpv4,
            QueryStrategy::UseIpv6,
        ]
        .into_iter()
        .map(|option| strategy_chip(dns, option)),
    );

    view()
        .flex_col()
        .gap_3()
        .child(setting_card(vec![
            text(DNS_SCOPE_NOTE)
                .text_sm()
                .text_color(move || theme().muted_foreground)
                .into_element(),
            text(move || dns.with(evidence::draft_dns_fact))
                .text_xs()
                .font_family(mono_family)
                .test_id("dns-draft-fact")
                .text_color(move || theme().muted_foreground)
                .into_element(),
            when(
                {
                    let condition_session = session.clone();
                    move || evidence::running_dns_fact(&condition_session).is_some()
                },
                {
                    let text_session = session.clone();
                    move || {
                        let session = text_session.clone();
                        text(move || evidence::running_dns_fact(&session).unwrap_or_default())
                            .text_xs()
                            .font_family(mono_family)
                            .test_id("dns-kernel-fact")
                            .text_color(move || theme().muted_foreground)
                            .into_element()
                    }
                },
            )
            .into_element(),
            super::shared::setting_row_dynamic_hint(
                "查询策略",
                strategy,
                text(move || {
                    dns.with(|prefs| {
                        if prefs.servers.is_empty() {
                            "添加 DNS 服务器后可选择查询策略".to_owned()
                        } else {
                            prefs.query_strategy.hint().to_owned()
                        }
                    })
                })
                .ui_hint()
                .text_color(|| theme().muted_foreground)
                .into_element(),
            )
            .into_element(),
            super::shared::setting_row(
                "DNS 服务器",
                default_button("添加服务器", || true, add),
                "",
            )
            .into_element(),
            dns_settings::preset_row(dns, toasts).into_element(),
            dns_settings::cache_row(dns).into_element(),
        ]))
        .child(dns_list(dns, open_edit))
        .child(dns_settings::hosts_section(dns, open_host))
        .child(dns_diag.panel(data, nav))
        .into_element()
}

fn strategy_chip(dns: Signal<DnsPrefs>, strategy: QueryStrategy) -> impl IntoElement {
    radio_chip(
        strategy.label(),
        "查询策略",
        move || dns.with(|p| !p.servers.is_empty()),
        move || dns.with(|prefs| prefs.query_strategy == strategy),
        move || {
            dns.update(|prefs| prefs.query_strategy = strategy);
        },
    )
}

fn dns_list(dns: Signal<DnsPrefs>, open_edit: EditDns) -> impl IntoElement {
    dynamic(move || {
        let prefs = dns.get();
        if prefs.servers.is_empty() {
            return view().hidden().into_element();
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        for index in 0..prefs.servers.len() {
            rows.push(dns_row(index, dns, open_edit.clone()).into_element());
        }
        view().flex_col().child(setting_card(rows)).into_element()
    })
}

fn dns_row(index: usize, dns: Signal<DnsPrefs>, open_edit: EditDns) -> impl IntoElement {
    let server = computed(move || dns.with(|prefs| prefs.servers.get(index).cloned()));

    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(move || {
                server.with(|server| {
                    server
                        .as_ref()
                        .map(|server| server.address.clone())
                        .unwrap_or_default()
                })
            })
            .font_family(mono_family)
            .text_sm()
            .truncate()
            .flex_1()
            .min_w_0()
            .text_color(move || theme().foreground),
        )
        .child(
            text(move || {
                server.with(|server| match server {
                    Some(server) => {
                        let endpoint = evidence::endpoint_summary(&server.address);
                        let domains = if server.domains.is_empty() {
                            "全部域名".to_owned()
                        } else {
                            server.domains.join(";")
                        };
                        format!("{endpoint} · {domains}")
                    }
                    None => String::new(),
                })
            })
            .text_xs()
            .truncate()
            .text_color(move || theme().muted_foreground),
        )
        .child(when(
            move || {
                server.with(|server| server.as_ref().is_some_and(|server| server.skip_fallback))
            },
            || crate::ui::semantic_chip(move || "不回落".to_owned(), warning_color),
        ))
        .child(reorder_controls(
            move || index,
            move || dns.with(|prefs| prefs.servers.len()),
            ("上移 DNS 服务器", "下移 DNS 服务器"),
            move || {
                dns.update(|prefs| {
                    prefs.move_server(index, -1);
                })
            },
            move || {
                dns.update(|prefs| {
                    prefs.move_server(index, 1);
                })
            },
        ))
        .child(dns_menu(index, server, dns, open_edit))
}

fn dns_menu(
    index: usize,
    server: Memo<Option<DnsServer>>,
    dns: Signal<DnsPrefs>,
    open_edit: EditDns,
) -> impl IntoElement {
    let edit = {
        let open_edit = open_edit.clone();
        row_menu_item("编辑服务器…", || theme().foreground)
            .on_select(move || open_edit(server.get().map(|server| (index, server))))
    };
    let remove = row_menu_item("删除服务器", destructive_color()).on_select(move || {
        dns.update(|prefs| {
            prefs.remove_server(index);
        });
    });

    let m = menu_popup(menu().offset(px(4.0)), None);
    m.trigger(row_menu_trigger())
        .child(edit)
        .child(crate::ui::menu_separator())
        .child(remove)
}

fn reorder_controls(
    index: impl Fn() -> usize + Copy + 'static,
    len: impl Fn() -> usize + Copy + 'static,
    labels: (&'static str, &'static str),
    up: impl Fn() + Clone + 'static,
    down: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    when(
        move || len() > 1,
        move || {
            view()
                .flex_row()
                .child(
                    icon_button(IconName::ChevronUp, labels.0, up.clone())
                        .disabled(move || index() == 0),
                )
                .child(
                    icon_button(IconName::ChevronDown, labels.1, down.clone())
                        .disabled(move || index() + 1 >= len()),
                )
        },
    )
}

fn icon_button(
    glyph: IconName,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .accessibility_label(label)
        .disabled_style(|s| s.bg(AdaptiveColor::TRANSPARENT).opacity(0.35))
        .w(px(26.0))
        .h(px(26.0))
        .px_0()
        .py_0()
        .flex_row()
        .items_center()
        .justify_center()
        .rounded_full()
        .focus_visible(keyboard_focus)
        .hover(|s| s.bg(move || theme().accent))
        .on_press(on_press)
        .child(icon(glyph, 14.0, theme().muted_foreground))
}

struct DnsDialog {
    open: Signal<bool>,
    editing: Signal<Option<usize>>,
    address: Signal<String>,
    domains: Signal<String>,
    skip_fallback: Signal<bool>,
    error: Signal<Option<String>>,
}

fn dns_dialog(dialog: DnsDialog, submit: Rc<dyn Fn()>) -> impl IntoElement {
    let DnsDialog {
        open,
        editing,
        address,
        domains,
        skip_fallback,
        error,
    } = dialog;
    let title = move || {
        if editing.get().is_some() {
            "编辑 DNS 服务器"
        } else {
            "添加 DNS 服务器"
        }
    };
    let close = move || open.set(false);
    let confirm = submit;
    super::shared::form_dialog(open, title, 500.0, move || {
        let body = view()
            .w_full()
            .flex_col()
            .gap_3()
            .child(
                text("服务器地址 · udp://、tcp:// 或 https://（DoH）")
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                crate::ui::tech_input(address, "DNS 服务器地址", move |text: &str| {
                    address.set(text.to_owned());
                    error.set(None);
                })
                .test_id("dns-address")
                .placeholder("https://dns.example/dns-query"),
            )
            .child(micro_label_zh(
                "IPv6 地址加方括号，如 tcp://[2001:db8::1]:53。",
            ))
            .child(micro_label_zh("优先使用这台服务器的域名（可选，分号分隔）"))
            .child(
                crate::ui::tech_input(
                    domains,
                    "优先使用这台服务器的域名",
                    move |text: &str| {
                        domains.set(text.to_owned());
                        error.set(None);
                    },
                )
                .test_id("dns-domains")
                .placeholder("domain:example.com;full:api.example.org"),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(preference_switch(
                        "不在回落序列中",
                        move || skip_fallback.get(),
                        || true,
                        move |enabled| skip_fallback.set(enabled),
                    ))
                    .child(
                        text("不在回落序列中")
                            .text_sm()
                            .text_color(move || theme().foreground),
                    ),
            )
            .child(when(
                move || skip_fallback.get(),
                || {
                    micro_label_zh(
                        "域名未匹配时跳过此服务器。若无匹配也无回落，仍会使用列表中的第一台。",
                    )
                },
            ))
            .child(inline_error(error));
        let actions = super::shared::dialog_footer(
            close,
            primary_button_dynamic(
                move || {
                    if editing.get().is_some() {
                        "保存"
                    } else {
                        "添加"
                    }
                },
                || true,
                {
                    let confirm = Rc::clone(&confirm);
                    move || confirm()
                },
            )
            .into_element(),
        );
        (body.into_element(), actions.into_element())
    })
}

#[cfg(test)]
mod dns_fact_tests {
    use super::evidence::{dns_fact_from_config, draft_dns_fact};
    use xrz_model::DnsPrefs;

    #[test]
    fn draft_and_kernel_dns_facts_are_distinct() {
        let empty = DnsPrefs::default();
        assert_eq!(
            draft_dns_fact(&empty),
            "当前草稿 DNS：使用系统解析（不写 dns 块）"
        );
        let mut configured = DnsPrefs::default();
        configured
            .add_server("udp://1.1.1.1:53", Vec::new(), false)
            .expect("add");
        let draft = draft_dns_fact(&configured);
        assert!(draft.contains("1 台"), "{draft}");
        assert!(draft.contains(configured.query_strategy.label()), "{draft}");
        let config = serde_json::json!({
            "dns": {
                "servers": [{"address": "tcp://[2001:db8::1]:53"}],
                "queryStrategy": "UseIPv6"
            }
        });
        let running = dns_fact_from_config(&config);
        assert!(running.contains("1 台"), "{running}");
        assert!(running.contains("仅 IPv6"), "{running}");
    }
}

#[cfg(test)]
mod save_label_tests {
    use super::rules_only_without_restart;
    use xrz_model::{KernelConfigValues, RoutingMode, RuleAction, RuleKind, Settings};

    fn config(mode: RoutingMode) -> KernelConfigValues {
        let mut settings = Settings::default();
        settings.routing.mode = mode;
        KernelConfigValues::from_settings(&settings)
    }

    #[test]
    fn inactive_mode_rule_only_changes_do_not_promise_restart() {
        let global = config(RoutingMode::Global);
        let mut rules_only = global.clone();
        rules_only
            .routing
            .add_rule(RuleKind::Domain, "example.com", RuleAction::Direct)
            .expect("add rule");
        assert!(rules_only_without_restart(&global, &rules_only));

        let direct = config(RoutingMode::Direct);
        let mut direct_rules = direct.clone();
        direct_rules
            .routing
            .add_rule(RuleKind::Domain, "example.com", RuleAction::Direct)
            .expect("add rule");
        assert!(rules_only_without_restart(&direct, &direct_rules));

        let mut with_dns = rules_only.clone();
        with_dns
            .dns
            .add_server("udp://1.1.1.1:53", Vec::new(), false)
            .expect("add dns");
        assert!(!rules_only_without_restart(&global, &with_dns));

        let mut dns_only = global.clone();
        dns_only
            .dns
            .add_server("udp://1.1.1.1:53", Vec::new(), false)
            .expect("add dns");
        assert!(!rules_only_without_restart(&global, &dns_only));

        let rules = config(RoutingMode::Rules);
        let mut rules_changed = rules.clone();
        rules_changed
            .routing
            .add_rule(RuleKind::Domain, "example.com", RuleAction::Direct)
            .expect("add rule");
        assert!(!rules_only_without_restart(&rules, &rules_changed));
        assert!(!rules_only_without_restart(&global, &global));
    }
}

#[cfg(test)]
mod outlet_label_tests {
    use super::{outlet_label, outlet_labels};
    use xrz_model::Node;

    const LINK: &str = "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:1?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg&sid=6ba85179&sni=www.microsoft.com&fp=chrome#东京";

    fn node(id: &str, name: &str) -> Node {
        let mut node = Node::from(xrz_share::parse(LINK).expect("parse"));
        node.id = id.to_owned();
        node.name = name.to_owned();
        node
    }

    #[test]
    fn outlet_label_hides_names_and_addresses_in_privacy_mode() {
        let address_named = node("node-a", "127.0.0.1:1");
        let nodes = vec![address_named];
        let public = outlet_label(&nodes, "node-a", false);
        assert_eq!(public, "127.0.0.1:1");
        let private = outlet_label(&nodes, "node-a", true);
        assert_eq!(private, "节点 01");
        assert!(!private.contains("127.0.0.1"));
        assert!(!private.contains("node-a"));
    }

    #[test]
    fn outlet_label_distinguishes_duplicate_names_and_reports_missing() {
        let nodes = vec![
            node("node-a", "东京"),
            node("node-b", "东京"),
            node("node-c", "香港"),
        ];
        assert_eq!(outlet_label(&nodes, "node-a", false), "东京 · 节点 01");
        assert_eq!(outlet_label(&nodes, "node-b", false), "东京 · 节点 02");
        assert_eq!(outlet_label(&nodes, "node-c", false), "香港");
        assert_eq!(outlet_label(&nodes, "node-b", true), "节点 02");
        assert_eq!(outlet_label(&nodes, "missing", false), "节点已丢失");
        assert_eq!(outlet_label(&nodes, "missing", true), "节点已丢失");
        assert_eq!(
            outlet_labels(&nodes, false),
            vec!["东京 · 节点 01", "东京 · 节点 02", "香港"]
        );
        assert_eq!(
            outlet_labels(&nodes, true),
            vec!["节点 01", "节点 02", "节点 03"]
        );
    }

    #[test]
    fn outlet_labels_show_only_index_for_unnamed_nodes() {
        let nodes = vec![
            node("node-u1", ""),
            node("node-u2", "  "),
            node("node-a", "东京"),
        ];
        assert_eq!(outlet_label(&nodes, "node-u1", false), "节点 01");
        assert_eq!(outlet_label(&nodes, "node-u2", false), "节点 02");
        assert_eq!(outlet_label(&nodes, "node-a", false), "东京");
        assert_eq!(
            outlet_labels(&nodes, false),
            vec!["节点 01", "节点 02", "东京"]
        );
        assert_eq!(
            outlet_labels(&nodes, true),
            vec!["节点 01", "节点 02", "节点 03"]
        );
        assert!(!outlet_labels(&nodes, false).join(" ").contains("127.0.0.1"));
    }
}
