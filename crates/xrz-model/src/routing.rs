use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub const RULE_EXPORT_FORMAT: &str = "xun-routing-rules";
pub const RULE_EXPORT_VERSION: u32 = 1;
pub const MAX_IMPORT_RULES: usize = 2000;
pub const MAX_RULE_FILE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DomainStrategy {
    #[default]
    #[serde(rename = "AsIs")]
    AsIs,
    #[serde(rename = "IPIfNonMatch")]
    IpIfNonMatch,
    #[serde(rename = "IPOnDemand")]
    IpOnDemand,
}

impl DomainStrategy {
    pub fn combination_warning(self, conditions: &RuleConditions) -> Option<&'static str> {
        if conditions.domains.is_empty() || conditions.ips.is_empty() {
            return None;
        }
        match self {
            Self::AsIs => {
                Some("域名与 IP 需同时命中。当前不解析域名，请拆成两条规则或检查高级策略。")
            }
            Self::IpIfNonMatch => Some("域名与 IP 需同时命中。首轮有其他规则命中时不会解析域名。"),
            Self::IpOnDemand => None,
        }
    }

    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::AsIs => "AsIs",
            Self::IpIfNonMatch => "IPIfNonMatch",
            Self::IpOnDemand => "IPOnDemand",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AsIs => "不解析域名",
            Self::IpIfNonMatch => "未命中时解析",
            Self::IpOnDemand => "按需解析",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::AsIs => "IP 规则只匹配 IP 字面量目标",
            Self::IpIfNonMatch => "规则全未命中后解析域名，仅重走 IP 规则",
            Self::IpOnDemand => "需要匹配 IP 规则时立即解析域名",
        }
    }

    pub fn from_config_str(value: &str) -> Option<Self> {
        match value {
            "AsIs" => Some(Self::AsIs),
            "IPIfNonMatch" => Some(Self::IpIfNonMatch),
            "IPOnDemand" => Some(Self::IpOnDemand),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DefaultOutbound {
    #[default]
    Proxy,
    Direct,
}

impl DefaultOutbound {
    pub fn label(self) -> &'static str {
        match self {
            Self::Proxy => "代理",
            Self::Direct => "直连",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RuleNetwork {
    #[default]
    #[serde(rename = "any")]
    Any,
    #[serde(rename = "tcp")]
    Tcp,
    #[serde(rename = "udp")]
    Udp,
    #[serde(rename = "tcp,udp", alias = "tcp_udp", alias = "tcp+udp")]
    TcpUdp,
}

impl RuleNetwork {
    pub fn as_config_str(self) -> Option<&'static str> {
        match self {
            Self::Any => None,
            Self::Tcp => Some("tcp"),
            Self::Udp => Some("udp"),
            Self::TcpUdp => Some("tcp,udp"),
        }
    }

    pub fn is_any(&self) -> bool {
        matches!(self, Self::Any)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "不限",
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
            Self::TcpUdp => "TCP + UDP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleProtocol {
    Http,
    Tls,
}

impl RuleProtocol {
    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Tls => "tls",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleConditions {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ips: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        alias = "sourcePorts",
        alias = "sourcePort"
    )]
    pub source_ports: Vec<String>,
    #[serde(default, skip_serializing_if = "RuleNetwork::is_any")]
    pub network: RuleNetwork,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        alias = "inboundTags",
        alias = "inboundTag"
    )]
    pub inbound_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<RuleProtocol>,
}

impl RuleConditions {
    pub fn is_empty(&self) -> bool {
        self.domains.is_empty()
            && self.ips.is_empty()
            && self.ports.is_empty()
            && self.source_ports.is_empty()
            && self.network.is_any()
            && self.inbound_tags.is_empty()
            && self.protocol.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleKind {
    Domain,
    Ip,
    Port,
}

impl RuleKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Domain => "域名",
            Self::Ip => "IP",
            Self::Port => "端口",
        }
    }

    pub fn example(self) -> &'static str {
        match self {
            Self::Domain => "geosite:cn / domain:example.com / full:api.example.com",
            Self::Ip => "geoip:cn / 10.0.0.0/8 / 1.1.1.1",
            Self::Port => "443 / 1000-2000 / 80,443",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    Direct,
    Proxy,
    Block,
}

impl RuleAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "直连",
            Self::Proxy => "代理",
            Self::Block => "拦截",
        }
    }

    pub fn outbound_tag(self) -> &'static str {
        match self {
            Self::Direct => crate::contract::DIRECT_OUTBOUND_TAG,
            Self::Proxy => crate::contract::PROXY_OUTBOUND_TAG,
            Self::Block => crate::contract::BLOCK_OUTBOUND_TAG,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingRule {
    pub id: String,
    pub kind: RuleKind,
    pub pattern: String,
    pub action: RuleAction,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "RuleConditions::is_empty")]
    pub conditions: RuleConditions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_node_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleExportFile {
    format: String,
    version: u32,
    rules: Vec<RuleExportRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleExportRule {
    kind: RuleKind,
    pattern: String,
    action: RuleAction,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    domains: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ips: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ports: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        alias = "sourcePorts",
        alias = "sourcePort"
    )]
    source_ports: Vec<String>,
    #[serde(default, skip_serializing_if = "RuleNetwork::is_any")]
    network: RuleNetwork,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        alias = "inboundTags",
        alias = "inboundTag"
    )]
    inbound_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<RuleProtocol>,
}

impl RuleExportRule {
    fn from_rule(rule: &RoutingRule) -> Self {
        Self {
            kind: rule.kind,
            pattern: rule.pattern.clone(),
            action: rule.action,
            enabled: rule.enabled,
            domains: rule.conditions.domains.clone(),
            ips: rule.conditions.ips.clone(),
            ports: rule.conditions.ports.clone(),
            source_ports: rule.conditions.source_ports.clone(),
            network: rule.conditions.network,
            inbound_tags: rule.conditions.inbound_tags.clone(),
            protocol: rule.conditions.protocol,
        }
    }

    fn conditions(&self) -> RuleConditions {
        RuleConditions {
            domains: self.domains.clone(),
            ips: self.ips.clone(),
            ports: self.ports.clone(),
            source_ports: self.source_ports.clone(),
            network: self.network,
            inbound_tags: self.inbound_tags.clone(),
            protocol: self.protocol,
        }
    }

    fn to_rule(&self, id: String, pattern: String) -> RoutingRule {
        RoutingRule {
            id,
            kind: self.kind,
            pattern,
            action: self.action,
            enabled: self.enabled,
            conditions: self.conditions(),
            fixed_node_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleImportStatus {
    Add,
    Update,
    Duplicate,
    Invalid(String),
}

impl RuleImportStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Add => "新增",
            Self::Update => "更新",
            Self::Duplicate => "重复",
            Self::Invalid(_) => "无效",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleImportItem {
    pub position: usize,
    pub kind: Option<RuleKind>,
    pub pattern: String,
    pub action: Option<RuleAction>,
    pub enabled: bool,
    pub status: RuleImportStatus,
    pub detail: String,
    pub conditions: RuleConditions,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleImportPreview {
    pub items: Vec<RuleImportItem>,
}

impl RuleImportPreview {
    pub fn added(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.status, RuleImportStatus::Add))
            .count()
    }

    pub fn updated(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.status, RuleImportStatus::Update))
            .count()
    }

