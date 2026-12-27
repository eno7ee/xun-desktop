use crate::error::ParseError;
use crate::model::{
    Flow, Network, RealitySettings, Security, TlsSettings, TransportSettings, VlessUrl,
};

pub fn parse(input: &str) -> Result<VlessUrl, ParseError> {
    let input = input.trim();
    let rest = match input.get(..8) {
        Some(prefix) if prefix.eq_ignore_ascii_case("vless://") => &input[8..],
        _ => {
            return Err(ParseError::NotVless {
                input_head: input.chars().take(24).collect(),
            });
        }
    };

    let (rest, name) = match rest.split_once('#') {
        Some((rest, frag)) => {
            let name = percent_decode(frag);
            let name = (!name.trim().is_empty()).then_some(name);
            (rest, name)
        }
        None => (rest, None),
    };
    let (authority, query) = match rest.split_once('?') {
        Some((authority, query)) => (authority, Some(query)),
        None => (rest, None),
    };

    let (uuid_raw, hostport) = match authority.rsplit_once('@') {
        Some((uuid, hostport)) => (uuid, hostport),
        None => return Err(ParseError::MissingUuid),
    };
    let uuid = percent_decode(uuid_raw);
    if uuid.is_empty() {
        return Err(ParseError::MissingUuid);
    }
    let (address, port) = split_host_port(hostport)?;

    let mut params: Vec<(String, String)> = Vec::new();
    if let Some(query) = query {
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            params.push((percent_decode(key), percent_decode(value)));
        }
    }

    distribute(uuid, address, port, name, params)
}

fn split_host_port(hostport: &str) -> Result<(String, u16), ParseError> {
    let (address, port_raw) = if let Some(rest) = hostport.strip_prefix('[') {
        let closing = rest
            .split_once(']')
            .ok_or_else(|| ParseError::Malformed("IPv6 地址缺少右方括号".into()))?;
        let after = closing
            .1
            .strip_prefix(':')
            .ok_or_else(|| ParseError::Malformed("IPv6 地址后应跟 :端口".into()))?;
        (closing.0, after)
    } else {
        match hostport.rsplit_once(':') {
            Some((host, port)) => (host, port),
            None => return Err(ParseError::Malformed("缺少 :端口".into())),
        }
    };

    let address = percent_decode(address);
    if address.is_empty() {
        return Err(ParseError::Malformed("缺少服务器地址".into()));
    }
    let port: u16 = port_raw
        .parse()
        .map_err(|_| ParseError::InvalidPort(port_raw.to_string()))?;
    if port == 0 {
        return Err(ParseError::InvalidPort(port_raw.to_string()));
    }
    Ok((address, port))
}

