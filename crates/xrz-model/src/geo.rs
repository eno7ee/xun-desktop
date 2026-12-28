use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeoFile {
    GeoSite,
    GeoIp,
}

impl GeoFile {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::GeoSite => "geosite.dat",
            Self::GeoIp => "geoip.dat",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeoAssets {
    geosite: Sections,
    geoip: Sections,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Sections {
    #[default]
    Unchecked,
    Missing,
    Unreadable,
    Known(BTreeSet<String>),
}

impl GeoAssets {
    pub fn absent() -> Self {
        Self {
            geosite: Sections::Missing,
            geoip: Sections::Missing,
        }
    }

    pub fn load(dir: &Path) -> Self {
        Self {
            geosite: read_file(dir.join(GeoFile::GeoSite.file_name())),
            geoip: read_file(dir.join(GeoFile::GeoIp.file_name())),
        }
    }

    fn sections(&self, file: GeoFile) -> &Sections {
        match file {
            GeoFile::GeoSite => &self.geosite,
            GeoFile::GeoIp => &self.geoip,
        }
    }

    pub fn status(&self, file: GeoFile) -> &'static str {
        match self.sections(file) {
            Sections::Unchecked => "尚未核验",
            Sections::Missing => "缺少资源",
            Sections::Unreadable => "读取失败",
            Sections::Known(_) => "已读取",
        }
    }

    pub fn contains(&self, file: GeoFile, name: &str) -> Option<bool> {
        match self.sections(file) {
            Sections::Known(set) => {
                Some(set.contains(name) || set.contains(&name.to_ascii_uppercase()))
            }
            _ => None,
        }
    }

    pub fn readable(&self, file: GeoFile) -> bool {
        matches!(self.sections(file), Sections::Known(_))
    }

    pub fn missing(&self, file: GeoFile) -> bool {
        matches!(self.sections(file), Sections::Missing)
    }

    pub fn site_section<'a>(mut bytes: &'a [u8], tag: &str) -> Option<&'a [u8]> {
        while !bytes.is_empty() {
            let (1, 2, after_key) = take_key(bytes)? else {
                return None;
            };
            let (entry, rest) = take_length_delimited(after_key)?;
            if entry_name(entry)?.eq_ignore_ascii_case(tag) {
                return Some(&bytes[..bytes.len() - rest.len()]);
            }
            bytes = rest;
        }
        None
    }

    pub fn search_sites(&self, input: &str) -> Vec<String> {
        let Sections::Known(names) = &self.geosite else {
            return Vec::new();
        };
        let input = input.trim().to_ascii_lowercase();
        let term = input.strip_prefix("geosite:").unwrap_or(&input);
        let term = match term {
            "国内" | "中国" => "cn",
            "局域网" => "private",
            "广告" => "category-ads-all",
            "谷歌" => "google",
            "人工智能" | "聊天" => "openai",
            "电报" => "telegram",
            "油管" => "youtube",
            "" => {
                return ["cn", "private", "github", "openai", "category-ads-all"]
                    .into_iter()
                    .filter(|name| self.contains(GeoFile::GeoSite, name) == Some(true))
                    .map(String::from)
                    .collect();
            }
            _ => term,
        };
        let mut matches = names
            .iter()
            .filter_map(|name| {
                let label = name.to_ascii_lowercase();
                let pos = label.find(term)?;
                let value = if name == &label.to_ascii_uppercase() {
                    label
                } else {
                    name.clone()
                };
                Some((pos, value.len(), value))
            })
            .collect::<Vec<_>>();
        matches.sort_unstable();
        matches
            .into_iter()
            .take(5)
            .map(|(_, _, name)| name)
            .collect()
    }

    pub fn check_update(
        file: GeoFile,
        bytes: &[u8],
        settings: &crate::Settings,
        supplement: Option<&str>,
    ) -> Result<bool, String> {
        let mut names = parse_sections(bytes, Some(file))
            .filter(|names| !names.is_empty())
            .ok_or_else(|| format!("{} 格式无效，已保留原文件", file.file_name()))?;
        let append = supplement
            .is_some_and(|name| !names.contains(name) && names.insert(name.to_ascii_uppercase()));
        let check = |pattern: &str| {
            let Some((kind, tag)) = pattern.split_once(':') else {
                return Ok(());
            };
            let prefix = match file {
                GeoFile::GeoSite => "geosite",
                GeoFile::GeoIp => "geoip",
            };
            if !kind.eq_ignore_ascii_case(prefix)
                || (file == GeoFile::GeoIp && tag.eq_ignore_ascii_case("private"))
                || names.contains(tag)
                || names.contains(&tag.to_ascii_uppercase())
            {
                return Ok(());
            }
            Err(format!("新库缺少已使用的 {pattern}，已保留原文件"))
        };
        for rule in &settings.routing.rules {
            let conditions = rule.resolved_conditions();
            for pattern in conditions.domains.iter().chain(&conditions.ips) {
                check(pattern)?;
            }
        }
        for domain in settings
            .dns
            .servers
            .iter()
            .flat_map(|server| &server.domains)
            .chain(settings.dns.hosts.iter().map(|host| &host.domain))
        {
            check(domain)?;
        }
        Ok(append)
    }
}

