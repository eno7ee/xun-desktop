use xrz_model::Node;
use xrz_share::{Flow, Network, Security, VlessUrl, check_combinations};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewRow {
    pub label: &'static str,
    pub value: String,
    pub unsupported: bool,
}

impl PreviewRow {
    fn plain(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label,
            value: value.into(),
            unsupported: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPreview {
    pub rows: Vec<PreviewRow>,
    pub blocking: Vec<String>,
    pub warnings: Vec<String>,
}

impl ImportPreview {
    pub fn can_import(&self) -> bool {
        self.blocking.is_empty()
    }
}

pub fn empty_preview() -> ImportPreview {
    ImportPreview {
        rows: Vec::new(),
        blocking: Vec::new(),
        warnings: Vec::new(),
    }
}

pub fn build_preview(url: &VlessUrl) -> ImportPreview {
    let mut rows = vec![
        PreviewRow::plain(
            "名称",
            url.name.clone().unwrap_or_else(|| "（未命名）".to_owned()),
        ),
        PreviewRow::plain("地址", xrz_share::format_endpoint(&url.address, url.port)),
        PreviewRow::plain("UUID", url.uuid.clone()),
        PreviewRow::plain("传输", network_label(&url.network)),
        PreviewRow::plain("flow", flow_label(&url.flow)),
        PreviewRow::plain("安全", security_label(&url.security)),
    ];

    if let Some(transport) = &url.transport {
        if let Some(path) = &transport.path {
            rows.push(PreviewRow::plain("path", path.clone()));
        }
        if let Some(host) = &transport.host {
            rows.push(PreviewRow::plain("host", host.clone()));
        }
    }

    if let Some(reality) = &url.reality {
        rows.push(PreviewRow::plain(
            "SNI",
            reality
                .server_name
                .clone()
                .unwrap_or_else(|| "（默认）".to_owned()),
        ));
        rows.push(PreviewRow::plain(
            "公钥 pbk",
            reality
                .public_key
                .clone()
                .unwrap_or_else(|| "（缺失）".to_owned()),
        ));
        rows.push(PreviewRow::plain(
            "shortId",
            reality
                .short_id
                .clone()
                .unwrap_or_else(|| "（空）".to_owned()),
        ));
        rows.push(PreviewRow::plain("指纹", reality.fingerprint.clone()));
        if let Some(spx) = &reality.spider_x {
            rows.push(PreviewRow {
                label: "spx",
                value: spx.clone(),
                unsupported: true,
            });
        }
    }

    if let Some(tls) = &url.tls {
        rows.push(PreviewRow::plain(
            "SNI",
            tls.server_name
                .clone()
                .unwrap_or_else(|| "（默认）".to_owned()),
        ));
        if !tls.alpn.is_empty() {
            rows.push(PreviewRow::plain("alpn", tls.alpn.join(", ")));
        }
        if let Some(allow) = tls.allow_insecure {
            rows.push(PreviewRow::plain("allowInsecure", allow.to_string()));
        }
    }

    for (key, value) in &url.unknown {
        rows.push(PreviewRow {
            label: "未知参数",
            value: format!("{key}={value}"),
            unsupported: true,
        });
    }

    let (blocking, warnings) = combination_messages(url);

    ImportPreview {
        rows,
        blocking,
        warnings,
    }
}

fn combination_messages(url: &VlessUrl) -> (Vec<String>, Vec<String>) {
    let mut blocking = Vec::new();
    let mut warnings = Vec::new();
    for issue in check_combinations(url) {
        let message = issue.message();
        if issue.blocking() {
            blocking.push(message);
        } else {
            warnings.push(message);
        }
    }
    (blocking, warnings)
}

fn parse_link(raw: &str) -> Result<VlessUrl, String> {
    xrz_share::parse(raw).map_err(|error| format!("链接解析失败：{error}"))
}

pub(crate) struct AnalyzedLink {
    pub(crate) node: Node,
    pub(crate) preview: ImportPreview,
}

pub(crate) fn analyze_link(raw: &str) -> Result<AnalyzedLink, String> {
    let url = parse_link(raw)?;
    let preview = build_preview(&url);
    Ok(AnalyzedLink {
        node: Node::from(&url),
        preview,
    })
}

pub(crate) fn validate_link(raw: &str) -> Result<Node, String> {
    let url = parse_link(raw)?;
    let (blocking, _) = combination_messages(&url);
    if !blocking.is_empty() {
        return Err(blocking.join("；"));
    }
    Ok(Node::from(&url))
}

fn network_label(network: &Network) -> &'static str {
    match network {
        Network::Tcp => "TCP",
        Network::Ws => "WebSocket",
        Network::HttpUpgrade => "HTTPUpgrade",
        Network::Xhttp => "XHTTP",
    }
}

fn flow_label(flow: &Flow) -> &'static str {
    match flow {
        Flow::None => "无",
        Flow::Vision => "Vision (xtls-rprx-vision)",
        Flow::VisionUdp443 => "Vision-udp443",
    }
}