fn distribute(
    uuid: String,
    address: String,
    port: u16,
    name: Option<String>,
    params: Vec<(String, String)>,
) -> Result<VlessUrl, ParseError> {
    use ParseError::InvalidField;

    let mut network = Network::Tcp;
    let mut security = Security::None;
    let mut flow = Flow::None;

    let mut pbk: Option<String> = None;
    let mut sid = String::new();
    let mut fp: Option<String> = None;
    let mut spx: Option<String> = None;
    let mut pqv: Option<String> = None;
    let mut post_quantum: Option<bool> = None;
    let mut mldsa65_seed: Option<String> = None;
    let mut sni: Option<String> = None;
    let mut alpn = String::new();
    let mut allow_insecure: Option<bool> = None;
    let mut path: Option<String> = None;
    let mut host_header: Option<String> = None;
    let mut unknown: Vec<(String, String)> = Vec::new();

    for (key, value) in params {
        match key.as_str() {
            "id" => {
                return Err(InvalidField {
                    key,
                    value,
                    reason: "uuid 只应出现在 @ 之前".into(),
                });
            }
            "encryption" => {
                if !value.eq_ignore_ascii_case("none") {
                    return Err(InvalidField {
                        key,
                        value,
                        reason: "VLESS 加密固定为 none".into(),
                    });
                }
            }
            "type" => {
                network = match value.to_ascii_lowercase().as_str() {
                    "tcp" | "raw" => Network::Tcp,
                    "ws" => Network::Ws,
                    "httpupgrade" => Network::HttpUpgrade,
                    "xhttp" => Network::Xhttp,
                    _ => {
                        return Err(InvalidField {
                            key,
                            value,
                            reason: "仅支持 tcp/raw、ws、httpupgrade、xhttp".into(),
                        });
                    }
                };
            }
            "security" => {
                security = match value.to_ascii_lowercase().as_str() {
                    "none" => Security::None,
                    "tls" => Security::Tls,
                    "reality" => Security::Reality,
                    _ => {
                        return Err(InvalidField {
                            key,
                            value,
                            reason: "仅支持 none、tls、reality".into(),
                        });
                    }
                };
            }
            "flow" => {
                flow = match value.to_ascii_lowercase().as_str() {
                    "" | "none" => Flow::None,
                    "xtls-rprx-vision" => Flow::Vision,
                    "xtls-rprx-vision-udp443" => Flow::VisionUdp443,
                    _ => {
                        return Err(InvalidField {
                            key,
                            value,
                            reason: "仅支持 none、xtls-rprx-vision、xtls-rprx-vision-udp443".into(),
                        });
                    }
                };
            }
            "pbk" => pbk = Some(value),
            "sid" => sid = value,
            "fp" => fp = Some(value),
            "spx" => spx = Some(value),
            "pqv" => pqv = Some(value),
            "postQuantum" => post_quantum = Some(parse_bool(&key, &value)?),
            "mldsa65Seed" => mldsa65_seed = Some(value),
            "sni" => sni = Some(value),
            "alpn" => alpn = value,
            "allowInsecure" => allow_insecure = Some(parse_bool(&key, &value)?),
            "path" => path = Some(value),
            "host" => host_header = Some(value),
            _ => unknown.push((key, value)),
        }
    }

    let mut misplaced: Vec<(String, String)> = Vec::new();
    let reality = if security == Security::Reality {
        Some(RealitySettings {
            public_key: pbk,
            short_id: validate_short_id(&sid)?,
            server_name: sni.take(),
            fingerprint: fp.take().unwrap_or_else(|| "chrome".to_string()),
            spider_x: spx,
            mldsa65_verify: pqv,
            post_quantum,
            mldsa65_seed,
        })
    } else {
        for (key, value) in [
            ("pbk", pbk),
            ("sid", (!sid.is_empty()).then_some(sid.clone())),
            ("fp", fp),
            ("spx", spx),
            ("pqv", pqv),
            ("mldsa65Seed", mldsa65_seed),
        ] {
            if let Some(value) = value {
                misplaced.push((key.to_string(), value));
            }
        }
        if let Some(value) = post_quantum {
            misplaced.push(("postQuantum".to_string(), value.to_string()));
        }
        None
    };

    let tls = if security == Security::Tls {
        Some(TlsSettings {
            server_name: sni.take(),
            alpn: split_alpn(&alpn),
            allow_insecure,
        })
    } else {
        if !alpn.is_empty() {
            misplaced.push(("alpn".to_string(), alpn.clone()));
        }
        if let Some(value) = allow_insecure {
            misplaced.push(("allowInsecure".to_string(), value.to_string()));
        }
        None
    };

    let transport = if network != Network::Tcp {
        Some(TransportSettings {
            path,
            host: host_header,
        })
    } else {
        if let Some(value) = path {
            misplaced.push(("path".to_string(), value));
        }
        if let Some(value) = host_header {
            misplaced.push(("host".to_string(), value));
        }
        None
    };

    unknown.extend(misplaced);

    Ok(VlessUrl {
        uuid,
        address,
        port,
        name,
        network,
        flow,
        security,
        reality,
        tls,
        transport,
        unknown,
    })
}

fn parse_bool(key: &str, value: &str) -> Result<bool, ParseError> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(ParseError::InvalidField {
            key: key.to_string(),
            value: value.to_string(),
            reason: "应为 true/false/1/0".into(),
        }),
    }
}

fn validate_short_id(sid: &str) -> Result<Option<String>, ParseError> {
    if sid.is_empty() {
        return Ok(None);
    }
    if sid.len() > 16 {
        return Err(ParseError::InvalidField {
            key: "sid".into(),
            value: sid.to_string(),
            reason: "hex 长度不能超过 16（内核上限 8 字节）".into(),
        });
    }
    if !sid.len().is_multiple_of(2) || !sid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ParseError::InvalidField {
            key: "sid".into(),
            value: sid.to_string(),
            reason: "应为偶数长度的十六进制字符串".into(),
        });
    }
    Ok(Some(sid.to_string()))
}

