use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use xrz_share::{Flow, Network, Security, TlsSettings, TransportSettings, VlessUrl, generate};

pub type NodeId = String;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub uuid: String,
    pub flow: Flow,
    pub network: Network,
    pub security: Security,
    pub reality: Option<xrz_share::RealitySettings>,
    pub tls: Option<TlsSettings>,
    pub transport: Option<TransportSettings>,
    pub note: Option<String>,
}

impl Node {
    pub fn new_id() -> NodeId {
        new_id()
    }
}

pub fn new_id() -> NodeId {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    #[cfg(target_arch = "wasm32")]
    let t: u128 = 0;
    #[cfg(not(target_arch = "wasm32"))]
    let t: u128 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("n{t:016x}{n:04x}")
}

impl From<&VlessUrl> for Node {
    fn from(url: &VlessUrl) -> Self {
        Node {
            id: new_id(),
            name: url
                .name
                .clone()
                .unwrap_or_else(|| format!("{}:{}", url.address, url.port)),
            address: url.address.clone(),
            port: url.port,
            uuid: url.uuid.clone(),
            flow: url.flow.clone(),
            network: url.network.clone(),
            security: url.security.clone(),
            reality: url.reality.clone(),
            tls: url.tls.clone(),
            transport: url.transport.clone(),
            note: None,
        }
    }
}

impl From<VlessUrl> for Node {
    fn from(url: VlessUrl) -> Self {
        Self::from(&url)
    }
}

impl From<&Node> for VlessUrl {
    fn from(node: &Node) -> Self {
        VlessUrl {
            uuid: node.uuid.clone(),
            address: node.address.clone(),
            port: node.port,
            name: Some(node.name.clone()),
            network: node.network.clone(),
            flow: node.flow.clone(),
            security: node.security.clone(),
            reality: node.reality.clone(),
            tls: node.tls.clone(),
            transport: node.transport.clone(),
            unknown: Vec::new(),
        }
    }
}

impl Node {
    pub fn endpoint(&self) -> String {
        xrz_share::format_endpoint(&self.address, self.port)
    }

    pub fn share_link(&self) -> String {
        generate(&VlessUrl::from(self))
    }

