use crate::model::{Flow, Network, Security, VlessUrl};

pub fn format_endpoint(address: &str, port: u16) -> String {
    if address.contains(':') {
        format!("[{address}]:{port}")
    } else {
        format!("{address}:{port}")
    }
}

pub fn generate(url: &VlessUrl) -> String {
    let mut out = String::from("vless://");
    out.push_str(&percent_encode(&url.uuid));
    out.push('@');
    out.push_str(&format_endpoint(&url.address, url.port));

    let mut query: Vec<(&str, String)> = Vec::new();
    query.push(("encryption", "none".to_string()));
    query.push(("type", url.network.as_config_str().to_string()));
    query.push(("security", url.security.as_config_str().to_string()));
    if url.flow != Flow::None {
        query.push(("flow", url.flow.as_config_str().to_string()));
    }

    match (&url.security, &url.reality, &url.tls) {
        (Security::Reality, Some(r), _) => {
            if let Some(pbk) = &r.public_key {
                query.push(("pbk", pbk.clone()));
            }
            if let Some(sid) = &r.short_id {
                query.push(("sid", sid.clone()));
            }
            if let Some(sni) = &r.server_name {
                query.push(("sni", sni.clone()));
            }
            query.push(("fp", r.fingerprint.clone()));
            if let Some(spx) = &r.spider_x {
                query.push(("spx", spx.clone()));
            }
            if let Some(pqv) = &r.mldsa65_verify {
                query.push(("pqv", pqv.clone()));
            }
            if let Some(pq) = r.post_quantum {
                query.push(("postQuantum", bool_str(pq)));
            }
            if let Some(seed) = &r.mldsa65_seed {
                query.push(("mldsa65Seed", seed.clone()));
            }
        }
        (Security::Tls, _, Some(t)) => {
            if let Some(sni) = &t.server_name {
                query.push(("sni", sni.clone()));
            }
            if !t.alpn.is_empty() {
                query.push(("alpn", t.alpn.join(",")));
            }
            if let Some(allow) = t.allow_insecure {
                query.push(("allowInsecure", bool_str(allow)));
            }
        }
        _ => {}
    }

    if url.network != Network::Tcp
        && let Some(t) = &url.transport
    {
        if let Some(path) = &t.path {
            query.push(("path", path.clone()));
        }
        if let Some(host) = &t.host {
            query.push(("host", host.clone()));
        }
    }
    for (key, value) in &url.unknown {
        query.push((key, value.clone()));
    }

    if !query.is_empty() {
        out.push('?');
        let pairs: Vec<String> = query
            .iter()
            .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
            .collect();
        out.push_str(&pairs.join("&"));
    }

    if let Some(name) = &url.name {
        out.push('#');
        out.push_str(&percent_encode(name));
    }
    out
}