    pub fn duplicates(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.status, RuleImportStatus::Duplicate))
            .count()
    }

    pub fn invalid(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.status, RuleImportStatus::Invalid(_)))
            .count()
    }

    pub fn can_apply(&self) -> bool {
        self.added() + self.updated() > 0
    }

    pub fn apply(&self, prefs: &mut RoutingPrefs) -> RuleImportSummary {
        let mut summary = RuleImportSummary::default();
        let mut identities: HashMap<RuleIdentity, usize> = HashMap::new();
        for (index, rule) in prefs.rules.iter().enumerate() {
            identities.entry(rule_identity(rule)).or_insert(index);
        }
        for item in &self.items {
            let (Some(kind), Some(action)) = (item.kind, item.action) else {
                summary.skipped += 1;
                continue;
            };
            let candidate = RoutingRule {
                id: String::new(),
                kind,
                pattern: item.pattern.clone(),
                action,
                enabled: item.enabled,
                conditions: item.conditions.clone(),
                fixed_node_id: None,
            };
            let identity = rule_identity(&candidate);
            match &item.status {
                RuleImportStatus::Add => {
                    if identities.contains_key(&identity) {
                        summary.skipped += 1;
                        continue;
                    }
                    let mut rule = candidate;
                    rule.id = crate::node::new_id();
                    identities.insert(identity, prefs.rules.len());
                    prefs.rules.push(rule);
                    summary.added += 1;
                }
                RuleImportStatus::Update => {
                    if let Some(index) = identities.get(&identity).copied() {
                        let Some(rule) = prefs.rules.get_mut(index) else {
                            summary.skipped += 1;
                            continue;
                        };
                        if rule.fixed_node_id.is_some() {
                            summary.skipped += 1;
                            continue;
                        }
                        rule.kind = kind;
                        rule.pattern = item.pattern.clone();
                        rule.action = action;
                        rule.enabled = item.enabled;
                        rule.conditions = item.conditions.clone();
                        summary.updated += 1;
                    } else {
                        let mut rule = candidate;
                        rule.id = crate::node::new_id();
                        identities.insert(identity, prefs.rules.len());
                        prefs.rules.push(rule);
                        summary.added += 1;
                    }
                }
                RuleImportStatus::Duplicate | RuleImportStatus::Invalid(_) => {
                    summary.skipped += 1;
                }
            }
        }
        summary
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RuleImportSummary {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleQualitySeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleQualityCode {
    DomainStrategy,
    EmptyMatcher,
    InvalidPattern,
    Duplicate,
    UnknownInbound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleQualityIssue {
    pub rule_id: String,
    pub index: usize,
    pub severity: RuleQualitySeverity,
    pub code: RuleQualityCode,
    pub shadowed_by: Option<usize>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoutingMode {
    #[default]
    Rules,
    Global,
    Direct,
}

impl RoutingMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rules => "规则模式",
            Self::Global => "全局代理",
            Self::Direct => "直连",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Rules => "按规则表逐条匹配",
            Self::Global => "全部流量经由当前节点",
            Self::Direct => "全部流量不经代理",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoutingPrefs {
    pub mode: RoutingMode,
    pub rules: Vec<RoutingRule>,
    #[serde(default, alias = "domainStrategy")]
    pub domain_strategy: DomainStrategy,
    #[serde(default, alias = "defaultOutbound")]
    pub default_outbound: DefaultOutbound,
    #[serde(default)]
    pub sniffing: bool,
}

impl Default for RoutingPrefs {
    fn default() -> Self {
        Self {
            mode: RoutingMode::Rules,
            rules: vec![RoutingRule {
                id: "default-private".to_owned(),
                kind: RuleKind::Ip,
                pattern: "geoip:private".to_owned(),
                action: RuleAction::Direct,
                enabled: true,
                conditions: RuleConditions::default(),
                fixed_node_id: None,
            }],
            domain_strategy: DomainStrategy::AsIs,
            default_outbound: DefaultOutbound::Proxy,
            sniffing: false,
        }
    }
}

impl RoutingPrefs {
    pub fn default_outbound_for_mode(&self) -> DefaultOutbound {
        match self.mode {
            RoutingMode::Global => DefaultOutbound::Proxy,
            RoutingMode::Direct => DefaultOutbound::Direct,
            RoutingMode::Rules => self.default_outbound,
        }
    }

    pub fn add_rule(
        &mut self,
        kind: RuleKind,
        pattern: impl Into<String>,
        action: RuleAction,
    ) -> Result<String, String> {
        let pattern = pattern.into().trim().to_owned();
        validate_pattern(kind, &pattern)?;
        self.insert_rule(kind, pattern, RuleConditions::default(), action)
    }

    pub fn add_rule_with_conditions(
        &mut self,
        conditions: RuleConditions,
        action: RuleAction,
    ) -> Result<String, String> {
        let mut conditions = trim_conditions(conditions);
        validate_resolved_rule(&conditions)?;
        let (kind, pattern) = take_primary_legacy(&mut conditions);
        self.insert_rule(kind, pattern, conditions, action)
    }

    fn insert_rule(
        &mut self,
        kind: RuleKind,
        pattern: String,
        conditions: RuleConditions,
        action: RuleAction,
    ) -> Result<String, String> {
        let candidate = RoutingRule {
            id: crate::node::new_id(),
            kind,
            pattern,
            action,
            enabled: true,
            conditions,
            fixed_node_id: None,
        };
        self.check_candidate(&candidate, None)?;
        let id = candidate.id.clone();
        self.rules.push(candidate);
        Ok(id)
    }

    fn check_candidate(
        &self,
        candidate: &RoutingRule,
        replacing: Option<usize>,
    ) -> Result<(), String> {
        validate_rule(candidate)?;
        let identity = rule_identity(candidate);
        if self
            .rules
            .iter()
            .enumerate()
            .any(|(i, rule)| Some(i) != replacing && rule_identity(rule) == identity)
        {
            return Err(format!("已存在同维度同匹配的规则：{}", candidate.pattern));
        }
        Ok(())
    }

    pub fn replace_rule(
        &mut self,
        id: &str,
        kind: RuleKind,
        pattern: impl Into<String>,
        action: RuleAction,
    ) -> Result<(), String> {
        let pattern = pattern.into().trim().to_owned();
        validate_pattern(kind, &pattern)?;
        self.replace_rule_inner(id, kind, pattern, None, action)
    }

    pub fn replace_rule_with_conditions(
        &mut self,
        id: &str,
        kind: RuleKind,
        pattern: impl Into<String>,
        conditions: RuleConditions,
        action: RuleAction,
    ) -> Result<(), String> {
        let pattern = pattern.into().trim().to_owned();
        self.replace_rule_inner(id, kind, pattern, Some(trim_conditions(conditions)), action)
    }

    fn replace_rule_inner(
        &mut self,
        id: &str,
        kind: RuleKind,
        pattern: String,
        conditions: Option<RuleConditions>,
        action: RuleAction,
    ) -> Result<(), String> {
        let (index, existing) = self
            .rules
            .iter()
            .enumerate()
            .find(|(_, rule)| rule.id == id)
            .ok_or_else(|| "规则已不存在，请刷新后重试".to_owned())?;
        let next_fixed_node_id = if action == RuleAction::Proxy {
            existing.fixed_node_id.clone()
        } else {
            None
        };
        let candidate = RoutingRule {
            id: id.to_owned(),
            kind,
            pattern,
            action,
            enabled: existing.enabled,
            conditions: conditions.unwrap_or_else(|| existing.conditions.clone()),
            fixed_node_id: next_fixed_node_id,
        };
        self.check_candidate(&candidate, Some(index))?;
        self.rules[index] = candidate;
        Ok(())
    }

    pub fn remove_rule(&mut self, id: &str) -> bool {
        let before = self.rules.len();
        self.rules.retain(|rule| rule.id != id);
        self.rules.len() != before
    }

    pub fn set_rule_enabled(&mut self, id: &str, enabled: bool) -> bool {
        let Some(rule) = self.rules.iter_mut().find(|rule| rule.id == id) else {
            return false;
        };
        rule.enabled = enabled;
        true
    }

    pub fn move_rule(&mut self, id: &str, delta: i32) -> bool {
        let Some(index) = self.rules.iter().position(|rule| rule.id == id) else {
            return false;
        };
        let Some(target) = swap_adjacent(self.rules.len(), index, delta) else {
            return false;
        };
        self.rules.swap(index, target);
        true
    }

    pub fn active_rules(&self) -> impl Iterator<Item = &RoutingRule> {
        self.indexed_active_rules().map(|(_, rule)| rule)
    }

    pub fn indexed_active_rules(&self) -> impl Iterator<Item = (usize, &RoutingRule)> {
        self.rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.enabled && !rule.resolved_conditions().is_empty())
    }

    pub fn validate(&self) -> Result<(), String> {
        for rule in &self.rules {
            validate_rule(rule).map_err(|reason| {
                format!("{}规则 {}：{reason}", rule.kind.label(), rule.pattern)
            })?;
            if let Some(id) = rule.fixed_node_id.as_deref() {
                validate_fixed_binding(rule.action, id).map_err(|reason| {
                    format!("{}规则 {}：{reason}", rule.kind.label(), rule.pattern)
                })?;
            }
        }
        if !self.sniffing
            && self
                .rules
                .iter()
                .any(|rule| rule.enabled && rule.resolved_conditions().protocol.is_some())
        {
            return Err("已启用含协议条件的规则，需要开启嗅探或先停用相关规则".to_owned());
        }
        Ok(())
    }

    pub fn validate_node_refs(&self, nodes: &[crate::node::Node]) -> Result<(), String> {
        for (index, rule) in self.rules.iter().enumerate() {
            let Some(id) = rule.fixed_node_id.as_deref() else {
                continue;
            };
            validate_fixed_binding(rule.action, id)
                .map_err(|reason| format!("第 {} 条规则：{reason}", index + 1))?;
            let matches = nodes.iter().filter(|node| node.id == id).count();
            match matches {
                0 => {
                    return Err(format!(
                        "第 {} 条规则指定的固定节点已不存在，请重新选择节点或改为跟随当前节点",
                        index + 1
                    ));
                }
                1 => {}
                _ => {
                    return Err(format!(
                        "第 {} 条规则引用的节点 ID 在节点库中重复，无法确定固定节点",
                        index + 1
                    ));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn fixed_outbound_index(&self) -> HashMap<String, String> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut tags = HashMap::new();
        for rule in &self.rules {
            if !rule.enabled {
                continue;
            }
            let Some(fixed) = rule.fixed_node_id.as_deref() else {
                continue;
            };
            if seen.insert(fixed) {
                tags.insert(fixed.to_owned(), format!("fixed-{}", seen.len()));
            }
        }
        tags
    }

    pub fn fixed_outbound_tag(&self, id: &str) -> Option<String> {
        self.fixed_outbound_index().get(id).cloned()
    }

    pub fn references_node(&self, id: &str) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.fixed_node_id.as_deref() == Some(id))
    }

    pub fn quality_issues(&self) -> Vec<RuleQualityIssue> {
        let mut issues = Vec::new();
        let mut accepted: Vec<(PreparedRule, usize)> = Vec::new();
        let mut exact_ports: HashMap<u16, Vec<usize>> = HashMap::new();
        let mut other_ports: Vec<usize> = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            let resolved = rule.resolved_conditions();
            let validation = validate_resolved_rule(&resolved);
            if let Err(reason) = &validation {
                let code = if resolved.is_empty() {
                    RuleQualityCode::EmptyMatcher
                } else {
                    RuleQualityCode::InvalidPattern
                };
                issues.push(RuleQualityIssue {
                    rule_id: rule.id.clone(),
                    index,
                    severity: RuleQualitySeverity::Error,
                    code,
                    shadowed_by: None,
                    message: reason.clone(),
                });
            }
            for tag in &resolved.inbound_tags {
                if !is_known_inbound_tag(tag) {
                    issues.push(RuleQualityIssue {
                        rule_id: rule.id.clone(),
                        index,
                        severity: RuleQualitySeverity::Warning,
                        code: RuleQualityCode::UnknownInbound,
                        shadowed_by: None,
                        message: format!("入站 tag 不存在于当前本地入站：{tag}"),
                    });
                }
            }
            if !rule.enabled || validation.is_err() {
                continue;
            }
            if let Some(message) = self.domain_strategy.combination_warning(&resolved) {
                issues.push(RuleQualityIssue {
                    rule_id: rule.id.clone(),
                    index,
                    severity: RuleQualitySeverity::Warning,
                    code: RuleQualityCode::DomainStrategy,
                    shadowed_by: None,
                    message: message.to_owned(),
                });
            }
            let prepared = PreparedRule::from_conditions(&resolved);
            let port = prepared.single_port();
            let covering = if let Some(port) = port {
                let first = |indexes: &[usize]| {
                    indexes
                        .iter()
                        .copied()
                        .find(|&i| rule_covers(&accepted[i].0, &prepared))
                };
                first(&other_ports)
                    .into_iter()
                    .chain(exact_ports.get(&port).and_then(|indexes| first(indexes)))
                    .min()
                    .map(|i| &accepted[i])
            } else {
                accepted
                    .iter()
                    .find(|(previous, _)| rule_covers(previous, &prepared))
            };
            if let Some((previous, first_index)) = covering {
                let message = if previous.identity == prepared.identity {
                    format!(
                        "与第 {} 条规则匹配条件重复，首条命中后本条不可达",
                        first_index + 1
                    )
                } else {
                    format!(
                        "被第 {} 条更宽的规则覆盖，首条命中后本条不可达",
                        first_index + 1
                    )
                };
                issues.push(RuleQualityIssue {
                    rule_id: rule.id.clone(),
                    index,
                    severity: RuleQualitySeverity::Warning,
                    code: RuleQualityCode::Duplicate,
                    shadowed_by: Some(*first_index),
                    message,
                });
            } else {
                match port {
                    Some(port) => exact_ports.entry(port).or_default().push(accepted.len()),
                    None => other_ports.push(accepted.len()),
                }
                accepted.push((prepared, index));
            }
        }
        issues
    }

    pub fn add_preset(&mut self, preset: &RulePreset) -> (usize, usize) {
        let result = self.insert_preset(preset);
        (result.added.len(), result.skipped)
    }

    pub fn preset_states(&self) -> HashMap<&'static str, PresetState> {
        let mut first = HashMap::new();
        for rule in &self.rules {
            first.entry(rule_identity(rule)).or_insert(rule);
        }
        RULE_PRESETS
            .iter()
            .chain([&CN_DOMAINS])
            .map(|preset| {
                let mut matched = 0;
                for item in preset.rules {
                    if let Some(rule) = first.get(&item.identity()) {
                        if item.conflicts(rule) {
                            return (preset.id, PresetState::Conflict);
                        }
                        matched += 1;
                    }
                }
                let state = if matched == 0 {
                    PresetState::Absent
                } else if matched == preset.rules.len() {
                    PresetState::Complete
                } else {
                    PresetState::Partial
                };
                (preset.id, state)
            })
            .collect()
    }

    pub fn insert_preset(&mut self, preset: &RulePreset) -> PresetInsertion {
        let mut added: Vec<RoutingRule> = Vec::new();
        let mut skipped = 0;
        let mut conflicts = Vec::new();
        for item in preset.rules {
            let identity = item.identity();
            if let Some((index, rule)) = self
                .rules
                .iter()
                .enumerate()
                .find(|(_, rule)| rule_identity(rule) == identity)
            {
                if item.conflicts(rule) {
                    conflicts.push(index);
                }
                skipped += 1;
                continue;
            }
            if added.iter().any(|rule| rule_identity(rule) == identity) {
                skipped += 1;
                continue;
            }
            added.push(RoutingRule {
                id: crate::node::new_id(),
                kind: item.kind,
                pattern: item.pattern.to_owned(),
                action: item.action,
                enabled: true,
                conditions: RuleConditions::default(),
                fixed_node_id: None,
            });
        }
        let count = added.len();
        let position = if matches!(preset.id, "cn-direct" | "cn-domains") {
            self.rules
                .iter()
                .rposition(|rule| {
                    rule.action == RuleAction::Proxy
                        && RULE_PRESETS.iter().flat_map(|p| p.rules).any(|item| {
                            item.action == RuleAction::Proxy
                                && item.kind == rule.kind
                                && item.pattern == rule.pattern
                        })
                })
                .map_or(0, |index| index + 1)
        } else {
            0
        };
        self.rules.splice(position..position, added);
        PresetInsertion {
            added: position..position + count,
            skipped,
            conflicts,
        }
    }

    pub fn export_rules_json(&self) -> Result<String, String> {
        if self.rules.iter().any(|rule| rule.fixed_node_id.is_some()) {
            return Err("含指定节点的规则不能导出，请先解除固定出口".to_owned());
        }
        if self.rules.len() > MAX_IMPORT_RULES {
            return Err(format!(
                "无法导出 {} 条规则：规则文件最多 {MAX_IMPORT_RULES} 条，请先减少规则数量",
                self.rules.len()
            ));
        }
        let file = RuleExportFile {
            format: RULE_EXPORT_FORMAT.to_owned(),
            version: RULE_EXPORT_VERSION,
            rules: self.rules.iter().map(RuleExportRule::from_rule).collect(),
        };
        let json =
            serde_json::to_string_pretty(&file).map_err(|_| "规则导出生成失败".to_owned())?;
        if json.len() > MAX_RULE_FILE_BYTES {
            return Err("无法导出：规则文件超过 1 MiB，请先减少规则内容".into());
        }
        Ok(json)
    }

    pub fn preview_rule_import(&self, source: &str) -> Result<RuleImportPreview, String> {
        if source.len() > MAX_RULE_FILE_BYTES {
            return Err("规则文件超过 1 MiB 上限".into());
        }
        let trimmed = source.trim();
        if trimmed.is_empty() {
            return Err("规则内容为空".to_owned());
        }
        let value: serde_json::Value = serde_json::from_str(source).map_err(|error| {
            let reason = if error.is_eof() {
                "JSON 不完整，请补全内容"
            } else {
                "JSON 格式有误，请检查引号和分隔符"
            };
            format!(
                "{reason}（第 {} 行，第 {} 列）",
                error.line(),
                error.column().max(1)
            )
        })?;
        let rules = match &value {
            serde_json::Value::Array(items) => items.as_slice(),
            serde_json::Value::Object(map) => {
                match map.get("format").and_then(serde_json::Value::as_str) {
                    Some(RULE_EXPORT_FORMAT) => {}
                    Some(other) => return Err(format!("不是分流规则文件：format={other}")),
                    None => return Err("规则文件缺少 format 字段".to_owned()),
                }
                match map.get("version").and_then(serde_json::Value::as_u64) {
                    Some(version) if version == u64::from(RULE_EXPORT_VERSION) => {}
                    Some(version) => return Err(format!("不支持的规则文件版本：{version}")),
                    None => return Err("规则文件缺少 version 字段".to_owned()),
                }
                map.get("rules")
                    .and_then(serde_json::Value::as_array)
                    .ok_or_else(|| "规则文件缺少 rules 列表".to_owned())?
                    .as_slice()
            }
            _ => return Err("规则文件需为 JSON 对象或规则数组".to_owned()),
        };
        if rules.len() > MAX_IMPORT_RULES {
            return Err(format!("规则文件最多 {MAX_IMPORT_RULES} 条"));
        }
        let mut preview = RuleImportPreview::default();
        let mut existing: HashMap<RuleIdentity, usize> = HashMap::new();
        for (index, rule) in self.rules.iter().enumerate() {
            existing.entry(rule_identity(rule)).or_insert(index);
        }
        let mut seen: HashSet<RuleIdentity> = HashSet::new();
        for (offset, entry) in rules.iter().enumerate() {
            let position = offset + 1;
            let item = match serde_json::from_value::<RuleExportRule>(entry.clone()) {
                Err(error) => {
                    let kind = entry
                        .get("kind")
                        .and_then(|value| serde_json::from_value::<RuleKind>(value.clone()).ok());
                    let action = entry
                        .get("action")
                        .and_then(|value| serde_json::from_value::<RuleAction>(value.clone()).ok());
                    let pattern = entry
                        .get("pattern")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    let enabled = entry
                        .get("enabled")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true);
                    RuleImportItem {
                        position,
                        kind,
                        pattern,
                        action,
                        enabled,
                        status: RuleImportStatus::Invalid(format!("字段不可用：{error}")),
                        detail: String::new(),
                        conditions: RuleConditions::default(),
                    }
                }
                Ok(rule) => {
                    let candidate = rule.to_rule(String::new(), rule.pattern.trim().to_owned());
                    let kind = candidate.kind;
                    let pattern = candidate.pattern.clone();
                    let action = candidate.action;
                    let enabled = candidate.enabled;
                    let conditions = candidate.conditions.clone();
                    let resolved = candidate.resolved_conditions();
                    if let Err(reason) = validate_resolved_rule(&resolved) {
                        RuleImportItem {
                            position,
                            kind: Some(kind),
                            pattern,
                            action: Some(action),
                            enabled,
                            status: RuleImportStatus::Invalid(reason.clone()),
                            detail: reason,
                            conditions,
                        }
                    } else {
                        let identity = RuleIdentity::from_conditions(&resolved);
                        if seen.contains(&identity) {
                            RuleImportItem {
                                position,
                                kind: Some(kind),
                                pattern,
                                action: Some(action),
                                enabled,
                                status: RuleImportStatus::Duplicate,
                                detail: "文件内重复，仅采用第一条".to_owned(),
                                conditions,
                            }
                        } else {
                            seen.insert(identity.clone());
                            match existing
                                .get(&identity)
                                .and_then(|index| self.rules.get(*index))
                            {
                                Some(existing) if existing.fixed_node_id.is_some() => {
                                    let reason =
                                        "冲突：现有规则已绑定固定节点，导入跳过".to_owned();
                                    RuleImportItem {
                                        position,
                                        kind: Some(kind),
                                        pattern,
                                        action: Some(action),
                                        enabled,
                                        status: RuleImportStatus::Invalid(reason.clone()),
                                        detail: reason,
                                        conditions,
                                    }
                                }
                                Some(existing)
                                    if existing.action == action
                                        && existing.enabled == enabled
                                        && existing.kind == kind
                                        && existing.pattern == pattern
                                        && existing.conditions == conditions =>
                                {
                                    RuleImportItem {
                                        position,
                                        kind: Some(kind),
                                        pattern,
                                        action: Some(action),
                                        enabled,
                                        status: RuleImportStatus::Duplicate,
                                        detail: "与现有规则完全相同".to_owned(),
                                        conditions,
                                    }
                                }
                                Some(existing) => {
                                    let matcher_changed = existing.kind != kind
                                        || existing.pattern != pattern
                                        || existing.conditions != conditions;
                                    RuleImportItem {
                                        position,
                                        kind: Some(kind),
                                        pattern,
                                        action: Some(action),
                                        enabled,
                                        status: RuleImportStatus::Update,
                                        detail: rule_change_detail(
                                            existing.action,
                                            action,
                                            existing.enabled,
                                            enabled,
                                            matcher_changed,
                                        ),
                                        conditions,
                                    }
                                }
                                None => RuleImportItem {
                                    position,
                                    kind: Some(kind),
                                    pattern,
                                    action: Some(action),
                                    enabled,
                                    status: RuleImportStatus::Add,
                                    detail: "追加到草稿末尾".to_owned(),
                                    conditions,
                                },
                            }
                        }
                    }
                }
            };
            preview.items.push(item);
        }
        Ok(preview)
    }
}

fn rule_change_detail(
    previous_action: RuleAction,
    action: RuleAction,
    previous_enabled: bool,
    enabled: bool,
    matcher_changed: bool,
) -> String {
    let mut parts = Vec::new();
    if previous_action != action {
        parts.push(format!(
            "动作 {} → {}",
            previous_action.label(),
            action.label()
        ));
    }
    if previous_enabled != enabled {
        parts.push(format!(
            "启用 {} → {}",
            if previous_enabled { "开" } else { "关" },
            if enabled { "开" } else { "关" }
        ));
    }
    if matcher_changed {
        parts.push("更新匹配条件".to_owned());
    }
    if parts.is_empty() {
        "更新现有规则".to_owned()
    } else {
        parts.join("；")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum QueryStrategy {
    #[default]
    UseIp,
    UseIpv4,
    UseIpv6,
}

impl QueryStrategy {
    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::UseIp => "UseIP",
            Self::UseIpv4 => "UseIPv4",
            Self::UseIpv6 => "UseIPv6",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::UseIp => "默认",
            Self::UseIpv4 => "仅 IPv4",
            Self::UseIpv6 => "仅 IPv6",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::UseIp => "UseIP：双栈查询，IPv4 优先",
            Self::UseIpv4 => "UseIPv4：只查 A 记录",
            Self::UseIpv6 => "UseIPv6：只查 AAAA 记录",
        }
    }

    pub fn from_config_str(value: &str) -> Option<Self> {
        match value {
            "UseIP" => Some(Self::UseIp),
            "UseIPv4" => Some(Self::UseIpv4),
            "UseIPv6" => Some(Self::UseIpv6),
            _ => None,
        }
    }

    pub fn allows_ipv4(self) -> bool {
        !matches!(self, Self::UseIpv6)
    }

    pub fn allows_ipv6(self) -> bool {
        !matches!(self, Self::UseIpv4)
    }

    pub fn unexpected_families(self, addresses: &[std::net::IpAddr]) -> Vec<AddressFamily> {
        let mut families = Vec::new();
        if !self.allows_ipv4() && addresses.iter().any(std::net::IpAddr::is_ipv4) {
            families.push(AddressFamily::Ipv4);
        }
        if !self.allows_ipv6() && addresses.iter().any(std::net::IpAddr::is_ipv6) {
            families.push(AddressFamily::Ipv6);
        }
        families
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressFamily {
    Ipv4,
    Ipv6,
}

impl AddressFamily {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ipv4 => "IPv4",
            Self::Ipv6 => "IPv6",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AddressMix {
    pub ipv4: usize,
    pub ipv6: usize,
}

impl AddressMix {
    pub fn from_addresses(addresses: &[std::net::IpAddr]) -> Self {
        let mut mix = Self::default();
        for address in addresses {
            match address {
                std::net::IpAddr::V4(_) => mix.ipv4 += 1,
                std::net::IpAddr::V6(_) => mix.ipv6 += 1,
            }
        }
        mix
    }

    pub fn total(self) -> usize {
        self.ipv4 + self.ipv6
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsTransport {
    Udp,
    Tcp,
    Https,
}

impl DnsTransport {
    pub fn label(self) -> &'static str {
        match self {
            Self::Udp => "UDP",
            Self::Tcp => "TCP",
            Self::Https => "DoH",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsEndpoint {
    pub transport: DnsTransport,
    pub host: String,
    pub port: Option<u16>,
}

impl DnsEndpoint {
    pub fn parse(address: &str) -> Result<Self, String> {
        parse_dns_endpoint(address).map(|(endpoint, _)| endpoint)
    }

    pub fn host_family(&self) -> Option<AddressFamily> {
        if self.host.parse::<std::net::Ipv4Addr>().is_ok() {
            Some(AddressFamily::Ipv4)
        } else if self.host.parse::<std::net::Ipv6Addr>().is_ok() {
            Some(AddressFamily::Ipv6)
        } else {
            None
        }
    }

    pub fn summary(&self) -> String {
        match self.host_family() {
            Some(family) => format!("{} · {}", self.transport.label(), family.label()),
            None => format!("{} · 域名", self.transport.label()),
        }
    }
}

fn parse_dns_endpoint(address: &str) -> Result<(DnsEndpoint, String), String> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return Err("地址不能为空".to_owned());
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(format!("地址不能包含空白或控制字符：{trimmed}"));
    }
    let (transport, rest) = match trimmed.split_once("://") {
        Some((scheme, rest)) => {
            let transport = match scheme.to_ascii_lowercase().as_str() {
                "udp" => DnsTransport::Udp,
                "tcp" => DnsTransport::Tcp,
                "https" => DnsTransport::Https,
                _ => {
                    return Err(format!(
                        "不支持的前缀 {scheme}://；可用 udp://、tcp://、https://"
                    ));
                }
            };
            (transport, rest)
        }
        None => (DnsTransport::Udp, trimmed),
    };
    if rest.contains("://") {
        return Err(format!("地址格式不可用：{trimmed}"));
    }
    let (authority, suffix) = if transport == DnsTransport::Https {
        let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..cut];
        let suffix = &rest[cut..];
        if suffix.contains('#') {
            return Err(format!("DoH 地址不应包含片段：{trimmed}"));
        }
        (authority, suffix)
    } else {
        if rest.contains('/') || rest.contains('?') || rest.contains('#') {
            return Err(format!("{} 地址不应包含路径：{trimmed}", transport.label()));
        }
        (rest, "")
    };
    if authority.is_empty() {
        return Err(format!("地址缺少主机：{trimmed}"));
    }
    if authority.contains('@') {
        return Err(format!("地址不应包含用户信息：{trimmed}"));
    }
    let (host, port) = split_host_port(authority, trimmed)?;
    if host.is_empty() {
        return Err(format!("地址缺少主机：{trimmed}"));
    }
    validate_dns_host(host, trimmed)?;
    let default_port = if transport == DnsTransport::Https {
        443
    } else {
        53
    };
    let effective_port = port.unwrap_or(default_port);
    let host_key = match host.parse::<std::net::Ipv6Addr>() {
        Ok(address) => format!("[{address}]"),
        Err(_) => host.to_ascii_lowercase(),
    };
    let scheme = match transport {
        DnsTransport::Udp => "udp",
        DnsTransport::Tcp => "tcp",
        DnsTransport::Https => "https",
    };
    let canonical = format!("{scheme}://{host_key}:{effective_port}{suffix}");
    Ok((
        DnsEndpoint {
            transport,
            host: host.to_owned(),
            port,
        },
        canonical,
    ))
}

fn validate_dns_host(host: &str, original: &str) -> Result<(), String> {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return Ok(());
    }
    if host.chars().all(|ch| ch.is_ascii_digit() || ch == '.') {
        return Err(format!("主机不是合法的 IPv4 地址：{original}"));
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Err(format!("DNS 服务器不能使用 localhost：{original}"));
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() || host.len() > 253 {
        return Err(format!("主机名不可用：{original}"));
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(format!("主机名标签不可用：{original}"));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(format!("主机名标签不能以连字符开头或结尾：{original}"));
        }
        if !label
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            return Err(format!(
                "主机名只支持 IPv4、ASCII 域名或方括号 IPv6：{original}"
            ));
        }
    }
    Ok(())
}

pub fn parse_dns_address(address: &str) -> Result<DnsEndpoint, String> {
    DnsEndpoint::parse(address)
}

pub(crate) fn split_host_port<'a>(
    authority: &'a str,
    original: &str,
) -> Result<(&'a str, Option<u16>), String> {
    if let Some(after) = authority.strip_prefix('[') {
        let Some(end) = after.find(']') else {
            return Err(format!("IPv6 地址缺少右括号：{original}"));
        };
        let host = &after[..end];
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(format!("方括号内不是 IPv6 地址：{original}"));
        }
        let rest = &after[end + 1..];
        let port = if rest.is_empty() {
            None
        } else if let Some(port_text) = rest.strip_prefix(':') {
            Some(parse_port(port_text, original)?)
        } else {
            return Err(format!("IPv6 地址右括号后只能是端口：{original}"));
        };
        return Ok((host, port));
    }
    if authority.contains('[') || authority.contains(']') {
        return Err(format!("方括号位置不可用：{original}"));
    }
    let mut parts = authority.split(':');
    let host = parts.next().unwrap_or_default();
    let port_text = parts.next();
    if parts.next().is_some() {
        return Err(format!(
            "IPv6 地址需用方括号括起，例如 [2001:db8::1]:53：{original}"
        ));
    }
    let port = match port_text {
        Some(text) => Some(parse_port(text, original)?),
        None => None,
    };
    Ok((host, port))
}

fn parse_port(text: &str, original: &str) -> Result<u16, String> {
    if text.is_empty() {
        return Err(format!("端口不能为空：{original}"));
    }
    if !text.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(format!("端口格式不可用：{original}"));
    }
    let port: u16 = text
        .parse()
        .map_err(|_| format!("端口需在 1–65535 之间：{original}"))?;
    if port == 0 {
        return Err(format!("端口需在 1–65535 之间：{original}"));
    }
    Ok(port)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsPlanReason {
    DomainMatch,
    Fallback,
    SoleServer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsServerPlan {
    pub index: usize,
    pub address: String,
    pub endpoint: Option<DnsEndpoint>,
    pub skip_fallback: bool,
    pub reason: DnsPlanReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsResolutionPlan {
    pub system: bool,
    pub strategy: QueryStrategy,
    pub servers: Vec<DnsServerPlan>,
    pub unknown_filters: bool,
}

pub fn dns_domain_filter_matches(pattern: &str, domain: &str) -> Option<bool> {
    let pattern = pattern.trim();
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if pattern.is_empty() || domain.is_empty() {
        return Some(false);
    }
    let lower = pattern.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("full:") {
        return Some(domain == rest);
    }
    if let Some(rest) = lower.strip_prefix("domain:") {
        return Some(domain == rest || domain.ends_with(&format!(".{rest}")));
    }
    if let Some(rest) = lower.strip_prefix("keyword:") {
        return Some(domain.contains(rest));
    }
    if lower.starts_with("regexp:") || lower.starts_with("geosite:") {
        return None;
    }
    Some(domain.contains(&lower))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsServer {
    pub address: String,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub skip_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsHost {
    pub domain: String,
    #[serde(default)]
    pub ips: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsPrefs {
    pub servers: Vec<DnsServer>,
    pub query_strategy: QueryStrategy,
    pub hosts: Vec<DnsHost>,
    #[serde(default, alias = "disableCache")]
    pub disable_cache: bool,
}

impl Default for DnsPrefs {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            query_strategy: QueryStrategy::UseIp,
            hosts: Vec::new(),
            disable_cache: false,
        }
    }
}

impl DnsPrefs {
    pub fn is_empty(&self) -> bool {
        self.servers.is_empty() && self.hosts.is_empty()
    }

    pub fn add_server(
        &mut self,
        address: impl Into<String>,
        domains: Vec<String>,
        skip_fallback: bool,
    ) -> Result<(), String> {
        let address = address.into().trim().to_owned();
        let key = dns_address_key(&address)?;
        let domains = normalize_domains(domains);
        validate_domains(&domains)?;
        if self
            .servers
            .iter()
            .any(|server| dns_address_key(&server.address).ok().as_deref() == Some(key.as_str()))
        {
            return Err(format!("DNS 服务器已存在：{address}"));
        }
        self.servers.push(DnsServer {
            address,
            domains,
            skip_fallback,
        });
        Ok(())
    }

    pub fn remove_server(&mut self, index: usize) -> bool {
        if index >= self.servers.len() {
            return false;
        }
        self.servers.remove(index);
        true
    }

    pub fn replace_server(
        &mut self,
        index: usize,
        address: impl Into<String>,
        domains: Vec<String>,
        skip_fallback: bool,
    ) -> Result<(), String> {
        let address = address.into().trim().to_owned();
        let key = dns_address_key(&address)?;
        let domains = normalize_domains(domains);
        validate_domains(&domains)?;
        if self.servers.iter().enumerate().any(|(other, server)| {
            other != index && dns_address_key(&server.address).ok().as_deref() == Some(key.as_str())
        }) {
            return Err(format!("DNS 服务器已存在：{address}"));
        }
        let slot = self
            .servers
            .get_mut(index)
            .ok_or_else(|| "服务器已不存在，请刷新后重试".to_owned())?;
        *slot = DnsServer {
            address,
            domains,
            skip_fallback,
        };
        Ok(())
    }

    pub fn move_server(&mut self, index: usize, delta: i32) -> bool {
        if index >= self.servers.len() {
            return false;
        }
        let Some(target) = swap_adjacent(self.servers.len(), index, delta) else {
            return false;
        };
        self.servers.swap(index, target);
        true
    }

    pub fn add_host(&mut self, domain: impl Into<String>, ips: Vec<String>) -> Result<(), String> {
        let (domain, ips) = normalize_host(domain.into(), ips)?;
        let key = host_domain_key(&domain);
        if self
            .hosts
            .iter()
            .any(|host| host_domain_key(&host.domain) == key)
        {
            return Err(format!("hosts 域名已存在：{domain}"));
        }
        self.hosts.push(DnsHost { domain, ips });
        Ok(())
    }

    pub fn replace_host(
        &mut self,
        index: usize,
        domain: impl Into<String>,
        ips: Vec<String>,
    ) -> Result<(), String> {
        let (domain, ips) = normalize_host(domain.into(), ips)?;
        let key = host_domain_key(&domain);
        if self
            .hosts
            .iter()
            .enumerate()
            .any(|(other, host)| other != index && host_domain_key(&host.domain) == key)
        {
            return Err(format!("hosts 域名已存在：{domain}"));
        }
        let slot = self
            .hosts
            .get_mut(index)
            .ok_or_else(|| "hosts 条目已不存在，请刷新后重试".to_owned())?;
        *slot = DnsHost { domain, ips };
        Ok(())
    }

    pub fn remove_host(&mut self, index: usize) -> bool {
        if index >= self.hosts.len() {
            return false;
        }
        self.hosts.remove(index);
        true
    }

    pub fn move_host(&mut self, index: usize, delta: i32) -> bool {
        if index >= self.hosts.len() {
            return false;
        }
        let Some(target) = swap_adjacent(self.hosts.len(), index, delta) else {
            return false;
        };
        self.hosts.swap(index, target);
        true
    }

    pub fn validate(&self) -> Result<(), String> {
        for (index, server) in self.servers.iter().enumerate() {
            validate_dns_address(&server.address)
                .map_err(|reason| format!("DNS 服务器第 {} 行：{reason}", index + 1))?;
            validate_domains(&server.domains)
                .map_err(|reason| format!("DNS 服务器第 {} 行：{reason}", index + 1))?;
            let key = dns_address_key(&server.address)?;
            if self
                .servers
                .iter()
                .take(index)
                .any(|other| dns_address_key(&other.address).ok().as_deref() == Some(key.as_str()))
            {
                return Err(format!("DNS 服务器第 {} 行：地址与前面重复", index + 1));
            }
        }
        for (index, host) in self.hosts.iter().enumerate() {
            normalize_host(host.domain.clone(), host.ips.clone())
                .map_err(|reason| format!("hosts 第 {} 行：{reason}", index + 1))?;
            let key = host_domain_key(&host.domain);
            if self
                .hosts
                .iter()
                .take(index)
                .any(|other| host_domain_key(&other.domain) == key)
            {
                return Err(format!("hosts 第 {} 行：域名与前面重复", index + 1));
            }
        }
        Ok(())
    }

    pub fn plan_for(&self, domain: &str) -> DnsResolutionPlan {
        if self.servers.is_empty() {
            return DnsResolutionPlan {
                system: true,
                strategy: self.query_strategy,
                servers: Vec::new(),
                unknown_filters: false,
            };
        }
        let mut matched = Vec::with_capacity(self.servers.len());
        let mut unknown_filters = false;
        for server in &self.servers {
            let mut server_matched = false;
            for entry in &server.domains {
                for pattern in split_pattern_list(entry) {
                    match dns_domain_filter_matches(&pattern, domain) {
                        Some(true) => server_matched = true,
                        Some(false) => {}
                        None => unknown_filters = true,
                    }
                }
            }
            matched.push(server_matched);
        }
        let mut included = vec![false; self.servers.len()];
        let mut plan = Vec::new();
        for (index, server) in self.servers.iter().enumerate() {
            if matched[index] {
                included[index] = true;
                plan.push(dns_server_plan(index, server, DnsPlanReason::DomainMatch));
            }
        }
        for (index, server) in self.servers.iter().enumerate() {
            if !included[index] && !server.skip_fallback {
                included[index] = true;
                plan.push(dns_server_plan(index, server, DnsPlanReason::Fallback));
            }
        }
        if plan.is_empty() {
            let server = &self.servers[0];
            plan.push(dns_server_plan(0, server, DnsPlanReason::SoleServer));
        }
        DnsResolutionPlan {
            system: false,
            strategy: self.query_strategy,
            servers: plan,
            unknown_filters,
        }
    }
}

fn dns_server_plan(index: usize, server: &DnsServer, reason: DnsPlanReason) -> DnsServerPlan {
    DnsServerPlan {
        index,
        address: server.address.clone(),
        endpoint: DnsEndpoint::parse(&server.address).ok(),
        skip_fallback: server.skip_fallback,
        reason,
    }
}

fn validate_domains(domains: &[String]) -> Result<(), String> {
    for entry in domains {
        let parts = split_pattern_list(entry);
        if parts.is_empty() {
            validate_domain_filter(entry)?;
        }
        for domain in parts {
            validate_domain_filter(&domain)?;
        }
    }
    Ok(())
}

fn validate_domain_filter(domain: &str) -> Result<(), String> {
    let domain = domain.trim();
    if domain.is_empty() {
        return Err("专用于域名不能为空".to_owned());
    }
    if domain
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(format!("专用于域名不能包含空格或控制字符：{domain}"));
    }
    let lower = domain.to_ascii_lowercase();
    for prefix in ["full:", "domain:", "keyword:", "regexp:"] {
        if lower.starts_with(prefix) {
            let rest = &domain[prefix.len()..];
            if rest.trim().is_empty() {
                return Err(format!("{prefix} 后缺少域名"));
            }
            return Ok(());
        }
    }
    if lower.starts_with("geosite:") {
        let rest = &domain["geosite:".len()..];
        if rest.trim().is_empty() {
            return Err("geosite: 后缺少分类名".to_owned());
        }
        if rest.contains('@') {
            return Err("geosite: 不支持 @attr 属性匹配".to_owned());
        }
    }
    Ok(())
}

fn dns_address_key(address: &str) -> Result<String, String> {
    parse_dns_endpoint(address).map(|(_, key)| key)
}

fn validate_dns_address(address: &str) -> Result<(), String> {
    DnsEndpoint::parse(address).map(|_| ())
}

fn host_domain_key(domain: &str) -> String {
    domain.trim().to_ascii_lowercase()
}

fn domain_filter_key(domain: &str) -> String {
    let trimmed = domain.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("regexp:") {
        format!("regexp:{}", &trimmed["regexp:".len()..])
    } else {
        lower
    }
}

fn validate_plain_host_pattern(host: &str) -> Result<(), String> {
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() || host.len() > 253 {
        return Err("hosts 域名不可用".to_owned());
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err("hosts 域名标签不可用".to_owned());
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err("hosts 域名标签不能以连字符开头或结尾".to_owned());
        }
        if !label
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            return Err("hosts 域名只支持 ASCII 主机名".to_owned());
        }
    }
    Ok(())
}

fn validate_host_domain(domain: &str) -> Result<(), String> {
    let domain = domain.trim();
    if domain.is_empty() {
        return Err("hosts 域名不能为空".to_owned());
    }
    if domain
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(format!("hosts 域名不能包含空格或控制字符：{domain}"));
    }
    let lower = domain.to_ascii_lowercase();
    for prefix in ["full:", "domain:", "geosite:"] {
        if lower.starts_with(prefix) {
            let rest = &domain[prefix.len()..];
            if rest.trim().is_empty() {
                return Err(format!("{prefix} 后缺少域名"));
            }
            if prefix == "geosite:" {
                if rest.contains('@') {
                    return Err("geosite: 不支持 @attr 属性匹配".to_owned());
                }
                if rest.chars().any(char::is_whitespace) {
                    return Err("geosite: 分类不能包含空格".to_owned());
                }
                return Ok(());
            }
            return validate_plain_host_pattern(rest);
        }
    }
    if domain.split_once(':').is_some() {
        return Err("hosts 仅支持裸域名、full:、domain: 或 geosite:".to_owned());
    }
    validate_plain_host_pattern(domain)
}

