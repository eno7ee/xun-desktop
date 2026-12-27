use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::capture;
use crate::text::{exit_code_text, io_reason, truncate_tail, with_detail};

pub const VALIDATE_TIMEOUT: Duration = Duration::from_secs(10);

const GENERIC_ISSUE_ADVICE: &str = "配置不符合内核约束；请检查保存配置后重试";

const SAFE_CONFIG_ROOTS: &[&str] = &[
    "api",
    "burstObservatory",
    "config",
    "dns",
    "fakedns",
    "inbounds",
    "log",
    "metrics",
    "observatory",
    "outbounds",
    "policy",
    "reverse",
    "routing",
    "shutdown_grace_period",
    "shutdownGracePeriod",
    "stats",
    "transport",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidateIssue {
    pub path: Option<String>,
    pub code: Option<String>,
    pub hint: Option<String>,
}

impl ValidateIssue {
    pub fn advice(&self) -> String {
        self.hint
            .clone()
            .unwrap_or_else(|| GENERIC_ISSUE_ADVICE.to_owned())
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(path) = &self.path {
            parts.push(format!("位置 {path}"));
        }
        if let Some(code) = &self.code {
            parts.push(format!("代码 {code}"));
        }
        parts.push(format!("建议 {}", self.advice()));
        parts.join("；")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidateOutcome {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub issues: Vec<String>,
    pub locations: Vec<ValidateIssue>,
    pub output: String,
}

pub const PASS_CONCLUSION: &str = "校验通过";

impl ValidateOutcome {
    pub fn conclusion(&self) -> String {
        if self.ok {
            return PASS_CONCLUSION.to_owned();
        }
        let detail = self.output.trim();
        if self.timed_out {
            with_detail("校验超时：内核未在限定时间内退出".to_owned(), detail)
        } else if !self.issues.is_empty() {
            format!("校验失败：{}", self.issues.join("；"))
        } else if detail.is_empty() {
            format!("校验失败（退出码 {}）", exit_code_text(self.exit_code))
        } else {
            format!(
                "校验失败（退出码 {}）：{}",
                exit_code_text(self.exit_code),
                detail
            )
        }
    }

    pub fn safe_issues(&self) -> Vec<String> {
        if self.ok {
            return Vec::new();
        }
        let mut safe = Vec::new();
        if !self.locations.is_empty() {
            for (index, issue) in self.locations.iter().enumerate() {
                if issue.code.is_some() || issue.hint.is_some() {
                    safe.push(issue.advice());
                } else if let Some(message) = self.issues.get(index) {
                    safe.push(redact_detail(message));
                } else {
                    safe.push(issue.advice());
                }
            }
        } else {
            safe.extend(self.issues.iter().map(|message| redact_detail(message)));
        }
        if safe.is_empty() {
            if self.timed_out {
                safe.push("校验超时：内核未在限定时间内退出".to_owned());
            } else if self.output.trim().is_empty() {
                safe.push(format!(
                    "校验失败（退出码 {}）",
                    exit_code_text(self.exit_code)
                ));
            } else {
                safe.push(redact_detail(&self.output));
            }
        }
        safe
    }
}

pub fn validate_config(kernel: &Path, config_path: &Path) -> ValidateOutcome {
    validate_config_with_timeout(kernel, config_path, VALIDATE_TIMEOUT)
}

pub fn validate_config_with_timeout(
    kernel: &Path,
    config_path: &Path,
    timeout: Duration,
) -> ValidateOutcome {
    let mut command = Command::new(kernel);
    command
        .arg("-c")
        .arg(config_path)
        .arg("validate")
        .arg("--json");
    run_captured(command, timeout)
}

fn run_captured(command: Command, timeout: Duration) -> ValidateOutcome {
    let captured = match capture::run(command, timeout) {
        Ok(captured) => captured,
        Err(error) => {
            return ValidateOutcome {
                ok: false,
                exit_code: None,
                timed_out: false,
                issues: Vec::new(),
                locations: Vec::new(),
                output: with_detail("无法运行内核校验".to_owned(), &io_reason(&error)),
            };
        }
    };

    if let Some(wait_error) = &captured.wait_error {
        return ValidateOutcome {
            ok: false,
            exit_code: None,
            timed_out: false,
            issues: Vec::new(),
            locations: Vec::new(),
            output: truncate_tail(&format!("{wait_error}；{}", captured.merged()), 400),
        };
    }

    let from_verdict = (!captured.timed_out)
        .then(|| parse_verdict(&captured.stdout))
        .flatten()
        .map(|(valid, issues, locations)| ValidateOutcome {
            ok: valid && captured.success(),
            exit_code: captured.exit_code(),
            timed_out: captured.timed_out,
            issues,
            locations,
            output: String::new(),
        });

    from_verdict.unwrap_or_else(|| ValidateOutcome {
        ok: captured.success(),
        exit_code: captured.exit_code(),
        timed_out: captured.timed_out,
        issues: Vec::new(),
        locations: Vec::new(),
        output: truncate_tail(&captured.merged(), 400),
    })
}

fn legacy_issue_field(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in raw.trim().chars() {
        if ch.is_control() || ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            if out.len() >= 159 {
                out.push('…');
                break;
            }
            out.push(' ');
            pending_space = false;
        }
        if out.len() + ch.len_utf8() > 159 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    (!out.is_empty()).then_some(out)
}

fn boundary_before(chars: &[char], index: usize) -> bool {
    index
        .checked_sub(1)
        .and_then(|previous| chars.get(previous))
        .is_none_or(|ch| !ch.is_ascii_alphanumeric() && *ch != '_')
}

fn skip_spaces(chars: &[char], mut index: usize) -> usize {
    while chars.get(index).is_some_and(|ch| ch.is_whitespace()) {
        index += 1;
    }
    index
}

fn starts_with_ascii_ci(chars: &[char], index: usize, pattern: &str) -> bool {
    for (cursor, expected) in (index..).zip(pattern.chars()) {
        let Some(actual) = chars.get(cursor) else {
            return false;
        };
        if !actual.eq_ignore_ascii_case(&expected) {
            return false;
        }
    }
    true
}

fn is_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            ',' | ';' | ')' | ']' | '}' | '，' | '；' | '。' | '"' | '\''
        )
}

fn consume_value(chars: &[char], index: usize) -> usize {
    let mut cursor = skip_spaces(chars, index);
    if let Some(quote @ ('"' | '\'')) = chars.get(cursor).copied() {
        cursor += 1;
        while let Some(ch) = chars.get(cursor).copied() {
            cursor += 1;
            if ch == '\\' {
                cursor += 1;
                continue;
            }
            if ch == quote {
                break;
            }
        }
        return cursor;
    }
    let start = cursor;
    while let Some(ch) = chars.get(cursor).copied() {
        if is_delimiter(ch) || matches!(ch, ':' | '=') {
            break;
        }
        cursor += 1;
    }
    if cursor == start { start } else { cursor }
}

fn sensitive_key(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("passwd")
        || lower.contains("authorization")
        || lower.contains("credential")
        || lower.contains("apikey")
        || lower.contains("api_key")
        || lower.contains("api-key")
        || matches!(lower.as_str(), "auth" | "bearer" | "basic")
}

fn credential_span(chars: &[char], index: usize) -> Option<usize> {
    if !boundary_before(chars, index) {
        return None;
    }
    let first = chars.get(index).copied()?;
    if !(first.is_ascii_alphanumeric() || first == '_') {
        return None;
    }
    let mut end = index;
    while chars
        .get(end)
        .copied()
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
    {
        end += 1;
    }
    let word: String = chars[index..end].iter().collect();
    let lower = word.to_ascii_lowercase();
    if !sensitive_key(&word) {
        return None;
    }
    let mut cursor = skip_spaces(chars, end);
    if matches!(chars.get(cursor).copied(), Some('"' | '\'')) {
        let after_quote = cursor + 1;
        let separator = skip_spaces(chars, after_quote);
        if matches!(chars.get(separator).copied(), Some('=' | ':' | '：')) {
            cursor = separator;
        } else {
            return Some(consume_value(chars, cursor));
        }
    }
    if matches!(chars.get(cursor).copied(), Some('=' | ':' | '：')) {
        cursor += 1;
        cursor = skip_spaces(chars, cursor);
        let value_start = cursor;
        let after = consume_value(chars, cursor);
        let value: String = chars[value_start..after.min(chars.len())].iter().collect();
        let trimmed_value = value
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_ascii_lowercase();
        if lower.contains("authorization") && matches!(trimmed_value.as_str(), "bearer" | "basic") {
            return Some(consume_value(chars, after));
        }
        return Some(after);
    }
    if matches!(lower.as_str(), "bearer" | "basic") {
        let after = skip_spaces(chars, cursor);
        if after > end && after < chars.len() {
            return Some(consume_value(chars, after));
        }
    }
    if cursor > end && cursor < chars.len() {
        let mut value_start = cursor;
        for connector in ["is", "was"] {
            if starts_with_ascii_ci(chars, value_start, connector) {
                let after_connector = value_start + connector.len();
                if chars
                    .get(after_connector)
                    .copied()
                    .is_some_and(|ch| ch.is_whitespace())
                {
                    let next = skip_spaces(chars, after_connector);
                    if next > after_connector && next < chars.len() {
                        value_start = next;
                    }
                    break;
                }
            }
        }
        return Some(consume_value(chars, value_start));
    }
    None
}

fn uuid_span(chars: &[char], index: usize) -> Option<usize> {
    if !boundary_before(chars, index) {
        return None;
    }
    let mut cursor = index;
    for (group_index, length) in [8, 4, 4, 4, 12].into_iter().enumerate() {
        if group_index > 0 {
            if chars.get(cursor).copied() != Some('-') {
                return None;
            }
            cursor += 1;
        }
        for _ in 0..length {
            if !chars.get(cursor).copied()?.is_ascii_hexdigit() {
                return None;
            }
            cursor += 1;
        }
    }
    let after = chars
        .get(cursor)
        .is_none_or(|ch| !ch.is_ascii_alphanumeric() && *ch != '_');
    after.then_some(cursor)
}

fn url_span(chars: &[char], index: usize) -> Option<usize> {
    if !boundary_before(chars, index) {
        return None;
    }
    if ![
        "http://", "https://", "file://", "unix://", "ws://", "wss://",
    ]
    .iter()
    .any(|prefix| starts_with_ascii_ci(chars, index, prefix))
    {
        return None;
    }
    let mut cursor = index;
    while let Some(ch) = chars.get(cursor).copied() {
        if is_delimiter(ch) {
            break;
        }
        cursor += 1;
    }
    (cursor > index).then_some(cursor)
}

fn path_span(chars: &[char], index: usize) -> Option<usize> {
    if !boundary_before(chars, index) {
        return None;
    }
    let first = chars.get(index).copied()?;
    if first.is_whitespace() || matches!(first, '(' | '[' | '{' | '=' | ':' | '：') {
        return None;
    }
    let mut cursor = index;
    while let Some(ch) = chars.get(cursor).copied() {
        if is_delimiter(ch) || matches!(ch, '：') {
            break;
        }
        cursor += 1;
    }
    if cursor == index {
        return None;
    }
    let token: String = chars[index..cursor].iter().collect();
    let trimmed = token.trim_end_matches([':', '：', '，', '；', '。']);
    if trimmed.is_empty() {
        return None;
    }
    let probe = trimmed
        .trim_end_matches(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')))
        .trim_end_matches('.');
    let lower = probe.to_ascii_lowercase();
    let bytes = trimmed.as_bytes();
    let windows_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let has_separator = trimmed.contains('/') || trimmed.contains('\\');
    let has_extension = [
        ".json", ".toml", ".yaml", ".yml", ".dat", ".log", ".sock", ".pid", ".conf", ".ini",
        ".key", ".pem",
    ]
    .iter()
    .any(|extension| lower.ends_with(extension));
    (windows_drive || has_separator || has_extension).then_some(cursor)
}

fn redact_detail(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        if let Some(end) = credential_span(&chars, index) {
            out.push_str("[凭据]");
            index = end;
            continue;
        }
        if let Some(end) = url_span(&chars, index) {
            out.push_str("[地址]");
            index = end;
            continue;
        }
        if let Some(end) = uuid_span(&chars, index) {
            out.push_str("[标识]");
            index = end;
            continue;
        }
        if let Some(end) = path_span(&chars, index) {
            out.push_str("[路径]");
            index = end;
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    legacy_issue_field(&out).unwrap_or_else(|| "未提供校验详情".to_owned())
}

fn safe_issue_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 120 || !trimmed.is_ascii() {
        return None;
    }
    if !trimmed
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '[' | ']' | '-'))
    {
        return None;
    }
    let root = trimmed.split(['.', '[']).next().unwrap_or_default();
    SAFE_CONFIG_ROOTS
        .contains(&root)
        .then(|| trimmed.to_owned())
}

