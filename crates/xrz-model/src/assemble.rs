use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use xrz_share::{Flow, Network, Security};

use crate::contract::{
    BLOCK_OUTBOUND_TAG, DIRECT_OUTBOUND_TAG, HTTP_INBOUND_TAG, PROXY_OUTBOUND_TAG,
    SOCKS_INBOUND_TAG,
};
use crate::node::Node;
use crate::routing::{DefaultOutbound, DnsPrefs, RoutingMode, RoutingPrefs, RuleAction};
use crate::settings::{LogLevel, Settings, validate_local_ports};

#[derive(Clone, PartialEq, Eq)]
pub struct AssembledConfig {
    pub json: Value,
    pub socks_port: u16,
    pub http_port: u16,
    pub api_addr: String,
    pub token: String,
    pub log_level: LogLevel,
}

impl fmt::Debug for AssembledConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut json = self.json.clone();
        if let Some(token) = json.get_mut("api").and_then(|api| api.get_mut("token")) {
            *token = Value::String("***".to_owned());
        }
        f.debug_struct("AssembledConfig")
            .field("json", &json)
            .field("socks_port", &self.socks_port)
            .field("http_port", &self.http_port)
            .field("api_addr", &self.api_addr)
            .field("token", &"***")
            .field("log_level", &self.log_level)
            .finish()
    }
}

#[derive(Debug)]
pub enum AssembleError {
    NoNode,
    MissingPublicKey,
    PortProbe(std::io::Error),
    InvalidPorts(String),
    InvalidRouting(String),
    MissingFixedNode(String),
}

fn probe_reason(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::AddrInUse => "端口已被其它程序占用".to_owned(),
        std::io::ErrorKind::PermissionDenied => "没有监听该端口的权限".to_owned(),
        std::io::ErrorKind::AddrNotAvailable => "本机没有可用的网络地址".to_owned(),
        std::io::ErrorKind::InvalidInput => "端口或地址无效".to_owned(),
        std::io::ErrorKind::Unsupported => "当前平台不支持该端口探测方式".to_owned(),
        _ => match error.raw_os_error() {
            Some(code) => format!("系统错误（错误码 {code}）"),
            None => "系统未给出可读原因".to_owned(),
        },
    }
}

impl std::fmt::Display for AssembleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoNode => write!(f, "还没有可用节点——先导入一条分享链接"),
            Self::MissingPublicKey => write!(f, "REALITY 节点缺少公钥（pbk）"),
            Self::PortProbe(e) => write!(f, "控制面端口探测失败：{}", probe_reason(e)),
            Self::InvalidPorts(message) => write!(f, "本地入站端口不可用：{message}"),
            Self::InvalidRouting(message) => write!(f, "分流规则不可用：{message}"),
            Self::MissingFixedNode(message) => write!(f, "固定出口不可用：{message}"),
        }
    }
}

impl std::error::Error for AssembleError {}

pub fn assemble(
    node: Option<&Node>,
    settings: &Settings,
) -> Result<AssembledConfig, AssembleError> {
    assemble_with_nodes(node, settings, &[])
}

pub fn assemble_with_nodes(
    node: Option<&Node>,
    settings: &Settings,
    nodes: &[Node],
) -> Result<AssembledConfig, AssembleError> {
    let mut config = traffic_config(node, settings, nodes)?;
    let api_port = if settings.api_port != 0 {
        settings.api_port
    } else {
        probe_free_port().map_err(AssembleError::PortProbe)?
    };
    let api_addr = format!("127.0.0.1:{api_port}");
    let token = random_token();
    config["api"] = json!({ "listen": api_addr, "token": token });
    Ok(AssembledConfig {
        json: config,
        socks_port: settings.socks_port,
        http_port: settings.http_port,
        api_addr,
        token,
        log_level: settings.log_level,
    })
}

pub fn traffic_matches_launch(
    node: Option<&Node>,
    settings: &Settings,
    nodes: &[Node],
    launch: &Value,
) -> Result<bool, AssembleError> {
    let expected = traffic_config(node, settings, nodes)?;
    Ok(["inbounds", "outbounds", "routing", "dns"]
        .into_iter()
        .all(|key| launch.get(key) == expected.get(key)))
}

fn traffic_config(
    node: Option<&Node>,
    settings: &Settings,
    nodes: &[Node],
) -> Result<Value, AssembleError> {
    let node = node.ok_or(AssembleError::NoNode)?;

    validate_local_ports(settings.socks_port, settings.http_port)
        .map_err(AssembleError::InvalidPorts)?;

    let rules_mode = settings.routing.mode == RoutingMode::Rules;
    if rules_mode {
        settings
            .routing
            .validate()
            .map_err(AssembleError::InvalidRouting)?;
    }
    settings
        .routing
        .validate_node_refs(nodes)
        .map_err(AssembleError::MissingFixedNode)?;
    let fixed_tags = if rules_mode {
        settings.routing.fixed_outbound_index()
    } else {
        HashMap::new()
    };

    let socks_port = settings.socks_port;
    let http_port = settings.http_port;

    let proxy = assemble_outbound(node)?;
    let direct = json!({
        "tag": DIRECT_OUTBOUND_TAG,
        "protocol": "freedom",
        "settings": {},
    });
    let block = json!({
        "tag": BLOCK_OUTBOUND_TAG,
        "protocol": "blackhole",
        "settings": {},
    });
    let mut outbounds = match settings.routing.default_outbound_for_mode() {
        DefaultOutbound::Proxy => vec![proxy, direct, block],
        DefaultOutbound::Direct => vec![direct, proxy, block],
    };
    if rules_mode {
        outbounds.extend(assemble_fixed_outbounds(
            &settings.routing,
            nodes,
            &fixed_tags,
        )?);
    }
    let mut config = json!({
        "inbounds": [
            {
                "listen": "127.0.0.1",
                "port": socks_port,
                "protocol": "socks",
                "tag": SOCKS_INBOUND_TAG,
                "settings": {},
            },
            {
                "listen": "127.0.0.1",
                "port": http_port,
                "protocol": "http",
                "tag": HTTP_INBOUND_TAG,
                "settings": {},
            },
        ],
        "outbounds": outbounds,
    });
    if rules_mode
        && settings.routing.sniffing
        && let Some(inbounds) = config["inbounds"].as_array_mut()
    {
        for inbound in inbounds {
            inbound["sniffing"] = json!({
                "enabled": true,
                "routeOnly": true,
                "destOverride": ["http", "tls"],
            });
        }
    }
    let domain_strategy = match settings.routing.mode {
        RoutingMode::Rules => settings.routing.domain_strategy.as_config_str(),
        RoutingMode::Global | RoutingMode::Direct => "AsIs",
    };
    let mut routing = json!({ "domainStrategy": domain_strategy });
    if let Some(dir) = &settings.geo_asset_dir {
        routing["geoAssetDir"] = json!(dir.to_string_lossy());
    }
    let rules = assemble_rules(&settings.routing, &fixed_tags)?;
    if !rules.is_empty() {
        routing["rules"] = json!(rules);
    }
    config["routing"] = routing;
    if !settings.dns.is_empty() {
        config["dns"] = assemble_dns(&settings.dns);
    }

    Ok(config)
}

