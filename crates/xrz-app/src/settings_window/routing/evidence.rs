use std::net::IpAddr;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

#[cfg(not(target_arch = "wasm32"))]
use serde_json::{Value, json};
use xrz_model::routing::{AddressMix, DnsEndpoint, DnsPrefs, QueryStrategy};
#[cfg(not(target_arch = "wasm32"))]
use xrz_model::{
    BLOCK_OUTBOUND_TAG, DIRECT_OUTBOUND_TAG, RoutingMode, SOCKS_INBOUND_TAG, assemble::assemble_dns,
};
use xrz_model::{DomainStrategy, RoutingPrefs};

use crate::session::KernelSession;

#[cfg(not(target_arch = "wasm32"))]
pub(super) const DIAG_DOMAIN_STRATEGY: &str = "IPOnDemand";
#[cfg(not(target_arch = "wasm32"))]
const DIAG_INBOUND_PORT: u16 = 10808;

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn running_config(session: &KernelSession) -> Option<serde_json::Value> {
    session.running_launch().map(|launch| launch.config.clone())
}

#[cfg(target_arch = "wasm32")]
pub(super) fn running_config(_session: &KernelSession) -> Option<serde_json::Value> {
    None
}

pub(super) fn running_dns_fact(session: &KernelSession) -> Option<String> {
    running_config(session).map(|config| dns_fact_from_config(&config))
}

pub(super) fn running_rules_fact(session: &KernelSession) -> Option<String> {
    running_config(session).map(|config| rules_fact_from_config(&config))
}