fn security_label(security: &Security) -> &'static str {
    crate::ui::security_label(security)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xrz_share::parse;

    const REALITY_LINK: &str = "vless://a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b@example.com:443\
         ?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
         &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision#香港 01";

    fn row<'a>(preview: &'a ImportPreview, label: &str) -> &'a PreviewRow {
        preview
            .rows
            .iter()
            .find(|r| r.label == label)
            .unwrap_or_else(|| panic!("预览缺少 {label} 行：{preview:?}"))
    }

    #[test]
    fn reality_link_previews_all_key_fields() {
        let url = parse(REALITY_LINK).expect("parse");
        let preview = build_preview(&url);

        assert!(preview.can_import());
        assert!(preview.blocking.is_empty());

        assert_eq!(row(&preview, "名称").value, "香港 01");
        assert_eq!(row(&preview, "地址").value, "example.com:443");
        assert_eq!(
            row(&preview, "UUID").value,
            "a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b"
        );
        assert_eq!(row(&preview, "传输").value, "TCP");
        assert_eq!(row(&preview, "flow").value, "Vision (xtls-rprx-vision)");
        assert_eq!(row(&preview, "安全").value, "REALITY");
        assert_eq!(row(&preview, "SNI").value, "www.microsoft.com");
        assert_eq!(
            row(&preview, "公钥 pbk").value,
            "ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg"
        );
        assert_eq!(row(&preview, "shortId").value, "6ba85179");
        assert_eq!(row(&preview, "指纹").value, "chrome");
    }

    #[test]
    fn unknown_params_are_marked_unsupported() {
        let url = parse(
            "vless://u@h.example:443?security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
             &ed=2048&spx=/",
        )
        .expect("parse");
        let preview = build_preview(&url);

        let unknown: Vec<&PreviewRow> = preview.rows.iter().filter(|r| r.unsupported).collect();
        assert!(
            unknown.iter().any(|r| r.value.contains("ed=2048")),
            "ed 应作为未知参数标注：{unknown:?}"
        );
        assert!(unknown.iter().any(|r| r.label == "spx"));
    }

    #[test]
    fn combination_blockers_disable_import() {
        let url = parse(
            "vless://u@h.example:443?type=ws&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg",
        )
        .expect("parse");
        let preview = build_preview(&url);
        assert!(!preview.can_import(), "reality+ws 应阻塞导入");
        assert!(
            preview.blocking.iter().any(|m| m.contains("REALITY")),
            "阻塞结论应提及 REALITY：{:?}",
            preview.blocking
        );
    }

    #[test]
    fn transport_details_render_when_present() {
        let url = parse(
            "vless://u@h.example:443?type=ws&security=tls&path=%2Fray&host=cdn.example&sni=s.example",
        )
        .expect("parse");
        let preview = build_preview(&url);
        assert!(preview.can_import());
        assert_eq!(row(&preview, "path").value, "/ray");
        assert_eq!(row(&preview, "host").value, "cdn.example");
        assert_eq!(row(&preview, "SNI").value, "s.example");
        assert_eq!(row(&preview, "传输").value, "WebSocket");
    }

    #[test]
    fn empty_preview_is_placeholder() {
        let preview = empty_preview();
        assert!(preview.rows.is_empty());
        assert!(preview.can_import());
    }

    #[test]
    fn analysis_and_import_validation_share_results() {
        let blocking = "vless://u@h.example:443?type=ws&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg";
        let analyzed = analyze_link(blocking).expect("parse");
        assert!(!analyzed.preview.can_import());
        assert_eq!(
            validate_link(blocking).unwrap_err(),
            analyzed.preview.blocking.join("；")
        );

        let analyzed = analyze_link(REALITY_LINK).expect("parse");
        assert!(analyzed.preview.can_import());
        let mut validated = validate_link(REALITY_LINK).unwrap();
        validated.id = analyzed.node.id.clone();
        assert_eq!(validated, analyzed.node);

        let error = analyze_link("not-a-url").err().unwrap();
        assert!(error.starts_with("链接解析失败："), "{error}");
        assert_eq!(validate_link("not-a-url").unwrap_err(), error);
    }
}
