#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Network {
    Tcp,
    Ws,
    HttpUpgrade,
    Xhttp,
}

impl Network {
    pub fn as_config_str(&self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Ws => "ws",
            Self::HttpUpgrade => "httpupgrade",
            Self::Xhttp => "xhttp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Security {
    None,
    Tls,
    Reality,
}

impl Security {
    pub fn as_config_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Tls => "tls",
            Self::Reality => "reality",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Flow {
    None,
    Vision,
    VisionUdp443,
}

impl Flow {
    pub fn as_config_str(&self) -> &'static str {
        match self {
            Self::None => "",
            Self::Vision => "xtls-rprx-vision",
            Self::VisionUdp443 => "xtls-rprx-vision-udp443",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RealitySettings {
    pub public_key: Option<String>,
    pub short_id: Option<String>,
    pub server_name: Option<String>,
    pub fingerprint: String,
    pub spider_x: Option<String>,
    pub mldsa65_verify: Option<String>,
    pub post_quantum: Option<bool>,
    pub mldsa65_seed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TlsSettings {
    pub server_name: Option<String>,
    pub alpn: Vec<String>,
    pub allow_insecure: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TransportSettings {
    pub path: Option<String>,
    pub host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VlessUrl {
    pub uuid: String,
    pub address: String,
    pub port: u16,
    pub name: Option<String>,
    pub network: Network,
    pub flow: Flow,
    pub security: Security,
    pub reality: Option<RealitySettings>,
    pub tls: Option<TlsSettings>,
    pub transport: Option<TransportSettings>,
    pub unknown: Vec<(String, String)>,
}