fn bool_str(v: bool) -> String {
    if v { "1" } else { "0" }.to_string()
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RealitySettings;
    use crate::parse::parse;

    fn assert_round_trip(input: &str) -> VlessUrl {
        let first = parse(input).expect("parse");
        let generated = generate(&first);
        let second = parse(&generated).expect("re-parse generated");
        assert_eq!(first, second, "round-trip 不恒等：\n{input}\n→ {generated}");
        second
    }

    #[test]
    fn full_reality_round_trip_is_identical() {
        let url = assert_round_trip(
            "vless://a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b@example.com:443\
             ?type=tcp&security=reality&pbk=SbVKOEMjK0s2lw0U6Wg3Zkca9zNtOOaBjmjGBMn7mmm\
             &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision\
             #HK-%20%E9%A6%99%E6%B8%AF%2001",
        );
        let issues = crate::combinations::check_combinations(&url);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn tls_ws_round_trip_is_identical() {
        let url = assert_round_trip(
            "vless://u@cdn.example.com:443?type=ws&security=tls&sni=cdn.example.com\
             &alpn=h2,http/1.1&allowInsecure=1&path=%2Fws&host=cdn.example.com#%E9%A6%99%E6%B8%AF",
        );
        assert_eq!(url.name.as_deref(), Some("香港"));
    }

    #[test]
    fn minimal_link_round_trip_is_identical() {
        assert_round_trip("vless://uuid-0001@host.example:8443");
    }

    #[test]
    fn ipv6_round_trip_is_identical() {
        let url = assert_round_trip("vless://u@[2001:db8::1]:9443");
        assert_eq!(url.address, "2001:db8::1");
    }

    #[test]
    fn unknown_params_survive_round_trip_in_order() {
        let url = assert_round_trip(
            "vless://u@h:1?security=reality&pbk=abc123ef&ed=2048&headerType=none",
        );
        assert_eq!(
            url.unknown,
            vec![
                ("ed".to_string(), "2048".to_string()),
                ("headerType".to_string(), "none".to_string()),
            ]
        );
    }

    #[test]
    fn vision_udp443_and_spider_x_round_trip() {
        let url = assert_round_trip(
            "vless://u@h:443?type=tcp&security=reality&pbk=abc123ef\
             &spx=%2Fx&flow=xtls-rprx-vision-udp443",
        );
        assert_eq!(url.flow, Flow::VisionUdp443);
        let r = url.reality.as_ref().expect("reality");
        assert_eq!(r.spider_x.as_deref(), Some("/x"));
        let issues = crate::combinations::check_combinations(&url);
        assert_eq!(
            issues,
            vec![crate::combinations::CombinationIssue::SpiderXUnsupported]
        );
        assert!(!issues[0].blocking());
    }

    #[test]
    fn post_quantum_and_seed_round_trip() {
        let url = assert_round_trip(
            "vless://u@h:443?security=reality&pbk=abc123ef&postQuantum=1&pqv=pubkey123&mldsa65Seed=seedxyz",
        );
        let r = url.reality.expect("reality");
        assert_eq!(r.post_quantum, Some(true));
        assert_eq!(r.mldsa65_verify.as_deref(), Some("pubkey123"));
        assert_eq!(r.mldsa65_seed.as_deref(), Some("seedxyz"));
    }

    #[test]
    fn encode_special_characters() {
        assert_eq!(percent_encode("a b/c?d#e&f=g"), "a%20b%2Fc%3Fd%23e%26f%3Dg");
        assert_eq!(percent_encode("香港"), "%E9%A6%99%E6%B8%AF");
        assert_eq!(percent_encode("a.b-c_d~e"), "a.b-c_d~e");
    }

    #[test]
    fn generated_link_has_stable_param_order() {
        let url = parse(
            "vless://u@h:443?type=tcp&security=reality&pbk=abc123ef&sid=0123abcd\
             &sni=s.example.com&fp=firefox&flow=xtls-rprx-vision",
        )
        .expect("parse");
        let generated = generate(&url);
        let query = generated.split('?').nth(1).expect("query");
        let pairs: Vec<(&str, &str)> = query
            .split('&')
            .map(|p| {
                let (key, value) = p.split_once('=').expect("pair");
                (key, value)
            })
            .collect();
        assert_eq!(
            pairs.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec![
                "encryption",
                "type",
                "security",
                "flow",
                "pbk",
                "sid",
                "sni",
                "fp"
            ]
        );
        assert_eq!(pairs[0], ("encryption", "none"));
    }

    #[test]
    fn generated_link_carries_encryption_none_without_input() {
        let generated = generate(&parse("vless://u@h:443").expect("parse"));
        assert!(
            generated.contains("?encryption=none&"),
            "生成的链接应显式携带 encryption=none：{generated}"
        );
    }

    #[test]
    fn model_manual_construction_round_trips() {
        let url = VlessUrl {
            uuid: "01234567-89ab-cdef-0123-456789abcdef".into(),
            address: "relay.example.com".into(),
            port: 8443,
            name: Some("自建 01".into()),
            network: Network::Tcp,
            flow: Flow::Vision,
            security: Security::Reality,
            reality: Some(RealitySettings {
                public_key: Some("pbk-value".into()),
                short_id: Some("01ab".into()),
                server_name: Some("www.microsoft.com".into()),
                fingerprint: "chrome".into(),
                spider_x: None,
                mldsa65_verify: None,
                post_quantum: None,
                mldsa65_seed: None,
            }),
            tls: None,
            transport: None,
            unknown: Vec::new(),
        };
        let generated = generate(&url);
        assert!(
            generated.starts_with(
                "vless://01234567-89ab-cdef-0123-456789abcdef@relay.example.com:8443?"
            )
        );
        let reparsed = parse(&generated).expect("parse generated");
        assert_eq!(reparsed, url);
    }
}