fn normalize_host(domain: String, ips: Vec<String>) -> Result<(String, Vec<String>), String> {
    let domain = domain.trim().to_owned();
    validate_host_domain(&domain)?;
    if ips.is_empty() {
        return Err("hosts 至少需要一个 IP 地址".to_owned());
    }
    let mut normalized = Vec::new();
    for ip in ips {
        let trimmed = ip.trim();
        if trimmed.is_empty() {
            return Err("hosts 的 IP 地址不能为空".to_owned());
        }
        let address: std::net::IpAddr = trimmed
            .parse()
            .map_err(|_| format!("hosts 值需为 IP 地址：{trimmed}"))?;
        let text = address.to_string();
        if !normalized.contains(&text) {
            normalized.push(text);
        }
    }
    Ok((domain, normalized))
}

fn swap_adjacent(len: usize, index: usize, delta: i32) -> Option<usize> {
    if delta != -1 && delta != 1 {
        return None;
    }
    let target = index as i32 + delta;
    if target < 0 || target >= len as i32 {
        return None;
    }
    Some(target as usize)
}

fn current_is_expression(current: &str) -> bool {
    let trimmed = current.trim_start().to_ascii_lowercase();
    trimmed.starts_with("regexp:") || trimmed.starts_with("keyword:")
}

pub fn split_pattern_list(input: &str) -> Vec<String> {
    split_patterns(input, true)
}

fn split_patterns(input: &str, commas: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    let mut escaped = false;
    let flush = |current: &mut String, out: &mut Vec<String>, depth: &mut i32| {
        let trimmed = current.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_owned());
        }
        current.clear();
        *depth = 0;
    };
    for ch in input.chars() {
        if ch == '\n' || ch == '\r' {
            escaped = false;
            flush(&mut current, &mut out, &mut depth);
            continue;
        }
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            current.push(ch);
            escaped = true;
            continue;
        }
        match ch {
            '(' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' => {
                depth = (depth - 1).max(0);
                current.push(ch);
            }
            ',' | '，' if commas && depth == 0 && !current_is_expression(&current) => {
                flush(&mut current, &mut out, &mut depth);
            }
            ';' | '；' if depth == 0 => {
                flush(&mut current, &mut out, &mut depth);
            }
            _ => current.push(ch),
        }
    }
    flush(&mut current, &mut out, &mut depth);
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DomainMatch {
    Suffix,
    Exact,
    Keyword,
    Regex,
    Category,
    Raw,
}

impl DomainMatch {
    pub const ALL: [Self; 6] = [
        Self::Suffix,
        Self::Exact,
        Self::Keyword,
        Self::Regex,
        Self::Category,
        Self::Raw,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Suffix => "域名及子域名",
            Self::Exact => "精确域名",
            Self::Keyword => "包含关键词",
            Self::Regex => "正则表达式",
            Self::Category => "域名分类",
            Self::Raw => "原始表达式",
        }
    }

    pub fn expression(self, input: &str) -> String {
        let prefix = match self {
            Self::Suffix => "domain:",
            Self::Exact => "full:",
            Self::Keyword => "keyword:",
            Self::Regex => "regexp:",
            Self::Category => "geosite:",
            Self::Raw => return input.to_owned(),
        };
        let input = input.trim();
        if input.is_empty() {
            return String::new();
        }
        let prefixed = |value: &str| {
            if matches!(domain_pattern_kind(value), DomainPatternKind::Bare(_)) {
                format!("{prefix}{value}")
            } else {
                value.to_owned()
            }
        };
        let values = split_patterns(input, !matches!(self, Self::Keyword | Self::Regex));
        values
            .iter()
            .map(|s| prefixed(s))
            .collect::<Vec<_>>()
            .join(";")
    }

    pub fn switch_input(self, next: Self, input: &str) -> Result<String, &'static str> {
        if self == next || input.trim().is_empty() {
            return Ok(input.to_owned());
        }
        let current = self.expression(input);
        if next == Self::Raw {
            return Ok(current);
        }
        let plain = split_pattern_list(&current)
            .into_iter()
            .map(|v| match domain_pattern_kind(&v) {
                DomainPatternKind::Full(s)
                | DomainPatternKind::Domain(s)
                | DomainPatternKind::Keyword(s)
                | DomainPatternKind::Regexp(s)
                | DomainPatternKind::GeoSite(s)
                | DomainPatternKind::Bare(s) => s.to_owned(),
            })
            .collect::<Vec<_>>();
        let input = plain.join("; ");
        if plain
            .iter()
            .any(|v| v.is_empty() || !matches!(domain_pattern_kind(v), DomainPatternKind::Bare(_)))
            || plain.len() != split_pattern_list(&next.expression(&input)).len()
        {
            return Err("切换方式会改变原表达式的分组，请先修改匹配内容。");
        }
        Ok(input)
    }
}