fn combine_port_specs(specs: &[String]) -> Option<String> {
    let items: Vec<&str> = specs
        .iter()
        .map(|spec| spec.trim())
        .filter(|spec| !spec.is_empty())
        .collect();
    (!items.is_empty()).then(|| items.join(","))
}

fn assemble_rules(
    prefs: &RoutingPrefs,
    fixed_tags: &HashMap<String, String>,
) -> Result<Vec<Value>, AssembleError> {
    match prefs.mode {
        RoutingMode::Global => return Ok(Vec::new()),
        RoutingMode::Direct => {
            return Ok(vec![json!({
                "type": "field",
                "outboundTag": crate::contract::DIRECT_OUTBOUND_TAG,
                "port": "1-65535",
            })]);
        }
        RoutingMode::Rules => {}
    }
    let mut rules = Vec::new();
    for rule in prefs.active_rules() {
        let conditions = rule.resolved_conditions();
        let outbound_tag = match (rule.action, rule.fixed_node_id.as_deref()) {
            (RuleAction::Proxy, Some(id)) => fixed_tags.get(id).cloned().ok_or_else(|| {
                AssembleError::MissingFixedNode("固定规则缺少出口标签，不能回退当前节点".to_owned())
            })?,
            (RuleAction::Proxy, None) => rule.action.outbound_tag().to_owned(),
            (_, Some(_)) => {
                return Err(AssembleError::InvalidRouting(
                    "只有代理动作的规则可以指定固定节点".to_owned(),
                ));
            }
            (_, None) => rule.action.outbound_tag().to_owned(),
        };
        let mut obj = json!({
            "type": "field",
            "outboundTag": outbound_tag,
        });
        let mut any = false;
        if !conditions.domains.is_empty() {
            obj["domain"] = json!(conditions.domains);
            any = true;
        }
        if !conditions.ips.is_empty() {
            obj["ip"] = json!(conditions.ips);
            any = true;
        }
        if let Some(ports) = combine_port_specs(&conditions.ports) {
            obj["port"] = json!(ports);
            any = true;
        }
        if let Some(ports) = combine_port_specs(&conditions.source_ports) {
            obj["sourcePort"] = json!(ports);
            any = true;
        }
        if let Some(network) = conditions.network.as_config_str() {
            obj["network"] = json!(network);
            any = true;
        }
        if !conditions.inbound_tags.is_empty() {
            obj["inboundTag"] = json!(conditions.inbound_tags);
            any = true;
        }
        if let Some(protocol) = conditions.protocol {
            obj["protocol"] = json!([protocol.as_config_str()]);
            any = true;
        }
        if any {
            rules.push(obj);
        }
    }
    Ok(rules)
}

fn assemble_fixed_outbounds(
    prefs: &RoutingPrefs,
    nodes: &[Node],
    fixed_tags: &HashMap<String, String>,
) -> Result<Vec<Value>, AssembleError> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut outbounds = Vec::new();
    for rule in &prefs.rules {
        if !rule.enabled {
            continue;
        }
        let Some(id) = rule.fixed_node_id.as_deref() else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let tag = fixed_tags.get(id).ok_or_else(|| {
            AssembleError::MissingFixedNode("固定规则缺少出口标签，不能回退当前节点".to_owned())
        })?;
        let node = nodes
            .iter()
            .find(|node| node.id == id)
            .ok_or_else(|| AssembleError::MissingFixedNode("规则引用的节点不存在".to_owned()))?;
        outbounds.push(assemble_outbound_with_tag(node, tag)?);
    }
    Ok(outbounds)
}

pub fn fixed_outbounds_changed(
    routing: &RoutingPrefs,
    nodes: &[Node],
    running: &serde_json::Value,
) -> bool {
    if routing.mode != RoutingMode::Rules {
        return false;
    }
    let fixed_tags = routing.fixed_outbound_index();
    if fixed_tags.is_empty() {
        return false;
    }
    let Ok(assembled) = assemble_fixed_outbounds(routing, nodes, &fixed_tags) else {
        return true;
    };
    if assembled.is_empty() {
        return false;
    }
    let Some(running_outbounds) = running.get("outbounds").and_then(Value::as_array) else {
        return true;
    };
    assembled.iter().any(|outbound| {
        let Some(tag) = outbound.get("tag").and_then(Value::as_str) else {
            return true;
        };
        running_outbounds
            .iter()
            .find(|running| running.get("tag").and_then(Value::as_str) == Some(tag))
            .is_none_or(|running| running != outbound)
    })
}

fn normalize_dns_scheme(address: &str) -> String {
    let trimmed = address.trim();
    match trimmed.split_once("://") {
        Some((scheme, rest)) => format!("{}://{rest}", scheme.to_ascii_lowercase()),
        None => trimmed.to_owned(),
    }
}