fn read_file(path: std::path::PathBuf) -> Sections {
    match std::fs::read(path) {
        Ok(bytes) => read_sections(&bytes)
            .filter(|set| !set.is_empty())
            .map_or(Sections::Unreadable, Sections::Known),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Sections::Missing,
        Err(_) => Sections::Unreadable,
    }
}

fn read_sections(bytes: &[u8]) -> Option<BTreeSet<String>> {
    parse_sections(bytes, None)
}

fn parse_sections(bytes: &[u8], validate: Option<GeoFile>) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (field, wire, after_key) = take_key(rest)?;
        if field == 1 && wire == 2 {
            let (entry, after_entry) = take_length_delimited(after_key)?;
            rest = after_entry;
            if let Some(file) = validate {
                validate_records(entry, file)?;
            }
            names.insert(entry_name(entry)?);
        } else {
            rest = skip_value(wire, after_key)?;
        }
    }
    Some(names)
}

fn validate_records(mut entry: &[u8], file: GeoFile) -> Option<()> {
    let mut found = false;
    while !entry.is_empty() {
        let (field, wire, after_key) = take_key(entry)?;
        if field != 2 {
            entry = skip_value(wire, after_key)?;
            continue;
        }
        if wire != 2 {
            return None;
        }
        let (mut row, rest) = take_length_delimited(after_key)?;
        entry = rest;
        let mut size = 0;
        let mut prefix = 0;
        while !row.is_empty() {
            let (key, wire, value) = take_key(row)?;
            row = match (file, key, wire) {
                (GeoFile::GeoSite, 2, 2) => {
                    let (domain, tail) = take_length_delimited(value)?;
                    size = std::str::from_utf8(domain).ok()?.len();
                    tail
                }
                (GeoFile::GeoIp, 1, 2) => {
                    let (ip, tail) = take_length_delimited(value)?;
                    if !matches!(ip.len(), 4 | 16) {
                        return None;
                    }
                    size = ip.len();
                    tail
                }
                (GeoFile::GeoIp, 2, 0) => {
                    let (bits, tail) = take_varint(value)?;
                    prefix = bits;
                    tail
                }
                (GeoFile::GeoSite, 1, 0) => take_varint(value)?.1,
                (_, 1 | 2, _) => return None,
                _ => skip_value(wire, value)?,
            };
        }
        if size == 0 || prefix > size as u64 * 8 {
            return None;
        }
        found = true;
    }
    found.then_some(())
}

fn entry_name(entry: &[u8]) -> Option<String> {
    let mut rest = entry;
    while !rest.is_empty() {
        let (field, wire, after_key) = take_key(rest)?;
        if field == 1 && wire == 2 {
            let (payload, _) = take_length_delimited(after_key)?;
            let text = std::str::from_utf8(payload).ok()?.to_owned();
            return (!text.is_empty()).then_some(text);
        }
        rest = skip_value(wire, after_key)?;
    }
    None
}

