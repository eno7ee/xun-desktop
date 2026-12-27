use crate::model::{Flow, Network as N, Security as S, VlessUrl};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CombinationIssue {
    RealityNotTcp,
    RealityMissingPbk,
    VisionNotTcp,
    SpiderXUnsupported,
}

impl CombinationIssue {
    pub fn blocking(&self) -> bool {
        !matches!(self, Self::SpiderXUnsupported)
    }

    pub fn message(&self) -> String {
        match self {
            Self::RealityNotTcp => {
                "REALITY 只能搭配 TCP 传输（type=tcp）；ws/httpupgrade 等场景应使用 TLS".to_string()
            }
            Self::RealityMissingPbk => {
                "REALITY 缺少公钥（pbk 参数）——服务端的 REALITY 公钥必填".to_string()
            }
            Self::VisionNotTcp => "xtls-rprx-vision 只能搭配 TCP 传输（type=tcp）".to_string(),
            Self::SpiderXUnsupported => {
                "spiderX（spx）参数当前内核只接受不实现，已原样保留".to_string()
            }
        }
    }
}

pub fn check_combinations(url: &VlessUrl) -> Vec<CombinationIssue> {
    use CombinationIssue::*;

    let mut issues = Vec::new();
    if url.security == S::Reality {
        if url.network != N::Tcp {
            issues.push(RealityNotTcp);
        }
        let missing_pbk = url
            .reality
            .as_ref()
            .and_then(|r| r.public_key.as_deref())
            .is_none_or(str::is_empty);
        if missing_pbk {
            issues.push(RealityMissingPbk);
        }
    }
    if url.flow != Flow::None && url.network != N::Tcp {
        issues.push(VisionNotTcp);
    }
    if url
        .reality
        .as_ref()
        .and_then(|r| r.spider_x.as_deref())
        .is_some_and(|s| !s.is_empty())
    {
        issues.push(SpiderXUnsupported);
    }
    issues
}