pub(super) fn draft_dns_fact(prefs: &DnsPrefs) -> String {
    let servers = prefs.servers.len();
    let hosts = prefs.hosts.len();
    if servers == 0 && hosts == 0 {
        if prefs.disable_cache {
            return "当前草稿 DNS：使用系统解析（无服务器与 Hosts；缓存开关不生效）".to_owned();
        }
        return "当前草稿 DNS：使用系统解析（不写 dns 块）".to_owned();
    }
    let mut parts = Vec::new();
    if servers > 0 {
        parts.push(format!("{servers} 台"));
        parts.push(prefs.query_strategy.label().to_owned());
    } else {
        parts.push("无上游服务器".to_owned());
    }
    if hosts > 0 {
        parts.push(format!("Hosts {hosts} 条"));
    }
    if prefs.disable_cache {
        parts.push("缓存已禁用".to_owned());
    }
    format!("当前草稿 DNS：{}", parts.join(" · "))
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn draft_route_fact(prefs: &RoutingPrefs) -> String {
    let default = prefs.default_outbound_for_mode();
    match prefs.mode {
        RoutingMode::Rules => {
            let active = prefs.active_rules().count();
            let total = prefs.rules.len();
            let strategy = prefs.domain_strategy;
            format!(
                "当前草稿规则与策略：{active} 条启用（共 {total} 条） · {}（{}） · 缺省{}",
                strategy.label(),
                strategy.as_config_str(),
                default.label()
            )
        }
        RoutingMode::Global => format!(
            "当前草稿规则与策略：全局代理（不采用规则档规则） · AsIs（不解析域名） · 缺省{}",
            default.label()
        ),
        RoutingMode::Direct => format!(
            "当前草稿规则与策略：直连（内置全部流量直连，不采用规则档规则） · AsIs（不解析域名） · 缺省{}",
            default.label()
        ),
    }
}

pub(super) fn dns_fact_from_config(config: &serde_json::Value) -> String {
    let Some(dns) = config.get("dns") else {
        return "当前内核 DNS 配置：使用系统解析".to_owned();
    };
    let count = dns
        .get("servers")
        .and_then(serde_json::Value::as_array)
        .map_or(0, |servers| servers.len());
    let hosts = dns
        .get("hosts")
        .and_then(serde_json::Value::as_object)
        .map_or(0, |hosts| hosts.len());
    let disable_cache = dns
        .get("disableCache")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if count == 0 && hosts == 0 {
        return "当前内核 DNS 配置：使用系统解析".to_owned();
    }
    let mut parts = Vec::new();
    if count > 0 {
        let strategy = dns
            .get("queryStrategy")
            .and_then(serde_json::Value::as_str)
            .map(|value| {
                QueryStrategy::from_config_str(value)
                    .map(QueryStrategy::label)
                    .unwrap_or(value)
            })
            .unwrap_or("默认");
        parts.push(format!("{count} 台"));
        parts.push(strategy.to_owned());
    } else {
        parts.push("无上游服务器".to_owned());
    }
    if hosts > 0 {
        parts.push(format!("Hosts {hosts} 条"));
    }
    if disable_cache {
        parts.push("缓存已禁用".to_owned());
    }
    format!("当前内核 DNS 配置：{}", parts.join(" · "))
}

pub(super) fn rules_fact_from_config(config: &serde_json::Value) -> String {
    let count = config
        .pointer("/routing/rules")
        .and_then(serde_json::Value::as_array)
        .map_or(0, |rules| rules.len());
    let outbounds_present = config
        .get("outbounds")
        .and_then(serde_json::Value::as_array)
        .is_some();
    let default = outbounds_present.then(|| default_outbound_label_from_config(config));
    match (count, default) {
        (0, Some(label)) => format!("当前内核规则：无启用规则（缺省走{label}）"),
        (0, None) => "当前内核规则：无启用规则（缺省走代理）".to_owned(),
        (count, Some(label)) => format!("当前内核规则：{count} 条 · 缺省走{label}"),
        (count, None) => format!("当前内核规则：{count} 条"),
    }
}

pub(super) fn route_fact_from_config(config: &serde_json::Value) -> String {
    let count = config
        .pointer("/routing/rules")
        .and_then(serde_json::Value::as_array)
        .map_or(0, |rules| rules.len());
    let strategy_raw = config
        .pointer("/routing/domainStrategy")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("AsIs");
    let strategy = DomainStrategy::from_config_str(strategy_raw)
        .map(|strategy| format!("{}（{}）", strategy.as_config_str(), strategy.label()))
        .unwrap_or_else(|| strategy_raw.to_owned());
    let default = default_outbound_label_from_config(config);
    format!("当前内核规则与策略：{count} 条规则 · {strategy} · 缺省走{default}")
}

pub(super) fn domain_strategy_fact_from_config(config: &serde_json::Value) -> String {
    let raw = config
        .pointer("/routing/domainStrategy")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("AsIs");
    let label = DomainStrategy::from_config_str(raw)
        .map(|strategy| format!("{}（{}）", strategy.as_config_str(), strategy.label()))
        .unwrap_or_else(|| raw.to_owned());
    format!("当前内核域名策略：{label}")
}

fn default_outbound_tag(config: &serde_json::Value) -> Option<&str> {
    config
        .get("outbounds")
        .and_then(serde_json::Value::as_array)
        .and_then(|outbounds| outbounds.first())
        .and_then(|outbound| outbound.get("tag"))
        .and_then(serde_json::Value::as_str)
}

fn default_outbound_label_from_config(config: &serde_json::Value) -> &'static str {
    match config
        .get("outbounds")
        .and_then(serde_json::Value::as_array)
    {
        None => "代理",
        Some(_) => default_outbound_tag(config).map_or("未确定", outbound_label),
    }
}

pub(super) fn outbound_label(tag: &str) -> &'static str {
    match tag {
        "proxy" => "代理",
        "direct" => "直连",
        "block" => "拦截",
        "" => "未确定",
        _ => "自定义出站",
    }
}