fn take_length_delimited(rest: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, after_len) = take_varint(rest)?;
    let len = usize::try_from(len).ok()?;
    let payload = after_len.get(..len)?;
    Some((payload, &after_len[len..]))
}

fn take_key(bytes: &[u8]) -> Option<(u64, u8, &[u8])> {
    let (key, rest) = take_varint(bytes)?;
    let wire = (key & 0x7) as u8;
    let field = key >> 3;
    if field == 0 {
        return None;
    }
    Some((field, wire, rest))
}

fn skip_value(wire: u8, bytes: &[u8]) -> Option<&[u8]> {
    match wire {
        0 => take_varint(bytes).map(|(_, rest)| rest),
        1 => bytes.get(8..),
        2 => {
            let (len, rest) = take_varint(bytes)?;
            let len = usize::try_from(len).ok()?;
            rest.get(len..)
        }
        5 => bytes.get(4..),
        _ => None,
    }
}

fn take_varint(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let mut value: u64 = 0;
    for (index, byte) in bytes.iter().take(10).enumerate() {
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Some((value, &bytes[index + 1..]));
        }
    }
    None
}

pub const GEO_LOYALSOLDIER_REPO: &str = "Loyalsoldier/v2ray-rules-dat";
pub const GEO_METACUBEX_REPO: &str = "MetaCubeX/meta-rules-dat";

const GITHUB_ROOT: &str = "https://github.com";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeoSource {
    #[default]
    Loyalsoldier,
    MetaCubeX,
    Custom {
        url: String,
    },
}

impl GeoSource {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Loyalsoldier => "Loyalsoldier",
            Self::MetaCubeX => "MetaCubeX",
            Self::Custom { .. } => "自定义",
        }
    }

    pub fn detail(&self) -> &'static str {
        match self {
            Self::Loyalsoldier => "社区维护（默认）",
            Self::MetaCubeX => "mihomo 社区维护，更新频繁",
            Self::Custom { .. } => "目录式前缀：补全 <文件名> 与 <文件名>.sha256sum",
        }
    }

    pub fn validate_custom_url(url: &str) -> Result<(), String> {
        custom_base(url).map(|_| ())
    }

    pub fn urls(&self, file_name: &str) -> Option<(String, String)> {
        let base = match self {
            Self::Loyalsoldier => {
                format!("{GITHUB_ROOT}/{GEO_LOYALSOLDIER_REPO}/releases/latest/download")
            }
            Self::MetaCubeX => {
                format!("{GITHUB_ROOT}/{GEO_METACUBEX_REPO}/releases/download/latest")
            }
            Self::Custom { url } => custom_base(url).ok()?,
        };
        Some((
            format!("{base}/{file_name}"),
            format!("{base}/{file_name}.sha256sum"),
        ))
    }
}

fn custom_base(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("链接尚不完整".to_owned());
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err("需使用 HTTPS（https://）".to_owned());
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return Err("需使用 HTTPS（https://）".to_owned());
    }
    if rest.is_empty() {
        return Err("链接尚不完整".to_owned());
    }
    if rest.contains("://")
        || rest
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '?' | '#' | '\\'))
    {
        return Err("链接格式无效".to_owned());
    }
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() {
        return Err("链接尚不完整".to_owned());
    }
    validate_custom_authority(authority)?;
    Ok(format!("https://{rest}").trim_end_matches('/').to_owned())
}

fn validate_custom_authority(authority: &str) -> Result<(), String> {
    if authority.contains('@') || authority.contains('+') {
        return Err("链接格式无效".to_owned());
    }
    let (host, _) =
        crate::routing::split_host_port(authority, "").map_err(|_| "链接格式无效".to_owned())?;
    if !host.is_ascii() {
        return Err("请将国际化域名转换为 Punycode 格式".to_owned());
    }
    if !authority.starts_with('[') && !valid_custom_host(host) {
        return Err("链接格式无效".to_owned());
    }
    Ok(())
}