pub fn assemble_dns(prefs: &DnsPrefs) -> Value {
    let servers: Vec<Value> = prefs
        .servers
        .iter()
        .map(|server| {
            let mut obj = json!({ "address": normalize_dns_scheme(&server.address) });
            let domains = crate::routing::normalize_domains(server.domains.clone());
            if !domains.is_empty() {
                obj["domains"] = json!(domains);
            }
            if server.skip_fallback {
                obj["skipFallback"] = json!(true);
            }
            obj
        })
        .collect();
    let mut dns = json!({
        "servers": servers,
        "queryStrategy": prefs.query_strategy.as_config_str(),
    });
    if !prefs.hosts.is_empty() {
        let mut hosts = serde_json::Map::new();
        for host in &prefs.hosts {
            let value = if host.ips.len() == 1 {
                json!(host.ips[0])
            } else {
                json!(host.ips)
            };
            hosts.insert(host.domain.clone(), value);
        }
        dns["hosts"] = Value::Object(hosts);
    }
    if prefs.disable_cache {
        dns["disableCache"] = json!(true);
    }
    dns
}

fn set_non_empty(obj: &mut Value, key: &str, val: Option<&str>) {
    if let Some(text) = val.filter(|text| !text.is_empty()) {
        obj[key] = json!(text);
    }
}

fn assemble_outbound(node: &Node) -> Result<Value, AssembleError> {
    assemble_outbound_with_tag(node, PROXY_OUTBOUND_TAG)
}

fn assemble_outbound_with_tag(node: &Node, tag: &str) -> Result<Value, AssembleError> {
    let mut user = json!({ "id": node.uuid, "encryption": "none" });
    if node.flow != Flow::None {
        user["flow"] = json!(node.flow.as_config_str());
    }

    let mut stream = json!({
        "network": node.network.as_config_str(),
        "security": node.security.as_config_str(),
    });
    match &node.security {
        Security::Reality => {
            let reality = node
                .reality
                .as_ref()
                .ok_or(AssembleError::MissingPublicKey)?;
            let pbk = reality
                .public_key
                .as_deref()
                .filter(|k| !k.is_empty())
                .ok_or(AssembleError::MissingPublicKey)?;
            let mut obj = json!({ "publicKey": pbk });
            set_non_empty(&mut obj, "fingerprint", Some(reality.fingerprint.as_str()));
            set_non_empty(&mut obj, "shortId", reality.short_id.as_deref());
            set_non_empty(&mut obj, "serverName", reality.server_name.as_deref());
            set_non_empty(&mut obj, "spiderX", reality.spider_x.as_deref());
            if let Some(pq) = reality.post_quantum {
                obj["postQuantum"] = json!(pq);
            }
            set_non_empty(&mut obj, "mldsa65Verify", reality.mldsa65_verify.as_deref());
            set_non_empty(&mut obj, "mldsa65Seed", reality.mldsa65_seed.as_deref());
            stream["realitySettings"] = obj;
        }
        Security::Tls => {
            let tls = node.tls.as_ref();
            let mut obj = json!({});
            set_non_empty(
                &mut obj,
                "serverName",
                tls.and_then(|t| t.server_name.as_deref()),
            );
            let alpn = tls.map(|t| t.alpn.as_slice()).unwrap_or(&[]);
            if !alpn.is_empty() {
                obj["alpn"] = json!(alpn);
            }
            if let Some(allow) = tls.and_then(|t| t.allow_insecure) {
                obj["allowInsecure"] = json!(allow);
            }
            stream["tlsSettings"] = obj;
        }
        Security::None => {}
    }
    if node.network != Network::Tcp {
        let key = match node.network {
            Network::Ws => "wsSettings",
            Network::HttpUpgrade => "httpupgradeSettings",
            Network::Xhttp => "xhttpSettings",
            Network::Tcp => unreachable!("上面已排除"),
        };
        let mut obj = json!({});
        set_non_empty(
            &mut obj,
            "path",
            node.transport.as_ref().and_then(|t| t.path.as_deref()),
        );
        set_non_empty(
            &mut obj,
            "host",
            node.transport.as_ref().and_then(|t| t.host.as_deref()),
        );
        stream[key] = obj;
    }

    Ok(json!({
        "tag": tag,
        "protocol": "vless",
        "settings": { "vnext": [{
            "address": node.address,
            "port": node.port,
            "users": [user],
        }]},
        "streamSettings": stream,
    }))
}

fn probe_free_port() -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

