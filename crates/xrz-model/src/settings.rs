use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::geo::GeoSource;
use crate::routing::{DnsPrefs, RoutingPrefs};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogLevel {
    Debug,
    Info,
    Warning,
    Error,
}

impl LogLevel {
    pub fn as_cli_str(&self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SysProxyProtocols {
    pub http: bool,
    pub https: bool,
    pub socks: bool,
}

impl Default for SysProxyProtocols {
    fn default() -> Self {
        Self {
            http: true,
            https: true,
            socks: true,
        }
    }
}

impl SysProxyProtocols {
    pub fn is_last_on(&self, on: bool) -> bool {
        let count = [self.http, self.https, self.socks]
            .into_iter()
            .filter(|enabled| *enabled)
            .count();
        on && count == 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SysProxyPrefs {
    pub enabled: bool,
    pub pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_fingerprint: Option<String>,
    pub protocols: SysProxyProtocols,
    pub bypass: Vec<String>,
}

impl Default for SysProxyPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            pending: false,
            applied_fingerprint: None,
            protocols: SysProxyProtocols::default(),
            bypass: xrz_share::default_bypass(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct KernelToken(String);

impl KernelToken {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Debug for KernelToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KernelToken(***)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProbeMode {
    #[default]
    Full,
    Quick,
    TunnelExit,
}

impl ProbeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "完整",
            Self::Quick => "快速",
            Self::TunnelExit => "经隧道检测出口",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Full => "ICMP + TCP + 隧道，逐层给出结论",
            Self::Quick => "TCP + 隧道，跳过系统 ping",
            Self::TunnelExit => "隧道层改为访问公共端点，检测真实出口",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbePrefs {
    pub mode: ProbeMode,
}

impl Default for ProbePrefs {
    fn default() -> Self {
        Self {
            mode: ProbeMode::Full,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleView {
    #[default]
    Default,
    Advanced,
}

impl ConsoleView {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "默认视图",
            Self::Advanced => "高级视图",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontMode {
    System,
    Custom,
    #[default]
    #[serde(other)]
    Modern,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    Light,
    Dark,
    #[default]
    #[serde(other)]
    System,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontPrefs {
    pub mode: FontMode,
    pub chinese: String,
    pub latin: String,
    pub mono: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Preview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub update_channel: UpdateChannel,
    pub socks_port: u16,
    #[serde(default = "default_http_port")]
    pub http_port: u16,
    pub api_port: u16,
    pub log_level: LogLevel,
    pub geo_asset_dir: Option<std::path::PathBuf>,
    pub routing: crate::routing::RoutingPrefs,
    pub dns: crate::routing::DnsPrefs,
    pub sysproxy: SysProxyPrefs,
    pub current_node: Option<crate::node::NodeId>,
    pub auto_connect: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    pub background_alerts: bool,
    #[serde(default = "default_accent")]
    pub accent: String,
    pub appearance: AppearanceMode,
    pub fonts: FontPrefs,
    pub kernel_token: Option<KernelToken>,
    pub probe: ProbePrefs,
    pub geo_source: GeoSource,
    #[serde(default)]
    pub console_view: ConsoleView,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            update_channel: UpdateChannel::default(),
            socks_port: 10808,
            http_port: default_http_port(),
            api_port: 0,
            log_level: LogLevel::Info,
            geo_asset_dir: None,
            routing: crate::routing::RoutingPrefs::default(),
            dns: crate::routing::DnsPrefs::default(),
            sysproxy: SysProxyPrefs::default(),
            current_node: None,
            auto_connect: false,
            start_minimized: false,
            close_to_tray: true,
            background_alerts: true,
            accent: default_accent(),
            appearance: AppearanceMode::default(),
            fonts: FontPrefs::default(),
            kernel_token: None,
            probe: ProbePrefs::default(),
            geo_source: GeoSource::default(),
            console_view: ConsoleView::default(),
        }
    }
}

fn default_accent() -> String {
    "sage".to_owned()
}

fn default_http_port() -> u16 {
    10809
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelConfigValues {
    pub socks_port: u16,
    pub http_port: u16,
    pub log_level: LogLevel,
    pub geo_asset_dir: Option<PathBuf>,
    pub routing: RoutingPrefs,
    pub dns: DnsPrefs,
}

impl KernelConfigValues {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            socks_port: settings.socks_port,
            http_port: settings.http_port,
            log_level: settings.log_level,
            geo_asset_dir: settings.geo_asset_dir.clone(),
            routing: settings.routing.clone(),
            dns: settings.dns.clone(),
        }
    }

    pub fn apply_to(&self, settings: &mut Settings) {
        settings.socks_port = self.socks_port;
        settings.http_port = self.http_port;
        settings.log_level = self.log_level;
        settings.geo_asset_dir = self.geo_asset_dir.clone();
        settings.routing = self.routing.clone();
        settings.dns = self.dns.clone();
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_local_ports(self.socks_port, self.http_port)?;
        if let Some(dir) = &self.geo_asset_dir {
            validate_geo_asset_dir(dir)?;
        }
        self.routing.validate()?;
        self.dns.validate()
    }
}

pub fn validate_geo_asset_dir(dir: &Path) -> Result<(), String> {
    match std::fs::metadata(dir) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(format!("geo 资产目录不是目录：{}", dir.display())),
        Err(_) => Err(format!("geo 资产目录不存在：{}", dir.display())),
    }
}

pub fn validate_local_ports(socks_port: u16, http_port: u16) -> Result<(), String> {
    if socks_port == 0 || http_port == 0 {
        return Err("本地端口需在 1–65535 之间".to_owned());
    }
    if socks_port == http_port {
        return Err(format!("SOCKS5 与 HTTP 不能共用端口 {socks_port}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_design() {
        let s = Settings::default();
        assert_eq!(s.socks_port, 10808);
        assert_eq!(s.http_port, 10809);
        assert_eq!(s.api_port, 0);
        assert_eq!(s.log_level, LogLevel::Info);
        assert!(!s.sysproxy.enabled);
        assert_eq!(s.sysproxy.protocols, SysProxyProtocols::default());
        assert_eq!(s.sysproxy.bypass, xrz_share::default_bypass());
        assert!(!s.auto_connect);
        assert!(!s.start_minimized);
        assert!(s.close_to_tray);
        assert!(s.kernel_token.is_none());
        assert!(s.current_node.is_none());
        assert_eq!(s.probe.mode, ProbeMode::Full);
        assert_eq!(s.geo_source, GeoSource::default());
        assert_eq!(s.console_view, ConsoleView::Default);
        assert_eq!(s.update_channel, super::UpdateChannel::Stable);
    }

    #[test]
    fn kernel_token_serializes_plain_but_stays_out_of_debug() {
        let token = KernelToken::new("ghp_example");
        let json = serde_json::to_string(&token).expect("serialize");
        assert_eq!(json, "\"ghp_example\"", "按普通字符串落盘");
        let restored: KernelToken = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored, token);

        let debug = format!("{token:?}");
        assert!(
            !debug.contains("ghp_example"),
            "Debug 不应带出 token：{debug}"
        );
        assert!(KernelToken::new("   ").is_empty());
    }

    #[test]
    fn close_to_tray_false_round_trips_through_json() {
        let saved = serde_json::to_string(&Settings {
            close_to_tray: false,
            ..Settings::default()
        })
        .expect("序列化设置");
        let restored: Settings = serde_json::from_str(&saved).expect("重读设置");
        assert!(!restored.close_to_tray);
    }

    #[test]
    fn legacy_settings_without_http_port_use_default() {
        let legacy = r#"{"socks_port":10808,"api_port":0,"log_level":"Info",
            "geo_asset_dir":null,"sysproxy":{"enabled":false},
            "current_node":null,"auto_connect":false}"#;
        let settings: Settings = serde_json::from_str(legacy).expect("旧设置应可反序列化");
        assert_eq!(settings.http_port, 10809);
        assert_eq!(settings.probe.mode, ProbeMode::Full, "探测档位缺省完整");
    }

    #[test]
    fn legacy_settings_fill_new_fields_with_defaults() {
        let legacy = r#"{"socks_port":10810,"http_port":10811,"api_port":0,
            "log_level":"Warning","geo_asset_dir":null,
            "sysproxy":{"enabled":true},"current_node":null}"#;
        let settings: Settings = serde_json::from_str(legacy).expect("旧设置应可反序列化");
        assert_eq!(settings.socks_port, 10810);
        assert_eq!(settings.http_port, 10811);
        assert_eq!(settings.log_level, LogLevel::Warning);
        assert!(settings.sysproxy.enabled, "已有标记不应被默认值覆盖");
        assert_eq!(settings.sysproxy.protocols, SysProxyProtocols::default());
        assert_eq!(settings.sysproxy.bypass, xrz_share::default_bypass());
        assert!(!settings.auto_connect);
        assert!(!settings.start_minimized);
        assert!(settings.close_to_tray);
        assert!(settings.background_alerts);
        assert_eq!(settings.accent, "sage");
        assert_eq!(settings.appearance, AppearanceMode::System);
        let unknown: Settings =
            serde_json::from_str(r#"{"appearance":"future","accent":"honey"}"#).unwrap();
        assert_eq!(unknown.appearance, AppearanceMode::System);
        assert_eq!(unknown.accent, "honey");
        assert_eq!(settings.fonts, FontPrefs::default());
        assert_eq!(
            settings.routing,
            crate::routing::RoutingPrefs::default(),
            "旧设置应补默认规则表"
        );
        assert_eq!(
            settings.routing.domain_strategy,
            crate::routing::DomainStrategy::AsIs
        );
        assert_eq!(
            settings.routing.default_outbound,
            crate::routing::DefaultOutbound::Proxy
        );
        assert!(settings.dns.servers.is_empty(), "旧设置不启用 DNS 块");
        assert!(settings.dns.hosts.is_empty());
        assert!(!settings.dns.disable_cache);
    }

    #[test]
    fn settings_round_trip_keeps_new_routing_and_dns_fields() {
        let mut settings = Settings::default();
        settings.routing.domain_strategy = crate::routing::DomainStrategy::IpOnDemand;
        settings.routing.default_outbound = crate::routing::DefaultOutbound::Direct;
        settings.dns.disable_cache = true;
        settings
            .dns
            .add_host("example.com", vec!["1.2.3.4".into()])
            .expect("host");
        let json = serde_json::to_string(&settings).expect("serialize");
        let restored: Settings = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored, settings);
        assert_eq!(
            restored.routing.domain_strategy,
            crate::routing::DomainStrategy::IpOnDemand
        );
        assert_eq!(
            restored.routing.default_outbound,
            crate::routing::DefaultOutbound::Direct
        );
        assert!(restored.dns.disable_cache);
        assert_eq!(restored.dns.hosts.len(), 1);
    }

    #[test]
    fn protocols_know_when_the_last_one_is_on() {
        let mut protocols = SysProxyProtocols::default();
        assert!(
            protocols.http && protocols.https && protocols.socks,
            "默认三个协议全接管"
        );
        assert!(!protocols.is_last_on(true), "三个都开着时没有最后一个");

        protocols.http = false;
        protocols.https = false;
        assert!(protocols.is_last_on(true), "只留 SOCKS 时它是最后一个");
        assert!(protocols.is_last_on(protocols.socks));
        assert!(!protocols.is_last_on(false));

        protocols.socks = false;
        assert!(
            !(protocols.http || protocols.https || protocols.socks),
            "全关不是可应用的配置"
        );
    }

    #[test]
    fn local_ports_must_be_nonzero_and_distinct() {
        assert_eq!(validate_local_ports(10808, 10809), Ok(()));
        assert!(validate_local_ports(0, 10809).is_err(), "0 不是可监听端口");
        assert!(validate_local_ports(10808, 0).is_err());
        let same = validate_local_ports(10808, 10808).expect_err("同端口应拒绝");
        assert!(same.contains("10808"), "错误信息应给出冲突端口：{same}");
    }

    #[test]
    fn kernel_config_round_trips_through_settings() {
        let settings = Settings {
            socks_port: 10810,
            http_port: 10811,
            log_level: LogLevel::Warning,
            geo_asset_dir: Some(PathBuf::from("/opt/geo")),
            ..Settings::default()
        };
        let values = KernelConfigValues::from_settings(&settings);
        let mut restored = Settings::default();
        values.apply_to(&mut restored);
        assert_eq!(values, KernelConfigValues::from_settings(&restored));
        assert_eq!(values.socks_port, 10810);
        assert_eq!(values.log_level, LogLevel::Warning);
    }

    #[test]
    fn kernel_config_validation_checks_ports_and_geo_dir() {
        let mut values = KernelConfigValues::from_settings(&Settings::default());
        assert_eq!(values.validate(), Ok(()), "默认值应可用（不设 geo 目录）");

        values.http_port = values.socks_port;
        assert!(values.validate().is_err(), "同端口应被拒");

        values.http_port = 10809;
        values.geo_asset_dir = Some(PathBuf::from("/definitely/not/a/real/dir"));
        values.validate().expect_err("不存在的目录应被拒");

        let file = std::env::temp_dir().join(format!("xrz-geo-file-{}", std::process::id()));
        std::fs::write(&file, b"x").expect("写临时文件");
        values.geo_asset_dir = Some(file.clone());
        values.validate().expect_err("文件不是目录");
        let _ = std::fs::remove_file(file);

        let dir = std::env::temp_dir();
        values.geo_asset_dir = Some(dir);
        assert_eq!(values.validate(), Ok(()));

        values.routing.rules.push(crate::routing::RoutingRule {
            id: "bad".into(),
            kind: crate::routing::RuleKind::Port,
            pattern: "9000-8000".into(),
            action: crate::routing::RuleAction::Proxy,
            enabled: true,
            conditions: crate::routing::RuleConditions::default(),
            fixed_node_id: None,
        });
        values.validate().expect_err("倒置端口区间应被拒");

        values.routing.rules.clear();
        values.dns.servers.push(crate::routing::DnsServer {
            address: "  ".into(),
            domains: Vec::new(),
            skip_fallback: false,
        });
        values.validate().expect_err("空 DNS 地址应被拒");
        values.dns.servers.clear();
        values.dns.hosts.push(crate::routing::DnsHost {
            domain: "example.com".into(),
            ips: vec!["not-an-ip".into()],
        });
        values.validate().expect_err("hosts 非 IP 值应被拒");
    }

    #[test]
    fn log_level_cli_words_match_kernel_cli() {
        assert_eq!(LogLevel::Warning.as_cli_str(), "warning");
        assert_eq!(LogLevel::Info.as_cli_str(), "info");
    }
}