fn valid_custom_host(host: &str) -> bool {
    host.bytes().any(|ch| ch.is_ascii_alphanumeric())
        && host
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'.' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> Vec<u8> {
        let mut out = vec![0x0a, name.len() as u8];
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&[0x12, 0x03, 1, 2, 3]);
        out
    }

    fn list(entries: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for name in entries {
            let body = entry(name);
            out.push(0x0a);
            out.push(body.len() as u8);
            out.extend_from_slice(&body);
        }
        out
    }

    #[test]
    fn updates_require_a_valid_record_of_the_correct_kind_and_referenced_tags() {
        let site = b"\x0a\x0c\x0a\x02CN\x12\x06\x08\x02\x12\x02cn";
        let ip = b"\x0a\x0e\x0a\x02CN\x12\x08\x0a\x04\xc0\x00\x02\x00\x10\x18";
        let mut settings = crate::Settings::default();
        settings.routing.add_preset(&crate::routing::CN_DOMAINS);
        for (kind, bytes) in [
            (GeoFile::GeoSite, site.as_slice()),
            (GeoFile::GeoIp, ip.as_slice()),
        ] {
            assert_eq!(
                GeoAssets::check_update(kind, bytes, &settings, None),
                Ok(false)
            );
            for bad in [
                b"\x0a\x04\x0a\x02CN".as_slice(),
                &bytes[..bytes.len() - 1],
                b"bad",
            ] {
                assert!(GeoAssets::check_update(kind, bad, &settings, None).is_err());
            }
        }
        assert!(GeoAssets::check_update(GeoFile::GeoSite, ip, &settings, None).is_err());
        assert!(GeoAssets::check_update(GeoFile::GeoIp, site, &settings, None).is_err());
        settings.routing.rules[0]
            .conditions
            .domains
            .push("geosite:midjourney".into());
        assert!(GeoAssets::check_update(GeoFile::GeoSite, site, &settings, None).is_err());
        assert_eq!(
            GeoAssets::check_update(GeoFile::GeoSite, site, &settings, Some("midjourney")),
            Ok(true)
        );
        let starter = include_bytes!("../../../resources/geo/geosite.dat");
        assert_eq!(
            GeoAssets::check_update(GeoFile::GeoSite, starter, &settings, Some("midjourney")),
            Ok(false)
        );
    }

    #[test]
    fn reads_top_level_section_names() {
        let names =
            read_sections(&list(&["cn", "geolocation-!cn", "private"])).expect("valid wire format");
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            ["cn", "geolocation-!cn", "private"]
        );
    }

    #[test]
    fn skips_unknown_fields_inside_entries() {
        let mut body = vec![0x18, 0x2a, 0x0a, 0x02];
        body.extend_from_slice(b"cn");
        let mut bytes = vec![0x0a, body.len() as u8];
        bytes.extend_from_slice(&body);
        let names = read_sections(&bytes).expect("valid");
        assert!(names.contains("cn"));
    }

    #[test]
    fn truncated_or_malformed_data_is_unknown() {
        assert_eq!(read_sections(&[0x0a, 0x05, 0x0a, 0x02, b'c']), None);
        assert_eq!(read_sections(&[0x0f, 0x00]), None);
        assert_eq!(read_sections(&[0x0a, 0x00]), None);
    }

    #[test]
    fn missing_directory_is_unknown_not_empty() {
        let assets = GeoAssets::load(Path::new("/definitely/not/a/geo/dir"));
        assert_eq!(assets.contains(GeoFile::GeoSite, "cn"), None);
        assert_eq!(assets.contains(GeoFile::GeoIp, "cn"), None);
        assert!(!assets.readable(GeoFile::GeoSite));
        assert_eq!(assets.status(GeoFile::GeoSite), "缺少资源");
        assert_eq!(GeoAssets::default().status(GeoFile::GeoSite), "尚未核验");
    }

    #[test]
    fn reads_assets_from_directory() {
        let dir = std::env::temp_dir().join(format!("xrz-geo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("geosite.dat"), list(&["cn", "openai"])).expect("write");
        std::fs::write(dir.join("geoip.dat"), list(&["private"])).expect("write");
        let assets = GeoAssets::load(&dir);
        assert_eq!(assets.contains(GeoFile::GeoSite, "openai"), Some(true));
        assert_eq!(assets.contains(GeoFile::GeoSite, "github"), Some(false));
        assert_eq!(assets.contains(GeoFile::GeoIp, "private"), Some(true));
        assert_eq!(assets.contains(GeoFile::GeoIp, "cn"), Some(false));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn contains_accepts_lowercase_names_for_uppercase_sections_and_keeps_exact_hits() {
        let dir = std::env::temp_dir().join(format!("xrz-geo-case-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("geosite.dat"), list(&["OPENAI", "CN", "github"])).expect("write");
        std::fs::write(dir.join("geoip.dat"), list(&["CN"])).expect("write");
        let assets = GeoAssets::load(&dir);
        assert_eq!(assets.contains(GeoFile::GeoSite, "openai"), Some(true));
        assert_eq!(assets.contains(GeoFile::GeoSite, "OPENAI"), Some(true));
        assert_eq!(assets.contains(GeoFile::GeoSite, "cn"), Some(true));
        assert_eq!(assets.contains(GeoFile::GeoSite, "github"), Some(true));
        assert_eq!(assets.contains(GeoFile::GeoSite, "missing"), Some(false));
        assert_eq!(assets.contains(GeoFile::GeoIp, "cn"), Some(true));
        assert_eq!(assets.contains(GeoFile::GeoIp, "private"), Some(false));
        std::fs::remove_file(dir.join("geoip.dat")).expect("remove");
        let assets = GeoAssets::load(&dir);
        assert_eq!(assets.contains(GeoFile::GeoIp, "cn"), None);
        assert_eq!(assets.contains(GeoFile::GeoSite, "openai"), Some(true));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn builtin_sources_point_at_release_direct_links_with_sha256sum() {
        let (asset, checksum) = GeoSource::Loyalsoldier
            .urls("geosite.dat")
            .expect("内置源必有直链");
        assert_eq!(
            asset,
            "https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest/download/geosite.dat"
        );
        assert_eq!(
            checksum,
            "https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest/download/geosite.dat.sha256sum"
        );
        let (asset, checksum) = GeoSource::MetaCubeX
            .urls("geoip.dat")
            .expect("内置源必有直链");
        assert_eq!(
            asset,
            "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.dat"
        );
        assert_eq!(
            checksum,
            "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.dat.sha256sum"
        );
    }

    #[test]
    fn custom_prefix_completes_both_files_and_rejects_non_http() {
        let custom = GeoSource::Custom {
            url: "https://mirror.example.com/geo/".to_owned(),
        };
        let (asset, checksum) = custom.urls("geosite.dat").expect("合法前缀必有直链");
        assert_eq!(asset, "https://mirror.example.com/geo/geosite.dat");
        assert_eq!(
            checksum,
            "https://mirror.example.com/geo/geosite.dat.sha256sum"
        );
        let no_slash = GeoSource::Custom {
            url: "https://mirror.example.com/geo".to_owned(),
        };
        assert_eq!(no_slash.urls("geosite.dat"), custom.urls("geosite.dat"));
        assert_eq!(
            GeoSource::Custom {
                url: "ftp://example.com/geo".to_owned()
            }
            .urls("geosite.dat"),
            None
        );
        assert_eq!(
            GeoSource::Custom {
                url: "not a url".to_owned()
            }
            .urls("geosite.dat"),
            None
        );
        assert_eq!(
            GeoSource::Custom {
                url: "http://mirror.example.com/geo".to_owned()
            }
            .urls("geosite.dat"),
            None
        );
    }

    #[test]
    fn degenerate_custom_prefixes_are_unavailable_not_malformed_links() {
        for url in ["https://", "https:///", "  ", "https://:8080/geo"] {
            assert_eq!(
                GeoSource::Custom {
                    url: url.to_owned()
                }
                .urls("geosite.dat"),
                None,
                "退化前缀应判源不可用：{url}"
            );
        }
        let ok = GeoSource::Custom {
            url: "https://mirror.example.com/geo".to_owned(),
        };
        assert_eq!(
            ok.urls("geosite.dat").expect("正常前缀必有直链").0,
            "https://mirror.example.com/geo/geosite.dat"
        );
    }

    #[test]
    fn custom_prefix_is_case_insensitive_on_scheme_and_tolerates_paste_whitespace() {
        let (asset, checksum) = GeoSource::Custom {
            url: "  HTTPS://Mirror.example.com/geo/".to_owned(),
        }
        .urls("geosite.dat")
        .expect("大写 scheme 与首尾空白不该被拒绝");
        assert_eq!(asset, "https://Mirror.example.com/geo/geosite.dat");
        assert_eq!(
            checksum,
            "https://Mirror.example.com/geo/geosite.dat.sha256sum"
        );
        assert_eq!(
            GeoSource::Custom {
                url: "HTTP://mirror.example.com/geo".to_owned()
            }
            .urls("geosite.dat"),
            None
        );
    }

    #[test]
    fn custom_url_validation_is_the_single_rule_for_urls() {
        for url in [
            "https://mirror.example.com/geo",
            "  HTTPS://Mirror.example.com/geo/  ",
            "https://127.0.0.1:8443/geo",
            "https://[2001:db8::1]:8443/geo",
            "https://mirror.example.com/geo//",
            "https://xn--fsqu00a.example/geo",
        ] {
            assert_eq!(GeoSource::validate_custom_url(url), Ok(()), "{url}");
            assert!(
                GeoSource::Custom {
                    url: url.to_owned()
                }
                .urls("geosite.dat")
                .is_some(),
                "{url}"
            );
        }
        for url in [
            "",
            "   ",
            "https://",
            "https:///geo",
            "https://:8443/geo",
            "http://mirror.example.com/geo",
            "ftp://mirror.example.com/geo",
            "mirror.example.com/geo",
            "https://mirror.example.com/geo path",
            "https://mirror.example.com/geo?raw=1",
            "https://mirror.example.com/geo#frag",
            "https://user:pass@mirror.example.com/geo",
            "https://mirror.example.com:0/geo",
            "https://mirror.example.com:70000/geo",
            "https://mirror.example.com:abc/geo",
            "https://mirror.example.com:+443/geo",
            "https://[2001:db8::1]:+443/geo",
            "https://2001:db8::1/geo",
            "https://[2001:db8::1/geo",
            "https://exa!mple.com/geo",
            "https://例子.example/geo",
        ] {
            let error = GeoSource::validate_custom_url(url).expect_err(url);
            assert!(!error.contains("mirror.example.com"), "{error}");
            assert!(
                GeoSource::Custom {
                    url: url.to_owned()
                }
                .urls("geosite.dat")
                .is_none(),
                "{url}"
            );
        }
        assert_eq!(
            GeoSource::validate_custom_url("http://mirror.example.com/geo"),
            Err("需使用 HTTPS（https://）".to_owned())
        );
        assert_eq!(
            GeoSource::validate_custom_url("https://"),
            Err("链接尚不完整".to_owned())
        );
    }

    #[test]
    fn serde_uses_snake_case_and_defaults_to_loyalsoldier() {
        assert_eq!(GeoSource::default(), GeoSource::Loyalsoldier);
        assert_eq!(
            serde_json::from_str::<GeoSource>("\"loyalsoldier\"").expect("snake_case 命名"),
            GeoSource::Loyalsoldier
        );
        assert_eq!(
            serde_json::from_str::<GeoSource>("\"meta_cube_x\"").expect("snake_case 命名"),
            GeoSource::MetaCubeX
        );
        let custom = GeoSource::Custom {
            url: "https://m.example.com/".to_owned(),
        };
        let json = serde_json::to_string(&custom).expect("序列化");
        assert!(
            json.contains("custom") && json.contains("m.example.com"),
            "{json}"
        );
    }
}