fn known_issue_code(raw: &str) -> Option<(&'static str, &'static str)> {
    let normalized = raw.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "required" | "missing_field" | "missing_required_field" => {
            Some(("missing_field", "缺少必填字段；请补全保存配置后重试"))
        }
        "unknown_field" | "unsupported_field" | "deny_unknown_fields" => Some((
            "unknown_field",
            "包含当前内核不支持的字段；请移除或更新内核",
        )),
        "invalid_type" => Some(("invalid_type", "字段类型不符合内核要求；请检查保存配置")),
        "invalid_value" | "invalid_format" | "invalid_pattern" => Some((
            "invalid_value",
            "字段值或格式不符合内核要求；请检查保存配置",
        )),
        "invalid_range" | "invalid_port" => {
            Some(("invalid_range", "端口或数值范围无效；请检查保存配置"))
        }
        "invalid_dns" | "dns_error" => {
            Some(("invalid_dns", "DNS 配置无效；请检查 DNS 服务器与解析策略"))
        }
        "invalid_routing" | "invalid_rule" | "routing_error" => {
            Some(("invalid_routing", "分流规则无效；请检查规则目标与出站引用"))
        }
        "invalid_inbound" | "invalid_outbound" => Some((
            "invalid_inbound",
            "入站或出站配置无效；请检查节点与本地端口",
        )),
        "invalid_api" => Some(("invalid_api", "管理接口配置无效；请检查本地管理地址")),
        "duplicate_tag" | "duplicate" | "duplicate_field" => {
            Some(("duplicate_tag", "存在重复标识；请检查入站、出站与规则标识"))
        }
        "dangling_reference" | "unknown_tag" | "missing_outbound" => {
            Some(("dangling_reference", "引用了不存在的出站或标识；请检查规则"))
        }
        "parse_error" | "json_parse" | "invalid_config" | "config_parse" => {
            Some(("parse_error", "配置无法解析；请检查保存配置格式"))
        }
        "config_invalid" => Some(("config_invalid", GENERIC_ISSUE_ADVICE)),
        _ => None,
    }
}