pub fn parse_domain_list(input: &str) -> Vec<String> {
    split_pattern_list(input)
}

fn normalize_inbound_tag(tag: &str) -> String {
    let trimmed = tag.trim();
    let lower = trimmed.to_ascii_lowercase();
    if crate::contract::LOCAL_INBOUND_TAGS.contains(&lower.as_str()) {
        lower
    } else {
        trimmed.to_owned()
    }
}

fn is_known_inbound_tag(tag: &str) -> bool {
    crate::contract::LOCAL_INBOUND_TAGS
        .iter()
        .any(|known| tag.trim().eq_ignore_ascii_case(known))
}

fn trim_conditions(mut conditions: RuleConditions) -> RuleConditions {
    for list in [
        &mut conditions.domains,
        &mut conditions.ips,
        &mut conditions.ports,
        &mut conditions.source_ports,
        &mut conditions.inbound_tags,
    ] {
        for item in list.iter_mut() {
            *item = item.trim().to_owned();
        }
    }
    for tag in &mut conditions.inbound_tags {
        *tag = normalize_inbound_tag(tag);
    }
    conditions
}

fn take_primary_legacy(conditions: &mut RuleConditions) -> (RuleKind, String) {
    if !conditions.domains.is_empty() {
        return (RuleKind::Domain, conditions.domains.remove(0));
    }
    if !conditions.ips.is_empty() {
        return (RuleKind::Ip, conditions.ips.remove(0));
    }
    if !conditions.ports.is_empty() {
        return (RuleKind::Port, conditions.ports.remove(0));
    }
    (RuleKind::Domain, String::new())
}

impl RoutingRule {
    pub fn resolved_conditions(&self) -> RuleConditions {
        let mut out = self.conditions.clone();
        let legacy = self.pattern.trim();
        if !legacy.is_empty() {
            match self.kind {
                RuleKind::Domain => {
                    let mut items = split_pattern_list(legacy);
                    items.extend(out.domains);
                    out.domains = items;
                }
                RuleKind::Ip => {
                    let mut items = split_pattern_list(legacy);
                    items.extend(out.ips);
                    out.ips = items;
                }
                RuleKind::Port => {
                    out.ports.insert(0, legacy.to_owned());
                }
            }
        }
        trim_conditions(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RuleIdentity {
    domains: Vec<String>,
    ips: Vec<String>,
    ports: String,
    source_ports: String,
    network: RuleNetwork,
    inbound_tags: Vec<String>,
    protocol: Option<RuleProtocol>,
}

impl RuleIdentity {
    fn from_conditions(resolved: &RuleConditions) -> Self {
        let mut domains: Vec<String> = resolved
            .domains
            .iter()
            .map(|entry| normalize_pattern_entry(RuleKind::Domain, entry))
            .collect();
        domains.sort();
        domains.dedup();
        let mut ips: Vec<String> = resolved
            .ips
            .iter()
            .map(|entry| normalize_pattern_entry(RuleKind::Ip, entry))
            .collect();
        ips.sort();
        ips.dedup();
        let ports = canonical_port_key(&resolved.ports).unwrap_or_else(|| resolved.ports.join(","));
        let source_ports = canonical_port_key(&resolved.source_ports)
            .unwrap_or_else(|| resolved.source_ports.join(","));
        let mut inbound_tags = Vec::with_capacity(resolved.inbound_tags.len());
        for tag in &resolved.inbound_tags {
            inbound_tags.push(normalize_inbound_tag(tag));
        }
        inbound_tags.sort();
        inbound_tags.dedup();
        Self {
            domains,
            ips,
            ports,
            source_ports,
            network: resolved.network,
            inbound_tags,
            protocol: resolved.protocol,
        }
    }
}

fn normalize_pattern_entry(kind: RuleKind, entry: &str) -> String {
    let trimmed = entry.trim();
    match kind {
        RuleKind::Domain => {
            let lower = trimmed.to_ascii_lowercase();
            for prefix in ["full:", "domain:", "keyword:", "regexp:", "geosite:"] {
                if lower.starts_with(prefix) {
                    let rest = &trimmed[prefix.len()..];
                    if prefix == "regexp:" {
                        return format!("regexp:{rest}");
                    }
                    return format!("{prefix}{}", rest.to_ascii_lowercase());
                }
            }
            lower
        }
        RuleKind::Ip => {
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("geoip:") {
                return format!("geoip:{}", trimmed["geoip:".len()..].to_ascii_lowercase());
            }
            match trimmed.split_once('/') {
                Some((address, prefix)) => {
                    if let (Ok(ip), Ok(len)) = (
                        address.parse::<std::net::IpAddr>(),
                        prefix.trim().parse::<u8>(),
                    ) {
                        return format!("{ip}/{len}");
                    }
                }
                None => {
                    if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
                        return ip.to_string();
                    }
                }
            }
            trimmed.to_ascii_lowercase()
        }
        RuleKind::Port => {
            canonical_port_key(&[trimmed.to_owned()]).unwrap_or_else(|| trimmed.to_owned())
        }
    }
}

fn parse_port_number(text: &str) -> Result<u16, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(format!("{text:?} 不是端口号"));
    }
    let port: u16 = trimmed
        .parse()
        .map_err(|_| format!("{text:?} 不是端口号"))?;
    if port == 0 {
        return Err("端口需在 1–65535 之间".to_owned());
    }
    Ok(port)
}

fn parse_port_ranges(spec: &str) -> Result<Vec<(u16, u16)>, String> {
    let mut ranges = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err("列表里有空项".to_owned());
        }
        match part.split_once('-') {
            Some((start, end)) => {
                let start = parse_port_number(start)?;
                let end = parse_port_number(end)?;
                if start > end {
                    return Err(format!("区间 {part} 的起点大于终点"));
                }
                ranges.push((start, end));
            }
            None => {
                let port = parse_port_number(part)?;
                ranges.push((port, port));
            }
        }
    }
    if ranges.is_empty() {
        return Err("端口不能为空".to_owned());
    }
    Ok(ranges)
}

fn canonical_port_key(specs: &[String]) -> Option<String> {
    let mut ranges = Vec::new();
    for spec in specs {
        let mut parsed = parse_port_ranges(spec).ok()?;
        ranges.append(&mut parsed);
    }
    if ranges.is_empty() {
        return None;
    }
    ranges.sort_unstable();
    let mut merged: Vec<(u16, u16)> = Vec::new();
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut()
            && start <= last.1.saturating_add(1)
        {
            if end > last.1 {
                last.1 = end;
            }
            continue;
        }
        merged.push((start, end));
    }
    let parts: Vec<String> = merged
        .into_iter()
        .map(|(start, end)| {
            if start == end {
                start.to_string()
            } else {
                format!("{start}-{end}")
            }
        })
        .collect();
    Some(parts.join(","))
}

fn rule_identity(rule: &RoutingRule) -> RuleIdentity {
    RuleIdentity::from_conditions(&rule.resolved_conditions())
}

struct PreparedRule {
    identity: RuleIdentity,
    port_ranges: Vec<(u16, u16)>,
    source_port_ranges: Vec<(u16, u16)>,
}

impl PreparedRule {
    fn single_port(&self) -> Option<u16> {
        match self.port_ranges.as_slice() {
            [(start, end)] if start == end => Some(*start),
            _ => None,
        }
    }

    fn from_conditions(conditions: &RuleConditions) -> Self {
        let identity = RuleIdentity::from_conditions(conditions);
        let port_ranges = if identity.ports.is_empty() {
            Vec::new()
        } else {
            parse_port_ranges(&identity.ports).unwrap_or_default()
        };
        let source_port_ranges = if identity.source_ports.is_empty() {
            Vec::new()
        } else {
            parse_port_ranges(&identity.source_ports).unwrap_or_default()
        };
        Self {
            identity,
            port_ranges,
            source_port_ranges,
        }
    }
}

fn rule_covers(earlier: &PreparedRule, current: &PreparedRule) -> bool {
    let a = &earlier.identity;
    let b = &current.identity;
    domain_list_covers(&a.domains, &b.domains)
        && ip_list_covers(&a.ips, &b.ips)
        && port_ranges_cover(&earlier.port_ranges, &current.port_ranges)
        && port_ranges_cover(&earlier.source_port_ranges, &current.source_port_ranges)
        && network_covers(a.network, b.network)
        && inbound_tags_cover(&a.inbound_tags, &b.inbound_tags)
        && protocol_covers(a.protocol, b.protocol)
}

fn protocol_covers(earlier: Option<RuleProtocol>, current: Option<RuleProtocol>) -> bool {
    match earlier {
        None => true,
        Some(protocol) => current == Some(protocol),
    }
}

fn domain_list_covers(earlier: &[String], current: &[String]) -> bool {
    if earlier.is_empty() {
        return true;
    }
    if current.is_empty() {
        return false;
    }
    current
        .iter()
        .all(|cur| earlier.iter().any(|prev| domain_pattern_covers(prev, cur)))
}

enum DomainPatternKind<'a> {
    Full(&'a str),
    Domain(&'a str),
    Keyword(&'a str),
    Regexp(&'a str),
    GeoSite(&'a str),
    Bare(&'a str),
}

fn domain_pattern_kind(pattern: &str) -> DomainPatternKind<'_> {
    if let Some(rest) = pattern.strip_prefix("full:") {
        DomainPatternKind::Full(rest)
    } else if let Some(rest) = pattern.strip_prefix("domain:") {
        DomainPatternKind::Domain(rest)
    } else if let Some(rest) = pattern.strip_prefix("keyword:") {
        DomainPatternKind::Keyword(rest)
    } else if let Some(rest) = pattern.strip_prefix("regexp:") {
        DomainPatternKind::Regexp(rest)
    } else if let Some(rest) = pattern.strip_prefix("geosite:") {
        DomainPatternKind::GeoSite(rest)
    } else {
        DomainPatternKind::Bare(pattern)
    }
}

fn same_or_subdomain(candidate: &str, base: &str) -> bool {
    candidate == base
        || candidate
            .strip_suffix(base)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn domain_pattern_covers(earlier: &str, current: &str) -> bool {
    if earlier == current {
        return true;
    }
    use DomainPatternKind::{
        Bare as BarePattern, Domain as DomainPattern, Full as FullPattern,
        GeoSite as GeoSitePattern, Keyword as KeywordPattern, Regexp as RegexpPattern,
    };
    match (domain_pattern_kind(earlier), domain_pattern_kind(current)) {
        (FullPattern(a), FullPattern(b)) => a == b,
        (DomainPattern(a), FullPattern(b)) | (DomainPattern(a), DomainPattern(b)) => {
            same_or_subdomain(b, a)
        }
        (
            KeywordPattern(a),
            FullPattern(b) | DomainPattern(b) | KeywordPattern(b) | BarePattern(b),
        ) => b.contains(a),
        (
            BarePattern(a),
            FullPattern(b) | DomainPattern(b) | KeywordPattern(b) | BarePattern(b),
        ) => b.contains(a),
        (RegexpPattern(a), RegexpPattern(b)) => a == b,
        (GeoSitePattern(a), GeoSitePattern(b)) => a == b,
        _ => false,
    }
}

fn ip_list_covers(earlier: &[String], current: &[String]) -> bool {
    if earlier.is_empty() {
        return true;
    }
    if current.is_empty() {
        return false;
    }
    current
        .iter()
        .all(|cur| earlier.iter().any(|prev| ip_pattern_covers(prev, cur)))
}

enum IpNet {
    V4(u32, u8),
    V6(u128, u8),
}

fn parse_ip_net(pattern: &str) -> Option<IpNet> {
    let (address, prefix) = match pattern.split_once('/') {
        Some((address, prefix)) => (address, Some(prefix.parse::<u8>().ok()?)),
        None => (pattern, None),
    };
    match address.parse::<std::net::IpAddr>().ok()? {
        std::net::IpAddr::V4(ip) => {
            let prefix = prefix.unwrap_or(32);
            if prefix <= 32 {
                Some(IpNet::V4(u32::from(ip), prefix))
            } else {
                None
            }
        }
        std::net::IpAddr::V6(ip) => {
            let prefix = prefix.unwrap_or(128);
            if prefix <= 128 {
                Some(IpNet::V6(u128::from(ip), prefix))
            } else {
                None
            }
        }
    }
}

fn mask_v4(address: u32, prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        address & (u32::MAX << (32 - u32::from(prefix)))
    }
}

fn mask_v6(address: u128, prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        address & (u128::MAX << (128 - u32::from(prefix)))
    }
}

fn ip_pattern_covers(earlier: &str, current: &str) -> bool {
    if earlier == current {
        return true;
    }
    if earlier.starts_with("geoip:") || current.starts_with("geoip:") {
        return false;
    }
    let (Some(earlier_net), Some(current_net)) = (parse_ip_net(earlier), parse_ip_net(current))
    else {
        return false;
    };
    match (earlier_net, current_net) {
        (IpNet::V4(a, pa), IpNet::V4(b, pb)) => pa <= pb && mask_v4(a, pa) == mask_v4(b, pa),
        (IpNet::V6(a, pa), IpNet::V6(b, pb)) => pa <= pb && mask_v6(a, pa) == mask_v6(b, pa),
        _ => false,
    }
}

fn port_ranges_cover(earlier: &[(u16, u16)], current: &[(u16, u16)]) -> bool {
    if earlier.is_empty() {
        return true;
    }
    if current.is_empty() {
        return false;
    }
    current.iter().all(|&(cur_start, cur_end)| {
        earlier
            .iter()
            .any(|&(prev_start, prev_end)| prev_start <= cur_start && cur_end <= prev_end)
    })
}

fn network_covers(earlier: RuleNetwork, current: RuleNetwork) -> bool {
    match earlier {
        RuleNetwork::Any => true,
        RuleNetwork::Tcp => matches!(current, RuleNetwork::Tcp),
        RuleNetwork::Udp => matches!(current, RuleNetwork::Udp),
        RuleNetwork::TcpUdp => !matches!(current, RuleNetwork::Any),
    }
}

fn inbound_tags_cover(earlier: &[String], current: &[String]) -> bool {
    if earlier.is_empty() {
        return true;
    }
    if current.is_empty() {
        return false;
    }
    current
        .iter()
        .all(|tag| earlier.iter().any(|previous| previous == tag))
}

fn validate_inbound_tag(tag: &str) -> Result<(), String> {
    let tag = tag.trim();
    if tag.is_empty() {
        return Err("入站 tag 不能为空".to_owned());
    }
    if tag.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err(format!("入站 tag 不能包含空格或控制字符：{tag}"));
    }
    Ok(())
}

fn validate_resolved_rule(resolved: &RuleConditions) -> Result<(), String> {
    if resolved.is_empty() {
        return Err("规则至少需要一个匹配条件".to_owned());
    }
    validate_conditions(resolved)
}

fn validate_conditions(conditions: &RuleConditions) -> Result<(), String> {
    for domain in &conditions.domains {
        let domain = domain.trim();
        if domain.is_empty() {
            return Err("域名匹配内容不能为空".to_owned());
        }
        if domain
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
        {
            return Err(format!("域名匹配内容不能包含空格：{domain}"));
        }
        validate_domain_pattern(domain)?;
    }
    for ip in &conditions.ips {
        let ip = ip.trim();
        if ip.is_empty() {
            return Err("IP 匹配内容不能为空".to_owned());
        }
        if ip.chars().any(char::is_whitespace) {
            return Err(format!("IP 匹配内容不能包含空格：{ip}"));
        }
        validate_ip_pattern(ip)?;
    }
    for port in &conditions.ports {
        validate_port_spec(port).map_err(|reason| format!("端口格式不可用（{reason}）"))?;
    }
    for port in &conditions.source_ports {
        validate_port_spec(port).map_err(|reason| format!("来源端口格式不可用（{reason}）"))?;
    }
    for tag in &conditions.inbound_tags {
        validate_inbound_tag(tag)?;
    }
    if conditions.protocol.is_some()
        && matches!(conditions.network, RuleNetwork::Udp | RuleNetwork::TcpUdp)
    {
        return Err("协议条件只适用于 TCP，不能与 UDP 组合".to_owned());
    }
    Ok(())
}

fn validate_rule(rule: &RoutingRule) -> Result<(), String> {
    validate_resolved_rule(&rule.resolved_conditions())
}

fn validate_fixed_binding(action: RuleAction, id: &str) -> Result<(), String> {
    if action != RuleAction::Proxy {
        return Err("只有代理动作的规则可以指定固定节点".to_owned());
    }
    if id.is_empty() || id.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err("固定节点 ID 不能为空或包含空白".to_owned());
    }
    Ok(())
}

fn validate_pattern(kind: RuleKind, pattern: &str) -> Result<(), String> {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Err("匹配内容不能为空".to_owned());
    }
    match kind {
        RuleKind::Port => validate_port_spec(pattern)
            .map_err(|reason| format!("端口格式不可用（{reason}）；示例：{}", kind.example()))?,
        RuleKind::Domain | RuleKind::Ip => {
            let items = split_pattern_list(pattern);
            if items.is_empty() {
                return Err("匹配内容不能为空".to_owned());
            }
            for item in items {
                if item.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
                    return Err(format!("匹配内容不能包含空格：{item}"));
                }
                if kind == RuleKind::Domain {
                    validate_domain_pattern(&item)?;
                } else {
                    validate_ip_pattern(&item)?;
                }
            }
        }
    }
    Ok(())
}

fn validate_domain_pattern(pattern: &str) -> Result<(), String> {
    let lower = pattern.to_ascii_lowercase();
    for prefix in ["full:", "domain:", "keyword:", "regexp:"] {
        if lower.starts_with(prefix) {
            let rest = &pattern[prefix.len()..];
            if rest.trim().is_empty() {
                return Err(format!("{prefix} 后缺少匹配内容"));
            }
            return Ok(());
        }
    }
    if lower.starts_with("geosite:") {
        let rest = &pattern["geosite:".len()..];
        if rest.trim().is_empty() {
            return Err("geosite: 后缺少分类名".to_owned());
        }
        if rest.contains('@') {
            return Err("geosite: 不支持 @attr 属性匹配".to_owned());
        }
    }
    Ok(())
}