pub(super) fn fixed_node_for_tag(prefs: &RoutingPrefs, tag: &str) -> Option<String> {
    for rule in prefs.rules.iter().filter(|rule| rule.enabled) {
        let Some(node_id) = rule.fixed_node_id.as_deref() else {
            continue;
        };
        if prefs.fixed_outbound_tag(node_id).as_deref() == Some(tag) {
            return Some(node_id.to_owned());
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SniffEvidence {
    pub enabled: bool,
    pub dest_override: Vec<String>,
    pub route_only: bool,
    pub assumed_protocol: Option<String>,
    pub assumed_domain: Option<String>,
    pub assumed_no_hit: bool,
}

impl SniffEvidence {
    pub(super) const BOUNDARY: &'static str = "嗅探仅读取连接初始协议元数据，不记录载荷、不改写拨号目标；解释中的嗅探前提是假设输入，不是实测结果。";

    pub(super) fn from_parts(
        enabled: bool,
        dest_override: &[String],
        route_only: bool,
        assumed_protocol: Option<&str>,
        assumed_domain: Option<&str>,
        assumed_no_hit: bool,
    ) -> Self {
        Self {
            enabled,
            dest_override: dest_override.to_vec(),
            route_only,
            assumed_protocol: assumed_protocol.map(str::to_owned),
            assumed_domain: assumed_domain.map(str::to_owned),
            assumed_no_hit,
        }
    }

    pub(super) fn state_text(&self) -> String {
        if self.enabled {
            let overrides = if self.dest_override.is_empty() {
                "仅元数据".to_owned()
            } else {
                self.dest_override.join(", ")
            };
            format!(
                "开启（destOverride: {overrides}；routeOnly: {}）",
                self.route_only
            )
        } else {
            "关闭".to_owned()
        }
    }

    pub(super) fn is_assumed(&self) -> bool {
        self.assumed_protocol.is_some()
            || self.assumed_domain.is_some()
            || (self.enabled && self.assumed_no_hit)
    }

    pub(super) fn assumption_text(&self) -> String {
        let mut explicit = Vec::new();
        if let Some(protocol) = &self.assumed_protocol {
            explicit.push(format!("假设协议：{protocol}"));
        }
        if let Some(domain) = &self.assumed_domain {
            explicit.push(format!("假设嗅探域名：{domain}"));
        }
        if !explicit.is_empty() {
            return format!("{}（模拟嗅探结果，不是实测）", explicit.join("；"));
        }
        if !self.enabled {
            return "未开启嗅探：不假设嗅探命中，协议维度不参与匹配，域名按目标本身评估".to_owned();
        }
        if self.assumed_no_hit {
            return "假设无嗅探命中（运行时若嗅探出协议或域名，命中可能不同）".to_owned();
        }
        "未提供嗅探假设：结果不依赖嗅探改写".to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DiagnosticError {
    SystemResolution,
    ServerUnavailable(usize),
}

impl DiagnosticError {
    pub(super) fn message(&self) -> String {
        match self {
            Self::SystemResolution => {
                "草稿未配置 DNS 服务器和 Hosts：使用系统解析，内核 explain 不代查系统解析器。添加服务器或 Hosts 后再诊断。"
                    .to_owned()
            }
            Self::ServerUnavailable(index) => {
                format!("所选 DNS 服务器 #{} 已不存在，请重新选择。", index + 1)
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn diagnostic_config(
    dns: &DnsPrefs,
    selected: Option<usize>,
    geo_asset_dir: Option<&Path>,
) -> Result<Value, DiagnosticError> {
    if dns.servers.is_empty() && dns.hosts.is_empty() {
        return Err(DiagnosticError::SystemResolution);
    }
    let mut scoped = dns.clone();
    if let Some(index) = selected {
        let server = scoped
            .servers
            .get(index)
            .cloned()
            .ok_or(DiagnosticError::ServerUnavailable(index))?;
        scoped.servers = vec![server];
    }
    let mut routing = json!({
        "domainStrategy": DIAG_DOMAIN_STRATEGY,
        "rules": [{
            "type": "field",
            "outboundTag": DIRECT_OUTBOUND_TAG,
            "ip": ["0.0.0.0/0", "::/0"],
        }],
    });
    if let Some(dir) = geo_asset_dir {
        routing["geoAssetDir"] = json!(dir.to_string_lossy().into_owned());
    }
    Ok(json!({
        "inbounds": [{
            "listen": "127.0.0.1",
            "port": DIAG_INBOUND_PORT,
            "protocol": "socks",
            "tag": SOCKS_INBOUND_TAG,
            "settings": {},
        }],
        "outbounds": [
            {
                "tag": DIRECT_OUTBOUND_TAG,
                "protocol": "freedom",
                "settings": {},
            },
            {
                "tag": BLOCK_OUTBOUND_TAG,
                "protocol": "blackhole",
                "settings": {},
            },
        ],
        "routing": routing,
        "dns": assemble_dns(&scoped),
    }))
}

pub(super) fn diagnostic_config_fact(dns: &DnsPrefs, selected: Option<usize>) -> String {
    let scope_server = dns
        .servers
        .get(selected.unwrap_or(0))
        .map(|server| server.address.as_str());
    let mut parts = vec![dns.query_strategy.label().to_owned()];
    if let Some(address) = selected.and(scope_server) {
        parts.push(format!("仅 {address}"));
    } else if dns.servers.len() == 1 {
        parts.push(format!("仅 {}", dns.servers[0].address));
    }
    if dns.hosts.is_empty() {
        parts.push("无 Hosts".to_owned());
    } else {
        parts.push(format!("Hosts {} 条", dns.hosts.len()));
    }
    if dns.disable_cache {
        parts.push("缓存已禁用".to_owned());
    }
    parts.join(" · ")
}

pub(super) fn diagnostic_scope_label(dns: &DnsPrefs, selected: Option<usize>) -> String {
    if !dns.servers.is_empty() {
        if let Some(index) = selected {
            let address = dns
                .servers
                .get(index)
                .map(|server| server.address.as_str())
                .unwrap_or("已不存在");
            format!("仅 #{} {address}", index + 1)
        } else {
            format!("全部服务器（{} 台）", dns.servers.len())
        }
    } else if !dns.hosts.is_empty() {
        format!("全部 Hosts（{} 条）", dns.hosts.len())
    } else {
        "系统解析（未配置 DNS）".to_owned()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn hosts_match(dns: &DnsPrefs, target: &str) -> Option<bool> {
    let mut unknown = false;
    for host in &dns.hosts {
        match host_pattern_matches(&host.domain, target) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => unknown = true,
        }
    }
    if unknown { None } else { Some(false) }
}

#[cfg(not(target_arch = "wasm32"))]
fn host_pattern_matches(pattern: &str, target: &str) -> Option<bool> {
    let pattern = pattern.trim().to_ascii_lowercase();
    let target = target.trim().trim_end_matches('.').to_ascii_lowercase();
    if pattern.starts_with("geosite:") {
        return None;
    }
    if let Some(exact) = pattern.strip_prefix("full:") {
        return Some(target == exact);
    }
    if let Some(suffix) = pattern.strip_prefix("domain:") {
        return Some(target == suffix || target.ends_with(&format!(".{suffix}")));
    }
    Some(target == pattern)
}

pub(super) fn endpoint_summary(address: &str) -> String {
    DnsEndpoint::parse(address)
        .map(|endpoint| endpoint.summary())
        .unwrap_or_else(|_| "地址待校验".to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DnsEvidence {
    pub mode: String,
    pub allowed: Option<bool>,
    pub queried: Option<bool>,
    pub addresses: Option<Vec<IpAddr>>,
    pub error: Option<String>,
}

impl DnsEvidence {
    pub(super) fn from_parts(mode: &str, resolved: Option<&[IpAddr]>, error: Option<&str>) -> Self {
        let allowed = match mode {
            "resolve" => Some(true),
            "no-resolve" => Some(false),
            _ => None,
        };
        let addresses = resolved.map(|items| items.to_vec());
        let reported_data = addresses.is_some() || error.is_some();
        let queried = match mode {
            "no-resolve" if !reported_data => Some(false),
            _ if reported_data => Some(true),
            _ => None,
        };
        Self {
            mode: mode.to_owned(),
            allowed,
            queried,
            addresses,
            error: error.map(str::to_owned),
        }
    }

    pub(super) fn allowed_text(&self) -> String {
        match self.allowed {
            Some(true) => "允许真实 DNS 查询：是（resolve）".to_owned(),
            Some(false) => "允许真实 DNS 查询：否（no-resolve）".to_owned(),
            None => format!("允许真实 DNS 查询：未知（模式 {}）", self.mode),
        }
    }

    pub(super) fn queried_text(&self) -> &'static str {
        match self.queried {
            Some(true) => "实际查询：是",
            Some(false) => "实际查询：否",
            None => "实际查询：未知（报告缺少查询证据）",
        }
    }

    pub(super) fn addresses_text(&self) -> String {
        if let Some(error) = &self.error {
            return format!("取得地址：未取得（查询失败：{error}）");
        }
        match &self.addresses {
            Some(list) if list.is_empty() => "取得地址：未取得（查询无地址）".to_owned(),
            Some(list) => {
                let mix = AddressMix::from_addresses(list);
                format!(
                    "取得地址：{} 个（IPv4 {} · IPv6 {}）",
                    mix.total(),
                    mix.ipv4,
                    mix.ipv6
                )
            }
            None if self.queried == Some(false) => "取得地址：未查询".to_owned(),
            None => "取得地址：未知（内核未报告）".to_owned(),
        }
    }

    pub(super) fn strategy_text(&self, strategy: QueryStrategy) -> String {
        if self.error.is_some() {
            return format!(
                "策略与地址：{} · 查询失败，无法验证可用性",
                strategy.label()
            );
        }
        match &self.addresses {
            Some(list) if list.is_empty() => format!(
                "策略与地址：{} · 未返回地址，无法验证可用性",
                strategy.label()
            ),
            Some(list) => {
                let mix = AddressMix::from_addresses(list);
                let unexpected = strategy.unexpected_families(list);
                if unexpected.is_empty() {
                    format!(
                        "策略与地址：{} · 返回 IPv4 {} / IPv6 {}，符合当前策略",
                        strategy.label(),
                        mix.ipv4,
                        mix.ipv6
                    )
                } else {
                    let names = unexpected
                        .iter()
                        .map(|family| family.label())
                        .collect::<Vec<_>>()
                        .join("、");
                    format!(
                        "策略与地址：{} · 返回 IPv4 {} / IPv6 {}，但出现了不符合策略的 {names}",
                        strategy.label(),
                        mix.ipv4,
                        mix.ipv6
                    )
                }
            }
            None => format!(
                "策略与地址：{} · 未知（缺少实际查询结果）",
                strategy.label()
            ),
        }
    }

    pub(super) fn availability_text(&self) -> &'static str {
        if self.error.is_some() {
            return "可用性：查询失败";
        }
        match &self.addresses {
            Some(list) if !list.is_empty() => "可用性：已返回地址（连通性未验证）",
            Some(_) => "可用性：未返回地址（查询无结果）",
            None => "可用性：未知（缺少查询证据）",
        }
    }

    pub(super) fn addresses(&self) -> Vec<String> {
        self.addresses
            .as_ref()
            .map(|list| list.iter().map(ToString::to_string).collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xrz_model::{DnsHost, DnsServer};

    #[test]
    fn dns_facts_come_from_actual_config_json() {
        let empty = serde_json::json!({ "routing": {} });
        assert_eq!(
            dns_fact_from_config(&empty),
            "当前内核 DNS 配置：使用系统解析"
        );
        assert_eq!(
            rules_fact_from_config(&empty),
            "当前内核规则：无启用规则（缺省走代理）"
        );
        let configured = serde_json::json!({
            "dns": {
                "servers": [{"address": "udp://1.1.1.1:53"}],
                "queryStrategy": "UseIPv6"
            },
            "routing": {
                "rules": [{"port": "1-65535", "outboundTag": "direct"}]
            }
        });
        assert_eq!(
            dns_fact_from_config(&configured),
            "当前内核 DNS 配置：1 台 · 仅 IPv6"
        );
        assert_eq!(rules_fact_from_config(&configured), "当前内核规则：1 条");
        let cache_only = serde_json::json!({
            "dns": {"servers": [], "hosts": {}, "disableCache": true}
        });
        assert_eq!(
            dns_fact_from_config(&cache_only),
            "当前内核 DNS 配置：使用系统解析"
        );
    }

    #[test]
    fn facts_include_hosts_cache_default_outbound_and_domain_strategy() {
        let config = serde_json::json!({
            "outbounds": [
                {"tag": "direct", "protocol": "freedom"},
                {"tag": "proxy", "protocol": "vless"}
            ],
            "routing": {
                "domainStrategy": "IPOnDemand",
                "rules": []
            },
            "dns": {
                "servers": [{"address": "udp://1.1.1.1:53"}],
                "queryStrategy": "UseIP",
                "hosts": {"local.test": "192.0.2.10"},
                "disableCache": true
            }
        });
        assert_eq!(
            rules_fact_from_config(&config),
            "当前内核规则：无启用规则（缺省走直连）"
        );
        assert_eq!(
            dns_fact_from_config(&config),
            "当前内核 DNS 配置：1 台 · 默认 · Hosts 1 条 · 缓存已禁用"
        );
        assert_eq!(
            route_fact_from_config(&config),
            "当前内核规则与策略：0 条规则 · IPOnDemand（按需解析） · 缺省走直连"
        );
        assert_eq!(
            domain_strategy_fact_from_config(&config),
            "当前内核域名策略：IPOnDemand（按需解析）"
        );
        let hosts_only = serde_json::json!({
            "outbounds": [{"tag": "proxy"}],
            "routing": {"domainStrategy": "IPIfNonMatch", "rules": [{"outboundTag": "proxy"}]},
            "dns": {"servers": [], "hosts": {"only.test": "192.0.2.20"}}
        });
        assert_eq!(
            dns_fact_from_config(&hosts_only),
            "当前内核 DNS 配置：无上游服务器 · Hosts 1 条"
        );
        assert_eq!(
            rules_fact_from_config(&hosts_only),
            "当前内核规则：1 条 · 缺省走代理"
        );
        let unknown_default = serde_json::json!({
            "outbounds": [{"protocol": "freedom"}],
            "routing": {"rules": []}
        });
        assert_eq!(
            rules_fact_from_config(&unknown_default),
            "当前内核规则：无启用规则（缺省走未确定）"
        );
    }

    #[test]
    fn draft_facts_include_hosts_and_cache_while_keeping_defaults() {
        let empty = DnsPrefs::default();
        assert_eq!(
            draft_dns_fact(&empty),
            "当前草稿 DNS：使用系统解析（不写 dns 块）"
        );
        let mut prefs = DnsPrefs::default();
        prefs
            .add_server("udp://1.1.1.1:53", Vec::new(), false)
            .expect("server");
        prefs
            .add_host("local.test", vec!["192.0.2.10".to_owned()])
            .expect("host");
        prefs.disable_cache = true;
        assert_eq!(
            draft_dns_fact(&prefs),
            "当前草稿 DNS：1 台 · 默认 · Hosts 1 条 · 缓存已禁用"
        );
        let mut hosts_only = DnsPrefs::default();
        hosts_only
            .add_host("local.test", vec!["192.0.2.10".to_owned()])
            .expect("host");
        assert_eq!(
            draft_dns_fact(&hosts_only),
            "当前草稿 DNS：无上游服务器 · Hosts 1 条"
        );
        let cache_only = DnsPrefs {
            disable_cache: true,
            ..DnsPrefs::default()
        };
        assert_eq!(
            draft_dns_fact(&cache_only),
            "当前草稿 DNS：使用系统解析（无服务器与 Hosts；缓存开关不生效）"
        );
        let routing = RoutingPrefs {
            default_outbound: xrz_model::DefaultOutbound::Direct,
            domain_strategy: DomainStrategy::IpIfNonMatch,
            ..RoutingPrefs::default()
        };
        let fact = draft_route_fact(&routing);
        assert!(fact.contains("IPIfNonMatch"), "{fact}");
        assert!(fact.contains("未命中时解析"), "{fact}");
        assert!(fact.contains("缺省直连"), "{fact}");
        let global = RoutingPrefs {
            mode: RoutingMode::Global,
            rules: routing.rules.clone(),
            default_outbound: xrz_model::DefaultOutbound::Direct,
            domain_strategy: DomainStrategy::IpOnDemand,
            sniffing: routing.sniffing,
        };
        let fact = draft_route_fact(&global);
        assert!(fact.contains("全局代理"), "{fact}");
        assert!(fact.contains("不采用规则档规则"), "{fact}");
        assert!(fact.contains("AsIs（不解析域名）"), "{fact}");
        assert!(fact.contains("缺省代理"), "{fact}");
        assert!(!fact.contains("条启用"), "{fact}");
        let direct = RoutingPrefs {
            mode: RoutingMode::Direct,
            ..global.clone()
        };
        let fact = draft_route_fact(&direct);
        assert!(fact.contains("内置全部流量直连"), "{fact}");
        assert!(fact.contains("AsIs（不解析域名）"), "{fact}");
        assert!(fact.contains("缺省直连"), "{fact}");
        assert!(!fact.contains("条启用"), "{fact}");
    }

    #[test]
    fn diagnostic_config_is_local_minimal_and_keeps_only_dns_dependencies() {
        let mut dns = DnsPrefs {
            query_strategy: QueryStrategy::UseIpv4,
            hosts: vec![DnsHost {
                domain: "local.test".to_owned(),
                ips: vec!["192.0.2.10".to_owned()],
            }],
            disable_cache: true,
            ..Default::default()
        };
        dns.servers = vec![
            DnsServer {
                address: "udp://1.1.1.1:53".to_owned(),
                domains: vec!["example.com".to_owned()],
                skip_fallback: false,
            },
            DnsServer {
                address: "tcp://9.9.9.9:53".to_owned(),
                domains: Vec::new(),
                skip_fallback: true,
            },
        ];
        let geo = Path::new("/tmp/xrz-diag-geo");
        let all = diagnostic_config(&dns, None, Some(geo)).expect("all config");
        assert_eq!(all["outbounds"].as_array().map(Vec::len), Some(2));
        assert_eq!(all["outbounds"][0]["tag"], DIRECT_OUTBOUND_TAG);
        assert_eq!(all["outbounds"][0]["protocol"], "freedom");
        assert_eq!(all["outbounds"][1]["tag"], BLOCK_OUTBOUND_TAG);
        assert_eq!(all["outbounds"][1]["protocol"], "blackhole");
        assert_eq!(all["inbounds"][0]["tag"], SOCKS_INBOUND_TAG);
        assert_eq!(all["inbounds"][0]["listen"], "127.0.0.1");
        assert_eq!(all["routing"]["domainStrategy"], DIAG_DOMAIN_STRATEGY);
        assert_eq!(
            all["routing"]["geoAssetDir"],
            serde_json::json!(geo.to_string_lossy().into_owned())
        );
        let rules = all["routing"]["rules"].as_array().expect("rules");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0]["outboundTag"], DIRECT_OUTBOUND_TAG);
        assert_eq!(rules[0]["ip"], serde_json::json!(["0.0.0.0/0", "::/0"]));
        assert_eq!(all["dns"]["servers"].as_array().map(Vec::len), Some(2));
        assert_eq!(all["dns"]["queryStrategy"], "UseIPv4");
        assert_eq!(all["dns"]["hosts"]["local.test"], "192.0.2.10");
        assert_eq!(all["dns"]["disableCache"], true);
        let text = serde_json::to_string(&all).expect("json");
        assert!(!text.contains("proxy"), "{text}");
        assert!(!text.contains("vless"), "{text}");
        assert!(!text.contains("geoip:private"), "{text}");

        let single = diagnostic_config(&dns, Some(1), None).expect("single config");
        let servers = single["dns"]["servers"].as_array().expect("servers");
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["address"], "tcp://9.9.9.9:53");
        assert_eq!(single["dns"]["hosts"]["local.test"], "192.0.2.10");
        assert_eq!(single["dns"]["disableCache"], true);
        assert_eq!(
            diagnostic_config(&dns, Some(9), None),
            Err(DiagnosticError::ServerUnavailable(9))
        );
        assert_eq!(
            diagnostic_config(&DnsPrefs::default(), None, None),
            Err(DiagnosticError::SystemResolution)
        );
        assert_eq!(diagnostic_scope_label(&dns, None), "全部服务器（2 台）");
        assert_eq!(
            diagnostic_scope_label(&dns, Some(1)),
            "仅 #2 tcp://9.9.9.9:53"
        );
        assert_eq!(
            diagnostic_config_fact(&dns, None),
            "仅 IPv4 · Hosts 1 条 · 缓存已禁用"
        );
        assert_eq!(
            diagnostic_config_fact(&dns, Some(1)),
            "仅 IPv4 · 仅 tcp://9.9.9.9:53 · Hosts 1 条 · 缓存已禁用"
        );
    }

    #[test]
    fn hosts_only_and_pattern_matching_are_honest() {
        let mut dns = DnsPrefs::default();
        dns.add_host("local.test", vec!["192.0.2.44".to_owned()])
            .expect("host");
        dns.add_host("domain:example.test", vec!["192.0.2.45".to_owned()])
            .expect("host");
        let config = diagnostic_config(&dns, None, None).expect("hosts config");
        assert_eq!(config["dns"]["servers"].as_array().map(Vec::len), Some(0));
        assert_eq!(config["dns"]["hosts"]["local.test"], "192.0.2.44");
        assert_eq!(hosts_match(&dns, "local.test"), Some(true));
        assert_eq!(hosts_match(&dns, "sub.local.test"), Some(false));
        assert_eq!(hosts_match(&dns, "sub.example.test"), Some(true));
        assert_eq!(hosts_match(&dns, "other.test"), Some(false));
        dns.add_host("geosite:cn", vec!["192.0.2.46".to_owned()])
            .expect("geosite");
        assert_eq!(hosts_match(&dns, "unknown.test"), None);
        assert_eq!(diagnostic_scope_label(&dns, None), "全部 Hosts（3 条）");
        assert_eq!(diagnostic_config_fact(&dns, None), "默认 · Hosts 3 条");
    }

    #[test]
    fn fixed_outbound_tags_follow_enabled_first_reference_order() {
        let mut prefs = RoutingPrefs::default();
        prefs.rules[0].fixed_node_id = Some("node-a".to_owned());
        let second = prefs
            .add_rule(
                xrz_model::RuleKind::Ip,
                "10.0.0.0/8",
                xrz_model::RuleAction::Proxy,
            )
            .expect("rule");
        if let Some(rule) = prefs.rules.iter_mut().find(|rule| rule.id == second) {
            rule.fixed_node_id = Some("node-b".to_owned());
        }
        assert_eq!(
            prefs.fixed_outbound_tag("node-a").as_deref(),
            Some("fixed-1")
        );
        assert_eq!(
            prefs.fixed_outbound_tag("node-b").as_deref(),
            Some("fixed-2")
        );
        assert_eq!(
            fixed_node_for_tag(&prefs, "fixed-1").as_deref(),
            Some("node-a")
        );
        assert_eq!(
            fixed_node_for_tag(&prefs, "fixed-2").as_deref(),
            Some("node-b")
        );
        if let Some(rule) = prefs.rules.iter_mut().find(|rule| rule.id == second) {
            rule.enabled = false;
        }
        assert_eq!(fixed_node_for_tag(&prefs, "fixed-2"), None);
    }

    #[test]
    fn sniffing_evidence_keeps_assumptions_separate_from_inbound_gate() {
        let disabled = SniffEvidence::from_parts(false, &[], false, None, None, false);
        assert!(!disabled.is_assumed());
        assert!(disabled.assumption_text().contains("未开启嗅探"));
        assert!(SniffEvidence::BOUNDARY.contains("不是实测"));

        let no_hit = SniffEvidence::from_parts(
            true,
            &["http".to_owned(), "tls".to_owned()],
            true,
            None,
            None,
            true,
        );
        assert!(no_hit.is_assumed());
        assert!(no_hit.state_text().contains("routeOnly: true"));
        assert!(no_hit.assumption_text().contains("假设无嗅探命中"));

        let assumed =
            SniffEvidence::from_parts(true, &["tls".to_owned()], true, Some("tls"), None, false);
        assert!(assumed.is_assumed());
        let text = assumed.assumption_text();
        assert!(text.contains("假设协议：tls"), "{text}");
        assert!(text.contains("不是实测"), "{text}");
    }

    #[test]
    fn permission_to_query_is_not_evidence_of_a_result() {
        let unresolved = DnsEvidence::from_parts("resolve", None, None);
        assert_eq!(
            unresolved.allowed_text(),
            "允许真实 DNS 查询：是（resolve）"
        );
        assert!(unresolved.queried_text().contains("未知"));
        assert!(unresolved.addresses_text().contains("未知"));
        assert!(unresolved.availability_text().contains("未知"));

        let skipped = DnsEvidence::from_parts("no-resolve", None, None);
        assert_eq!(skipped.queried, Some(false));
        assert_eq!(skipped.addresses_text(), "取得地址：未查询");
        assert_eq!(skipped.availability_text(), "可用性：未知（缺少查询证据）");
    }

    #[test]
    fn dual_stack_assessment_flags_unexpected_family() {
        let addresses = [
            "192.0.2.1".parse::<IpAddr>().expect("v4"),
            "2001:db8::1".parse::<IpAddr>().expect("v6"),
        ];
        let evidence = DnsEvidence::from_parts("resolve", Some(&addresses), None);
        assert!(evidence.addresses_text().contains("IPv4 1"));
        assert!(evidence.addresses_text().contains("IPv6 1"));
        assert_eq!(
            evidence.availability_text(),
            "可用性：已返回地址（连通性未验证）"
        );
        let ipv4_only = evidence.strategy_text(QueryStrategy::UseIpv4);
        assert!(ipv4_only.contains("不符合策略"), "{ipv4_only}");
        assert!(ipv4_only.contains("IPv6"), "{ipv4_only}");
        let dual = evidence.strategy_text(QueryStrategy::UseIp);
        assert!(dual.contains("符合当前策略"), "{dual}");
    }
}
