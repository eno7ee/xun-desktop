use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    NotVless {
        input_head: String,
    },
    Malformed(String),
    MissingUuid,
    InvalidPort(String),
    InvalidField {
        key: String,
        value: String,
        reason: String,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotVless { input_head } => {
                write!(f, "不是 vless:// 分享链接（开头为“{input_head}”）")
            }
            Self::Malformed(detail) => write!(f, "链接结构不完整：{detail}"),
            Self::MissingUuid => write!(f, "链接缺少用户 ID（uuid，应为 @ 前的部分）"),
            Self::InvalidPort(raw) => write!(f, "端口无效：{raw}（应为 1–65535 的数字）"),
            Self::InvalidField { key, value, reason } => {
                write!(f, "参数 {key} 的值“{value}”无效：{reason}")
            }
        }
    }
}

impl std::error::Error for ParseError {}