fn split_alpn(alpn: &str) -> Vec<String> {
    alpn.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(byte) = hex_pair(bytes[i + 1], bytes[i + 2])
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_pair(high: u8, low: u8) -> Option<u8> {
    Some((hex_digit(high)? << 4) | hex_digit(low)?)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reality(input: &str) -> RealitySettings {
        parse(input).expect("parse").reality.expect("reality")
    }

    #[test]
    fn full_reality_link_parses_every_field() {
        let url = parse(
            "vless://a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b@example.com:443\
             ?type=tcp&security=reality&pbk=SbVKOEMjK0s2lw0U6Wg3Zkca9zNtOOaBjmjGBMn7mmm\
             &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision\
             #HK-%20%E9%A6%99%E6%B8%AF%2001",
        )
        .expect("parse");
        assert_eq!(url.uuid, "a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b");
        assert_eq!(url.address, "example.com");
        assert_eq!(url.port, 443);
        assert_eq!(url.network, Network::Tcp);
        assert_eq!(url.flow, Flow::Vision);
        assert_eq!(url.name.as_deref(), Some("HK- 香港 01"));
        let r = url.reality.expect("reality");
        assert_eq!(
            r.public_key.as_deref(),
            Some("SbVKOEMjK0s2lw0U6Wg3Zkca9zNtOOaBjmjGBMn7mmm")
        );
        assert_eq!(r.short_id.as_deref(), Some("6ba85179"));
        assert_eq!(r.server_name.as_deref(), Some("www.microsoft.com"));
        assert_eq!(r.fingerprint, "chrome");
        assert!(r.spider_x.is_none());
    }

    #[test]
    fn minimal_link_without_query_and_fragment() {
        let url = parse("vless://uuid-0001@host.example:8443").expect("parse");
        assert_eq!(url.uuid, "uuid-0001");
        assert_eq!(url.security, Security::None);
        assert_eq!(url.network, Network::Tcp);
        assert_eq!(url.name, None);
        assert!(url.reality.is_none());
        assert!(url.tls.is_none());
        assert!(url.unknown.is_empty());
    }

    #[test]
    fn raw_normalizes_to_tcp_and_defaults() {
        let url = parse("vless://u@h:1?type=raw&security=reality&pbk=abc123ef").expect("parse");
        assert_eq!(url.network, Network::Tcp);
        let r = url.reality.expect("reality");
        assert_eq!(r.fingerprint, "chrome");
    }

    #[test]
    fn flow_none_and_udp443_suffix_normalize() {
        let none = parse("vless://u@h:1?flow=none").expect("parse").flow;
        assert_eq!(none, Flow::None);
        let empty = parse("vless://u@h:1?flow=").expect("parse").flow;
        assert_eq!(empty, Flow::None);
        let udp = parse("vless://u@h:1?flow=xtls-rprx-vision-udp443")
            .expect("parse")
            .flow;
        assert_eq!(udp, Flow::VisionUdp443);
    }

    #[test]
    fn ipv6_bracket_form() {
        let url = parse("vless://u@[2001:db8::1]:9443").expect("parse");
        assert_eq!(url.address, "2001:db8::1");
        assert_eq!(url.port, 9443);
    }

    #[test]
    fn tls_link_collects_tls_fields() {
        let url = parse(
            "vless://u@h:443?type=ws&security=tls&sni=cdn.example.com&alpn=h2,http/1.1&allowInsecure=1&path=%2Fws&host=cdn.example.com",
        )
        .expect("parse");
        let tls = url.tls.expect("tls");
        assert_eq!(tls.server_name.as_deref(), Some("cdn.example.com"));
        assert_eq!(tls.alpn, vec!["h2", "http/1.1"]);
        assert_eq!(tls.allow_insecure, Some(true));
        let t = url.transport.expect("transport");
        assert_eq!(t.path.as_deref(), Some("/ws"));
        assert_eq!(t.host.as_deref(), Some("cdn.example.com"));
    }

    #[test]
    fn reality_rejects_ws_and_misplaced_fields_land_in_unknown() {
        let url =
            parse("vless://u@h:443?type=ws&security=reality&pbk=abc123ef&ed=2048").expect("parse");
        assert_eq!(url.security, Security::Reality);
        assert_eq!(url.network, Network::Ws);
        assert!(url.transport.is_some());
        assert_eq!(url.unknown, vec![("ed".to_string(), "2048".to_string())]);
    }

    #[test]
    fn spx_is_preserved_on_reality() {
        let r = reality("vless://u@h:1?security=reality&pbk=abc123ef&spx=%2Fx");
        assert_eq!(r.spider_x.as_deref(), Some("/x"));
    }

    #[test]
    fn empty_sid_normalizes_to_none() {
        let r = reality("vless://u@h:1?security=reality&pbk=abc123ef&sid=");
        assert_eq!(r.short_id, None);
    }

    #[test]
    fn blank_fragment_normalizes_to_none_so_default_name_applies() {
        assert_eq!(parse("vless://u@h:443#").expect("parse").name, None);
        assert_eq!(parse("vless://u@h:443#%20").expect("parse").name, None);
        assert_eq!(
            parse("vless://u@h:443#HK").expect("parse").name.as_deref(),
            Some("HK")
        );
    }

    #[test]
    fn tls_fp_alpn_allowinsecure_without_tls_go_to_unknown() {
        let url = parse("vless://u@h:1?alpn=h2&allowInsecure=0").expect("parse");
        assert_eq!(
            url.unknown,
            vec![
                ("alpn".to_string(), "h2".to_string()),
                ("allowInsecure".to_string(), "false".to_string()),
            ]
        );
    }

    #[test]
    fn rejects_non_vless_and_broken_structures() {
        assert!(matches!(
            parse("https://example.com"),
            Err(ParseError::NotVless { .. })
        ));
        assert_eq!(
            parse("vless://host.example:443"),
            Err(ParseError::MissingUuid)
        );
        assert!(matches!(
            parse("vless://u@host.example"),
            Err(ParseError::Malformed(_))
        ));
        assert!(matches!(
            parse("vless://u@[2001:db8::1"),
            Err(ParseError::Malformed(_))
        ));
    }

    #[test]
    fn rejects_bad_port() {
        assert!(matches!(
            parse("vless://u@h:70000"),
            Err(ParseError::InvalidPort(_))
        ));
        assert!(matches!(
            parse("vless://u@h:abc"),
            Err(ParseError::InvalidPort(_))
        ));
        assert!(matches!(
            parse("vless://u@h:0"),
            Err(ParseError::InvalidPort(_))
        ));
    }

    #[test]
    fn rejects_unknown_enum_values_with_readable_reason() {
        for input in [
            "vless://u@h:1?type=kcp&security=reality&pbk=ab",
            "vless://u@h:1?security=ssh",
            "vless://u@h:1?flow=xtls-rprx-direct",
            "vless://u@h:1?security=reality&pbk=ab&sid=xyz",
            "vless://u@h:1?security=reality&pbk=ab&sid=abc",
            "vless://u@h:1?allowInsecure=yes",
            "vless://u@h:1?encryption=aes-128-gcm",
        ] {
            let err = parse(input).expect_err(input);
            assert!(matches!(err, ParseError::InvalidField { .. }), "{err}");
        }
    }

    #[test]
    fn scheme_is_case_insensitive_and_trims_whitespace() {
        let url = parse("  VLESS://u@h:1#n").expect("parse");
        assert_eq!(url.port, 1);
    }

    #[test]
    fn percent_decode_never_panics_on_multibyte_after_percent() {
        let url = parse("vless://u@h:443?type=ws&security=tls&path=%香").expect("parse");
        let path = url.transport.as_ref().and_then(|t| t.path.as_deref());
        assert_eq!(path, Some("%香"), "非法转义序列应原样保留");
    }

    #[test]
    fn percent_decode_decodes_utf8_bytes_and_keeps_invalid_sequences() {
        let url =
            parse("vless://u@h:443?security=reality&pbk=ab&sni=%E9%A6%99%E6%B8%AF").expect("parse");
        assert_eq!(
            url.reality.expect("reality").server_name.as_deref(),
            Some("香港")
        );

        let url = parse("vless://u@h:443#%zz%").expect("parse");
        assert_eq!(url.name.as_deref(), Some("%zz%"));
    }
}