fn validate_ip_pattern(pattern: &str) -> Result<(), String> {
    if pattern.to_ascii_lowercase().starts_with("geoip:") {
        let tag = &pattern["geoip:".len()..];
        if tag.trim().is_empty() {
            return Err("geoip: 后缺少国家或分类代码".to_owned());
        }
        if tag.starts_with('!') {
            return Err("geoip: 不支持取反".to_owned());
        }
        if tag.contains('@') {
            return Err("geoip: 不支持 @attr 属性匹配".to_owned());
        }
        return Ok(());
    }
    let (address, prefix) = match pattern.split_once('/') {
        Some((address, prefix)) => {
            if prefix.is_empty() || prefix.contains('/') {
                return Err(format!(
                    "CIDR 前缀长度不可用；示例：{}",
                    RuleKind::Ip.example()
                ));
            }
            (address, Some(prefix))
        }
        None => (pattern, None),
    };
    match address.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(_)) => {
            if let Some(prefix) = prefix {
                if !prefix.chars().all(|ch| ch.is_ascii_digit()) {
                    return Err(format!("IPv4 前缀长度不可用：{prefix}"));
                }
                let length: u8 = prefix
                    .parse()
                    .map_err(|_| format!("IPv4 前缀长度不可用：{prefix}"))?;
                if length > 32 {
                    return Err(format!("IPv4 前缀长度需在 0–32 之间：{prefix}"));
                }
            }
        }
        Ok(std::net::IpAddr::V6(_)) => {
            if let Some(prefix) = prefix {
                if !prefix.chars().all(|ch| ch.is_ascii_digit()) {
                    return Err(format!("IPv6 前缀长度不可用：{prefix}"));
                }
                let length: u8 = prefix
                    .parse()
                    .map_err(|_| format!("IPv6 前缀长度不可用：{prefix}"))?;
                if length > 128 {
                    return Err(format!("IPv6 前缀长度需在 0–128 之间：{prefix}"));
                }
            }
        }
        Err(_) => {
            return Err(format!(
                "IP 匹配内容需为 IP、CIDR 或 geoip:<分类>；示例：{}",
                RuleKind::Ip.example()
            ));
        }
    }
    Ok(())
}

fn validate_port_spec(spec: &str) -> Result<(), String> {
    parse_port_ranges(spec).map(|_| ())
}