fn parse_verdict(stdout: &str) -> Option<(bool, Vec<String>, Vec<ValidateIssue>)> {
    #[derive(serde::Deserialize)]
    struct Verdict {
        valid: bool,
        #[serde(default)]
        issues: Vec<Issue>,
    }
    #[derive(serde::Deserialize)]
    struct Issue {
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        code: Option<String>,
        #[serde(default)]
        hint: Option<String>,
    }
    let verdict: Verdict = serde_json::from_str(stdout.trim()).ok()?;
    let mut messages = Vec::new();
    let mut locations = Vec::new();
    for issue in verdict.issues {
        let path = issue.path.as_deref().and_then(safe_issue_path);
        let raw_code = issue
            .code
            .as_deref()
            .map(str::trim)
            .filter(|code| !code.is_empty());
        let raw_hint_present = issue
            .hint
            .as_deref()
            .is_some_and(|hint| !hint.trim().is_empty());
        let structured_mode = raw_code.is_some() || raw_hint_present;
        let (code, hint) = if structured_mode {
            match raw_code.and_then(known_issue_code) {
                Some((code, advice)) => (Some(code.to_owned()), Some(advice.to_owned())),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let text = if structured_mode {
            ValidateIssue {
                path: path.clone(),
                code: code.clone(),
                hint: hint.clone(),
            }
            .summary()
        } else {
            issue
                .message
                .as_deref()
                .and_then(legacy_issue_field)
                .unwrap_or_else(|| "未提供校验详情".to_owned())
        };
        messages.push(text);
        locations.push(ValidateIssue { path, code, hint });
    }
    Some((verdict.valid, messages, locations))
}

pub struct TempConfig {
    path: PathBuf,
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

impl TempConfig {
    pub fn write(contents: &[u8]) -> std::io::Result<Self> {
        for _ in 0..8 {
            let name = format!(
                "xrz-validate-{}-{}.json",
                std::process::id(),
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(name);
            match write_new(&path, contents) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "无法创建唯一的临时配置文件",
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn write_new(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    if let Err(error) = file.write_all(contents) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

impl Drop for TempConfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn kernel_bin() -> Option<PathBuf> {
        if let Ok(raw) = std::env::var("XC_KERNEL_BIN") {
            let path = PathBuf::from(raw);
            if path.is_file() {
                return Some(path);
            }
        }
        let name = if cfg!(windows) { "xun.exe" } else { "xun" };
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../bin")
            .join(name);
        path.is_file().then_some(path)
    }

    #[test]
    fn parse_verdict_reads_valid_and_issue_messages() {
        let (valid, issues, locations) =
            parse_verdict(r#"{"inbounds":1,"outbounds":1,"valid":true}"#).expect("合法输出");
        assert!(valid);
        assert!(issues.is_empty());
        assert!(locations.is_empty());

        let (valid, issues, locations) = parse_verdict(
            r#"{"issues":[{"hint":null,"message":"config error: 缺出站","path":"config"}],"valid":false}"#,
        )
        .expect("非法输出");
        assert!(!valid);
        assert_eq!(issues, vec!["config error: 缺出站".to_owned()]);
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0].path.as_deref(), Some("config"));
        assert!(locations[0].code.is_none());
        assert!(locations[0].hint.is_none());

        assert!(parse_verdict("Validating configuration: ...").is_none());
    }

    #[test]
    fn structured_issues_use_known_code_advice_instead_of_raw_fields() {
        let raw = r#"{"issues":[{"message":"token=secret-value raw config: {\"token\":\"secret\"}","path":"dns.servers[0]","code":"invalid_dns","hint":"check token=secret-hint"}],"valid":false}"#;
        let (valid, issues, locations) = parse_verdict(raw).expect("结构化非法输出");
        assert!(!valid);
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0].path.as_deref(), Some("dns.servers[0]"));
        assert_eq!(locations[0].code.as_deref(), Some("invalid_dns"));
        assert_eq!(
            locations[0].hint.as_deref(),
            Some("DNS 配置无效；请检查 DNS 服务器与解析策略")
        );
        assert_eq!(
            locations[0].advice(),
            "DNS 配置无效；请检查 DNS 服务器与解析策略"
        );
        let shown = format!("{issues:?} {locations:?}");
        for secret in ["secret-value", "secret-hint", "raw config"] {
            assert!(!shown.contains(secret), "{secret} leaked: {shown}");
        }
        assert!(issues[0].contains("invalid_dns"), "{issues:?}");
    }

    #[test]
    fn unknown_code_or_unsafe_path_never_falls_back_to_raw_hint_or_message() {
        let raw = serde_json::json!({
            "valid": false,
            "issues": [{
                "message": "token=secret-message",
                "path": "token.secretValue",
                "code": "secret_code_value",
                "hint": "secret-hint-value"
            }]
        });
        let (_, issues, locations) = parse_verdict(&raw.to_string()).expect("解析");
        assert!(locations[0].path.is_none());
        assert!(locations[0].code.is_none());
        assert!(locations[0].hint.is_none());
        assert_eq!(
            locations[0].advice(),
            "配置不符合内核约束；请检查保存配置后重试"
        );
        let shown = format!("{issues:?} {locations:?}");
        for secret in [
            "secret-message",
            "secretValue",
            "secret_code_value",
            "secret-hint",
        ] {
            assert!(!shown.contains(secret), "{secret} leaked: {shown}");
        }
    }

    #[test]
    fn legacy_messages_stay_compatible_and_unsafe_structured_paths_are_dropped() {
        let legacy = serde_json::json!({
            "valid": false,
            "issues": [{
                "path": "routing\nrule",
                "message": format!("x{}", "y".repeat(300)),
                "hint": null
            }]
        });
        let (_, issues, locations) = parse_verdict(&legacy.to_string()).expect("旧版解析");
        assert_eq!(locations[0].path, None);
        assert_eq!(locations[0].code, None);
        assert_eq!(locations[0].hint, None);
        assert!(issues[0].ends_with('…'), "{issues:?}");
        assert!(issues[0].len() <= 162, "{issues:?}");

        let structured = serde_json::json!({
            "valid": false,
            "issues": [{
                "path": "routing.rules[0].outboundTag",
                "code": "unknown_field",
                "hint": "raw-secret-hint",
                "message": "raw-secret-message"
            }]
        });
        let (_, issues, locations) = parse_verdict(&structured.to_string()).expect("结构化解析");
        assert_eq!(
            locations[0].path.as_deref(),
            Some("routing.rules[0].outboundTag")
        );
        assert_eq!(locations[0].code.as_deref(), Some("unknown_field"));
        assert_eq!(
            locations[0].hint.as_deref(),
            Some("包含当前内核不支持的字段；请移除或更新内核")
        );
        let shown = format!("{issues:?} {locations:?}");
        assert!(!shown.contains("raw-secret"), "{shown}");
    }

    #[test]
    fn safe_issues_redact_legacy_paths_credentials_and_urls_but_keep_business_text() {
        let outcome = ValidateOutcome {
            ok: false,
            exit_code: Some(1),
            timed_out: false,
            issues: vec![
                "config error: 缺出站；无法读取 /home/alice/.config/xun/config.json；token=secret-token-value；Authorization: Bearer secret-bearer；https://user:pass@example.com/path"
                    .to_owned(),
            ],
            locations: vec![ValidateIssue {
                path: Some("config".to_owned()),
                code: None,
                hint: None,
            }],
            output: String::new(),
        };
        let safe = outcome.safe_issues().join(" ");
        assert!(safe.contains("config error"), "{safe}");
        assert!(safe.contains("缺出站"), "{safe}");
        for leak in [
            "alice",
            "/home",
            "config.json",
            "secret-token-value",
            "secret-bearer",
            "Bearer",
            "user:pass",
            "example.com",
        ] {
            assert!(!safe.contains(leak), "{leak} leaked: {safe}");
        }

        let fallback = ValidateOutcome {
            ok: false,
            exit_code: Some(1),
            timed_out: false,
            issues: Vec::new(),
            locations: Vec::new(),
            output: "open /home/alice/xun/config.json failed\n读取config.json失败 Bearer secret-bearer\ntoken=secret-token \"secret\":\"secret-json\" C:\\Users\\alice\\xun\\config.json"
                .to_owned(),
        };
        let safe = fallback.safe_issues().join(" ");
        assert!(safe.contains("failed"), "{safe}");
        for leak in [
            "alice",
            "/home",
            "config.json",
            "Users",
            "secret-bearer",
            "secret-token",
            "secret-json",
        ] {
            assert!(!safe.contains(leak), "{leak} leaked: {safe}");
        }
    }

    #[test]
    fn safe_issues_redact_unknown_legacy_uuids_and_passwords() {
        let messages = [
            "config error: object 550e8400-e29b-41d4-a716-446655440000 failed",
            "config error: password hunter2 rejected",
            "config error: password \"hunter2\" rejected",
            "config error: password is hunter2 rejected",
            "config error: password：hunter2 rejected",
            "config error: {\"password\":\"hunter2\"} rejected",
        ];
        for message in messages {
            let outcome = ValidateOutcome {
                ok: false,
                exit_code: Some(1),
                timed_out: false,
                issues: vec![message.to_owned()],
                locations: vec![ValidateIssue {
                    path: None,
                    code: None,
                    hint: None,
                }],
                output: String::new(),
            };
            let safe = outcome.safe_issues().join(" ");
            assert!(safe.contains("config error"), "{message} -> {safe}");
            assert!(!safe.contains("550e8400"), "{message} -> {safe}");
            assert!(!safe.contains("e29b"), "{message} -> {safe}");
            assert!(!safe.contains("hunter2"), "{message} -> {safe}");
        }

        let fallback = ValidateOutcome {
            ok: false,
            exit_code: Some(1),
            timed_out: false,
            issues: Vec::new(),
            locations: Vec::new(),
            output: "open failed for 550E8400-E29B-41D4-A716-446655440000 password hunter2"
                .to_owned(),
        };
        let safe = fallback.safe_issues().join(" ");
        assert!(!safe.contains("550E8400"), "{safe}");
        assert!(!safe.contains("446655440000"), "{safe}");
        assert!(!safe.contains("hunter2"), "{safe}");
    }

    #[test]
    fn safe_issues_use_static_advice_for_structured_new_ui() {
        let raw = r#"{"issues":[{"message":"token=secret-message","path":"dns.servers[0]","code":"invalid_dns","hint":"/home/alice/secret-hint"}],"valid":false}"#;
        let (valid, issues, locations) = parse_verdict(raw).expect("结构化解析");
        let outcome = ValidateOutcome {
            ok: valid,
            exit_code: Some(1),
            timed_out: false,
            issues,
            locations,
            output: "raw-stderr /home/alice/secret-stdout".to_owned(),
        };
        let safe = outcome.safe_issues().join(" ");
        assert_eq!(safe, "DNS 配置无效；请检查 DNS 服务器与解析策略");
        assert!(!safe.contains("secret"), "{safe}");
        assert!(!safe.contains("/home"), "{safe}");
        assert!(!safe.contains("dns.servers"), "{safe}");

        let real = r#"{"issues":[{"category":"schema","code":"config_parse","column":2,"hint":"Fix the JSON syntax","line":1,"message":"Failed to parse uuid 550e8400-e29b-41d4-a716-446655440000 password hunter2","path":"config","severity":"error"}],"valid":false}"#;
        let (valid, issues, locations) = parse_verdict(real).expect("真实 0.6 --json 结构化输出");
        let outcome = ValidateOutcome {
            ok: valid,
            exit_code: Some(1),
            timed_out: false,
            issues,
            locations,
            output: String::new(),
        };
        let safe = outcome.safe_issues().join(" ");
        assert_eq!(safe, "配置无法解析；请检查保存配置格式");
        assert!(!safe.contains("550e8400"), "{safe}");
        assert!(!safe.contains("hunter2"), "{safe}");
        assert!(!safe.contains("Failed to parse"), "{safe}");
    }

    #[test]
    fn real_v06_validate_json_and_json_v1_share_structured_issue_fields() {
        let json = r#"{"issues":[{"code":"config_invalid","hint":"Correct the value at this path and run `xun validate` again","message":"config error: At least one outbound is required","path":"config","severity":"error"}],"valid":false}"#;
        let v1 = r#"{"command":"validate","error_code":"config_invalid","issues":[{"code":"config_invalid","hint":"Correct the value at this path and run `xun validate` again","message":"config error: At least one outbound is required","path":"config","severity":"error"}],"ok":false,"schema_version":1,"valid":false}"#;
        let (valid_json, issues_json, locations_json) = parse_verdict(json).expect("--json");
        let (valid_v1, issues_v1, locations_v1) = parse_verdict(v1).expect("--json-v1");
        assert_eq!(valid_json, valid_v1);
        assert_eq!(issues_json, issues_v1);
        assert_eq!(locations_json, locations_v1);
        assert_eq!(locations_json[0].code.as_deref(), Some("config_invalid"));
        assert_eq!(locations_json[0].path.as_deref(), Some("config"));
    }

    #[test]
    fn temp_config_is_private_and_removed_on_drop() {
        let temp = TempConfig::write(b"{\"inbounds\":[]}").expect("write temp config");
        let path = temp.path().to_path_buf();
        assert_eq!(std::fs::read(&path).expect("read"), b"{\"inbounds\":[]}");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "临时配置应仅属主可读写");
        }

        drop(temp);
        assert!(!path.exists(), "TempConfig 离开作用域应删除临时文件");
    }

    #[test]
    #[cfg(unix)]
    fn captured_output_and_exit_code() {
        let mut command = Command::new("sh");
        command.args(["-c", "printf hi; printf oops >&2; exit 3"]);
        let outcome = run_captured(command, Duration::from_secs(5));
        assert!(!outcome.ok);
        assert!(!outcome.timed_out);
        assert_eq!(outcome.exit_code, Some(3));
        assert!(outcome.output.contains("hi"), "{}", outcome.output);
        assert!(outcome.output.contains("oops"), "{}", outcome.output);
    }

    #[test]
    #[cfg(unix)]
    fn timeout_kills_process() {
        let mut command = Command::new("sh");
        command.args(["-c", "exec sleep 5"]);
        let started = std::time::Instant::now();
        let outcome = run_captured(command, std::time::Duration::from_millis(150));
        assert!(outcome.timed_out);
        assert!(!outcome.ok);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(4),
            "超时应及时返回，实际 {:?}",
            started.elapsed()
        );
    }

    #[test]
    #[cfg(windows)]
    fn timeout_kills_process() {
        let mut command = Command::new("cmd");
        command.args(["/C", "ping -n 6 127.0.0.1 >NUL"]);
        let outcome = run_captured(command, std::time::Duration::from_millis(150));
        assert!(outcome.timed_out);
        assert!(!outcome.ok);
    }

    #[test]
    fn real_kernel_validates_assembled_config() {
        let Some(kernel) = kernel_bin() else {
            eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
            return;
        };
        let temp = TempConfig::write(
            br#"{"inbounds":[{"port":10899,"listen":"127.0.0.1","protocol":"socks"}],"outbounds":[{"protocol":"freedom"}]}"#,
        )
        .expect("write config");

        let outcome = validate_config(&kernel, temp.path());
        assert!(outcome.ok, "应校验通过：{outcome:?}");
        assert!(outcome.ok);

        let bad = TempConfig::write(
            br#"{"inbounds":[{"port":10899,"listen":"127.0.0.1","protocol":"socks"}]}"#,
        )
        .expect("write bad config");
        let outcome = validate_config(&kernel, bad.path());
        assert!(!outcome.ok, "非法配置应校验失败：{outcome:?}");
        assert!(!outcome.issues.is_empty(), "应带回内核 issues：{outcome:?}");

        let unparseable =
            TempConfig::write(br#"{"inbounds": "not-an-array"}"#).expect("write bad config");
        let outcome = validate_config(&kernel, unparseable.path());
        assert!(!outcome.ok, "解析失败应校验失败：{outcome:?}");
        assert!(
            !outcome.issues.is_empty(),
            "解析错误应带回内核 issues：{outcome:?}"
        );
        assert_eq!(outcome.exit_code, Some(1), "解析失败应返回非零退出码");
    }
}
