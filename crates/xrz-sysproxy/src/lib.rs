use core::fmt;

use sha2::{Digest, Sha256};
use xrz_share::default_bypass;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod fallback;
#[cfg(target_os = "linux")]
mod gnome;
#[cfg(target_os = "macos")]
mod macos;
mod macos_logic;
mod restore;
pub use restore::{RestorePlan, restore_plan};
#[cfg(windows)]
mod windows;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProxyConfig {
    pub http: Option<String>,
    pub https: Option<String>,
    pub socks: Option<String>,
    pub bypass: Vec<String>,
}

impl ProxyConfig {
    pub fn single(addr: impl Into<String>) -> Self {
        Self {
            http: Some(addr.into()),
            bypass: default_bypass(),
            ..Self::default()
        }
    }

    pub fn mixed(http: impl Into<String>, socks: impl Into<String>) -> Self {
        Self {
            http: Some(http.into()),
            https: None,
            socks: Some(socks.into()),
            bypass: default_bypass(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxySnapshot {
    #[cfg(target_os = "linux")]
    Gnome(Box<gnome::State>),
    Windows {
        enabled: bool,
        server_raw: Option<String>,
        bypass_raw: Option<String>,
    },
    MacOs {
        enabled: bool,
        state_raw: String,
    },
}

fn hash_text(hash: &mut Sha256, text: &str) {
    hash.update((text.len() as u64).to_be_bytes());
    hash.update(text.as_bytes());
}

impl ProxySnapshot {
    pub fn fingerprint(&self) -> String {
        let mut hash = Sha256::new();
        hash.update([u8::from(self.enabled())]);
        match self {
            #[cfg(target_os = "linux")]
            Self::Gnome(state) => {
                hash.update(b"gnome");
                state.hash_fields(&mut hash);
            }
            Self::Windows {
                server_raw,
                bypass_raw,
                ..
            } => {
                hash.update(b"windows");
                for field in [server_raw, bypass_raw] {
                    hash.update([u8::from(field.is_some())]);
                    if let Some(text) = field {
                        hash_text(&mut hash, text);
                    }
                }
            }
            Self::MacOs { state_raw, .. } => {
                hash.update(b"macos");
                hash_text(&mut hash, state_raw);
            }
        }
        format!("v1:{:x}", hash.finalize())
    }

    pub fn enabled(&self) -> bool {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gnome(state) => state.enabled(),
            Self::Windows { enabled, .. } | Self::MacOs { enabled, .. } => *enabled,
        }
    }

    pub fn conflicts(&self) -> Vec<ProxyConflict> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gnome(state) => state.conflicts(),
            Self::MacOs { state_raw, .. } => macos_logic::conflicts_from_state(state_raw),
            Self::Windows { .. } => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProxyConflict {
    PacScript,
    AutoDiscovery,
}

impl ProxyConflict {
    pub fn label(self) -> &'static str {
        match self {
            Self::PacScript => "PAC 自动配置",
            Self::AutoDiscovery => "自动发现",
        }
    }
}

pub fn conflict_labels(conflicts: &[ProxyConflict]) -> String {
    conflicts
        .iter()
        .map(|conflict| conflict.label())
        .collect::<Vec<_>>()
        .join("、")
}

pub fn conflict_reason(conflicts: &[ProxyConflict]) -> Option<String> {
    if conflicts.is_empty() {
        return None;
    }
    Some(format!(
        "系统已启用 {}，未修改系统设置；请先在系统设置中关闭后重试，或使用本地端口",
        conflict_labels(conflicts)
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysProxyError {
    Backend(String),
    Unsupported,
}

impl fmt::Display for SysProxyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backend(m) => write!(f, "{m}"),
            Self::Unsupported => write!(f, "当前平台暂不支持系统代理设置"),
        }
    }
}

impl std::error::Error for SysProxyError {}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn io_reason(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let known = match error.kind() {
        ErrorKind::NotFound => "文件或命令不存在",
        ErrorKind::PermissionDenied => "没有权限修改系统代理设置",
        ErrorKind::WouldBlock | ErrorKind::TimedOut => "操作系统没有及时响应",
        ErrorKind::Interrupted => "操作被中断",
        _ => match error.raw_os_error() {
            Some(code) => return format!("系统错误码 {code}"),
            None => "系统未给出可读原因",
        },
    };
    known.to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyProtocol {
    Http,
    Https,
    Socks,
}

pub trait SysProxy {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError>;
    fn apply(&self, config: &ProxyConfig) -> Result<(), SysProxyError>;
    fn clear(&self) -> Result<(), SysProxyError>;
    fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), SysProxyError>;
    fn conflicts(&self) -> Result<Vec<ProxyConflict>, SysProxyError> {
        Ok(self.snapshot()?.conflicts())
    }

    fn applied_snapshot(&self, config: &ProxyConfig) -> Result<ProxySnapshot, SysProxyError> {
        let _ = config;
        self.snapshot()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProxyCapability {
    #[default]
    Available,
    Unsupported,
    Unavailable,
}

pub fn platform_capability() -> ProxyCapability {
    #[cfg(target_os = "linux")]
    {
        gnome::capability()
    }
    #[cfg(windows)]
    {
        if windows::can_access() {
            ProxyCapability::Available
        } else {
            ProxyCapability::Unavailable
        }
    }
    #[cfg(target_os = "macos")]
    {
        if macos::available() {
            ProxyCapability::Available
        } else {
            ProxyCapability::Unavailable
        }
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        ProxyCapability::Unsupported
    }
}

pub fn platform_backend() -> impl SysProxy {
    #[cfg(target_os = "linux")]
    {
        gnome::GnomeSysProxy
    }
    #[cfg(windows)]
    {
        windows::WindowsSysProxy
    }
    #[cfg(target_os = "macos")]
    {
        macos::MacSysProxy
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        fallback::UnsupportedSysProxy
    }
}

pub fn encode_proxy_server(config: &ProxyConfig) -> Result<String, SysProxyError> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(addr) = &config.http {
        parts.push(format!("http={addr}"));
    }
    if let Some(addr) = &config.https {
        parts.push(format!("https={addr}"));
    }
    if let Some(addr) = &config.socks {
        parts.push(format!("socks={addr}"));
    }
    if parts.is_empty() {
        return Err(SysProxyError::Backend(
            "代理配置为空：至少需要一个入口地址".to_string(),
        ));
    }
    Ok(parts.join(";"))
}

pub fn decode_proxy_server(raw: &str) -> Vec<(Option<ProxyProtocol>, String)> {
    let mut out = Vec::new();
    for seg in raw.split(';') {
        let seg = seg.trim();
        let Some(proto_addr) = match_proto(seg) else {
            continue;
        };
        out.push(proto_addr);
    }
    out
}

fn match_proto(seg: &str) -> Option<(Option<ProxyProtocol>, String)> {
    if seg.is_empty() {
        return None;
    }
    let Some((proto, addr)) = seg.split_once('=') else {
        return Some((None, seg.to_string()));
    };
    let proto = match proto {
        "http" => ProxyProtocol::Http,
        "https" => ProxyProtocol::Https,
        "socks" => ProxyProtocol::Socks,
        _ => return None,
    };
    Some((Some(proto), addr.to_string()))
}

pub fn encode_bypass(bypass: &[String]) -> String {
    bypass.join(";")
}

#[doc(hidden)]
pub mod test_support {
    pub use crate::macos_logic::{StateRow, deserialize_state, serialize_state};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_preserves_platform_and_optional_field_boundaries() {
        let windows = |server: &str, bypass: Option<&str>| {
            ProxySnapshot::Windows {
                enabled: true,
                server_raw: Some(server.into()),
                bypass_raw: bypass.map(String::from),
            }
            .fingerprint()
        };
        assert_ne!(windows("ab", Some("c")), windows("a", Some("bc")));
        assert_ne!(windows("abc", None), windows("abc", Some("")));
        let mac = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: "abc".into(),
        };
        assert_ne!(mac.fingerprint(), windows("abc", None));
    }

    #[test]
    fn single_http_address_has_explicit_protocol() {
        let cfg = ProxyConfig::single("127.0.0.1:10808");
        assert_eq!(encode_proxy_server(&cfg).unwrap(), "http=127.0.0.1:10808");
        assert_eq!(cfg.bypass, default_bypass());
    }

    #[test]
    fn multi_protocol_encodes_prefixed_entries() {
        let cfg = ProxyConfig {
            http: Some("127.0.0.1:10809".to_string()),
            socks: Some("127.0.0.1:10808".to_string()),
            ..ProxyConfig::default()
        };
        assert_eq!(
            encode_proxy_server(&cfg).unwrap(),
            "http=127.0.0.1:10809;socks=127.0.0.1:10808"
        );
    }

    #[test]
    fn mixed_uses_explicit_http_and_socks_entries() {
        let cfg = ProxyConfig::mixed("127.0.0.1:10809", "127.0.0.1:10808");
        assert_eq!(
            encode_proxy_server(&cfg).unwrap(),
            "http=127.0.0.1:10809;socks=127.0.0.1:10808"
        );
        assert_eq!(cfg.bypass, default_bypass());
    }

    #[test]
    fn empty_config_is_rejected() {
        let err = encode_proxy_server(&ProxyConfig::default()).unwrap_err();
        assert!(matches!(err, SysProxyError::Backend(_)));
    }

    #[test]
    fn server_value_decodes_entries() {
        let parsed = decode_proxy_server(
            "127.0.0.1:80;https=10.0.0.1:443 ;  socks=10.0.0.1:1080;ftp=x:21;;",
        );
        assert_eq!(
            parsed,
            vec![
                (None, "127.0.0.1:80".to_string()),
                (Some(ProxyProtocol::Https), "10.0.0.1:443".to_string()),
                (Some(ProxyProtocol::Socks), "10.0.0.1:1080".to_string()),
            ]
        );
    }

    #[test]
    fn bypass_joins_with_semicolon() {
        assert_eq!(encode_bypass(&[]), "");
        assert_eq!(
            encode_bypass(&["localhost".to_string(), "<local>".to_string()]),
            "localhost;<local>"
        );
    }

    #[test]
    fn backend_errors_display_without_an_english_prefix() {
        let error =
            SysProxyError::Backend("无法修改系统代理设置：没有权限修改系统代理设置".to_owned());
        assert_eq!(
            error.to_string(),
            "无法修改系统代理设置：没有权限修改系统代理设置"
        );
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn io_reason_keeps_chinese_for_known_kinds_and_codes_for_unknown_ones() {
        let denied = io_reason(&std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(denied, "没有权限修改系统代理设置");
        let unknown = io_reason(&std::io::Error::from_raw_os_error(9999));
        assert_eq!(unknown, "系统错误码 9999");
        assert!(!unknown.contains("os error"), "{unknown}");
    }
}

#[cfg(all(test, not(any(windows, target_os = "macos", target_os = "linux"))))]
mod fallback_tests {
    use super::*;

    #[test]
    fn unsupported_backend_reports_unsupported() {
        let backend = platform_backend();
        assert_eq!(backend.snapshot(), Err(SysProxyError::Unsupported));
        assert_eq!(
            backend.apply(&ProxyConfig::single("127.0.0.1:1")),
            Err(SysProxyError::Unsupported)
        );
        assert_eq!(backend.clear(), Err(SysProxyError::Unsupported));
        assert_eq!(
            backend.restore(&ProxySnapshot::MacOs {
                enabled: false,
                state_raw: String::new(),
            }),
            Err(SysProxyError::Unsupported)
        );
    }
}