pub(crate) fn normalize_domains(domains: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in domains {
        for domain in split_pattern_list(&entry) {
            let key = domain_filter_key(&domain);
            if out.iter().any(|kept| domain_filter_key(kept) == key) {
                continue;
            }
            out.push(domain);
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct PresetRule {
    pub kind: RuleKind,
    pub pattern: &'static str,
    pub action: RuleAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetState {
    Absent,
    Partial,
    Complete,
    Conflict,
}

impl PresetRule {
    fn identity(&self) -> RuleIdentity {
        rule_identity(&RoutingRule {
            id: String::new(),
            kind: self.kind,
            pattern: self.pattern.to_owned(),
            action: self.action,
            enabled: true,
            conditions: RuleConditions::default(),
            fixed_node_id: None,
        })
    }

    fn conflicts(&self, rule: &RoutingRule) -> bool {
        rule.action != self.action || !rule.enabled || rule.fixed_node_id.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetInsertion {
    pub added: std::ops::Range<usize>,
    pub skipped: usize,
    pub conflicts: Vec<usize>,
}

#[derive(Debug, Clone, Copy)]
pub struct RulePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub needs_geo: bool,
    pub rules: &'static [PresetRule],
}

pub const CN_DOMAINS: RulePreset = RulePreset {
    id: "cn-domains",
    name: "国内域名直连",
    summary: "仅国内域名直连，不匹配 IP 地址",
    needs_geo: true,
    rules: &[PresetRule {
        kind: RuleKind::Domain,
        pattern: "geosite:cn",
        action: RuleAction::Direct,
    }],
};

pub const RULE_PRESETS: &[RulePreset] = &[
    RulePreset {
        id: "lan-direct",
        name: "局域网直连",
        summary: "私有地址与局域网域名不走代理",
        needs_geo: true,
        rules: &[
            PresetRule {
                kind: RuleKind::Ip,
                pattern: "geoip:private",
                action: RuleAction::Direct,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:private",
                action: RuleAction::Direct,
            },
        ],
    },
    RulePreset {
        id: "ads-block",
        name: "屏蔽广告",
        summary: "路由级拦截（连接被拒），不是 DNS 过滤",
        needs_geo: true,
        rules: &[PresetRule {
            kind: RuleKind::Domain,
            pattern: "geosite:category-ads-all",
            action: RuleAction::Block,
        }],
    },
    RulePreset {
        id: "cn-direct",
        name: "国内直连",
        summary: "国内域名与 IP 直连；IP 条只匹配 IP 字面量目标",
        needs_geo: true,
        rules: &[
            CN_DOMAINS.rules[0],
            PresetRule {
                kind: RuleKind::Ip,
                pattern: "geoip:cn",
                action: RuleAction::Direct,
            },
        ],
    },
    RulePreset {
        id: "aigc-proxy",
        name: "AIGC",
        summary: "OpenAI / Anthropic / Gemini / Perplexity / Midjourney / HuggingFace",
        needs_geo: true,
        rules: &[
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:openai",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:anthropic",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:google-gemini",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:perplexity",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:midjourney",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:huggingface",
                action: RuleAction::Proxy,
            },
        ],
    },
    RulePreset {
        id: "telegram-proxy",
        name: "Telegram",
        summary: "geosite:telegram 走代理",
        needs_geo: true,
        rules: &[PresetRule {
            kind: RuleKind::Domain,
            pattern: "geosite:telegram",
            action: RuleAction::Proxy,
        }],
    },
    RulePreset {
        id: "github-proxy",
        name: "GitHub",
        summary: "geosite:github 走代理",
        needs_geo: true,
        rules: &[PresetRule {
            kind: RuleKind::Domain,
            pattern: "geosite:github",
            action: RuleAction::Proxy,
        }],
    },
    RulePreset {
        id: "streaming-proxy",
        name: "流媒体",
        summary: "Netflix / Disney / HBO / Prime Video / YouTube",
        needs_geo: true,
        rules: &[
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:netflix",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:disney",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:hbo",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:primevideo",
                action: RuleAction::Proxy,
            },
            PresetRule {
                kind: RuleKind::Domain,
                pattern: "geosite:youtube",
                action: RuleAction::Proxy,
            },
        ],
    },
];

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_editor_preserves_explicit_and_legacy_expressions() {
        assert_eq!(DomainMatch::Raw.expression("example.test"), "example.test");
        assert_eq!(
            DomainMatch::Suffix.expression("one.test,two.test;full:three.test;geosite:cn"),
            "domain:one.test;domain:two.test;full:three.test;geosite:cn"
        );
        assert_eq!(
            DomainMatch::Exact.expression("api.example.test"),
            "full:api.example.test"
        );
        assert_eq!(
            DomainMatch::Keyword.expression("one,two;three,four"),
            "keyword:one,two;keyword:three,four"
        );
        assert_eq!(
            DomainMatch::Regex.expression(r"^(a,b){1,2}$;test,abc"),
            r"regexp:^(a,b){1,2}$;regexp:test,abc"
        );
        assert_eq!(DomainMatch::Category.expression("cn"), "geosite:cn");
        assert_eq!(
            DomainMatch::Raw
                .switch_input(DomainMatch::Exact, "domain:x.test")
                .unwrap(),
            "x.test"
        );
        assert_eq!(
            DomainMatch::Exact
                .switch_input(DomainMatch::Raw, "x.test")
                .unwrap(),
            "full:x.test"
        );
        assert!(
            DomainMatch::Keyword
                .switch_input(DomainMatch::Suffix, "a,b")
                .is_err()
        );
        for matcher in DomainMatch::ALL {
            assert!(matcher.expression("").is_empty());
        }
    }

    #[test]
    fn default_is_conservative_and_geo_free() {
        let prefs = RoutingPrefs::default();
        assert_eq!(prefs.rules.len(), 1, "默认只留一条私有地址直连");
        let rule = &prefs.rules[0];
        assert_eq!(rule.kind, RuleKind::Ip);
        assert_eq!(rule.pattern, "geoip:private");
        assert_eq!(rule.action, RuleAction::Direct);
        assert!(rule.enabled);
        assert!(
            prefs
                .active_rules()
                .all(|rule| !rule.pattern.contains("geosite:")),
            "默认规则不得依赖 geo 资产"
        );
    }

    #[test]
    fn rule_edits_keep_order_and_reject_duplicates() {
        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        let a = prefs
            .add_rule(RuleKind::Domain, "geosite:cn", RuleAction::Direct)
            .expect("add a");
        let b = prefs
            .add_rule(RuleKind::Domain, "geosite:openai", RuleAction::Proxy)
            .expect("add b");

        prefs
            .add_rule(RuleKind::Domain, " geosite:cn ", RuleAction::Proxy)
            .expect_err("重复应被拒");
        assert_eq!(prefs.rules.len(), 2);

        prefs
            .add_rule(RuleKind::Port, "443", RuleAction::Proxy)
            .expect("port add");

        assert!(prefs.move_rule(&a, 1));
        assert_eq!(prefs.rules[1].id, a, "上移/下移按 delta 换位");
        assert!(!prefs.move_rule(&b, -1), "越界不应移动");
        assert!(!prefs.move_rule(&a, 2), "只接受 ±1");

        assert!(prefs.set_rule_enabled(&a, false));
        assert!(
            prefs.active_rules().all(|rule| rule.id != a),
            "关闭的规则不进入装配"
        );
        assert!(!prefs.set_rule_enabled("missing", true));

        prefs
            .replace_rule(&b, RuleKind::Domain, "geosite:anthropic", RuleAction::Proxy)
            .expect("edit b");
        assert_eq!(prefs.rules[0].pattern, "geosite:anthropic");
        prefs
            .replace_rule(&b, RuleKind::Port, "9000-8000", RuleAction::Proxy)
            .expect_err("倒置区间应被拒");
        assert_eq!(prefs.rules[0].pattern, "geosite:anthropic", "失败不改动");

        assert!(prefs.remove_rule(&a));
        assert!(!prefs.remove_rule(&a));
    }

    #[test]
    fn swap_adjacent_rejects_out_of_bounds_and_non_unit_delta() {
        let len = 3;
        assert_eq!(swap_adjacent(len, 0, -1), None, "首项不能再前移");
        assert_eq!(swap_adjacent(len, 2, 1), None, "末项不能再后移");
        assert_eq!(swap_adjacent(len, 1, 2), None, "只接受 ±1");
        assert_eq!(swap_adjacent(len, 1, 0), None, "只接受 ±1");
        assert_eq!(swap_adjacent(len, 3, 1), None, "index 出界");
        assert_eq!(swap_adjacent(len, 1, -1), Some(0));
        assert_eq!(swap_adjacent(len, 1, 1), Some(2));
        assert_eq!(swap_adjacent(0, 0, 1), None);
    }

    #[test]
    fn port_spec_accepts_single_range_and_list() {
        for spec in ["443", "1000-2000", "80,443", "80, 1000-2000"] {
            assert_eq!(validate_port_spec(spec), Ok(()), "{spec}");
        }
        for spec in [
            "",
            "0-",
            "-1",
            "70000",
            "2000-1000",
            "80,,443",
            "a-b",
            "1-2-3",
        ] {
            assert!(validate_port_spec(spec).is_err(), "{spec} 应被拒");
        }
    }

    #[test]
    fn dns_address_shape_is_validated_before_it_reaches_the_kernel() {
        let mut dns = DnsPrefs::default();
        for bad in [
            "ftp://1.1.1.1",
            "https://",
            "udp://:53",
            "https:///dns-query",
            "not a dns",
            "udp://localhost:53",
            "udp://999.999.999.999:53",
            "udp://bad_host:53",
            "udp://1.1.1.1:0",
            "udp://1.1.1.1:+53",
            "udp://1.1.1.1:53?x=1",
            "https://dns.example/dns-query#frag",
            "udp://user@1.1.1.1:53",
            "udp://2001:db8::1:53",
            "tcp://[2001:db8::1:53",
        ] {
            assert!(dns.add_server(bad, Vec::new(), false).is_err(), "{bad}");
        }
        dns.add_server("1.1.1.1:53", Vec::new(), false)
            .expect("bare udp");
        assert!(
            dns.add_server("udp://1.1.1.1:53", Vec::new(), false)
                .is_err(),
            "规范化后同地址应判重"
        );
        for good in [
            "udp://1.1.1.2:53",
            "tcp://9.9.9.9:53",
            "https://dns.example/dns-query",
            "tcp://[2001:db8::1]:53",
        ] {
            dns.add_server(good, Vec::new(), false)
                .unwrap_or_else(|error| panic!("{good}: {error}"));
        }
        assert!(dns.validate().is_ok());
    }

    #[test]
    fn normalized_rule_dedupe_covers_case_lists_ip_and_ports() {
        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        prefs
            .add_rule(RuleKind::Domain, "geosite:cn", RuleAction::Direct)
            .expect("base domain");
        assert!(
            prefs
                .add_rule(RuleKind::Domain, "GEOSITE:CN", RuleAction::Proxy)
                .is_err(),
            "域名前缀与分类大小写规范化后判重"
        );
        prefs
            .add_rule(
                RuleKind::Domain,
                "example.com, example.org",
                RuleAction::Proxy,
            )
            .expect("multi domain");
        assert!(
            prefs
                .add_rule(
                    RuleKind::Domain,
                    "EXAMPLE.ORG; Example.com",
                    RuleAction::Direct
                )
                .is_err(),
            "多值顺序、大小写与分隔符不影响判重"
        );
        prefs
            .add_rule(RuleKind::Domain, "regexp:^Example$", RuleAction::Direct)
            .expect("regexp upper");
        prefs
            .add_rule(RuleKind::Domain, "regexp:^example$", RuleAction::Direct)
            .expect("regexp 主体区分大小写");

        prefs
            .add_rule(RuleKind::Ip, "2001:0db8::1", RuleAction::Direct)
            .expect("ipv6");
        assert!(
            prefs
                .add_rule(RuleKind::Ip, "2001:db8::1", RuleAction::Proxy)
                .is_err(),
            "IPv6 规范形式判重"
        );
        prefs
            .add_rule(RuleKind::Ip, "geoip:CN", RuleAction::Direct)
            .expect("geoip upper");
        assert!(
            prefs
                .add_rule(RuleKind::Ip, "geoip:cn", RuleAction::Direct)
                .is_err()
        );

        prefs
            .add_rule(RuleKind::Port, "80, 443", RuleAction::Proxy)
            .expect("ports");
        assert!(
            prefs
                .add_rule(RuleKind::Port, "443,80", RuleAction::Direct)
                .is_err(),
            "端口列表排序后判重"
        );
        prefs
            .add_rule(RuleKind::Port, "80-81", RuleAction::Direct)
            .expect("port range");
        assert!(
            prefs
                .add_rule(RuleKind::Port, "80, 81", RuleAction::Direct)
                .is_err(),
            "相邻端口与区间合并后语义相同"
        );
        assert!(prefs.validate().is_ok());
    }

    #[test]
    fn pattern_list_split_preserves_regexp_and_validates_each_value() {
        let parts = split_pattern_list(
            "example.com, example.org; regexp:^foo[0-9]{1,3}\\.example\\.com$; regexp:a(b,c)d; geosite:cn",
        );
        assert_eq!(
            parts,
            vec![
                "example.com",
                "example.org",
                "regexp:^foo[0-9]{1,3}\\.example\\.com$",
                "regexp:a(b,c)d",
                "geosite:cn",
            ]
        );
        assert_eq!(
            split_pattern_list("keyword:a,b"),
            vec!["keyword:a,b"],
            "关键词表达式含裸逗号不拆"
        );
        assert_eq!(
            split_pattern_list("regexp:a,b"),
            vec!["regexp:a,b"],
            "正则表达式含裸逗号不拆"
        );
        assert_eq!(
            split_pattern_list("regexp:a,b; example.com\nkeyword:x,y；example.org"),
            vec!["regexp:a,b", "example.com", "keyword:x,y", "example.org"]
        );
        assert_eq!(
            split_pattern_list("example.com, keyword:a,b"),
            vec!["example.com", "keyword:a,b"]
        );
        let multiline = parse_domain_list("example.com\nexample.org；regexp:x{2,4}y");
        assert_eq!(
            multiline,
            vec!["example.com", "example.org", "regexp:x{2,4}y"]
        );
        assert!(validate_pattern(RuleKind::Domain, "example.com, example.org; geosite:cn").is_ok());
        assert!(validate_pattern(RuleKind::Domain, "regexp:^a{1,3}\\.com$; example.org").is_ok());
        assert!(validate_pattern(RuleKind::Domain, "keyword:a,b").is_ok());
        assert!(validate_pattern(RuleKind::Domain, "geosite:cn, bad domain").is_err());
        assert!(validate_pattern(RuleKind::Ip, "10.0.0.0/8, 2001:db8::/32, geoip:private").is_ok());
        assert!(validate_pattern(RuleKind::Ip, "10.0.0.0/33, 1.1.1.1").is_err());

        let legacy = RoutingRule {
            id: "legacy-regexp".into(),
            kind: RuleKind::Domain,
            pattern: "regexp:a,b".into(),
            action: RuleAction::Proxy,
            enabled: true,
            conditions: RuleConditions::default(),
            fixed_node_id: None,
        };
        assert_eq!(legacy.resolved_conditions().domains, vec!["regexp:a,b"]);

        let mut dns = DnsPrefs::default();
        dns.add_server(
            "udp://1.1.1.1:53",
            vec!["regexp:a,b".into(), "keyword:x,y".into()],
            false,
        )
        .expect("dns expressions with commas stay intact");
        assert_eq!(
            dns.servers[0].domains,
            vec!["regexp:a,b".to_owned(), "keyword:x,y".to_owned()]
        );
    }

    #[test]
    fn addresses_and_hosts_validate_and_normalize() {
        assert!(validate_dns_address("UDP://1.1.1.1:53").is_ok());
        assert!(validate_dns_address("https://dns.example/dns-query").is_ok());
        assert!(validate_dns_address("udp://1.1.1.1:53").is_ok());
        assert!(validate_dns_address("udp://dns..example:53").is_err());
        assert!(validate_dns_address("udp://-bad.example:53").is_err());
        assert!(validate_dns_address("udp://1.1.1.1:65536").is_err());
        assert!(validate_dns_address("https://[2001:db8::1]/dns-query").is_ok());

        let mut dns = DnsPrefs::default();
        assert!(dns.is_empty());
        dns.add_server("https://DNS.Example/dns-query", Vec::new(), false)
            .expect("doh upper");
        assert!(
            dns.add_server("https://dns.example:443/dns-query", Vec::new(), false)
                .is_err(),
            "DoH 主机大小写与默认端口规范化判重"
        );
        dns.add_server("https://dns.example/other", Vec::new(), false)
            .expect("different path");
        dns.add_server(
            "udp://9.9.9.9:53",
            vec![
                "regexp:^A{1,3}\\.com$".into(),
                "regexp:^a{1,3}\\.com$".into(),
            ],
            false,
        )
        .expect("regexp domains preserve case");
        assert_eq!(dns.servers[2].domains.len(), 2);
        assert!(!dns.is_empty());

        dns.add_host(
            "example.com",
            vec!["2001:0db8::1".into(), "2001:db8::1".into()],
        )
        .expect("host");
        assert_eq!(dns.hosts[0].ips, vec!["2001:db8::1".to_owned()]);
        assert!(!dns.hosts.is_empty());
        assert!(dns.add_host("EXAMPLE.COM", vec!["1.2.3.4".into()]).is_err());
        assert!(dns.add_host("bad host", vec!["1.2.3.4".into()]).is_err());
        assert!(dns.add_host("example.org", Vec::new()).is_err());
        assert!(dns.add_host("example.org", vec!["not-ip".into()]).is_err());
        assert!(dns.add_host("regexp:.*", vec!["1.2.3.4".into()]).is_err());
        dns.add_host("geosite:cn", vec!["1.2.3.4".into()])
            .expect("geosite host");
        assert!(
            dns.replace_host(1, "example.com", vec!["5.6.7.8".into()])
                .is_err()
        );
        assert!(dns.move_host(1, -1));
        assert!(dns.remove_host(0));
        assert!(dns.validate().is_ok());
    }

    #[test]
    fn composite_rule_conditions_preserve_dimensions_and_dedupe() {
        let mut prefs = RoutingPrefs::default();
        let conditions = RuleConditions {
            domains: vec!["geosite:OpenAI".into(), "domain:example.com".into()],
            ips: vec!["10.0.0.0/8".into()],
            ports: vec!["443".into(), "80, 443".into()],
            source_ports: vec!["1000-2000".into()],
            network: RuleNetwork::TcpUdp,
            inbound_tags: vec!["socks-in".into()],
            protocol: None,
        };
        let id = prefs
            .add_rule_with_conditions(conditions.clone(), RuleAction::Proxy)
            .expect("composite");
        let rule = prefs.rules.iter().find(|rule| rule.id == id).expect("rule");
        assert_eq!(rule.kind, RuleKind::Domain);
        assert_eq!(rule.pattern, "geosite:OpenAI");
        assert_eq!(rule.conditions.domains, vec!["domain:example.com"]);
        assert_eq!(rule.conditions.ips, vec!["10.0.0.0/8"]);
        assert_eq!(rule.conditions.network, RuleNetwork::TcpUdp);
        assert_eq!(rule.conditions.inbound_tags, vec!["socks-in"]);
        let resolved = rule.resolved_conditions();
        assert_eq!(
            resolved.domains,
            vec!["geosite:OpenAI".to_owned(), "domain:example.com".to_owned()]
        );

        let mut duplicate = RuleConditions {
            domains: vec!["DOMAIN:EXAMPLE.COM".into(), "GEOSITE:openai".into()],
            ips: vec!["10.0.0.0/8".into()],
            ports: vec!["80,443".into()],
            source_ports: vec!["1000-2000".into()],
            network: RuleNetwork::TcpUdp,
            inbound_tags: vec!["SOCKS-IN".into()],
            protocol: None,
        };
        duplicate.ports.push("443".into());
        assert!(
            prefs
                .add_rule_with_conditions(duplicate, RuleAction::Direct)
                .is_err()
        );
        let other_network = RuleConditions {
            network: RuleNetwork::Udp,
            inbound_tags: vec!["http-in".into()],
            ..RuleConditions::default()
        };
        prefs
            .add_rule_with_conditions(other_network, RuleAction::Block)
            .expect("network only");
        assert!(prefs.validate().is_ok());
        assert!(
            prefs
                .quality_issues()
                .iter()
                .all(|issue| issue.code != RuleQualityCode::UnknownInbound)
        );
    }

    #[test]
    fn unknown_inbound_tags_keep_case_distinct_in_identity() {
        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        let upper = RuleConditions {
            inbound_tags: vec!["CorpTag".into()],
            ..RuleConditions::default()
        };
        let lower = RuleConditions {
            inbound_tags: vec!["corptag".into()],
            ..RuleConditions::default()
        };
        prefs
            .add_rule_with_conditions(upper, RuleAction::Proxy)
            .expect("upper");
        prefs
            .add_rule_with_conditions(lower, RuleAction::Proxy)
            .expect("未知入站标签不应因大小写被判重");
        assert_eq!(prefs.rules.len(), 2);
        prefs
            .add_rule_with_conditions(
                RuleConditions {
                    inbound_tags: vec!["SOCKS-IN".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("已知标签规范化");
        assert!(
            prefs
                .add_rule_with_conditions(
                    RuleConditions {
                        inbound_tags: vec!["socks-in".into()],
                        ..RuleConditions::default()
                    },
                    RuleAction::Proxy
                )
                .is_err()
        );
        let issues = prefs.quality_issues();
        assert!(
            !issues
                .iter()
                .any(|issue| issue.code == RuleQualityCode::Duplicate),
            "未知标签不合并、已知标签规范化后判重"
        );
        assert_eq!(
            issues
                .iter()
                .filter(|issue| issue.code == RuleQualityCode::UnknownInbound)
                .count(),
            2
        );
        assert!(issues.iter().any(|issue| issue.message.contains("CorpTag")));
        assert!(issues.iter().any(|issue| issue.message.contains("corptag")));
    }

    #[test]
    fn rule_quality_covers_disabled_imported_and_shadowed_rules() {
        let mut prefs = RoutingPrefs::default();
        prefs
            .add_rule(RuleKind::Domain, "geosite:cn", RuleAction::Direct)
            .expect("rule");
        prefs.rules.push(RoutingRule {
            id: "disabled-bad".into(),
            kind: RuleKind::Ip,
            pattern: "not-an-ip".into(),
            action: RuleAction::Proxy,
            enabled: false,
            conditions: RuleConditions::default(),
            fixed_node_id: None,
        });
        prefs.rules.push(RoutingRule {
            id: "duplicate".into(),
            kind: RuleKind::Domain,
            pattern: "GEOSITE:CN".into(),
            action: RuleAction::Proxy,
            enabled: true,
            conditions: RuleConditions::default(),
            fixed_node_id: None,
        });
        assert!(prefs.validate().is_err(), "停用规则也纳入校验");
        let issues = prefs.quality_issues();
        assert!(issues.iter().any(|issue| {
            issue.rule_id == "disabled-bad"
                && issue.code == RuleQualityCode::InvalidPattern
                && issue.severity == RuleQualitySeverity::Error
        }));
        let duplicate = issues
            .iter()
            .find(|issue| {
                issue.rule_id == "duplicate"
                    && issue.code == RuleQualityCode::Duplicate
                    && issue.severity == RuleQualitySeverity::Warning
            })
            .expect("duplicate warning");
        assert!(
            !duplicate.message.contains("default-private")
                && !duplicate.message.contains("duplicate"),
            "提示只引用序号，不带规则随机 ID：{}",
            duplicate.message
        );

        let mut prefs = RoutingPrefs::default();
        prefs
            .add_rule_with_conditions(
                RuleConditions {
                    inbound_tags: vec!["missing-in".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("unknown inbound stored");
        assert!(prefs.quality_issues().iter().any(|issue| {
            issue.code == RuleQualityCode::UnknownInbound
                && issue.severity == RuleQualitySeverity::Warning
        }));
    }

    #[test]
    fn rule_quality_flags_provable_shadowing_and_ignores_disabled_predecessors() {
        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        let wide_id = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["domain:example.com".into(), "full:api.example.org".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Direct,
            )
            .expect("wide multi-domain");
        let narrow_id = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:www.example.com".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("narrow single domain");
        assert!(prefs.quality_issues().iter().any(|issue| {
            issue.rule_id == narrow_id
                && issue.code == RuleQualityCode::Duplicate
                && issue.message.contains("第 1 条")
                && !issue.message.contains(&wide_id)
        }));

        let mut broader_prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        broader_prefs
            .add_rule_with_conditions(
                RuleConditions {
                    ips: vec!["10.0.0.0/8".into()],
                    ports: vec!["80-90".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("broader rule");
        let constrained_id = broader_prefs
            .add_rule_with_conditions(
                RuleConditions {
                    ips: vec!["10.1.0.0/16".into()],
                    ports: vec!["85".into()],
                    source_ports: vec!["1000-2000".into()],
                    network: RuleNetwork::Tcp,
                    inbound_tags: vec!["socks-in".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Block,
            )
            .expect("constrained rule");
        assert!(broader_prefs.quality_issues().iter().any(|issue| {
            issue.rule_id == constrained_id
                && issue.code == RuleQualityCode::Duplicate
                && issue.severity == RuleQualitySeverity::Warning
        }));

        let mut disabled_prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        let disabled_id = disabled_prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["domain:example.com".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Direct,
            )
            .expect("disabled predecessor");
        let reachable_id = disabled_prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:www.example.com".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("later rule");
        assert!(disabled_prefs.set_rule_enabled(&disabled_id, false));
        assert!(
            !disabled_prefs
                .quality_issues()
                .iter()
                .any(|issue| issue.rule_id == reachable_id
                    && issue.code == RuleQualityCode::Duplicate),
            "停用前项不遮蔽后续规则"
        );

        let mut no_false_positive = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        no_false_positive
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:example.com".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Direct,
            )
            .expect("full predecessor");
        let subdomain_id = no_false_positive
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["domain:example.com".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("domain current");
        assert!(
            !no_false_positive
                .quality_issues()
                .iter()
                .any(|issue| issue.rule_id == subdomain_id),
            "full 不能证明覆盖 domain 子域"
        );
    }

    #[test]
    fn rule_export_import_round_trips_new_fields_and_keeps_legacy_files() {
        let mut prefs = RoutingPrefs::default();
        prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["geosite:openai".into(), "domain:example.com".into()],
                    ips: vec!["10.0.0.0/8".into()],
                    ports: vec!["80".into(), "443".into()],
                    source_ports: vec!["1000-2000".into()],
                    network: RuleNetwork::TcpUdp,
                    inbound_tags: vec!["socks-in".into()],
                    protocol: None,
                },
                RuleAction::Proxy,
            )
            .expect("composite");
        let exported = prefs.export_rules_json().expect("export");
        let parsed: serde_json::Value = serde_json::from_str(&exported).expect("json");
        let item = parsed["rules"]
            .as_array()
            .and_then(|rules| rules.last())
            .expect("composite export");
        assert_eq!(item["domains"], serde_json::json!(["domain:example.com"]));
        assert_eq!(item["ips"], serde_json::json!(["10.0.0.0/8"]));
        assert_eq!(item["ports"], serde_json::json!(["80", "443"]));
        assert_eq!(item["source_ports"], serde_json::json!(["1000-2000"]));
        assert_eq!(item["network"], "tcp,udp");
        assert_eq!(item["inbound_tags"], serde_json::json!(["socks-in"]));

        let mut restored = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        let preview = restored.preview_rule_import(&exported).expect("preview");
        assert_eq!(preview.added(), 2);
        preview.apply(&mut restored);
        let original = prefs.rules.last().expect("composite");
        let imported = restored.rules.last().expect("imported");
        assert_eq!(
            rule_identity(imported),
            rule_identity(original),
            "新字段导入后语义不丢"
        );
        assert_eq!(imported.conditions, original.conditions);
        assert_eq!(imported.pattern, original.pattern);

        let legacy = r#"{
          "format": "xun-routing-rules",
          "version": 1,
          "rules": [
            {"kind":"domain","pattern":"geosite:cn","action":"direct"},
            {"kind":"port","pattern":"443","action":"proxy","enabled":false}
          ]
        }"#;
        let legacy_preview = restored.preview_rule_import(legacy).expect("legacy");
        assert_eq!(legacy_preview.added(), 2);
        assert!(
            legacy_preview
                .items
                .iter()
                .all(|item| item.conditions.is_empty())
        );
        assert!(legacy_preview.items[0].enabled, "旧规则缺省启用");
        assert!(!legacy_preview.items[1].enabled);
        let summary = legacy_preview.apply(&mut restored);
        assert_eq!(summary.added, 2);
        assert!(
            restored
                .preview_rule_import(
                    r#"[{"kind":"domain","pattern":"geosite:cn","action":"proxy"}]"#
                )
                .expect("array")
                .updated()
                == 1
        );

        let camel = r#"[{"kind":"domain","pattern":"example.com","action":"proxy","sourcePorts":["1000-2000"],"network":"tcp","inboundTags":["http-in"]}]"#;
        assert_eq!(
            restored
                .preview_rule_import(camel)
                .expect("camel alias")
                .added(),
            1
        );

        let simple = prefs
            .rules
            .iter()
            .find(|rule| rule.pattern == "geoip:private")
            .expect("default");
        let simple_json = serde_json::to_value(RuleExportRule::from_rule(simple)).expect("json");
        assert!(simple_json.get("domains").is_none());
        assert!(simple_json.get("network").is_none());
        assert!(simple_json.get("inbound_tags").is_none());
    }

    #[test]
    fn import_preview_handles_maximum_rules_in_one_pass() {
        let mut rules = String::from("[");
        for index in 1..=MAX_IMPORT_RULES {
            if index > 1 {
                rules.push(',');
            }
            rules.push_str(&format!(
                r#"{{"kind":"port","pattern":"{index}","action":"direct"}}"#
            ));
        }
        rules.push(']');
        let source = RoutingPrefs::default();
        let preview = source.preview_rule_import(&rules).expect("preview max");
        assert_eq!(preview.added(), MAX_IMPORT_RULES);
        let mut target = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        let summary = preview.apply(&mut target);
        assert_eq!(summary.added, MAX_IMPORT_RULES);
        assert_eq!(target.rules.len(), MAX_IMPORT_RULES);
        let json = target.export_rules_json().unwrap();
        assert_eq!(
            source.preview_rule_import(&json).unwrap().added(),
            MAX_IMPORT_RULES
        );
        let mut with_default = source;
        assert_eq!(preview.apply(&mut with_default).added, MAX_IMPORT_RULES);
        let before = with_default.clone();
        let error = with_default.export_rules_json().unwrap_err();
        assert!(error.contains("2001") && error.contains("2000"));
        assert_eq!(with_default, before);
    }

    #[test]
    fn rule_exchange_checks_serialized_byte_limit_and_version() {
        let mut prefs = RoutingPrefs::default();
        prefs.rules[0].pattern = "a".into();
        prefs.rules[0].kind = RuleKind::Domain;
        let padding = MAX_RULE_FILE_BYTES - prefs.export_rules_json().unwrap().len();
        prefs.rules[0].pattern.push_str(&"a".repeat(padding));
        let at_limit = prefs.export_rules_json().unwrap();
        assert_eq!(at_limit.len(), MAX_RULE_FILE_BYTES);
        assert!(prefs.preview_rule_import(&at_limit).is_ok());
        assert!(
            prefs
                .preview_rule_import(&(at_limit + "\n"))
                .unwrap_err()
                .contains("1 MiB")
        );
        prefs.rules[0].pattern.push('b');
        assert!(prefs.export_rules_json().unwrap_err().contains("1 MiB"));
        assert!(
            prefs
                .preview_rule_import(r#"{"format":"xun-routing-rules","version":2,"rules":[]}"#)
                .unwrap_err()
                .contains("版本")
        );
    }

    #[test]
    fn port_index_matches_ordered_scan_with_mixed_conditions() {
        let mut prefs = RoutingPrefs::default();
        prefs.rules.clear();
        for port in 1..=36 {
            for pattern in [
                port.to_string(),
                format!("{port}-{}", port + 2),
                format!("{port},{}", port + 5),
            ] {
                let mut rule = RoutingRule {
                    id: crate::node::new_id(),
                    kind: RuleKind::Port,
                    pattern,
                    action: RuleAction::Proxy,
                    enabled: port % 7 != 0,
                    conditions: RuleConditions::default(),
                    fixed_node_id: None,
                };
                if port % 3 != 0 {
                    rule.conditions.domains.push("example.org".into());
                }
                if port % 2 == 0 {
                    rule.conditions.network = RuleNetwork::Tcp;
                }
                prefs.rules.push(rule);
            }
        }
        let mut accepted = Vec::new();
        let mut expected = Vec::new();
        for (index, rule) in prefs
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.enabled)
        {
            let current = PreparedRule::from_conditions(&rule.resolved_conditions());
            if let Some((i, _)) = accepted
                .iter()
                .find(|(_, previous)| rule_covers(previous, &current))
            {
                expected.push((index, *i));
            } else {
                accepted.push((index, current));
            }
        }
        assert!(!expected.is_empty());
        let actual = prefs
            .quality_issues()
            .into_iter()
            .filter_map(|issue| Some((issue.index, issue.shadowed_by?)))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }

    #[test]
    fn port_shadow_index_preserves_first_match_across_mixed_rules_and_edits() {
        let mut prefs = RoutingPrefs::default();
        prefs.rules.clear();
        let single = prefs
            .add_rule(RuleKind::Port, "443", RuleAction::Direct)
            .unwrap();
        let range = prefs
            .add_rule(RuleKind::Port, "440-450", RuleAction::Block)
            .unwrap();
        prefs
            .add_rule_with_conditions(
                RuleConditions {
                    ports: vec!["443".into()],
                    domains: vec!["example.com".into()],
                    ..Default::default()
                },
                RuleAction::Proxy,
            )
            .unwrap();
        let first = |prefs: &RoutingPrefs| {
            prefs
                .quality_issues()
                .into_iter()
                .find(|issue| issue.index == 2 && issue.code == RuleQualityCode::Duplicate)
                .and_then(|issue| issue.shadowed_by)
        };
        assert_eq!(first(&prefs), Some(0));
        prefs
            .replace_rule(&single, RuleKind::Port, "80", RuleAction::Direct)
            .unwrap();
        assert_eq!(first(&prefs), Some(1));
        prefs.set_rule_enabled(&range, false);
        assert_eq!(first(&prefs), None);
        prefs
            .replace_rule(&range, RuleKind::Port, "443,8443", RuleAction::Block)
            .unwrap();
        assert!(!prefs.rules[1].enabled);
        prefs.set_rule_enabled(&range, true);
        assert_eq!(first(&prefs), Some(1));
    }

    #[test]
    fn routing_prefs_serde_defaults_and_new_fields_round_trip() {
        let legacy: RoutingPrefs = serde_json::from_str(
            r#"{"mode":"rules","rules":[{"id":"a","kind":"domain","pattern":"geosite:cn","action":"direct","enabled":true}]}"#,
        )
        .expect("legacy routing");
        assert_eq!(legacy.domain_strategy, DomainStrategy::AsIs);
        assert_eq!(legacy.default_outbound, DefaultOutbound::Proxy);
        assert_eq!(legacy.default_outbound_for_mode(), DefaultOutbound::Proxy);

        let prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            domain_strategy: DomainStrategy::IpIfNonMatch,
            default_outbound: DefaultOutbound::Direct,
            ..RoutingPrefs::default()
        };
        assert_eq!(prefs.default_outbound_for_mode(), DefaultOutbound::Direct);
        let json = serde_json::to_string(&prefs).expect("serialize");
        assert!(json.contains("IPIfNonMatch"), "{json}");
        assert!(json.contains("\"direct\""), "{json}");
        let restored: RoutingPrefs = serde_json::from_str(&json).expect("restore");
        assert_eq!(restored, prefs);
        for (text, expected) in [
            ("AsIs", DomainStrategy::AsIs),
            ("IPIfNonMatch", DomainStrategy::IpIfNonMatch),
            ("IPOnDemand", DomainStrategy::IpOnDemand),
        ] {
            assert_eq!(DomainStrategy::from_config_str(text), Some(expected));
            assert_eq!(expected.as_config_str(), text);
        }
        let mut direct = prefs.clone();
        direct.mode = RoutingMode::Global;
        assert_eq!(direct.default_outbound_for_mode(), DefaultOutbound::Proxy);
        direct.mode = RoutingMode::Direct;
        assert_eq!(direct.default_outbound_for_mode(), DefaultOutbound::Direct);
    }

    #[test]
    fn dns_prefs_serde_defaults_hosts_and_disable_cache() {
        let legacy: DnsPrefs = serde_json::from_str(
            r#"{"servers":[{"address":"udp://1.1.1.1:53"}],"query_strategy":"UseIpv4"}"#,
        )
        .expect("legacy dns");
        assert!(legacy.hosts.is_empty());
        assert!(!legacy.disable_cache);
        assert!(legacy.validate().is_ok());

        let mut prefs = DnsPrefs {
            disable_cache: true,
            ..DnsPrefs::default()
        };
        prefs
            .add_server("udp://1.1.1.1:53", Vec::new(), false)
            .expect("server");
        prefs
            .add_host("example.com", vec!["1.2.3.4".into(), "2001:db8::1".into()])
            .expect("host");
        let json = serde_json::to_string(&prefs).expect("serialize");
        let restored: DnsPrefs = serde_json::from_str(&json).expect("restore");
        assert_eq!(restored, prefs);
        let camel: DnsPrefs =
            serde_json::from_str(r#"{"servers":[],"hosts":[],"disableCache":true}"#)
                .expect("camel alias");
        assert!(camel.disable_cache);
    }

    #[test]
    fn dns_servers_stay_ordered_and_normalized() {
        let mut dns = DnsPrefs::default();
        dns.add_server(
            "https://dns.example/dns-query",
            vec!["example.com".into(), " example.com ".into()],
            true,
        )
        .expect("add");
        dns.add_server("udp://1.1.1.1:53", Vec::new(), false)
            .expect("add");
        assert_eq!(dns.servers[0].domains, vec!["example.com".to_owned()]);
        assert!(dns.servers[0].skip_fallback);
        assert!(
            dns.add_server(" https://dns.example/dns-query ", Vec::new(), false)
                .is_err()
        );
        assert!(dns.add_server("   ", Vec::new(), false).is_err());

        assert!(dns.move_server(1, -1));
        assert_eq!(dns.servers[0].address, "udp://1.1.1.1:53");
        assert!(!dns.move_server(0, -1));
        assert!(dns.remove_server(0));
        assert!(!dns.remove_server(5));
    }

    #[test]
    fn dns_replace_server_normalizes_and_excludes_itself() {
        let mut dns = DnsPrefs::default();
        dns.add_server("udp://1.1.1.1:53", Vec::new(), false)
            .expect("add");
        dns.add_server(
            "https://dns.example/dns-query",
            vec![" example.com ".into(), "example.com".into()],
            false,
        )
        .expect("add");

        dns.replace_server(1, "udp://1.1.1.1:53", Vec::new(), false)
            .expect_err("与第 0 台重复");

        dns.replace_server(
            1,
            " tcp://8.8.8.8:53 ",
            vec!["a.com".into(), " a.com ".into(), "b.com".into()],
            true,
        )
        .expect("replace");
        assert_eq!(dns.servers[1].address, "tcp://8.8.8.8:53");
        assert_eq!(
            dns.servers[1].domains,
            vec!["a.com".to_owned(), "b.com".to_owned()]
        );
        assert!(dns.servers[1].skip_fallback);

        assert!(
            dns.replace_server(9, "udp://9.9.9.9:53", Vec::new(), false)
                .is_err()
        );
        assert!(dns.replace_server(1, "  ", Vec::new(), false).is_err());
    }

    #[test]
    fn preset_status_uses_the_same_first_match_as_preview() {
        use super::PresetState::{Absent, Complete, Conflict, Partial};
        let mut prefs = RoutingPrefs::default();
        let lan = &super::RULE_PRESETS[0];
        assert_eq!(prefs.preset_states()[lan.id], Partial);
        assert_eq!(prefs.preset_states()["github-proxy"], Absent);
        prefs.insert_preset(lan);
        assert_eq!(prefs.preset_states()[lan.id], Complete);
        let mut first = prefs.rules[0].clone();
        first.id = "first".into();
        first.enabled = false;
        prefs.rules.insert(0, first);
        assert_eq!(prefs.preset_states()[lan.id], Conflict);
        assert_eq!(prefs.insert_preset(lan).conflicts, [0]);
        prefs.rules[0].enabled = true;
        prefs.rules[0].action = RuleAction::Proxy;
        assert_eq!(prefs.preset_states()[lan.id], Conflict);
        assert_eq!(prefs.quality_issues()[0].shadowed_by, Some(0));
    }

    #[test]
    fn adding_an_ip_library_can_complete_the_domain_only_preset() {
        let mut prefs = RoutingPrefs::default();
        let find = |id: &str| super::RULE_PRESETS.iter().find(|p| p.id == id).unwrap();
        prefs.add_preset(find("github-proxy"));
        assert_eq!(prefs.add_preset(&super::CN_DOMAINS), (1, 0));
        assert_eq!(prefs.rules[1].pattern, "geosite:cn");
        let existing = prefs.rules[1].clone();
        assert_eq!(prefs.add_preset(find("cn-direct")), (1, 1));
        assert_eq!(prefs.rules[0].pattern, "geosite:github");
        assert_eq!(prefs.rules[1].pattern, "geoip:cn");
        assert_eq!(prefs.rules[2], existing);
        assert_eq!(prefs.add_preset(&super::CN_DOMAINS), (0, 1));
    }

    #[test]
    fn domestic_preset_keeps_specific_proxy_categories_first() {
        let mut prefs = RoutingPrefs::default();
        for id in ["aigc-proxy", "cn-direct"] {
            prefs.add_preset(super::RULE_PRESETS.iter().find(|p| p.id == id).unwrap());
        }
        assert_eq!(prefs.rules[0].pattern, "geosite:openai");
        let proxy_count = prefs
            .rules
            .iter()
            .take_while(|rule| rule.action == RuleAction::Proxy)
            .count();
        assert_eq!(prefs.rules[proxy_count].pattern, "geosite:cn");
        assert_eq!(prefs.rules[proxy_count + 1].pattern, "geoip:cn");
        assert_eq!(prefs.rules[proxy_count + 2].pattern, "geoip:private");
    }

    #[test]
    fn preset_conflict_preserves_existing_action_and_reports_position() {
        let mut prefs = RoutingPrefs::default();
        prefs.rules[0].action = RuleAction::Block;
        let result = prefs.insert_preset(&super::RULE_PRESETS[0]);
        assert_eq!(result.conflicts, [0]);
        assert_eq!(result.added, 0..1);
        assert_eq!(prefs.rules[1].action, RuleAction::Block);
    }

    #[test]
    fn presets_insert_at_top_and_skip_duplicates() {
        let mut prefs = RoutingPrefs::default();
        let lan = super::RULE_PRESETS
            .iter()
            .find(|preset| preset.id == "lan-direct")
            .expect("lan preset");
        let (added, skipped) = prefs.add_preset(lan);
        assert_eq!((added, skipped), (1, 1));
        assert_eq!(prefs.rules[0].pattern, "geosite:private");

        let cn = super::RULE_PRESETS
            .iter()
            .find(|preset| preset.id == "cn-direct")
            .expect("cn preset");
        assert_eq!(prefs.add_preset(cn), (2, 0));
        assert_eq!(prefs.rules[0].pattern, "geosite:cn");
        assert_eq!(prefs.rules[1].pattern, "geoip:cn");

        assert_eq!(prefs.add_preset(cn), (0, 2));
        assert_eq!(prefs.rules.len(), 4);
    }

    #[test]
    fn settings_fields_round_trip_without_losing_order() {
        let prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: vec![
                RoutingRule {
                    id: "a".into(),
                    kind: RuleKind::Domain,
                    pattern: "geosite:cn".into(),
                    action: RuleAction::Direct,
                    enabled: true,
                    conditions: RuleConditions::default(),
                    fixed_node_id: None,
                },
                RoutingRule {
                    id: "b".into(),
                    kind: RuleKind::Ip,
                    pattern: "geoip:cn".into(),
                    action: RuleAction::Direct,
                    enabled: false,
                    conditions: RuleConditions::default(),
                    fixed_node_id: None,
                },
            ],
            ..RoutingPrefs::default()
        };
        let json = serde_json::to_string(&prefs).expect("serialize");
        let restored: RoutingPrefs = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored, prefs);
    }

    #[test]
    fn dns_endpoint_parses_ipv4_ipv6_and_doh_shapes() {
        let v4 = DnsEndpoint::parse("udp://1.1.1.1:53").expect("v4");
        assert_eq!(v4.transport, DnsTransport::Udp);
        assert_eq!(v4.host, "1.1.1.1");
        assert_eq!(v4.port, Some(53));
        assert_eq!(v4.host_family(), Some(AddressFamily::Ipv4));

        let v6 = DnsEndpoint::parse("tcp://[2001:db8::1]:5353").expect("v6");
        assert_eq!(v6.transport, DnsTransport::Tcp);
        assert_eq!(v6.host, "2001:db8::1");
        assert_eq!(v6.port, Some(5353));
        assert_eq!(v6.host_family(), Some(AddressFamily::Ipv6));

        let doh = DnsEndpoint::parse("https://dns.example/dns-query").expect("doh");
        assert_eq!(doh.transport, DnsTransport::Https);
        assert_eq!(doh.host, "dns.example");
        assert_eq!(doh.port, None);
        assert_eq!(doh.host_family(), None);

        for bad in [
            "tcp://2001:db8::1:53",
            "tcp://[2001:db8::1",
            "tcp://[2001:db8::1]x",
            "udp://1.1.1.1:0",
            "udp://1.1.1.1:65536",
            "udp://user@1.1.1.1:53",
            "udp://1.1.1.1:53/path",
            "https://:443/dns-query",
        ] {
            assert!(DnsEndpoint::parse(bad).is_err(), "{bad} 应被拒");
        }
    }

    #[test]
    fn rule_pattern_validation_distinguishes_dimensions() {
        for (kind, pattern) in [
            (RuleKind::Domain, "geosite:cn"),
            (RuleKind::Domain, "domain:example.com"),
            (RuleKind::Domain, "full:api.example.com"),
            (RuleKind::Ip, "geoip:private"),
            (RuleKind::Ip, "10.0.0.0/8"),
            (RuleKind::Ip, "2001:db8::/32"),
            (RuleKind::Ip, "1.1.1.1"),
            (RuleKind::Port, "443"),
            (RuleKind::Port, "80, 1000-2000"),
        ] {
            assert!(validate_pattern(kind, pattern).is_ok(), "{pattern}");
        }
        for (kind, pattern) in [
            (RuleKind::Domain, "geosite:"),
            (RuleKind::Domain, "geosite:cn@cn"),
            (RuleKind::Domain, "domain:"),
            (RuleKind::Domain, "bad domain"),
            (RuleKind::Ip, "geoip:"),
            (RuleKind::Ip, "geoip:!cn"),
            (RuleKind::Ip, "geoip:cn@cn"),
            (RuleKind::Ip, "not-an-ip"),
            (RuleKind::Ip, "10.0.0.0/33"),
            (RuleKind::Ip, "2001:db8::/129"),
            (RuleKind::Port, "9000-8000"),
        ] {
            assert!(validate_pattern(kind, pattern).is_err(), "{pattern} 应被拒");
        }
    }

    #[test]
    fn query_strategy_tracks_allowed_families() {
        let v4 = "192.0.2.1".parse::<std::net::IpAddr>().expect("v4");
        let v6 = "2001:db8::1".parse::<std::net::IpAddr>().expect("v6");
        let addresses = [v4, v6];
        assert_eq!(
            QueryStrategy::from_config_str("UseIP"),
            Some(QueryStrategy::UseIp)
        );
        assert_eq!(
            QueryStrategy::from_config_str("UseIPv4"),
            Some(QueryStrategy::UseIpv4)
        );
        assert_eq!(
            QueryStrategy::from_config_str("UseIPv6"),
            Some(QueryStrategy::UseIpv6)
        );
        assert_eq!(QueryStrategy::from_config_str("Other"), None);
        assert!(QueryStrategy::UseIp.allows_ipv4());
        assert!(QueryStrategy::UseIp.allows_ipv6());
        assert!(
            QueryStrategy::UseIp
                .unexpected_families(&addresses)
                .is_empty()
        );
        assert_eq!(
            QueryStrategy::UseIpv4.unexpected_families(&addresses),
            vec![AddressFamily::Ipv6]
        );
        assert_eq!(
            QueryStrategy::UseIpv6.unexpected_families(&addresses),
            vec![AddressFamily::Ipv4]
        );
        let mix = AddressMix::from_addresses(&addresses);
        assert_eq!((mix.ipv4, mix.ipv6, mix.total()), (1, 1, 2));
    }

    #[test]
    fn dns_plan_orders_matches_then_fallbacks_and_flags_unknown_filters() {
        let mut dns = DnsPrefs::default();
        dns.add_server("udp://1.1.1.1:53", vec!["example.com".into()], false)
            .expect("s1");
        dns.add_server("udp://2.2.2.2:53", Vec::new(), true)
            .expect("s2");
        dns.add_server("tcp://[2001:db8::1]:53", Vec::new(), false)
            .expect("s3");

        let matched = dns.plan_for("api.example.com");
        assert!(!matched.system);
        assert!(!matched.unknown_filters);
        let reasons: Vec<_> = matched
            .servers
            .iter()
            .map(|server| (server.index, server.reason))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (0, DnsPlanReason::DomainMatch),
                (2, DnsPlanReason::Fallback)
            ]
        );

        let other = dns.plan_for("other.net");
        let other_reasons: Vec<_> = other
            .servers
            .iter()
            .map(|server| (server.index, server.reason))
            .collect();
        assert_eq!(
            other_reasons,
            vec![(0, DnsPlanReason::Fallback), (2, DnsPlanReason::Fallback)]
        );

        let mut unknown = DnsPrefs::default();
        unknown
            .add_server("udp://9.9.9.9:53", vec!["geosite:cn".into()], false)
            .expect("unknown");
        assert!(unknown.plan_for("example.com").unknown_filters);

        let system = DnsPrefs::default().plan_for("example.com");
        assert!(system.system);
        assert!(system.servers.is_empty());
    }

    #[test]
    fn rule_export_and_import_preview_apply_preserve_order() {
        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: vec![
                RoutingRule {
                    id: "existing-a".into(),
                    kind: RuleKind::Domain,
                    pattern: "geosite:cn".into(),
                    action: RuleAction::Direct,
                    enabled: true,
                    conditions: RuleConditions::default(),
                    fixed_node_id: None,
                },
                RoutingRule {
                    id: "existing-b".into(),
                    kind: RuleKind::Ip,
                    pattern: "geoip:private".into(),
                    action: RuleAction::Direct,
                    enabled: true,
                    conditions: RuleConditions::default(),
                    fixed_node_id: None,
                },
            ],
            ..RoutingPrefs::default()
        };
        let exported = prefs.export_rules_json().expect("export");
        let parsed: serde_json::Value = serde_json::from_str(&exported).expect("json");
        assert_eq!(parsed["format"].as_str(), Some(RULE_EXPORT_FORMAT));
        assert_eq!(
            parsed["version"].as_u64(),
            Some(u64::from(RULE_EXPORT_VERSION))
        );
        assert!(
            !exported.contains("existing-a"),
            "导出不应包含客户端规则 ID"
        );

        let import = r#"{
          "format": "xun-routing-rules",
          "version": 1,
          "rules": [
            {"kind": "domain", "pattern": "geosite:cn", "action": "proxy", "enabled": false},
            {"kind": "ip", "pattern": "geoip:private", "action": "direct", "enabled": true},
            {"kind": "domain", "pattern": "example.com", "action": "proxy", "enabled": true},
            {"kind": "domain", "pattern": "example.com", "action": "block", "enabled": true},
            {"kind": "ip", "pattern": "not-an-ip", "action": "proxy", "enabled": true}
          ]
        }"#;
        let preview = prefs.preview_rule_import(import).expect("preview");
        let statuses: Vec<_> = preview
            .items
            .iter()
            .map(|item| item.status.clone())
            .collect();
        assert_eq!(statuses[0], RuleImportStatus::Update);
        assert_eq!(statuses[1], RuleImportStatus::Duplicate);
        assert_eq!(statuses[2], RuleImportStatus::Add);
        assert_eq!(statuses[3], RuleImportStatus::Duplicate);
        assert!(matches!(statuses[4], RuleImportStatus::Invalid(_)));
        assert_eq!(
            (
                preview.added(),
                preview.updated(),
                preview.duplicates(),
                preview.invalid()
            ),
            (1, 1, 2, 1)
        );
        assert!(preview.can_apply());

        let before = prefs.clone();
        let summary = preview.apply(&mut prefs);
        assert_eq!((summary.added, summary.updated, summary.skipped), (1, 1, 3));
        assert_eq!(before.rules[0].id, prefs.rules[0].id);
        assert_eq!(prefs.rules[0].pattern, "geosite:cn");
        assert_eq!(prefs.rules[0].action, RuleAction::Proxy);
        assert!(!prefs.rules[0].enabled);
        assert_eq!(prefs.rules[1], before.rules[1]);
        assert_eq!(prefs.rules[2].pattern, "example.com");
        assert_eq!(prefs.rules[2].action, RuleAction::Proxy);
        assert_eq!(prefs.rules.len(), 3);

        let array_form = r#"[{"kind":"port","pattern":"443","action":"proxy"}]"#;
        let plan = prefs.preview_rule_import(array_form).expect("array");
        assert_eq!(plan.added(), 1);

        assert!(prefs.preview_rule_import("").is_err());
        assert!(prefs.preview_rule_import("not json").is_err());
        assert_eq!(
            prefs.preview_rule_import("\n{").unwrap_err(),
            "JSON 不完整，请补全内容（第 2 行，第 1 列）"
        );
        assert!(
            prefs
                .preview_rule_import(r#"{"format":"other","version":1,"rules":[]}"#)
                .is_err()
        );
        assert!(
            prefs
                .preview_rule_import(r#"{"format":"xun-routing-rules","version":2,"rules":[]}"#)
                .is_err()
        );
    }

    fn test_node_with_id(id: &str) -> crate::node::Node {
        let mut node = crate::node::Node::from(
            xrz_share::parse("vless://11111111-1111-4111-8111-111111111111@198.51.100.10:443")
                .expect("parse node"),
        );
        node.id = id.to_owned();
        node
    }

    #[test]
    fn protocol_condition_is_sole_condition_validates_sniffing_and_rejects_udp() {
        assert_eq!(RuleProtocol::Http.as_config_str(), "http");
        assert_eq!(RuleProtocol::Tls.as_config_str(), "tls");
        let mut set = HashSet::new();
        set.insert(RuleProtocol::Http);
        set.insert(RuleProtocol::Tls);
        assert_eq!(set.len(), 2);

        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        let id = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    protocol: Some(RuleProtocol::Http),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("protocol only rule");
        let rule = prefs.rules.iter().find(|rule| rule.id == id).expect("rule");
        assert_eq!(rule.kind, RuleKind::Domain);
        assert_eq!(rule.pattern, "");
        assert!(prefs.validate().is_err(), "启用协议规则需要嗅探");
        prefs.sniffing = true;
        prefs.validate().expect("嗅探开启后通过");
        assert!(
            prefs
                .add_rule_with_conditions(
                    RuleConditions {
                        protocol: Some(RuleProtocol::Http),
                        ..RuleConditions::default()
                    },
                    RuleAction::Block,
                )
                .is_err(),
            "协议条件参与判重"
        );
        prefs
            .add_rule_with_conditions(
                RuleConditions {
                    protocol: Some(RuleProtocol::Tls),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("不同协议不判重");

        for network in [RuleNetwork::Udp, RuleNetwork::TcpUdp] {
            let error = prefs
                .add_rule_with_conditions(
                    RuleConditions {
                        domains: vec!["full:udp.example.test".into()],
                        network,
                        protocol: Some(RuleProtocol::Http),
                        ..RuleConditions::default()
                    },
                    RuleAction::Proxy,
                )
                .expect_err("UDP 不能和协议条件组合");
            assert!(error.contains("UDP"), "{error}");
        }
        for network in [RuleNetwork::Any, RuleNetwork::Tcp] {
            prefs
                .add_rule_with_conditions(
                    RuleConditions {
                        domains: vec![format!("full:{}.example.test", network.label())],
                        network,
                        protocol: Some(RuleProtocol::Http),
                        ..RuleConditions::default()
                    },
                    RuleAction::Proxy,
                )
                .unwrap_or_else(|error| panic!("{network:?}: {error}"));
        }
        prefs
            .add_rule_with_conditions(
                RuleConditions {
                    network: RuleNetwork::Udp,
                    ..RuleConditions::default()
                },
                RuleAction::Direct,
            )
            .expect("UDP 不带协议条件可用");
        prefs.validate().expect("组合合法");

        let mut disabled = prefs.clone();
        for rule in &mut disabled.rules {
            if rule.resolved_conditions().protocol.is_some() {
                rule.enabled = false;
            }
        }
        disabled.sniffing = false;
        disabled.validate().expect("停用的协议规则不要求嗅探");

        let edit_id = prefs.rules[0].id.clone();
        assert!(
            prefs
                .replace_rule_with_conditions(
                    &edit_id,
                    RuleKind::Domain,
                    "",
                    RuleConditions {
                        protocol: Some(RuleProtocol::Tls),
                        network: RuleNetwork::Udp,
                        ..RuleConditions::default()
                    },
                    RuleAction::Proxy,
                )
                .is_err(),
            "编辑同样拦截 UDP 冲突"
        );
        prefs
            .replace_rule_with_conditions(
                &edit_id,
                RuleKind::Domain,
                "",
                RuleConditions {
                    protocol: Some(RuleProtocol::Tls),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect_err("编辑为已有 TLS 协议条件应判重");
        prefs
            .replace_rule_with_conditions(
                &edit_id,
                RuleKind::Domain,
                "",
                RuleConditions {
                    domains: vec!["full:edited.example.test".into()],
                    protocol: Some(RuleProtocol::Tls),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("编辑保留协议条件");
        let edited = prefs
            .rules
            .iter()
            .find(|rule| rule.id == edit_id)
            .expect("edited");
        assert_eq!(edited.conditions.protocol, Some(RuleProtocol::Tls));
        assert_eq!(
            edited.resolved_conditions().protocol,
            Some(RuleProtocol::Tls)
        );
    }

    #[test]
    fn fixed_node_refs_validate_tags_and_protect_disabled_rules() {
        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        prefs.sniffing = true;
        let a = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:a.example.test".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("a");
        let disabled_b = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:b.example.test".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("b");
        let b = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:b2.example.test".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("b2");
        let a_again = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:a2.example.test".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("a2");
        let disabled_c = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:c.example.test".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("c");
        for (id, fixed) in [
            (&a, Some("node-a")),
            (&disabled_b, Some("node-b")),
            (&b, Some("node-b")),
            (&a_again, Some("node-a")),
            (&disabled_c, Some("node-c")),
        ] {
            let rule = prefs
                .rules
                .iter_mut()
                .find(|rule| &rule.id == id)
                .expect("rule");
            rule.fixed_node_id = fixed.map(str::to_owned);
        }
        assert!(prefs.set_rule_enabled(&disabled_b, false));
        assert!(prefs.set_rule_enabled(&disabled_c, false));

        assert_eq!(
            prefs.fixed_outbound_tag("node-a"),
            Some("fixed-1".to_owned())
        );
        assert_eq!(
            prefs.fixed_outbound_tag("node-b"),
            Some("fixed-2".to_owned()),
            "停用规则不占固定出口序号"
        );
        assert_eq!(prefs.fixed_outbound_tag("node-c"), None);
        assert!(prefs.references_node("node-c"));
        assert!(prefs.references_node("node-a"));
        assert!(!prefs.references_node("node-missing"));

        let nodes = vec![test_node_with_id("node-a"), test_node_with_id("node-b")];
        let error = prefs
            .validate_node_refs(&nodes)
            .expect_err("停用规则引用的缺失节点也要报错");
        assert!(error.contains("第 5 条"), "{error}");
        let nodes = vec![
            test_node_with_id("node-a"),
            test_node_with_id("node-b"),
            test_node_with_id("node-c"),
        ];
        prefs.validate_node_refs(&nodes).expect("全部节点存在");
        prefs
            .validate_node_refs(&nodes[..2])
            .expect_err("缺失仍需防删");

        let mut non_proxy = prefs.clone();
        non_proxy.rules[0].action = RuleAction::Direct;
        assert!(non_proxy.validate().is_err(), "模型拒绝非代理固定绑定");
        assert!(
            non_proxy
                .validate_node_refs(&nodes)
                .expect_err("节点引用校验也拒绝非代理绑定")
                .contains("代理")
        );
        let mut blank = prefs.clone();
        blank.rules[0].fixed_node_id = Some("   ".to_owned());
        assert!(blank.validate().is_err(), "拒绝空白固定节点 ID");
        let error = blank
            .validate_node_refs(&nodes)
            .expect_err("节点引用校验拒绝空白 ID");
        assert!(error.contains("空白"), "{error}");
        let duplicate_nodes = vec![
            test_node_with_id("node-a"),
            test_node_with_id("node-a"),
            test_node_with_id("node-b"),
            test_node_with_id("node-c"),
        ];
        let error = prefs
            .validate_node_refs(&duplicate_nodes)
            .expect_err("重复节点 ID 引用有歧义");
        assert!(error.contains("重复"), "{error}");

        let mut editable = prefs.clone();
        let edit_id = editable.rules[0].id.clone();
        editable
            .replace_rule_with_conditions(
                &edit_id,
                RuleKind::Domain,
                "full:a.example.test",
                RuleConditions {
                    domains: vec!["full:a.example.test".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Direct,
            )
            .expect("edit to direct");
        assert_eq!(
            editable
                .rules
                .iter()
                .find(|rule| rule.id == edit_id)
                .expect("edited")
                .fixed_node_id,
            None
        );
        let mut simple_edit = prefs.clone();
        simple_edit
            .replace_rule(
                &edit_id,
                RuleKind::Domain,
                "full:a.example.test",
                RuleAction::Block,
            )
            .expect("simple edit to block");
        assert_eq!(
            simple_edit
                .rules
                .iter()
                .find(|rule| rule.id == edit_id)
                .expect("simple edited")
                .fixed_node_id,
            None
        );

        assert!(prefs.export_rules_json().is_err(), "含固定节点拒绝导出");
        let mut cleared = prefs.clone();
        cleared.rules[0].fixed_node_id = None;
        assert!(cleared.export_rules_json().is_err(), "其他规则仍有固定节点");
        for rule in &mut cleared.rules {
            rule.fixed_node_id = None;
        }
        cleared.export_rules_json().expect("清空固定绑定后可导出");
    }

    #[test]
    fn protocol_serialization_import_edit_and_fixed_binding_survive() {
        let legacy: RoutingPrefs = serde_json::from_str(
            r#"{"mode":"rules","rules":[{"id":"old","kind":"domain","pattern":"example.com","action":"proxy","enabled":true}]}"#,
        )
        .expect("legacy routing");
        assert!(!legacy.sniffing);
        assert_eq!(legacy.rules[0].fixed_node_id, None);
        assert_eq!(legacy.rules[0].conditions.protocol, None);
        assert_eq!(legacy.rules[0].resolved_conditions().protocol, None);

        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            sniffing: true,
            ..RoutingPrefs::default()
        };
        let id = prefs
            .add_rule_with_conditions(
                RuleConditions {
                    protocol: Some(RuleProtocol::Http),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("protocol rule");
        let rule = prefs
            .rules
            .iter_mut()
            .find(|rule| rule.id == id)
            .expect("rule");
        rule.fixed_node_id = Some("node-a".to_owned());
        assert!(prefs.export_rules_json().is_err());
        prefs.rules[0].fixed_node_id = None;

        let exported = prefs.export_rules_json().expect("export protocol");
        let parsed: serde_json::Value = serde_json::from_str(&exported).expect("json");
        assert_eq!(parsed["rules"][0]["protocol"], "http");
        let mut imported = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            sniffing: true,
            ..RoutingPrefs::default()
        };
        let preview = imported.preview_rule_import(&exported).expect("preview");
        assert_eq!(preview.added(), 1);
        preview.apply(&mut imported);
        assert_eq!(
            imported.rules[0].resolved_conditions().protocol,
            Some(RuleProtocol::Http)
        );
        assert_eq!(imported.rules[0].fixed_node_id, None);

        let mut target = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            sniffing: true,
            ..RoutingPrefs::default()
        };
        let target_id = target
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:bound.example.test".into()],
                    protocol: Some(RuleProtocol::Http),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("bound rule");
        target
            .rules
            .iter_mut()
            .find(|rule| rule.id == target_id)
            .expect("target rule")
            .fixed_node_id = Some("node-a".to_owned());
        let update = r#"[
          {"kind":"domain","pattern":"full:bound.example.test","action":"block","protocol":"http"},
          {"kind":"domain","pattern":"full:unsigned.example.test","action":"proxy","protocol":"tls"}
        ]"#;
        let preview = target.preview_rule_import(update).expect("update preview");
        assert_eq!(preview.updated(), 0);
        assert_eq!(preview.invalid(), 1, "同条件固定节点规则导入视为冲突");
        assert_eq!(preview.added(), 1);
        assert!(
            matches!(&preview.items[0].status, RuleImportStatus::Invalid(reason) if reason.contains("固定"))
        );
        assert!(preview.items[0].detail.contains("冲突"));
        let summary = preview.apply(&mut target);
        assert_eq!(summary.updated, 0);
        assert_eq!(summary.added, 1);
        assert!(summary.skipped >= 1);
        let updated = target
            .rules
            .iter()
            .find(|rule| rule.id == target_id)
            .expect("updated rule");
        assert_eq!(updated.action, RuleAction::Proxy);
        assert_eq!(
            updated.fixed_node_id.as_deref(),
            Some("node-a"),
            "导入不覆盖绑定"
        );
        assert_eq!(updated.conditions.protocol, Some(RuleProtocol::Http));
        let imported_new = target
            .rules
            .iter()
            .find(|rule| rule.pattern == "full:unsigned.example.test")
            .expect("imported");
        assert_eq!(imported_new.conditions.protocol, Some(RuleProtocol::Tls));
        assert_eq!(imported_new.fixed_node_id, None);

        let mut forged = RuleImportPreview::default();
        forged.items.push(RuleImportItem {
            position: 1,
            kind: Some(RuleKind::Domain),
            pattern: "full:bound.example.test".into(),
            action: Some(RuleAction::Block),
            enabled: true,
            status: RuleImportStatus::Update,
            detail: String::new(),
            conditions: target
                .rules
                .iter()
                .find(|rule| rule.id == target_id)
                .expect("fixed rule")
                .conditions
                .clone(),
        });
        let before = target.clone();
        let summary = forged.apply(&mut target);
        assert_eq!(summary.updated, 0, "apply 二次保护跳过固定节点规则");
        assert_eq!(summary.skipped, 1);
        assert_eq!(target, before);

        let with_fixed_field = r#"[{"kind":"domain","pattern":"full:x.example.test","action":"proxy","protocol":"http","fixed_node_id":"node-a"}]"#;
        let preview = target
            .preview_rule_import(with_fixed_field)
            .expect("preview with forbidden field");
        assert_eq!(preview.invalid(), 1, "导入不能携带固定节点绑定");
        assert_eq!(preview.added(), 0);

        let invalid_udp = r#"[{"kind":"domain","pattern":"full:udp.example.test","action":"proxy","protocol":"http","network":"udp"}]"#;
        let preview = target
            .preview_rule_import(invalid_udp)
            .expect("preview udp");
        assert_eq!(preview.invalid(), 1, "导入同样校验 UDP 冲突");

        let edit_id = target_id.clone();
        target
            .replace_rule_with_conditions(
                &edit_id,
                RuleKind::Domain,
                "full:bound.example.test",
                RuleConditions {
                    domains: Vec::new(),
                    protocol: Some(RuleProtocol::Tls),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("edit protocol");
        let edited = target
            .rules
            .iter()
            .find(|rule| rule.id == edit_id)
            .expect("edited");
        assert_eq!(edited.conditions.protocol, Some(RuleProtocol::Tls));
        assert_eq!(edited.fixed_node_id.as_deref(), Some("node-a"));

        target
            .replace_rule_with_conditions(
                &edit_id,
                RuleKind::Domain,
                "full:bound.example.test",
                RuleConditions {
                    domains: Vec::new(),
                    protocol: Some(RuleProtocol::Tls),
                    ..RuleConditions::default()
                },
                RuleAction::Direct,
            )
            .expect("edit to direct");
        let cleared = target
            .rules
            .iter()
            .find(|rule| rule.id == edit_id)
            .expect("cleared");
        assert_eq!(cleared.action, RuleAction::Direct);
        assert_eq!(cleared.fixed_node_id, None, "非代理动作清除固定节点");
        target.validate().expect("清除绑定后模型校验通过");

        target
            .replace_rule_with_conditions(
                &edit_id,
                RuleKind::Domain,
                "full:bound.example.test",
                RuleConditions {
                    domains: Vec::new(),
                    protocol: Some(RuleProtocol::Tls),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("back to proxy");
        target
            .rules
            .iter_mut()
            .find(|rule| rule.id == edit_id)
            .expect("back to proxy rule")
            .fixed_node_id = Some("node-a".to_owned());

        let json = serde_json::to_string(&target).expect("serialize target");
        let restored: RoutingPrefs = serde_json::from_str(&json).expect("restore target");
        assert!(restored.sniffing);
        assert_eq!(
            restored
                .rules
                .iter()
                .find(|rule| rule.id == edit_id)
                .expect("restored rule")
                .fixed_node_id
                .as_deref(),
            Some("node-a")
        );
    }

    #[test]
    fn protocol_participates_in_shadowing_quality_checks() {
        let mut broad = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            sniffing: true,
            ..RoutingPrefs::default()
        };
        broad
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:shadow.example.test".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Direct,
            )
            .expect("broad");
        let narrow = broad
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:shadow.example.test".into()],
                    protocol: Some(RuleProtocol::Tls),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("narrow protocol");
        assert!(broad.quality_issues().iter().any(|issue| {
            issue.rule_id == narrow
                && issue.code == RuleQualityCode::Duplicate
                && issue.severity == RuleQualitySeverity::Warning
        }));

        let mut reverse = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            sniffing: true,
            ..RoutingPrefs::default()
        };
        reverse
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:shadow.example.test".into()],
                    protocol: Some(RuleProtocol::Tls),
                    ..RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("narrow first");
        let wider_protocol = reverse
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec!["full:shadow.example.test".into()],
                    ..RuleConditions::default()
                },
                RuleAction::Direct,
            )
            .expect("wider protocol later");
        assert!(
            !reverse
                .quality_issues()
                .iter()
                .any(|issue| issue.rule_id == wider_protocol
                    && issue.code == RuleQualityCode::Duplicate),
            "仅匹配 TLS 的规则不能覆盖不限协议规则"
        );
    }
}