    pub fn target_address(&self) -> Cow<'_, str> {
        if self.address.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(self.address.to_ascii_lowercase())
        } else {
            Cow::Borrowed(&self.address)
        }
    }

    pub fn target_key(&self) -> impl Eq + std::hash::Hash + '_ {
        (self.target_address(), self.connection_parameters())
    }

    fn connection_parameters(&self) -> impl Eq + std::hash::Hash + '_ {
        (
            self.port,
            &self.uuid,
            &self.flow,
            &self.network,
            &self.security,
            &self.reality,
            &self.tls,
            &self.transport,
        )
    }

    pub fn same_target(&self, other: &Node) -> bool {
        self.address.eq_ignore_ascii_case(&other.address)
            && self.connection_parameters() == other.connection_parameters()
    }

    pub fn same_identity(&self, other: &Node) -> bool {
        self.address.eq_ignore_ascii_case(&other.address)
            && self.port == other.port
            && self.uuid == other.uuid
    }

    pub fn connection_diff(&self, incoming: &Node) -> Vec<FieldDiff> {
        let mut diffs = Vec::new();
        push_diff(
            &mut diffs,
            "地址",
            self.address.clone(),
            incoming.address.clone(),
        );
        push_diff(
            &mut diffs,
            "端口",
            self.port.to_string(),
            incoming.port.to_string(),
        );
        push_diff(&mut diffs, "UUID", self.uuid.clone(), incoming.uuid.clone());
        push_diff(
            &mut diffs,
            "传输",
            network_name(&self.network).to_owned(),
            network_name(&incoming.network).to_owned(),
        );
        push_diff(
            &mut diffs,
            "flow",
            flow_name(&self.flow).to_owned(),
            flow_name(&incoming.flow).to_owned(),
        );
        push_diff(
            &mut diffs,
            "安全",
            security_name(&self.security).to_owned(),
            security_name(&incoming.security).to_owned(),
        );
        let old_transport = self.transport.as_ref();
        let new_transport = incoming.transport.as_ref();
        push_diff(
            &mut diffs,
            "path",
            opt_text(old_transport.and_then(|t| t.path.as_deref())),
            opt_text(new_transport.and_then(|t| t.path.as_deref())),
        );
        push_diff(
            &mut diffs,
            "host",
            opt_text(old_transport.and_then(|t| t.host.as_deref())),
            opt_text(new_transport.and_then(|t| t.host.as_deref())),
        );
        let old_reality = self.reality.as_ref();
        let new_reality = incoming.reality.as_ref();
        push_diff(
            &mut diffs,
            "SNI",
            opt_text(old_reality.and_then(|r| r.server_name.as_deref())),
            opt_text(new_reality.and_then(|r| r.server_name.as_deref())),
        );
        push_diff(
            &mut diffs,
            "公钥 pbk",
            opt_text(old_reality.and_then(|r| r.public_key.as_deref())),
            opt_text(new_reality.and_then(|r| r.public_key.as_deref())),
        );
        push_diff(
            &mut diffs,
            "shortId",
            opt_text(old_reality.and_then(|r| r.short_id.as_deref())),
            opt_text(new_reality.and_then(|r| r.short_id.as_deref())),
        );
        push_diff(
            &mut diffs,
            "指纹",
            old_reality.map_or_else(|| "（无）".to_owned(), |r| r.fingerprint.clone()),
            new_reality.map_or_else(|| "（无）".to_owned(), |r| r.fingerprint.clone()),
        );
        push_diff(
            &mut diffs,
            "spx",
            opt_text(old_reality.and_then(|r| r.spider_x.as_deref())),
            opt_text(new_reality.and_then(|r| r.spider_x.as_deref())),
        );
        push_diff(
            &mut diffs,
            "postQuantum",
            opt_bool(old_reality.and_then(|r| r.post_quantum)),
            opt_bool(new_reality.and_then(|r| r.post_quantum)),
        );
        push_diff(
            &mut diffs,
            "mldsa65Verify",
            opt_text(old_reality.and_then(|r| r.mldsa65_verify.as_deref())),
            opt_text(new_reality.and_then(|r| r.mldsa65_verify.as_deref())),
        );
        push_diff(
            &mut diffs,
            "mldsa65Seed",
            opt_text(old_reality.and_then(|r| r.mldsa65_seed.as_deref())),
            opt_text(new_reality.and_then(|r| r.mldsa65_seed.as_deref())),
        );
        let old_tls = self.tls.as_ref();
        let new_tls = incoming.tls.as_ref();
        push_diff(
            &mut diffs,
            "TLS SNI",
            opt_text(old_tls.and_then(|t| t.server_name.as_deref())),
            opt_text(new_tls.and_then(|t| t.server_name.as_deref())),
        );
        push_diff(&mut diffs, "alpn", alpn_text(old_tls), alpn_text(new_tls));
        push_diff(
            &mut diffs,
            "allowInsecure",
            opt_bool(old_tls.and_then(|t| t.allow_insecure)),
            opt_bool(new_tls.and_then(|t| t.allow_insecure)),
        );
        diffs
    }

    pub fn updated_from(&self, incoming: &Node) -> Node {
        Node {
            id: self.id.clone(),
            name: self.name.clone(),
            address: incoming.address.clone(),
            port: incoming.port,
            uuid: incoming.uuid.clone(),
            flow: incoming.flow.clone(),
            network: incoming.network.clone(),
            security: incoming.security.clone(),
            reality: incoming.reality.clone(),
            tls: incoming.tls.clone(),
            transport: incoming.transport.clone(),
            note: self.note.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDiff {
    pub label: &'static str,
    pub before: String,
    pub after: String,
}

pub fn pinned_first(nodes: &[Node], is_pinned: impl Fn(&Node) -> bool) -> Vec<Node> {
    let mut ordered = Vec::with_capacity(nodes.len());
    ordered.extend(nodes.iter().filter(|node| is_pinned(node)).cloned());
    ordered.extend(nodes.iter().filter(|node| !is_pinned(node)).cloned());
    ordered
}

fn push_diff(diffs: &mut Vec<FieldDiff>, label: &'static str, before: String, after: String) {
    if before != after {
        diffs.push(FieldDiff {
            label,
            before,
            after,
        });
    }
}

fn opt_text(value: Option<&str>) -> String {
    value.map_or_else(|| "（无）".to_owned(), str::to_owned)
}

fn opt_bool(value: Option<bool>) -> String {
    value.map_or_else(|| "（无）".to_owned(), |flag| flag.to_string())
}

fn alpn_text(tls: Option<&TlsSettings>) -> String {
    match tls.map(|tls| tls.alpn.as_slice()) {
        Some([]) | None => "（无）".to_owned(),
        Some(alpn) => alpn.join(", "),
    }
}

fn network_name(network: &Network) -> &'static str {
    match network {
        Network::Tcp => "TCP",
        Network::Ws => "WebSocket",
        Network::HttpUpgrade => "HTTPUpgrade",
        Network::Xhttp => "XHTTP",
    }
}

fn flow_name(flow: &Flow) -> &'static str {
    match flow {
        Flow::None => "无",
        Flow::Vision => "Vision",
        Flow::VisionUdp443 => "Vision-udp443",
    }
}

