use super::{RoutingDraft, routing_matches, rule_markers};
use crate::data::DataStore;
use crate::session::KernelSession;
use crate::switch::{self, ConfigApply, SwitchFlow};
use crate::ui::Toasts;
use nsh_core::prelude::*;
use xrz_model::{DnsPrefs, KernelConfigValues, RoutingMode, RoutingPrefs};

pub(super) fn change_summary(
    saved: &xrz_model::Settings,
    draft: &RoutingPrefs,
    dns: &DnsPrefs,
) -> String {
    let before = &saved.routing;
    let markers = rule_markers(&draft.rules, &before.rules);
    let added = markers.iter().filter(|m| m.is_new).count();
    let removed = before.rules.len().saturating_sub(draft.rules.len() - added);
    let changed = markers.iter().filter(|m| m.modified || m.moved).count();
    let mut parts = Vec::new();
    for (label, count) in [("新增", added), ("移除", removed), ("调整", changed)] {
        if count > 0 {
            parts.push(format!("{label} {count}"));
        }
    }
    if before.domain_strategy != draft.domain_strategy
        || before.default_outbound != draft.default_outbound
    {
        parts.push("策略已改".into());
    }
    if before.sniffing != draft.sniffing {
        parts.push("嗅探已改".into());
    }
    if &saved.dns != dns {
        parts.push("DNS 已改".into());
    }
    parts.join(" · ")
}

pub(super) fn save_actions(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    toasts: &Toasts,
    draft: RoutingDraft,
) -> (
    impl Fn() -> bool + 'static,
    impl Fn() -> &'static str + 'static,
    impl Fn(super::super::shared::SaveReceipt) + 'static,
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
                let (_, _, deferred) = routing_save_values(&data, rules, dns);
                let plan = if deferred {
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
        move |receipt: super::super::shared::SaveReceipt| {
            let (previous, values, deferred) = routing_save_values(&data, rules, dns);
            if checking.get() || flow.configuration_busy(&session) {
                return;
            }
            if let Err(reason) = values.routing.validate_node_refs(&data.nodes()) {
                save_error.set(Some(reason.clone()));
                toasts.failure("规则未保存", reason);
                return;
            }
            checking.set(true);
            let revision = draft.geo_revision.get();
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
                    if data.kernel_config() != previous
                        || (values.geo_asset_dir.is_some()
                            && (revision.is_none() || draft.geo_revision.get() != revision))
                    {
                        return Err("配置已变化，请重新确认后再保存".into());
                    }
                    if !verified || deferred {
                        data.set_kernel_config(&values)?;
                        draft.unverified.set(!verified);
                        flow.record_config_change(&previous, &values);
                        toasts.info(if verified {
                            "规则草稿已保存 · 切回规则档位后生效"
                        } else {
                            "设置已保存 · 缺少节点或内核，尚未校验"
                        });
                        Ok(switch::ConfigSave::Saved)
                    } else {
                        let result =
                            switch::apply_kernel_config(&data, &session, &flow, &toasts, values)?;
                        draft.unverified.set(false);
                        Ok(result)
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
) -> (KernelConfigValues, KernelConfigValues, bool) {
    let previous = data.kernel_config();
    let mut values = KernelConfigValues {
        routing: rules.get(),
        dns: dns.get(),
        geo_asset_dir: previous.geo_asset_dir.clone(),
        ..previous
    };
    values.routing.mode = previous.routing.mode;
    let deferred = rules_only_without_restart(&previous, &values);
    (previous, values, deferred)
}

fn rules_only_without_restart(previous: &KernelConfigValues, values: &KernelConfigValues) -> bool {
    previous.routing.mode != RoutingMode::Rules
        && values.routing != previous.routing
        && values.dns == previous.dns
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
