pub mod assemble;
pub mod contract;
pub mod filter;
pub mod geo;
pub mod node;
pub mod routing;
pub mod settings;
pub mod store;

pub use assemble::{
    AssembleError, AssembledConfig, assemble, assemble_dns, assemble_with_nodes,
    fixed_outbounds_changed,
};
pub use contract::{
    BLOCK_OUTBOUND_TAG, DIRECT_OUTBOUND_TAG, HTTP_INBOUND_TAG, LOCAL_INBOUND_TAGS,
    PROXY_OUTBOUND_TAG, SOCKS_INBOUND_TAG,
};
pub use filter::filter_nodes;
pub use geo::{GeoAssets, GeoFile};

pub use node::{Node, new_id};
pub use routing::{
    DefaultOutbound, DnsHost, DnsPrefs, DnsServer, DomainStrategy, PresetRule, QueryStrategy,
    RULE_PRESETS, RoutingMode, RoutingPrefs, RoutingRule, RuleAction, RuleConditions, RuleKind,
    RuleNetwork, RulePreset, RuleProtocol, RuleQualityCode, RuleQualityIssue, RuleQualitySeverity,
};
pub use settings::{
    ConsoleView, KernelConfigValues, KernelToken, LogLevel, Settings, SysProxyPrefs,
    SysProxyProtocols, validate_geo_asset_dir, validate_local_ports,
};
pub use store::{CorruptFallback, Store, write_private};

pub use xrz_share::{
    Flow, Network, RealitySettings, Security, TlsSettings, TransportSettings, default_bypass,
};