fn security_name(security: &Security) -> &'static str {
    match security {
        Security::None => "无加密",
        Security::Tls => "TLS",
        Security::Reality => "REALITY",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xrz_share::parse;

    const REALITY_LINK: &str = "vless://a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b@example.com:443\
         ?type=tcp&security=reality&pbk=SbVKOEMjK0s2lw0U6Wg3Zkca9zNtOOaBjmjGBMn7mmm\
         &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision\
         #HK-%20%E9%A6%99%E6%B8%AF%2001";

    #[test]
    fn import_from_vless_url_maps_all_fields() {
        let url = parse(REALITY_LINK).expect("parse");
        let node = Node::from(&url);
        assert_eq!(node.name, "HK- 香港 01");
        assert_eq!(node.address, "example.com");
        assert_eq!(node.port, 443);
        assert_eq!(node.uuid, "a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b");
        assert_eq!(node.flow, Flow::Vision);
        assert_eq!(node.security, Security::Reality);
        assert!(node.reality.is_some());
        assert!(!node.id.is_empty());
        assert!(node.note.is_none());
    }

    #[test]
    fn unnamed_link_gets_address_default_name() {
        let url = parse("vless://u@host.example:8443").expect("parse");
        let node = Node::from(&url);
        assert_eq!(node.name, "host.example:8443");
    }

    #[test]
    fn import_export_round_trip_keeps_fields() {
        let url = parse(REALITY_LINK).expect("parse");
        let node = Node::from(&url);
        let re_url = parse(&node.share_link()).expect("parse share link");
        let re_node = Node::from(&re_url);
        assert_eq!(node.network, re_node.network);
        assert_eq!(node.security, re_node.security);
        assert_eq!(node.reality, re_node.reality);
        assert_eq!(node.flow, re_node.flow);
        assert_eq!(node.name, re_node.name);
        assert_eq!(node.address, re_node.address);
        assert_eq!(node.port, re_node.port);
        assert_eq!(node.uuid, re_node.uuid);
    }

    #[test]
    fn new_ids_are_unique() {
        let ids: Vec<NodeId> = (0..200).map(|_| new_id()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(ids.len(), sorted.len(), "id 出现重复");
    }

    #[test]
    fn unknown_params_are_dropped_on_import() {
        let url = parse("vless://u@h:1?security=reality&pbk=abc123ef&ed=2048").expect("parse");
        assert!(!url.unknown.is_empty(), "前置：unknown 已捕获");
        let node = Node::from(&url);
        assert!(!node.share_link().contains("ed="));
    }

    #[test]
    fn same_target_ignores_name_and_id_but_not_the_connection() {
        let url = parse(REALITY_LINK).expect("parse");
        let mut a = Node::from(&url);
        let mut b = Node::from(&url);
        b.name = "另一个名字".to_owned();
        assert_ne!(a.id, b.id, "前置：两次解析拿到不同 id");
        assert!(a.same_target(&b), "名称与 id 不同不构成新连接目标");

        b.address = b.address.to_uppercase();
        assert!(a.same_target(&b), "域名大小写不构成新连接目标");

        b.address = "other.example".to_owned();
        assert!(!a.same_target(&b));

        let mut c = Node::from(parse(REALITY_LINK).expect("parse"));
        c.port = 8443;
        assert!(!a.same_target(&c));

        let mut d = Node::from(parse(REALITY_LINK).expect("parse"));
        d.uuid = "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned();
        assert!(!a.same_target(&d));

        let mut e = Node::from(parse(REALITY_LINK).expect("parse"));
        e.reality.as_mut().expect("reality").short_id = Some("ffffffff".to_owned());
        assert!(!a.same_target(&e));

        a.note = Some("本地备注".to_owned());
        let f = Node::from(parse(REALITY_LINK).expect("parse"));
        assert!(a.same_target(&f), "备注不参与连接目标");
    }
}