fn random_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let first = {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(n);
        h.finish()
    };
    let second = {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(first);
        h.finish()
    };
    format!("xrz-{first:016x}{second:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::Node;
    use crate::settings::{LogLevel, SysProxyPrefs};
    use xrz_share::parse;

    #[test]
    fn assembled_config_debug_masks_token() {
        let cfg = assemble(Some(&reality_node()), &default_settings()).expect("assemble");
        let text = format!("{cfg:?}");
        assert!(!text.contains(&cfg.token), "{text}");
        assert!(text.contains(r#"token: "***""#), "{text}");
    }

    fn reality_node() -> Node {
        let url = parse(
            "vless://a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b@example.com:443\
             ?type=tcp&security=reality&pbk=SbVKOEMjK0s2lw0U6Wg3Zkca9zNtOOaBjmjGBMn7mmm\
             &sid=6ba85179&sni=www.microsoft.com&fp=firefox&flow=xtls-rprx-vision\
             &spx=%2Fx&postQuantum=1",
        )
        .expect("parse");
        Node::from(url)
    }

    fn default_settings() -> Settings {
        Settings {
            socks_port: 10808,
            api_port: 19527,
            ..Settings::default()
        }
    }

    #[test]
    fn reality_fields_map_one_to_one() {
        let cfg = assemble(Some(&reality_node()), &default_settings()).expect("assemble");
        let outbound = &cfg.json["outbounds"][0];
        assert_eq!(outbound["tag"], PROXY_OUTBOUND_TAG);
        assert_eq!(outbound["protocol"], "vless");
        assert_eq!(outbound["settings"]["vnext"][0]["address"], "example.com");
        assert_eq!(outbound["settings"]["vnext"][0]["port"], 443);
        let user = &outbound["settings"]["vnext"][0]["users"][0];
        assert_eq!(user["id"], "a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b");
        assert_eq!(user["encryption"], "none");
        assert_eq!(user["flow"], "xtls-rprx-vision");
        let stream = &outbound["streamSettings"];
        assert_eq!(stream["network"], "tcp");
        assert_eq!(stream["security"], "reality");
        let reality = &stream["realitySettings"];
        assert_eq!(
            reality["publicKey"],
            "SbVKOEMjK0s2lw0U6Wg3Zkca9zNtOOaBjmjGBMn7mmm"
        );
        assert_eq!(reality["shortId"], "6ba85179");
        assert_eq!(reality["serverName"], "www.microsoft.com");
        assert_eq!(reality["fingerprint"], "firefox");
        assert_eq!(reality["spiderX"], "/x");
        assert_eq!(reality["postQuantum"], true);
    }

    #[test]
    fn conflicting_local_ports_are_rejected_before_the_kernel() {
        let settings = Settings {
            http_port: 10808,
            ..default_settings()
        };
        let error = assemble(Some(&reality_node()), &settings).expect_err("同端口应拒绝装配");
        assert!(
            matches!(&error, AssembleError::InvalidPorts(message) if message.contains("10808")),
            "应为 InvalidPorts 并带上冲突端口：{error}"
        );
    }

    #[test]
    fn socks_and_http_inbounds_use_separate_ports() {
        let cfg = assemble(Some(&reality_node()), &default_settings()).expect("assemble");
        let inbounds = cfg.json["inbounds"].as_array().expect("inbounds");
        assert_eq!(inbounds.len(), 2);
        assert_eq!(inbounds[0]["protocol"], "socks");
        assert_eq!(inbounds[0]["tag"], SOCKS_INBOUND_TAG);
        assert_eq!(inbounds[0]["port"], 10808);
        assert_eq!(inbounds[0]["listen"], "127.0.0.1");
        assert_eq!(inbounds[1]["protocol"], "http");
        assert_eq!(inbounds[1]["tag"], HTTP_INBOUND_TAG);
        assert_eq!(inbounds[1]["port"], cfg.http_port);
        assert_eq!(inbounds[1]["listen"], "127.0.0.1");
        assert_eq!(cfg.http_port, 10809);
    }

    #[test]
    fn json_control_plane_faces_match_metadata() {
        let cfg = assemble(Some(&reality_node()), &default_settings()).expect("assemble");
        assert_eq!(cfg.json["api"]["listen"], cfg.api_addr);
        assert_eq!(cfg.json["api"]["token"], cfg.token);
        assert_eq!(cfg.json["inbounds"][0]["port"], cfg.socks_port);
    }

    #[test]
    fn flow_none_omits_field_and_reality_still_assembles() {
        let url = parse("vless://u@h:443?security=reality&pbk=abc123ef").expect("parse");
        let node = Node::from(url);
        let cfg = assemble(Some(&node), &default_settings()).expect("assemble");
        let user = &cfg.json["outbounds"][0]["settings"]["vnext"][0]["users"][0];
        assert!(user.get("flow").is_none(), "flow None 不写字段：{user}");
        assert_eq!(
            cfg.json["outbounds"][0]["streamSettings"]["realitySettings"]["fingerprint"],
            "chrome"
        );
    }

    #[test]
    fn tls_ws_assembles_tls_and_transport_blocks() {
        let url = parse(
            "vless://u@cdn.example.com:443?type=ws&security=tls&sni=cdn.example.com\
             &alpn=h2,http/1.1&allowInsecure=1&path=%2Fws&host=cdn.example.com",
        )
        .expect("parse");
        let node = Node::from(url);
        let cfg = assemble(Some(&node), &default_settings()).expect("assemble");
        let stream = &cfg.json["outbounds"][0]["streamSettings"];
        assert_eq!(stream["network"], "ws");
        assert_eq!(stream["security"], "tls");
        let tls = &stream["tlsSettings"];
        assert_eq!(tls["serverName"], "cdn.example.com");
        assert_eq!(tls["alpn"], json!(["h2", "http/1.1"]));
        assert_eq!(tls["allowInsecure"], true);
        assert_eq!(stream["wsSettings"]["path"], "/ws");
        assert_eq!(stream["wsSettings"]["host"], "cdn.example.com");
        assert!(stream.get("realitySettings").is_none());
    }

    #[test]
    fn security_none_has_no_stream_settings_blocks() {
        let url = parse("vless://u@h:1").expect("parse");
        let node = Node::from(url);
        let cfg = assemble(Some(&node), &default_settings()).expect("assemble");
        let stream = &cfg.json["outbounds"][0]["streamSettings"];
        assert_eq!(stream["network"], "tcp");
        assert_eq!(stream["security"], "none");
        assert!(stream.get("realitySettings").is_none());
        assert!(stream.get("tlsSettings").is_none());
        assert!(stream.get("wsSettings").is_none());
    }

    #[test]
    fn geo_asset_dir_injected_only_when_set() {
        let node = reality_node();
        let mut settings = default_settings();
        let cfg = assemble(Some(&node), &settings).expect("assemble");
        assert_eq!(cfg.json["routing"]["domainStrategy"], "AsIs");
        assert!(cfg.json["routing"].get("geoAssetDir").is_none());

        settings.geo_asset_dir = Some(std::path::PathBuf::from("/opt/geo"));
        let cfg = assemble(Some(&node), &settings).expect("assemble");
        assert_eq!(cfg.json["routing"]["geoAssetDir"], "/opt/geo");
    }

    #[test]
    fn proxy_stays_first_and_helpers_are_always_injected() {
        let cfg = assemble(Some(&reality_node()), &default_settings()).expect("assemble");
        let outbounds = cfg.json["outbounds"].as_array().expect("outbounds");
        assert_eq!(outbounds.len(), 3);
        assert_eq!(
            outbounds[0]["tag"], PROXY_OUTBOUND_TAG,
            "proxy 必须是缺省路由"
        );
        assert_eq!(outbounds[1]["tag"], DIRECT_OUTBOUND_TAG);
        assert_eq!(outbounds[1]["protocol"], "freedom");
        assert_eq!(outbounds[2]["tag"], BLOCK_OUTBOUND_TAG);
        assert_eq!(outbounds[2]["protocol"], "blackhole");
    }

    #[test]
    fn rules_preserve_order_skip_disabled_and_map_actions() {
        let mut settings = default_settings();
        let mut prefs = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        prefs
            .add_rule(
                crate::routing::RuleKind::Domain,
                "geosite:cn",
                crate::routing::RuleAction::Direct,
            )
            .expect("domain rule");
        prefs
            .add_rule(
                crate::routing::RuleKind::Ip,
                "geoip:openai",
                crate::routing::RuleAction::Proxy,
            )
            .expect("ip rule");
        let disabled = prefs
            .add_rule(
                crate::routing::RuleKind::Port,
                "8080-8081",
                crate::routing::RuleAction::Block,
            )
            .expect("port rule");
        prefs.set_rule_enabled(&disabled, false);
        settings.routing = prefs;

        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        let rules = cfg.json["routing"]["rules"].as_array().expect("rules");
        assert_eq!(rules.len(), 2, "关闭的规则不写入装配产物");
        assert_eq!(rules[0]["domain"], json!(["geosite:cn"]));
        assert_eq!(rules[0]["outboundTag"], DIRECT_OUTBOUND_TAG);
        assert_eq!(rules[1]["ip"], json!(["geoip:openai"]));
        assert_eq!(rules[1]["outboundTag"], PROXY_OUTBOUND_TAG);
        assert_eq!(rules[0]["type"], "field");
    }

    #[test]
    fn global_mode_writes_no_rules_and_keeps_the_table_untouched() {
        let mut settings = default_settings();
        settings
            .routing
            .add_rule(
                crate::routing::RuleKind::Domain,
                "geosite:cn",
                crate::routing::RuleAction::Direct,
            )
            .expect("rule");
        settings.routing.mode = RoutingMode::Global;

        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert!(cfg.json["routing"].get("rules").is_none());
        assert_eq!(settings.routing.rules.len(), 2, "切档不丢规则数据");
    }

    #[test]
    fn direct_mode_writes_a_port_catch_all_to_direct() {
        let mut settings = default_settings();
        settings.routing.mode = RoutingMode::Direct;

        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        let rules = cfg.json["routing"]["rules"].as_array().expect("rules");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0]["type"], "field");
        assert_eq!(rules[0]["port"], json!("1-65535"));
        assert_eq!(rules[0]["outboundTag"], DIRECT_OUTBOUND_TAG);
    }

    #[test]
    fn port_rules_use_the_kernel_string_form() {
        let mut settings = default_settings();
        settings.routing = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        settings
            .routing
            .add_rule(
                crate::routing::RuleKind::Port,
                "443,1000-2000",
                crate::routing::RuleAction::Block,
            )
            .expect("port rule");
        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert_eq!(cfg.json["routing"]["rules"][0]["port"], "443,1000-2000");
        assert!(
            cfg.json["routing"]["rules"][0].get("domain").is_none(),
            "单维度规则不写其他维度"
        );
    }

    #[test]
    fn dns_block_written_only_when_servers_exist() {
        let node = reality_node();
        let mut settings = default_settings();
        let cfg = assemble(Some(&node), &settings).expect("assemble");
        assert!(cfg.json.get("dns").is_none(), "空列表不写 dns 块");

        settings
            .dns
            .add_server("https://dns.example/dns-query", Vec::new(), false)
            .expect("doh");
        settings
            .dns
            .add_server("udp://1.1.1.1:53", vec!["example.com".into()], true)
            .expect("udp");
        settings.dns.query_strategy = crate::routing::QueryStrategy::UseIpv4;
        let cfg = assemble(Some(&node), &settings).expect("assemble");
        let dns = &cfg.json["dns"];
        assert_eq!(dns["queryStrategy"], "UseIPv4");
        assert_eq!(
            dns["servers"][0]["address"],
            "https://dns.example/dns-query"
        );
        assert!(
            dns["servers"][0].get("domains").is_none(),
            "空域名过滤不落键"
        );
        assert_eq!(dns["servers"][1]["domains"], json!(["example.com"]));
        assert_eq!(dns["servers"][1]["skipFallback"], true);
    }

    #[test]
    fn fixed_api_port_is_used_verbatim() {
        let cfg = assemble(Some(&reality_node()), &default_settings()).expect("assemble");
        assert_eq!(cfg.api_addr, "127.0.0.1:19527");
    }

    #[test]
    fn zero_api_port_probes_and_tokens_differ() {
        let mut settings = default_settings();
        settings.api_port = 0;
        let cfg1 = assemble(Some(&reality_node()), &settings).expect("assemble");
        let cfg2 = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert_ne!(cfg1.token, cfg2.token, "每次装配 token 应不同");
        let probed = cfg1.api_addr.strip_prefix("127.0.0.1:").expect("addr");
        assert_ne!(probed, "0", "探测端口不应为 0");
    }

    #[test]
    fn reality_without_public_key_is_rejected_defensively() {
        let mut node = reality_node();
        node.reality.as_mut().expect("reality").public_key = None;
        let err = assemble(Some(&node), &default_settings()).unwrap_err();
        assert!(matches!(err, AssembleError::MissingPublicKey));
    }

    #[test]
    fn log_level_not_in_config_single_source_is_cli() {
        let mut settings = default_settings();
        settings.log_level = LogLevel::Debug;
        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert!(
            cfg.json.get("log").is_none(),
            "日志级别走 CLI，配置不写 log 块"
        );
        assert_eq!(
            cfg.log_level,
            LogLevel::Debug,
            "装配产物携带日志级别，供 spawn 拼 --log-level"
        );
    }

    #[test]
    fn settings_defaults_not_relevant_fields_covered() {
        let settings = Settings {
            sysproxy: SysProxyPrefs {
                enabled: true,
                ..SysProxyPrefs::default()
            },
            ..default_settings()
        };
        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert_eq!(cfg.json["api"]["listen"], "127.0.0.1:19527");
    }

    #[test]
    fn domain_strategy_and_default_outbound_reorder_outbounds() {
        let mut settings = default_settings();
        settings.routing.domain_strategy = crate::routing::DomainStrategy::IpOnDemand;
        settings.routing.default_outbound = crate::routing::DefaultOutbound::Direct;
        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert_eq!(cfg.json["routing"]["domainStrategy"], "IPOnDemand");
        let outbounds = cfg.json["outbounds"].as_array().expect("outbounds");
        assert_eq!(outbounds.len(), 3);
        assert_eq!(outbounds[0]["tag"], DIRECT_OUTBOUND_TAG);
        assert_eq!(outbounds[0]["protocol"], "freedom");
        assert_eq!(outbounds[1]["tag"], PROXY_OUTBOUND_TAG);
        assert_eq!(outbounds[2]["tag"], BLOCK_OUTBOUND_TAG);

        settings.routing.mode = RoutingMode::Global;
        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert_eq!(cfg.json["outbounds"][0]["tag"], PROXY_OUTBOUND_TAG);
        assert_eq!(cfg.json["routing"]["domainStrategy"], "AsIs");
        assert!(cfg.json["routing"].get("rules").is_none());
        assert_eq!(
            settings.routing.domain_strategy,
            crate::routing::DomainStrategy::IpOnDemand,
            "装配不应改写已保存的草稿字段"
        );

        settings.routing.mode = RoutingMode::Direct;
        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert_eq!(cfg.json["outbounds"][0]["tag"], DIRECT_OUTBOUND_TAG);
        assert_eq!(cfg.json["routing"]["domainStrategy"], "AsIs");
        assert_eq!(
            cfg.json["routing"]["rules"][0]["outboundTag"],
            DIRECT_OUTBOUND_TAG
        );
    }

    #[test]
    fn composite_rules_emit_all_kernel_dimensions() {
        let mut settings = default_settings();
        settings.routing = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    domains: vec!["geosite:cn".into(), "domain:example.com".into()],
                    ips: vec!["10.0.0.0/8".into()],
                    ports: vec!["80".into(), "443".into()],
                    source_ports: vec!["1000-2000".into()],
                    network: crate::routing::RuleNetwork::TcpUdp,
                    inbound_tags: vec!["socks-in".into(), "http-in".into()],
                    protocol: None,
                },
                crate::routing::RuleAction::Proxy,
            )
            .expect("composite");
        settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    network: crate::routing::RuleNetwork::Udp,
                    inbound_tags: vec!["http-in".into()],
                    ..crate::routing::RuleConditions::default()
                },
                crate::routing::RuleAction::Block,
            )
            .expect("network only");
        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        let rules = cfg.json["routing"]["rules"].as_array().expect("rules");
        assert_eq!(rules.len(), 2);
        assert_eq!(
            rules[0]["domain"],
            json!(["geosite:cn", "domain:example.com"])
        );
        assert_eq!(rules[0]["ip"], json!(["10.0.0.0/8"]));
        assert_eq!(rules[0]["port"], "80,443");
        assert_eq!(rules[0]["sourcePort"], "1000-2000");
        assert_eq!(rules[0]["network"], "tcp,udp");
        assert_eq!(rules[0]["inboundTag"], json!(["socks-in", "http-in"]));
        assert_eq!(rules[0]["outboundTag"], PROXY_OUTBOUND_TAG);
        assert_eq!(rules[1]["network"], "udp");
        assert_eq!(rules[1]["inboundTag"], json!(["http-in"]));
        assert_eq!(rules[1]["outboundTag"], BLOCK_OUTBOUND_TAG);
        assert!(rules[1].get("domain").is_none());
        assert!(rules[1].get("ip").is_none());
        assert!(rules[1].get("port").is_none());
    }

    #[test]
    fn dns_hosts_disable_cache_and_empty_servers_assemble() {
        let mut dns = DnsPrefs::default();
        assert!(dns.is_empty());
        dns.disable_cache = true;
        dns.add_host("example.com", vec!["1.2.3.4".into(), "2001:db8::1".into()])
            .expect("multi host");
        dns.add_host("geosite:cn", vec!["5.6.7.8".into()])
            .expect("single host");
        let value = assemble_dns(&dns);
        assert_eq!(value["servers"], json!([]));
        assert_eq!(value["queryStrategy"], "UseIP");
        assert_eq!(value["disableCache"], true);
        assert_eq!(
            value["hosts"]["example.com"],
            json!(["1.2.3.4", "2001:db8::1"])
        );
        assert_eq!(value["hosts"]["geosite:cn"], json!("5.6.7.8"));

        let mut settings = default_settings();
        settings.dns = dns;
        let cfg = assemble(Some(&reality_node()), &settings).expect("assemble");
        assert_eq!(cfg.json["dns"], value);

        let mut servers_only = DnsPrefs::default();
        servers_only
            .add_server("UDP://1.1.1.1:53", Vec::new(), false)
            .expect("server");
        servers_only
            .add_server("HTTPS://dns.example/Dns-Query?X=AbC", Vec::new(), false)
            .expect("doh");
        let value = assemble_dns(&servers_only);
        assert_eq!(value["servers"][0]["address"], "udp://1.1.1.1:53");
        assert_eq!(
            value["servers"][1]["address"], "https://dns.example/Dns-Query?X=AbC",
            "只规范化协议名，保留路径和查询大小写"
        );
        assert!(value.get("hosts").is_none());
        assert!(value.get("disableCache").is_none());
    }

    fn fixed_node(id: &str, address: &str) -> Node {
        let mut node = Node::from(
            parse(&format!(
                "vless://22222222-2222-4222-8222-222222222222@{address}:8443"
            ))
            .expect("parse fixed node"),
        );
        node.id = id.to_owned();
        node
    }

    #[test]
    fn sniffing_is_enabled_for_both_inbounds_only_in_rules_mode() {
        let node = reality_node();
        let mut settings = default_settings();
        let cfg = assemble(Some(&node), &settings).expect("default assemble");
        for inbound in cfg.json["inbounds"].as_array().expect("inbounds") {
            assert!(inbound.get("sniffing").is_none(), "默认不嗅探：{inbound}");
        }

        settings.routing.sniffing = true;
        settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    protocol: Some(crate::routing::RuleProtocol::Http),
                    ..crate::routing::RuleConditions::default()
                },
                crate::routing::RuleAction::Proxy,
            )
            .expect("protocol rule");
        let cfg = assemble(Some(&node), &settings).expect("rules sniffing");
        let inbounds = cfg.json["inbounds"].as_array().expect("inbounds");
        assert_eq!(inbounds.len(), 2);
        for inbound in inbounds {
            assert_eq!(inbound["sniffing"]["enabled"], true, "{inbound}");
            assert_eq!(inbound["sniffing"]["routeOnly"], true, "{inbound}");
            assert_eq!(
                inbound["sniffing"]["destOverride"],
                json!(["http", "tls"]),
                "{inbound}"
            );
        }

        settings.routing.mode = RoutingMode::Global;
        let cfg = assemble(Some(&node), &settings).expect("global");
        for inbound in cfg.json["inbounds"].as_array().expect("inbounds") {
            assert!(inbound.get("sniffing").is_none(), "全局不发嗅探：{inbound}");
        }
        settings.routing.mode = RoutingMode::Direct;
        let cfg = assemble(Some(&node), &settings).expect("direct");
        for inbound in cfg.json["inbounds"].as_array().expect("inbounds") {
            assert!(inbound.get("sniffing").is_none(), "直连不发嗅探：{inbound}");
        }
    }

    #[test]
    fn fixed_outbounds_follow_first_reference_and_never_fall_back() {
        let current = reality_node();
        let node_a = fixed_node("node-a", "198.51.100.10");
        let node_b = fixed_node("node-b", "198.51.100.11");
        let nodes = vec![current.clone(), node_a.clone(), node_b.clone()];
        let mut settings = default_settings();
        settings.routing = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            sniffing: true,
            ..RoutingPrefs::default()
        };
        let a1 = settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    domains: vec!["full:a.example.test".into()],
                    protocol: Some(crate::routing::RuleProtocol::Http),
                    ..crate::routing::RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("a1");
        let b1 = settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    domains: vec!["full:b.example.test".into()],
                    ..crate::routing::RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("b1");
        let a2 = settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    domains: vec!["full:a2.example.test".into()],
                    protocol: Some(crate::routing::RuleProtocol::Tls),
                    ..crate::routing::RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("a2");
        let disabled = settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    domains: vec!["full:disabled.example.test".into()],
                    ..crate::routing::RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("disabled");
        settings.routing.set_rule_enabled(&disabled, false);
        for (id, fixed) in [
            (&a1, "node-a"),
            (&b1, "node-b"),
            (&a2, "node-a"),
            (&disabled, "node-b"),
        ] {
            settings
                .routing
                .rules
                .iter_mut()
                .find(|rule| &rule.id == id)
                .expect("rule")
                .fixed_node_id = Some(fixed.to_owned());
        }
        assert_eq!(
            settings.routing.fixed_outbound_tag("node-a").as_deref(),
            Some("fixed-1")
        );
        assert_eq!(
            settings.routing.fixed_outbound_tag("node-b").as_deref(),
            Some("fixed-2")
        );

        let cfg = assemble_with_nodes(Some(&current), &settings, &nodes).expect("fixed assemble");
        let outbounds = cfg.json["outbounds"].as_array().expect("outbounds");
        assert_eq!(outbounds.len(), 5);
        assert_eq!(outbounds[0]["tag"], PROXY_OUTBOUND_TAG);
        assert_eq!(
            outbounds[0]["settings"]["vnext"][0]["address"],
            current.address
        );
        assert_eq!(outbounds[3]["tag"], "fixed-1");
        assert_eq!(
            outbounds[3]["settings"]["vnext"][0]["address"],
            node_a.address
        );
        assert_eq!(outbounds[4]["tag"], "fixed-2");
        assert_eq!(
            outbounds[4]["settings"]["vnext"][0]["address"],
            node_b.address
        );
        let rules = cfg.json["routing"]["rules"].as_array().expect("rules");
        assert_eq!(rules.len(), 3, "停用规则不写入");
        assert_eq!(rules[0]["outboundTag"], "fixed-1");
        assert_eq!(rules[0]["protocol"], json!(["http"]));
        assert_eq!(rules[1]["outboundTag"], "fixed-2");
        assert_eq!(rules[2]["outboundTag"], "fixed-1");
        assert_eq!(rules[2]["protocol"], json!(["tls"]));

        let partial = vec![current.clone(), node_b.clone()];
        let error = assemble_with_nodes(Some(&current), &settings, &partial)
            .expect_err("缺失固定节点不能回落");
        assert!(
            matches!(error, AssembleError::MissingFixedNode(_)),
            "{error}"
        );
        let error = assemble(Some(&current), &settings).expect_err("旧入口也不能静默降级");
        assert!(
            matches!(error, AssembleError::MissingFixedNode(_)),
            "{error}"
        );
    }

    #[test]
    fn non_rules_modes_emit_no_fixed_outbounds_and_rules_require_sniffing() {
        let current = reality_node();
        let node_a = fixed_node("node-a", "198.51.100.10");
        let nodes = vec![current.clone(), node_a];
        let mut settings = default_settings();
        settings.routing = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            sniffing: false,
            ..RoutingPrefs::default()
        };
        let id = settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    protocol: Some(crate::routing::RuleProtocol::Http),
                    ..crate::routing::RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("protocol rule");
        settings
            .routing
            .rules
            .iter_mut()
            .find(|rule| rule.id == id)
            .expect("rule")
            .fixed_node_id = Some("node-a".to_owned());
        let error = assemble_with_nodes(Some(&current), &settings, &nodes)
            .expect_err("启用协议规则要求嗅探");
        assert!(matches!(error, AssembleError::InvalidRouting(_)), "{error}");

        settings.routing.sniffing = true;
        let cfg = assemble_with_nodes(Some(&current), &settings, &nodes).expect("rules");
        assert_eq!(cfg.json["outbounds"].as_array().map(Vec::len), Some(4));
        assert_eq!(cfg.json["inbounds"][0]["sniffing"]["enabled"], true);

        for mode in [RoutingMode::Global, RoutingMode::Direct] {
            settings.routing.mode = mode;
            let cfg = assemble_with_nodes(Some(&current), &settings, &nodes).expect("non-rules");
            let outbounds = cfg.json["outbounds"].as_array().expect("outbounds");
            assert_eq!(outbounds.len(), 3, "{mode:?} 不生成额外出口");
            assert!(
                outbounds.iter().all(|outbound| !outbound["tag"]
                    .as_str()
                    .is_some_and(|tag| tag.starts_with("fixed-"))),
                "{mode:?} 不应输出固定出口"
            );
            for inbound in cfg.json["inbounds"].as_array().expect("inbounds") {
                assert!(inbound.get("sniffing").is_none(), "{mode:?} 不发嗅探");
            }
        }
    }

    #[test]
    fn fixed_node_missing_on_disabled_rule_is_also_rejected() {
        let current = reality_node();
        let mut settings = default_settings();
        let id = settings
            .routing
            .add_rule(
                crate::routing::RuleKind::Domain,
                "geosite:cn",
                RuleAction::Proxy,
            )
            .expect("rule");
        let rule = settings
            .routing
            .rules
            .iter_mut()
            .find(|rule| rule.id == id)
            .expect("rule");
        rule.enabled = false;
        rule.fixed_node_id = Some("missing-node".to_owned());
        let error = assemble_with_nodes(Some(&current), &settings, std::slice::from_ref(&current))
            .expect_err("停用规则引用的缺失节点也要拒绝");
        assert!(
            matches!(error, AssembleError::MissingFixedNode(_)),
            "{error}"
        );
    }

    #[test]
    fn fixed_rule_missing_tag_never_falls_back_to_proxy() {
        let current = reality_node();
        let mut settings = default_settings();
        let id = settings
            .routing
            .add_rule(
                crate::routing::RuleKind::Domain,
                "geosite:cn",
                RuleAction::Proxy,
            )
            .expect("rule");
        settings
            .routing
            .rules
            .iter_mut()
            .find(|rule| rule.id == id)
            .expect("rule")
            .fixed_node_id = Some("node-a".to_owned());
        let error = assemble_rules(&settings.routing, &HashMap::new())
            .expect_err("固定规则缺少标签时不能回退 proxy");
        assert!(
            matches!(error, AssembleError::MissingFixedNode(_)),
            "{error}"
        );

        let mut invalid = settings.clone();
        invalid
            .routing
            .rules
            .iter_mut()
            .find(|rule| rule.id == id)
            .expect("rule")
            .action = RuleAction::Direct;
        let nodes = vec![current.clone(), fixed_node("node-a", "198.51.100.10")];
        let error = assemble_with_nodes(Some(&current), &invalid, &nodes)
            .expect_err("非代理动作不能绑定固定节点");
        assert!(matches!(error, AssembleError::InvalidRouting(_)), "{error}");
    }

    #[test]
    fn fixed_outbounds_changed_ignores_rename_and_detects_parameter_change() {
        let current = reality_node();
        let mut fixed = fixed_node("node-a", "198.51.100.10");
        let mut settings = default_settings();
        settings.routing = RoutingPrefs {
            mode: RoutingMode::Rules,
            rules: Vec::new(),
            ..RoutingPrefs::default()
        };
        let id = settings
            .routing
            .add_rule_with_conditions(
                crate::routing::RuleConditions {
                    domains: vec!["full:fixed.example.test".into()],
                    ..crate::routing::RuleConditions::default()
                },
                RuleAction::Proxy,
            )
            .expect("rule");
        settings
            .routing
            .rules
            .iter_mut()
            .find(|rule| rule.id == id)
            .expect("rule")
            .fixed_node_id = Some("node-a".to_owned());
        let nodes = vec![current.clone(), fixed.clone()];
        let running =
            assemble_with_nodes(Some(&current), &settings, &nodes).expect("assemble running");
        assert!(!fixed_outbounds_changed(
            &settings.routing,
            &nodes,
            &running.json
        ));

        fixed.name = "改名后的节点".to_owned();
        let renamed_nodes = vec![current.clone(), fixed.clone()];
        assert!(
            !fixed_outbounds_changed(&settings.routing, &renamed_nodes, &running.json),
            "仅改名不改变固定出站 JSON"
        );

        fixed.address = "198.51.100.99".to_owned();
        let address_nodes = vec![current.clone(), fixed.clone()];
        assert!(
            fixed_outbounds_changed(&settings.routing, &address_nodes, &running.json),
            "地址变化应视为固定出站变化"
        );

        fixed.address = "198.51.100.10".to_owned();
        fixed.port = 9443;
        let port_nodes = vec![current.clone(), fixed.clone()];
        assert!(
            fixed_outbounds_changed(&settings.routing, &port_nodes, &running.json),
            "端口变化应视为固定出站变化"
        );

        let missing_node = vec![current.clone()];
        assert!(
            fixed_outbounds_changed(&settings.routing, &missing_node, &running.json),
            "装配失败视为固定出站变化"
        );
        let mut missing_tag = running.json.clone();
        missing_tag["outbounds"]
            .as_array_mut()
            .expect("outbounds")
            .retain(|outbound| outbound["tag"] != "fixed-1");
        assert!(
            fixed_outbounds_changed(&settings.routing, &nodes, &missing_tag),
            "运行配置缺少固定出站标签视为变化"
        );

        let mut global = settings.clone();
        global.routing.mode = RoutingMode::Global;
        assert!(!fixed_outbounds_changed(
            &global.routing,
            &nodes,
            &missing_tag
        ));
        let mut disabled = settings.clone();
        disabled.routing.rules[0].enabled = false;
        assert!(!fixed_outbounds_changed(
            &disabled.routing,
            &nodes,
            &missing_tag
        ));
    }
}
