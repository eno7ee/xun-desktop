use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::Value;

use crate::capture;
use crate::text::io_reason;
use crate::update::Version;

pub const CAPABILITIES_TIMEOUT: Duration = Duration::from_secs(5);
pub const SCHEMA_TIMEOUT: Duration = Duration::from_secs(5);
pub const DIFF_TIMEOUT: Duration = Duration::from_secs(10);
pub const DOCTOR_TIMEOUT: Duration = Duration::from_secs(15);
pub const STATUS_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectionError {
    Timeout,
    Unsupported,
    Invalid,
    Rejected,
    Failed { code: Option<i32> },
    InvalidOutput,
    UnknownImpact,
    Inconsistent,
    NonLoopback,
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelCapabilities {
    pub version: String,
    pub commands: Vec<String>,
    pub config_schema: bool,
    pub routing_reload_on_hup: bool,
    pub runtime_status: bool,
    pub reload_supported: bool,
    pub reload_requires_opt_in: bool,
}

impl KernelCapabilities {
    pub fn has_command(&self, name: &str) -> bool {
        self.commands.iter().any(|command| command == name)
    }

    pub fn supports_config_schema(&self) -> bool {
        self.config_schema && self.has_command("config")
    }

    pub fn supports_config_diff(&self) -> bool {
        self.has_command("config")
    }

    pub fn supports_doctor(&self) -> bool {
        self.has_command("doctor")
    }

    pub fn supports_status(&self) -> bool {
        self.runtime_status && self.has_command("status")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigSchema {
    properties: BTreeSet<String>,
    routing: BTreeSet<String>,
    dns: BTreeSet<String>,
}

impl ConfigSchema {
    pub fn top_level_count(&self) -> usize {
        self.properties.len()
    }

    pub fn declares_top(&self, field: &str) -> bool {
        self.properties.contains(field)
    }

    pub fn declares_routing(&self, field: &str) -> bool {
        self.routing.contains(field)
    }

    pub fn declares_dns(&self, field: &str) -> bool {
        self.dns.contains(field)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffImpact {
    Unchanged,
    Reloadable,
    RestartRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigChange {
    pub path: String,
    pub kind: ChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDiff {
    pub equal: bool,
    pub impact: DiffImpact,
    pub changes: Vec<ConfigChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoctorStatus {
    Ok,
    Warning,
    Error,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorCheck {
    pub status: DoctorStatus,
    pub id: Option<String>,
    pub code: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    pub reported_ok: Option<bool>,
    pub checks: Vec<DoctorCheck>,
}

impl DoctorReport {
    pub fn count(&self, status: DoctorStatus) -> usize {
        self.checks
            .iter()
            .filter(|check| check.status == status)
            .count()
    }

    pub fn failed(&self) -> bool {
        self.reported_ok == Some(false) || self.count(DoctorStatus::Error) > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeStatus {
    pub disk_matches_runtime: Option<bool>,
    pub reload_enabled: Option<bool>,
    pub restart_required: Option<bool>,
}

pub fn probe_capabilities(kernel: &Path) -> Result<KernelCapabilities, InspectionError> {
    probe_capabilities_with_timeout(kernel, CAPABILITIES_TIMEOUT)
}

pub fn probe_capabilities_with_timeout(
    kernel: &Path,
    timeout: Duration,
) -> Result<KernelCapabilities, InspectionError> {
    let mut command = Command::new(kernel);
    command.arg("capabilities").arg("--json-v1");
    let captured = capture::run(command, timeout).map_err(io_error)?;
    if captured.timed_out {
        return Err(InspectionError::Timeout);
    }
    if captured.wait_error.is_some() {
        return Err(InspectionError::Failed { code: None });
    }
    if !captured.success() {
        return Err(exit_error(&captured));
    }
    parse_capabilities(&captured.stdout)
}

pub fn parse_capabilities(stdout: &str) -> Result<KernelCapabilities, InspectionError> {
    let value: Value =
        serde_json::from_str(stdout.trim()).map_err(|_| InspectionError::InvalidOutput)?;
    let object = value.as_object().ok_or(InspectionError::InvalidOutput)?;
    if object.get("schema_version").and_then(Value::as_u64) != Some(1) {
        return Err(InspectionError::InvalidOutput);
    }
    match object.get("ok") {
        Some(Value::Bool(true)) => {}
        Some(Value::Bool(false)) => return Err(InspectionError::Rejected),
        _ => return Err(InspectionError::InvalidOutput),
    }
    if object.get("command").and_then(Value::as_str) != Some("capabilities") {
        return Err(InspectionError::InvalidOutput);
    }
    let version_text = object
        .get("version")
        .and_then(Value::as_str)
        .ok_or(InspectionError::InvalidOutput)?;
    let version = Version::parse(version_text).map_err(|_| InspectionError::InvalidOutput)?;
    let commands = object
        .get("commands")
        .and_then(Value::as_array)
        .ok_or(InspectionError::InvalidOutput)?;
    let mut parsed_commands = BTreeSet::new();
    for command in commands {
        let name = command.as_str().ok_or(InspectionError::InvalidOutput)?;
        if name.is_empty() {
            return Err(InspectionError::InvalidOutput);
        }
        parsed_commands.insert(name.to_owned());
    }
    let features = object
        .get("features")
        .and_then(Value::as_object)
        .ok_or(InspectionError::InvalidOutput)?;
    let config_schema = feature_flag(features, "config_schema")?;
    let routing_reload_on_hup = feature_flag(features, "routing_reload_on_hup")?;
    let runtime_status = feature_flag(features, "runtime_status")?;
    let (reload_supported, reload_requires_opt_in) = match object.get("reload") {
        None | Some(Value::Null) => (false, false),
        Some(Value::Object(reload)) => (
            feature_flag(reload, "supported")?,
            feature_flag(reload, "requires_opt_in")?,
        ),
        Some(_) => return Err(InspectionError::InvalidOutput),
    };
    Ok(KernelCapabilities {
        version: version.to_string(),
        commands: parsed_commands.into_iter().collect(),
        config_schema,
        routing_reload_on_hup,
        runtime_status,
        reload_supported,
        reload_requires_opt_in,
    })
}

pub fn probe_config_schema(kernel: &Path) -> Result<ConfigSchema, InspectionError> {
    probe_config_schema_with_timeout(kernel, SCHEMA_TIMEOUT)
}

pub fn probe_config_schema_with_timeout(
    kernel: &Path,
    timeout: Duration,
) -> Result<ConfigSchema, InspectionError> {
    let mut command = Command::new(kernel);
    command.arg("config").arg("schema");
    let captured = capture::run(command, timeout).map_err(io_error)?;
    if captured.timed_out {
        return Err(InspectionError::Timeout);
    }
    if captured.wait_error.is_some() {
        return Err(InspectionError::Failed { code: None });
    }
    if !captured.success() {
        return Err(exit_error(&captured));
    }
    parse_config_schema(&captured.stdout)
}

pub fn parse_config_schema(stdout: &str) -> Result<ConfigSchema, InspectionError> {
    let value: Value =
        serde_json::from_str(stdout.trim()).map_err(|_| InspectionError::InvalidOutput)?;
    let object = value.as_object().ok_or(InspectionError::InvalidOutput)?;
    if let Some(schema_type) = object.get("type")
        && schema_type.as_str() != Some("object")
    {
        return Err(InspectionError::InvalidOutput);
    }
    let properties = object
        .get("properties")
        .and_then(Value::as_object)
        .ok_or(InspectionError::InvalidOutput)?;
    let names = object_keys(properties);
    let routing = property_keys(&value, properties.get("routing"));
    let dns = property_keys(&value, properties.get("dns"));
    Ok(ConfigSchema {
        properties: names,
        routing,
        dns,
    })
}

pub fn diff_config_files(
    kernel: &Path,
    old: &Path,
    new: &Path,
) -> Result<ConfigDiff, InspectionError> {
    diff_config_files_with_timeout(kernel, old, new, DIFF_TIMEOUT)
}

pub fn diff_config_files_with_timeout(
    kernel: &Path,
    old: &Path,
    new: &Path,
    timeout: Duration,
) -> Result<ConfigDiff, InspectionError> {
    let mut command = Command::new(kernel);
    command
        .arg("config")
        .arg("diff")
        .arg(old)
        .arg(new)
        .arg("--impact")
        .arg("--json-v1");
    let captured = capture::run(command, timeout).map_err(io_error)?;
    if captured.timed_out {
        return Err(InspectionError::Timeout);
    }
    if captured.wait_error.is_some() {
        return Err(InspectionError::Failed { code: None });
    }
    parse_config_diff(&captured.stdout, captured.exit_code())
}

pub fn parse_config_diff(
    stdout: &str,
    exit_code: Option<i32>,
) -> Result<ConfigDiff, InspectionError> {
    match exit_code {
        Some(0 | 1) => {}
        Some(2) => return Err(InspectionError::Invalid),
        Some(code) => return Err(InspectionError::Failed { code: Some(code) }),
        None => return Err(InspectionError::Failed { code: None }),
    }
    let value: Value =
        serde_json::from_str(stdout.trim()).map_err(|_| InspectionError::InvalidOutput)?;
    let object = value.as_object().ok_or(InspectionError::InvalidOutput)?;
    if object.get("schema_version").and_then(Value::as_u64) != Some(1) {
        return Err(InspectionError::InvalidOutput);
    }
    if object.get("command").and_then(Value::as_str) != Some("config diff") {
        return Err(InspectionError::InvalidOutput);
    }
    match object.get("ok") {
        Some(Value::Bool(true)) => {}
        Some(Value::Bool(false)) => return Err(InspectionError::Rejected),
        _ => return Err(InspectionError::InvalidOutput),
    }
    let equal = object
        .get("equal")
        .and_then(Value::as_bool)
        .ok_or(InspectionError::InvalidOutput)?;
    let impact = match object.get("impact").and_then(Value::as_str) {
        Some("unchanged" | "none") => DiffImpact::Unchanged,
        Some("reloadable") => DiffImpact::Reloadable,
        Some("restart" | "restart_required" | "restartRequired") => DiffImpact::RestartRequired,
        Some("invalid" | "unknown") | None => return Err(InspectionError::UnknownImpact),
        Some(_) => return Err(InspectionError::UnknownImpact),
    };
    let raw_changes = object
        .get("changes")
        .and_then(Value::as_array)
        .ok_or(InspectionError::InvalidOutput)?;
    let mut changes = Vec::with_capacity(raw_changes.len());
    for item in raw_changes {
        let change = item.as_object().ok_or(InspectionError::InvalidOutput)?;
        let raw_path = change
            .get("path")
            .and_then(Value::as_str)
            .ok_or(InspectionError::InvalidOutput)?;
        let raw_kind = change
            .get("kind")
            .and_then(Value::as_str)
            .ok_or(InspectionError::InvalidOutput)?;
        let path = safe_config_path(raw_path).unwrap_or_else(|| "未显示路径".to_owned());
        let kind = match raw_kind {
            "added" | "created" => ChangeKind::Added,
            "removed" | "deleted" => ChangeKind::Removed,
            "changed" => ChangeKind::Changed,
            _ => ChangeKind::Other,
        };
        changes.push(ConfigChange { path, kind });
    }
    if !equal && impact == DiffImpact::Unchanged {
        return Err(InspectionError::Inconsistent);
    }
    if equal && impact == DiffImpact::Unchanged && !changes.is_empty() {
        return Err(InspectionError::Inconsistent);
    }
    Ok(ConfigDiff {
        equal,
        impact,
        changes,
    })
}

pub fn run_doctor(kernel: &Path, config: &Path) -> Result<DoctorReport, InspectionError> {
    run_doctor_with_timeout(kernel, config, DOCTOR_TIMEOUT)
}

pub fn run_doctor_with_timeout(
    kernel: &Path,
    config: &Path,
    timeout: Duration,
) -> Result<DoctorReport, InspectionError> {
    let mut command = Command::new(kernel);
    command.arg("-c").arg(config).arg("doctor").arg("--json-v1");
    let captured = capture::run(command, timeout).map_err(io_error)?;
    if captured.timed_out {
        return Err(InspectionError::Timeout);
    }
    if captured.wait_error.is_some() {
        return Err(InspectionError::Failed { code: None });
    }
    let code = captured.exit_code();
    if !matches!(code, Some(0) | Some(1)) {
        return Err(exit_error(&captured));
    }
    match parse_doctor_with_exit(&captured.stdout, code) {
        Err(InspectionError::InvalidOutput) if !captured.success() => Err(exit_error(&captured)),
        result => result,
    }
}

pub fn parse_doctor(stdout: &str) -> Result<DoctorReport, InspectionError> {
    let value: Value =
        serde_json::from_str(stdout.trim()).map_err(|_| InspectionError::InvalidOutput)?;
    parse_doctor_value(&value, None, false)
}

fn parse_doctor_with_exit(
    stdout: &str,
    exit_code: Option<i32>,
) -> Result<DoctorReport, InspectionError> {
    match exit_code {
        Some(0 | 1) | None => {}
        Some(2) => return Err(InspectionError::Invalid),
        Some(code) => return Err(InspectionError::Failed { code: Some(code) }),
    }
    let value: Value =
        serde_json::from_str(stdout.trim()).map_err(|_| InspectionError::InvalidOutput)?;
    parse_doctor_value(&value, exit_code, true)
}

fn parse_doctor_value(
    value: &Value,
    exit_code: Option<i32>,
    require_envelope: bool,
) -> Result<DoctorReport, InspectionError> {
    let object = value.as_object().ok_or(InspectionError::InvalidOutput)?;
    match object.get("schema_version") {
        Some(version) if version.as_u64() == Some(1) => {}
        Some(_) => return Err(InspectionError::InvalidOutput),
        None if require_envelope => return Err(InspectionError::InvalidOutput),
        None => {}
    }
    match object.get("command") {
        Some(Value::String(name)) if name == "doctor" => {}
        Some(_) => return Err(InspectionError::InvalidOutput),
        None if require_envelope => return Err(InspectionError::InvalidOutput),
        None => {}
    }
    let reported_ok = match object.get("ok") {
        Some(Value::Bool(value)) => Some(*value),
        None | Some(Value::Null) if !require_envelope => None,
        _ => return Err(InspectionError::InvalidOutput),
    };
    let raw_checks = object
        .get("checks")
        .and_then(Value::as_array)
        .ok_or(InspectionError::InvalidOutput)?;
    let mut checks = Vec::with_capacity(raw_checks.len());
    for item in raw_checks {
        let check = item.as_object().ok_or(InspectionError::InvalidOutput)?;
        let status = match check.get("status").and_then(Value::as_str) {
            Some("ok") => DoctorStatus::Ok,
            Some("warning") => DoctorStatus::Warning,
            Some("error") => DoctorStatus::Error,
            Some(_) => DoctorStatus::Unknown,
            None => return Err(InspectionError::InvalidOutput),
        };
        checks.push(DoctorCheck {
            status,
            id: safe_identifier_field(check.get("id")),
            code: safe_identifier_field(check.get("code")),
            path: check
                .get("path")
                .and_then(Value::as_str)
                .and_then(safe_config_path),
        });
    }
    if checks.is_empty() {
        return Err(match reported_ok {
            Some(false) => InspectionError::Rejected,
            _ => InspectionError::InvalidOutput,
        });
    }
    let has_error = checks
        .iter()
        .any(|check| check.status == DoctorStatus::Error);
    match reported_ok {
        Some(false) if !has_error => return Err(InspectionError::Rejected),
        Some(true) if has_error => return Err(InspectionError::Inconsistent),
        _ => {}
    }
    if let Some(code) = exit_code {
        let contradictory = match code {
            0 => has_error || reported_ok == Some(false),
            1 => !has_error,
            _ => false,
        };
        if contradictory {
            return Err(InspectionError::Inconsistent);
        }
    }
    Ok(DoctorReport {
        reported_ok,
        checks,
    })
}

pub fn query_status(
    kernel: &Path,
    running_config: &Path,
) -> Result<RuntimeStatus, InspectionError> {
    query_status_with_timeout(kernel, running_config, STATUS_TIMEOUT)
}

pub fn query_status_with_timeout(
    kernel: &Path,
    running_config: &Path,
    timeout: Duration,
) -> Result<RuntimeStatus, InspectionError> {
    let text = std::fs::read_to_string(running_config).map_err(io_error)?;
    let config: Value = serde_json::from_str(&text).map_err(|_| InspectionError::InvalidOutput)?;
    let listen = config
        .pointer("/api/listen")
        .and_then(Value::as_str)
        .ok_or(InspectionError::NonLoopback)?;
    if !is_loopback_management_addr(listen) {
        return Err(InspectionError::NonLoopback);
    }
    let mut command = Command::new(kernel);
    command
        .arg("-c")
        .arg(running_config)
        .arg("status")
        .arg("--json-v1");
    let captured = capture::run(command, timeout).map_err(io_error)?;
    if captured.timed_out {
        return Err(InspectionError::Timeout);
    }
    if captured.wait_error.is_some() {
        return Err(InspectionError::Failed { code: None });
    }
    let code = captured.exit_code();
    match parse_runtime_status_with_exit(&captured.stdout, code) {
        Err(InspectionError::InvalidOutput) if !captured.success() => Err(exit_error(&captured)),
        result => result,
    }
}

fn parse_runtime_status_with_exit(
    stdout: &str,
    exit_code: Option<i32>,
) -> Result<RuntimeStatus, InspectionError> {
    match exit_code {
        Some(0 | 1) => {}
        Some(2) => return Err(InspectionError::Invalid),
        Some(code) => return Err(InspectionError::Failed { code: Some(code) }),
        None => return Err(InspectionError::Failed { code: None }),
    }
    let value: Value =
        serde_json::from_str(stdout.trim()).map_err(|_| InspectionError::InvalidOutput)?;
    parse_runtime_status_value(&value, exit_code, true)
}

pub fn parse_runtime_status(stdout: &str) -> Result<RuntimeStatus, InspectionError> {
    let value: Value =
        serde_json::from_str(stdout.trim()).map_err(|_| InspectionError::InvalidOutput)?;
    parse_runtime_status_value(&value, None, false)
}

fn parse_runtime_status_value(
    value: &Value,
    exit_code: Option<i32>,
    require_envelope: bool,
) -> Result<RuntimeStatus, InspectionError> {
    let object = value.as_object().ok_or(InspectionError::InvalidOutput)?;
    match object.get("schema_version") {
        Some(version) if version.as_u64() == Some(1) => {}
        Some(_) => return Err(InspectionError::InvalidOutput),
        None if require_envelope => return Err(InspectionError::InvalidOutput),
        None => {}
    }
    match object.get("command") {
        Some(Value::String(name)) if name == "status" => {}
        Some(_) => return Err(InspectionError::InvalidOutput),
        None if require_envelope => return Err(InspectionError::InvalidOutput),
        None => {}
    }
    let reported_ok = match object.get("ok") {
        Some(Value::Bool(value)) => Some(*value),
        None if !require_envelope => None,
        _ => return Err(InspectionError::InvalidOutput),
    };
    if let Some(code) = exit_code
        && matches!((reported_ok, code), (Some(true), 1) | (Some(false), 0))
    {
        return Err(InspectionError::Inconsistent);
    }
    if reported_ok == Some(false) {
        return Err(InspectionError::Rejected);
    }
    match object.get("config_state") {
        None | Some(Value::Null) => Ok(RuntimeStatus {
            disk_matches_runtime: None,
            reload_enabled: None,
            restart_required: None,
        }),
        Some(Value::Object(state)) => Ok(RuntimeStatus {
            disk_matches_runtime: nullable_bool(state.get("disk_matches_runtime"))?,
            reload_enabled: nullable_bool(state.get("reload_enabled"))?,
            restart_required: nullable_bool(state.get("restart_required"))?,
        }),
        Some(_) => Err(InspectionError::InvalidOutput),
    }
}

pub fn is_loopback_management_addr(listen: &str) -> bool {
    listen
        .parse::<SocketAddr>()
        .is_ok_and(|address| address.ip().is_loopback())
}

fn feature_flag(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<bool, InspectionError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(InspectionError::InvalidOutput),
    }
}

fn object_keys(object: &serde_json::Map<String, Value>) -> BTreeSet<String> {
    object
        .keys()
        .filter(|key| safe_identifier(key).is_some())
        .cloned()
        .collect()
}

fn property_keys(root: &Value, schema: Option<&Value>) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut visited = BTreeSet::new();
    collect_property_keys(root, schema, &mut keys, &mut visited, 0);
    keys
}

fn collect_property_keys(
    root: &Value,
    schema: Option<&Value>,
    keys: &mut BTreeSet<String>,
    visited: &mut BTreeSet<String>,
    depth: usize,
) {
    if depth > 8 {
        return;
    }
    let Some(schema) = schema else {
        return;
    };
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str)
        && visited.insert(reference.to_owned())
        && let Some(target) = resolve_local_ref(root, reference)
    {
        collect_property_keys(root, Some(target), keys, visited, depth + 1);
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        keys.extend(object_keys(properties));
    }
    for keyword in ["anyOf", "oneOf", "allOf"] {
        if let Some(branches) = schema.get(keyword).and_then(Value::as_array) {
            for branch in branches {
                collect_property_keys(root, Some(branch), keys, visited, depth + 1);
            }
        }
    }
}

fn resolve_local_ref<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    let pointer = reference.strip_prefix('#')?;
    if !pointer.starts_with('/') {
        return None;
    }
    root.pointer(pointer)
}

fn safe_identifier_field(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).and_then(safe_identifier)
}

fn safe_identifier(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::new();
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '[' | ']' | '-' | '/' | '#') {
            out.push(ch);
        } else {
            return None;
        }
        if out.len() >= 120 {
            out.push('…');
            break;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn safe_config_path(raw: &str) -> Option<String> {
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
    matches!(
        root,
        "api"
            | "burstObservatory"
            | "config"
            | "dns"
            | "fakedns"
            | "inbounds"
            | "log"
            | "metrics"
            | "observatory"
            | "outbounds"
            | "policy"
            | "reverse"
            | "routing"
            | "shutdown_grace_period"
            | "shutdownGracePeriod"
            | "stats"
            | "transport"
    )
    .then(|| trimmed.to_owned())
}

fn nullable_bool(value: Option<&Value>) -> Result<Option<bool>, InspectionError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(InspectionError::InvalidOutput),
    }
}

fn io_error(error: std::io::Error) -> InspectionError {
    InspectionError::Io(io_reason(&error))
}

fn exit_error(captured: &capture::Captured) -> InspectionError {
    if captured.timed_out {
        return InspectionError::Timeout;
    }
    if captured.wait_error.is_some() {
        return InspectionError::Failed { code: None };
    }
    let code = captured.exit_code();
    if code == Some(2) {
        InspectionError::Invalid
    } else {
        InspectionError::Failed { code }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::TempConfig;
    use std::path::PathBuf;
    #[cfg(unix)]
    use std::sync::atomic::{AtomicU64, Ordering};

    const CAPABILITIES_JSON: &str = r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"0.6.0","commands":["config","validate","doctor","status"],"features":{"config_schema":true,"routing_reload_on_hup":true,"runtime_status":true},"machine_versions":[1],"reload":{"supported":true,"requires_opt_in":true}}"#;

    #[test]
    fn capabilities_contract_gates_each_read_only_command() {
        let caps = parse_capabilities(CAPABILITIES_JSON).expect("真实 0.6 能力回执应解析");
        assert_eq!(caps.version, "0.6.0");
        assert!(caps.has_command("config"));
        assert!(caps.has_command("validate"));
        assert!(caps.has_command("doctor"));
        assert!(caps.has_command("status"));
        assert!(caps.config_schema);
        assert!(caps.routing_reload_on_hup);
        assert!(caps.runtime_status);
        assert!(caps.reload_supported);
        assert!(caps.reload_requires_opt_in);
        assert!(caps.supports_config_schema());
        assert!(caps.supports_config_diff());
        assert!(caps.supports_doctor());
        assert!(caps.supports_status());
    }

    #[test]
    fn capabilities_reject_unknown_envelopes_incomplete_output_and_rejections() {
        for broken in [
            r#"{"schema_version":2,"ok":true,"command":"capabilities","version":"0.6.0","commands":["config"],"features":{}}"#,
            r#"{"schema_version":1,"ok":true,"command":"other","version":"0.6.0","commands":["config"],"features":{}}"#,
            r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"dev","commands":["config"],"features":{}}"#,
            r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"0.6.0","features":{}}"#,
            r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"0.6.0","commands":[1],"features":{}}"#,
            r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"0.6.0","commands":["config"]}"#,
            r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"0.6.0","commands":["config"],"features":{"config_schema":"yes"}}"#,
            r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"0.6.0","commands":["config"],"features":{},"reload":[]}"#,
            "not json",
        ] {
            assert_eq!(
                parse_capabilities(broken),
                Err(InspectionError::InvalidOutput),
                "{broken}"
            );
        }
        let rejected = r#"{"schema_version":1,"ok":false,"command":"capabilities","version":"0.6.0","commands":[],"features":{}}"#;
        assert_eq!(parse_capabilities(rejected), Err(InspectionError::Rejected));
    }

    #[test]
    fn missing_features_do_not_enable_extended_operations() {
        let caps = parse_capabilities(
            r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"0.5.0","commands":["validate"],"features":{}}"#,
        )
        .expect("旧版能力回执仍可解析");
        assert!(!caps.supports_config_schema());
        assert!(!caps.supports_config_diff());
        assert!(!caps.supports_doctor());
        assert!(!caps.supports_status());
        assert!(!caps.routing_reload_on_hup);
    }

    #[test]
    fn schema_checks_declared_fields_without_treating_them_as_validation() {
        let schema = parse_config_schema(
            r#"{"type":"object","properties":{"inbounds":{"type":"array"},"outbounds":{"type":"array"},"api":{"type":"object"},"routing":{"type":"object","properties":{"domainStrategy":{"type":"string"},"geoAssetDir":{"type":"string"},"rules":{"type":"array"}}},"dns":{"type":"object","properties":{"servers":{"type":"array"},"queryStrategy":{"type":"string"}}}}}"#,
        )
        .expect("原生 JSON Schema");
        assert_eq!(schema.top_level_count(), 5);
        assert!(schema.declares_top("inbounds"));
        assert!(schema.declares_top("routing"));
        assert!(schema.declares_top("dns"));
        assert!(schema.declares_routing("domainStrategy"));
        assert!(schema.declares_routing("geoAssetDir"));
        assert!(schema.declares_dns("servers"));
        assert!(!schema.declares_dns("missing"));
        assert_eq!(
            parse_config_schema(r#"{"schema_version":1,"properties":{}}"#)
                .map(|value| value.top_level_count()),
            Ok(0)
        );
        assert_eq!(
            parse_config_schema(r#"{"type":"object"}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_config_schema(r#"{"type":"array","properties":{}}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_config_schema("not json"),
            Err(InspectionError::InvalidOutput)
        );
    }

    #[test]
    fn schema_resolves_local_defs_any_of_for_dns_and_routing() {
        let schema = parse_config_schema(
            r##"{
                "$schema":"https://json-schema.org/draft/2020-12/schema",
                "type":"object",
                "properties":{
                    "inbounds":{"type":"array"},
                    "outbounds":{"type":"array"},
                    "api":{"type":"object"},
                    "routing":{"anyOf":[{"$ref":"#/$defs/RoutingConfig"},{"type":"null"}],"default":null},
                    "dns":{"anyOf":[{"$ref":"#/$defs/DnsConfig"},{"type":"null"}],"default":null}
                },
                "$defs":{
                    "RoutingConfig":{"type":"object","properties":{"domainStrategy":{},"rules":{},"geoAssetDir":{}}},
                    "DnsConfig":{"type":"object","properties":{"servers":{},"hosts":{},"queryStrategy":{},"disableCache":{}}}
                }
            }"##,
        )
        .expect("0.6 原生 JSON Schema");
        assert_eq!(schema.top_level_count(), 5);
        assert!(schema.declares_top("routing"));
        assert!(schema.declares_top("dns"));
        assert!(schema.declares_routing("domainStrategy"));
        assert!(schema.declares_routing("rules"));
        assert!(schema.declares_routing("geoAssetDir"));
        assert!(schema.declares_dns("servers"));
        assert!(schema.declares_dns("hosts"));
        assert!(schema.declares_dns("queryStrategy"));
        assert!(schema.declares_dns("disableCache"));
        assert!(!schema.declares_routing("servers"));
        assert!(!schema.declares_dns("rules"));
    }

    #[test]
    fn diff_accepts_0_6_unchanged_and_equal_restart_required() {
        let diff = parse_config_diff(
            r#"{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"reloadable","changes":[{"path":"routing.domainStrategy","kind":"changed","old":"secret-old","new":"secret-new"}]}"#,
            Some(1),
        )
        .expect("正常可重载差异");
        assert!(!diff.equal);
        assert_eq!(diff.impact, DiffImpact::Reloadable);
        assert_eq!(diff.changes.len(), 1);
        assert_eq!(diff.changes[0].path, "routing.domainStrategy");
        assert_eq!(diff.changes[0].kind, ChangeKind::Changed);
        let shown = format!("{diff:?}");
        assert!(!shown.contains("secret-old"), "{shown}");
        assert!(!shown.contains("secret-new"), "{shown}");

        let unchanged = parse_config_diff(
            r#"{"command":"config diff","schema_version":1,"ok":true,"equal":true,"impact":"unchanged","changes":[]}"#,
            Some(0),
        )
        .expect("0.6 同文件回执");
        assert!(unchanged.equal);
        assert_eq!(unchanged.impact, DiffImpact::Unchanged);
        assert!(unchanged.changes.is_empty());

        let equal_restart = parse_config_diff(
            r#"{"command":"config diff","schema_version":1,"ok":true,"equal":true,"impact":"restart_required","changes":[]}"#,
            Some(0),
        )
        .expect("equal 仍可能 restart_required");
        assert!(equal_restart.equal);
        assert_eq!(equal_restart.impact, DiffImpact::RestartRequired);

        let equal_restart_exit_one = parse_config_diff(
            r#"{"command":"config diff","schema_version":1,"ok":true,"equal":true,"impact":"restart_required","changes":[]}"#,
            Some(1),
        )
        .expect("equal 与退出码不互相误判");
        assert_eq!(equal_restart_exit_one.impact, DiffImpact::RestartRequired);

        let restart = parse_config_diff(
            r#"{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"restart_required","changes":[{"path":"api.listen","kind":"changed"}]}"#,
            Some(1),
        )
        .expect("重启差异");
        assert_eq!(restart.impact, DiffImpact::RestartRequired);

        for impact in ["invalid", "unknown", "future"] {
            let body = format!(
                r#"{{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"{impact}","changes":[{{"path":"routing","kind":"changed"}}]}}"#
            );
            assert_eq!(
                parse_config_diff(&body, Some(1)),
                Err(InspectionError::UnknownImpact),
                "{impact}"
            );
        }

        assert_eq!(
            parse_config_diff(
                r#"{"command":"config diff","schema_version":1,"ok":true,"equal":true,"impact":"unchanged","changes":[{"path":"routing","kind":"changed"}]}"#,
                Some(0)
            ),
            Err(InspectionError::Inconsistent)
        );
        assert_eq!(
            parse_config_diff(
                r#"{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"unchanged","changes":[{"path":"routing","kind":"changed"}]}"#,
                Some(1)
            ),
            Err(InspectionError::Inconsistent)
        );
        assert_eq!(
            parse_config_diff(
                r#"{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"reloadable","changes":[{"path":"routing","kind":"changed"}]}"#,
                Some(2)
            ),
            Err(InspectionError::Invalid)
        );
        assert_eq!(
            parse_config_diff(
                r#"{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"reloadable","changes":[{"path":"routing","kind":"changed"}]}"#,
                Some(3)
            ),
            Err(InspectionError::Failed { code: Some(3) })
        );
    }

    #[test]
    fn diff_paths_cannot_smuggle_raw_values_or_unknown_fields() {
        let diff = parse_config_diff(
            r#"{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"reloadable","changes":[{"path":"token=secret value","kind":"changed","old":{"token":"secret"},"new":{"token":"other"},"extra":"secret"},{"path":"token.secretValue","kind":"changed"}]}"#,
            Some(1),
        )
        .expect("只丢弃不安全路径文本");
        assert_eq!(diff.changes[0].path, "未显示路径");
        assert_eq!(diff.changes[1].path, "未显示路径");
        let shown = format!("{diff:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(!shown.contains("token"), "{shown}");
        assert_eq!(
            parse_config_diff(
                r#"{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"reloadable","changes":[{"kind":"changed"}]}"#,
                Some(1)
            ),
            Err(InspectionError::InvalidOutput)
        );
    }

    #[test]
    fn doctor_keeps_only_controlled_counts_and_identifiers() {
        let report = parse_doctor(
            r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[{"status":"ok","id":"docker","code":"ok","path":"env","message":"raw secret token","hint":"raw hint secret"},{"status":"warning","id":"geo","code":"geo_missing","path":"routing.geoAssetDir","message":"bad /home/secret"},{"status":"error","id":"dns","code":"dns_unreachable","path":"dns.servers[0]","message":"secret config"}]}"#,
        )
        .expect("doctor 回执");
        assert_eq!(report.count(DoctorStatus::Ok), 1);
        assert_eq!(report.count(DoctorStatus::Warning), 1);
        assert_eq!(report.count(DoctorStatus::Error), 1);
        assert!(report.checks[0].path.is_none());
        assert_eq!(report.checks[1].id.as_deref(), Some("geo"));
        assert_eq!(report.checks[1].code.as_deref(), Some("geo_missing"));
        assert_eq!(
            report.checks[1].path.as_deref(),
            Some("routing.geoAssetDir")
        );
        let unsafe_path = parse_doctor(
            r#"{"ok":true,"checks":[{"status":"ok","path":"/home/alice/config.json"}]}"#,
        )
        .expect("不安全路径字段应被丢弃");
        assert!(unsafe_path.checks[0].path.is_none());
        let shown = format!("{report:?} {unsafe_path:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(!shown.contains("raw"), "{shown}");
        assert!(!shown.contains("/home"), "{shown}");
        let bare = parse_doctor(r#"{"checks":[{"status":"future","id":"bad id","code":1}]}"#)
            .expect("未知状态按未确认处理");
        assert_eq!(bare.checks[0].status, DoctorStatus::Unknown);
        assert!(bare.checks[0].id.is_none());
        assert!(bare.checks[0].code.is_none());
        assert_eq!(
            parse_doctor(r#"{"schema_version":2,"checks":[]}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_doctor(r#"{"command":"status","checks":[]}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_doctor(r#"{"command":"doctor","checks":[{"id":"no-status"}]}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_doctor("error: unknown command"),
            Err(InspectionError::InvalidOutput)
        );
    }

    #[test]
    fn doctor_rejects_empty_or_contradictory_results_and_marks_clear_failures() {
        assert_eq!(
            parse_doctor(r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[]}"#),
            Err(InspectionError::Rejected)
        );
        assert_eq!(
            parse_doctor(r#"{"schema_version":1,"ok":true,"command":"doctor","checks":[]}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_doctor(r#"{"schema_version":1,"command":"doctor","checks":[]}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_doctor(
                r#"{"schema_version":1,"ok":true,"command":"doctor","checks":[{"status":"error"}]}"#
            ),
            Err(InspectionError::Inconsistent)
        );
        assert_eq!(
            parse_doctor(
                r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[{"status":"warning"}]}"#
            ),
            Err(InspectionError::Rejected)
        );
        let failed = parse_doctor(
            r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[{"status":"error","id":"dns"}]}"#,
        )
        .expect("明确失败的 checks 可解析");
        assert!(failed.failed());
        assert_eq!(failed.reported_ok, Some(false));
        assert_eq!(failed.count(DoctorStatus::Error), 1);

        assert_eq!(
            parse_doctor_with_exit(
                r#"{"schema_version":1,"ok":true,"command":"doctor","checks":[{"status":"ok"}]}"#,
                Some(1)
            ),
            Err(InspectionError::Inconsistent)
        );
        assert_eq!(
            parse_doctor_with_exit(
                r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[{"status":"error"}]}"#,
                Some(0)
            ),
            Err(InspectionError::Inconsistent)
        );
        assert_eq!(
            parse_doctor_with_exit(
                r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[]}"#,
                Some(1)
            ),
            Err(InspectionError::Rejected)
        );
        assert_eq!(
            parse_doctor_with_exit(
                r#"{"schema_version":1,"ok":true,"command":"doctor","checks":[]}"#,
                Some(2)
            ),
            Err(InspectionError::Invalid)
        );
        assert_eq!(
            parse_doctor_with_exit(
                r#"{"schema_version":1,"ok":true,"command":"doctor","checks":[{"status":"warning"}]}"#,
                Some(1)
            ),
            Err(InspectionError::Inconsistent)
        );
        let exit_one_failed = parse_doctor_with_exit(
            r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[{"status":"error"}]}"#,
            Some(1),
        )
        .expect("退出码 1 与失败状态一致");
        assert!(exit_one_failed.failed());
        for incomplete in [
            r#"{"ok":true,"command":"doctor","checks":[{"status":"ok"}]}"#,
            r#"{"schema_version":1,"ok":true,"checks":[{"status":"ok"}]}"#,
            r#"{"schema_version":1,"command":"doctor","checks":[{"status":"ok"}]}"#,
        ] {
            assert_eq!(
                parse_doctor_with_exit(incomplete, Some(0)),
                Err(InspectionError::InvalidOutput),
                "{incomplete}"
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn doctor_command_rejects_exit_code_status_contradiction() {
        let config = TempConfig::write(b"{\"inbounds\":[]}").expect("cfg");
        let inconsistent = fake_kernel(
            "#!/bin/sh\ncat <<'JSON'\n{\"schema_version\":1,\"ok\":false,\"command\":\"doctor\",\"checks\":[{\"status\":\"error\",\"id\":\"dns\"}]}\nJSON\nexit 0\n",
        );
        assert_eq!(
            run_doctor(&inconsistent.0, config.path()),
            Err(InspectionError::Inconsistent)
        );
        let failed = fake_kernel(
            "#!/bin/sh\ncat <<'JSON'\n{\"schema_version\":1,\"ok\":false,\"command\":\"doctor\",\"checks\":[{\"status\":\"error\",\"id\":\"dns\"}]}\nJSON\nexit 1\n",
        );
        let report = run_doctor(&failed.0, config.path()).expect("明确失败回执");
        assert!(report.failed());
        assert_eq!(report.count(DoctorStatus::Error), 1);
        let empty = fake_kernel(
            "#!/bin/sh\ncat <<'JSON'\n{\"schema_version\":1,\"ok\":false,\"command\":\"doctor\",\"checks\":[]}\nJSON\nexit 1\n",
        );
        assert_eq!(
            run_doctor(&empty.0, config.path()),
            Err(InspectionError::Rejected)
        );
    }

    #[test]
    #[cfg(unix)]
    fn json_v1_commands_require_envelope_and_status_exit_consistency() {
        let config = TempConfig::write(
            br#"{"api":{"listen":"127.0.0.1:19527"},"inbounds":[],"outbounds":[]}"#,
        )
        .expect("cfg");
        for body in [
            r#"{"ok":true,"command":"doctor","checks":[{"status":"ok"}]}"#,
            r#"{"schema_version":1,"ok":true,"checks":[{"status":"ok"}]}"#,
            r#"{"schema_version":1,"command":"doctor","checks":[{"status":"ok"}]}"#,
        ] {
            let script = format!("#!/bin/sh\ncat <<'JSON'\n{body}\nJSON\n");
            let kernel = fake_kernel(&script);
            assert_eq!(
                run_doctor(&kernel.0, config.path()),
                Err(InspectionError::InvalidOutput),
                "{body}"
            );
        }
        for body in [
            r#"{"ok":true,"command":"status","config_state":null}"#,
            r#"{"schema_version":1,"ok":true,"config_state":null}"#,
            r#"{"schema_version":1,"command":"status","config_state":null}"#,
        ] {
            let script = format!("#!/bin/sh\ncat <<'JSON'\n{body}\nJSON\n");
            let kernel = fake_kernel(&script);
            assert_eq!(
                query_status(&kernel.0, config.path()),
                Err(InspectionError::InvalidOutput),
                "{body}"
            );
        }
        let contradictory = fake_kernel(
            "#!/bin/sh\ncat <<'JSON'\n{\"schema_version\":1,\"ok\":true,\"command\":\"status\",\"config_state\":null}\nJSON\nexit 1\n",
        );
        assert_eq!(
            query_status(&contradictory.0, config.path()),
            Err(InspectionError::Inconsistent)
        );
    }

    #[test]
    fn status_reads_only_nullable_config_state_booleans() {
        let status = parse_runtime_status(
            r#"{"schema_version":1,"ok":true,"command":"status","config_state":{"disk_matches_runtime":false,"reload_enabled":true,"restart_required":null},"secrets":{"token":"secret"}}"#,
        )
        .expect("status 回执");
        assert_eq!(status.disk_matches_runtime, Some(false));
        assert_eq!(status.reload_enabled, Some(true));
        assert_eq!(status.restart_required, None);

        let unknown = parse_runtime_status(r#"{"config_state":null}"#).expect("null config_state");
        assert_eq!(unknown.disk_matches_runtime, None);
        assert_eq!(unknown.reload_enabled, None);
        assert_eq!(unknown.restart_required, None);

        let all_null = parse_runtime_status(
            r#"{"config_state":{"disk_matches_runtime":null,"reload_enabled":null,"restart_required":null}}"#,
        )
        .expect("空状态");
        assert_eq!(all_null, unknown);

        assert_eq!(
            parse_runtime_status(r#"{"schema_version":2,"config_state":null}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_runtime_status(r#"{"ok":false,"config_state":null}"#),
            Err(InspectionError::Rejected)
        );
        assert_eq!(
            parse_runtime_status(r#"{"config_state":{"disk_matches_runtime":"yes"}}"#),
            Err(InspectionError::InvalidOutput)
        );
        assert_eq!(
            parse_runtime_status(r#"{"config_state":[]}"#),
            Err(InspectionError::InvalidOutput)
        );

        let command_ok = parse_runtime_status_with_exit(
            r#"{"schema_version":1,"ok":true,"command":"status","config_state":null}"#,
            Some(0),
        )
        .expect("完整 --json-v1 回执");
        assert_eq!(command_ok.disk_matches_runtime, None);
        assert_eq!(
            parse_runtime_status_with_exit(
                r#"{"schema_version":1,"ok":true,"command":"status","config_state":null}"#,
                Some(1)
            ),
            Err(InspectionError::Inconsistent)
        );
        assert_eq!(
            parse_runtime_status_with_exit(
                r#"{"schema_version":1,"ok":false,"command":"status","config_state":null}"#,
                Some(0)
            ),
            Err(InspectionError::Inconsistent)
        );
        assert_eq!(
            parse_runtime_status_with_exit(
                r#"{"schema_version":1,"ok":false,"command":"status","config_state":null}"#,
                Some(1)
            ),
            Err(InspectionError::Rejected)
        );
        assert_eq!(
            parse_runtime_status_with_exit(
                r#"{"schema_version":1,"ok":true,"command":"status","config_state":null}"#,
                Some(2)
            ),
            Err(InspectionError::Invalid)
        );
        for incomplete in [
            r#"{"ok":true,"command":"status","config_state":null}"#,
            r#"{"schema_version":1,"ok":true,"config_state":null}"#,
            r#"{"schema_version":1,"command":"status","config_state":null}"#,
        ] {
            assert_eq!(
                parse_runtime_status_with_exit(incomplete, Some(0)),
                Err(InspectionError::InvalidOutput),
                "{incomplete}"
            );
        }
    }

    #[test]
    fn only_loopback_management_addresses_are_accepted() {
        assert!(is_loopback_management_addr("127.0.0.1:19527"));
        assert!(is_loopback_management_addr("127.2.3.4:1"));
        assert!(is_loopback_management_addr("[::1]:19527"));
        assert!(!is_loopback_management_addr("0.0.0.0:19527"));
        assert!(!is_loopback_management_addr("192.168.1.10:19527"));
        assert!(!is_loopback_management_addr("[::]:19527"));
        assert!(!is_loopback_management_addr("localhost:19527"));
        assert!(!is_loopback_management_addr(""));
    }

    #[test]
    fn non_loopback_status_is_rejected_before_running_any_command() {
        let config = TempConfig::write(
            br#"{"api":{"listen":"0.0.0.0:19527","token":"secret"},"inbounds":[],"outbounds":[]}"#,
        )
        .expect("temp config");
        let missing = Path::new("/definitely/missing/inspection-kernel");
        assert_eq!(
            query_status(missing, config.path()),
            Err(InspectionError::NonLoopback)
        );
    }

    #[cfg(unix)]
    struct TempScript(PathBuf);

    #[cfg(unix)]
    impl Drop for TempScript {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[cfg(unix)]
    static SCRIPT_COUNTER: AtomicU64 = AtomicU64::new(0);

    #[cfg(unix)]
    fn fake_kernel(script: &str) -> TempScript {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!(
            "xrz-inspection-fake-{}-{}.sh",
            std::process::id(),
            SCRIPT_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, script).expect("write fake kernel");
        let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
        permissions.set_mode(0o700);
        std::fs::set_permissions(&path, permissions).expect("chmod fake kernel");
        TempScript(path)
    }

    #[test]
    #[cfg(unix)]
    fn commands_use_the_expected_arguments_and_ignore_extra_secret_fields() {
        let capabilities = fake_kernel(
            "#!/bin/sh\n[ \"$1\" = capabilities ] && [ \"$2\" = --json-v1 ] || exit 2\ncat <<'JSON'\n{\"schema_version\":1,\"ok\":true,\"command\":\"capabilities\",\"version\":\"0.6.0\",\"commands\":[\"config\",\"validate\",\"doctor\",\"status\"],\"features\":{\"config_schema\":true,\"routing_reload_on_hup\":true,\"runtime_status\":true}}\nJSON\n",
        );
        assert!(probe_capabilities(&capabilities.0).is_ok());

        let schema = fake_kernel(
            "#!/bin/sh\n[ \"$1\" = config ] && [ \"$2\" = schema ] || exit 2\ncat <<'JSON'\n{\"type\":\"object\",\"properties\":{\"dns\":{\"properties\":{\"servers\":{}}},\"routing\":{\"properties\":{\"rules\":{}}}}}\nJSON\n",
        );
        let parsed = probe_config_schema(&schema.0).expect("schema");
        assert!(parsed.declares_top("dns"));
        assert!(parsed.declares_routing("rules"));

        let old = TempConfig::write(b"{\"routing\":{\"domainStrategy\":\"AsIs\"}}").expect("old");
        let new =
            TempConfig::write(b"{\"routing\":{\"domainStrategy\":\"IPIfNonMatch\"}}").expect("new");
        let diff = fake_kernel(
            "#!/bin/sh\n[ \"$1\" = config ] && [ \"$2\" = diff ] && [ \"$5\" = --impact ] && [ \"$6\" = --json-v1 ] || exit 2\ncat <<'JSON'\n{\"command\":\"config diff\",\"schema_version\":1,\"ok\":true,\"equal\":false,\"impact\":\"reloadable\",\"changes\":[{\"path\":\"routing.domainStrategy\",\"kind\":\"changed\",\"old\":\"secret-old\",\"new\":\"secret-new\"}]}\nJSON\nexit 1\n",
        );
        let diff_result = diff_config_files(&diff.0, old.path(), new.path()).expect("diff");
        assert_eq!(diff_result.impact, DiffImpact::Reloadable);
        assert!(!format!("{diff_result:?}").contains("secret"));

        let doctor = fake_kernel(
            "#!/bin/sh\n[ \"$1\" = -c ] && [ \"$3\" = doctor ] && [ \"$4\" = --json-v1 ] || exit 2\ncat <<'JSON'\n{\"schema_version\":1,\"ok\":true,\"command\":\"doctor\",\"checks\":[{\"status\":\"warning\",\"id\":\"geo\",\"code\":\"geo_missing\",\"path\":\"routing.geoAssetDir\",\"message\":\"secret raw\",\"hint\":\"secret hint\"}]}\nJSON\n",
        );
        let report = run_doctor(&doctor.0, old.path()).expect("doctor");
        assert_eq!(report.count(DoctorStatus::Warning), 1);
        assert!(!format!("{report:?}").contains("secret"));

        let status_config = TempConfig::write(
            br#"{"api":{"listen":"127.0.0.1:19527","token":"secret"},"inbounds":[],"outbounds":[]}"#,
        )
        .expect("status config");
        let status = fake_kernel(
            "#!/bin/sh\n[ \"$1\" = -c ] && [ \"$3\" = status ] && [ \"$4\" = --json-v1 ] || exit 2\ncat <<'JSON'\n{\"schema_version\":1,\"ok\":true,\"command\":\"status\",\"config_state\":{\"disk_matches_runtime\":false,\"reload_enabled\":null,\"restart_required\":true}}\nJSON\n",
        );
        let runtime = query_status(&status.0, status_config.path()).expect("status");
        assert_eq!(runtime.disk_matches_runtime, Some(false));
        assert_eq!(runtime.reload_enabled, None);
        assert_eq!(runtime.restart_required, Some(true));
    }

    #[test]
    #[cfg(unix)]
    fn exit_code_two_is_invalid_and_timeout_is_not_a_result() {
        let invalid = fake_kernel("#!/bin/sh\nexit 2\n");
        assert_eq!(
            probe_capabilities(&invalid.0),
            Err(InspectionError::Invalid)
        );
        let config = TempConfig::write(b"{\"api\":{\"listen\":\"127.0.0.1:19527\"}}").expect("cfg");
        assert_eq!(
            run_doctor(&invalid.0, config.path()),
            Err(InspectionError::Invalid)
        );
        assert_eq!(
            query_status(&invalid.0, config.path()),
            Err(InspectionError::Invalid)
        );
        let old = TempConfig::write(b"{\"routing\":{}}").expect("old");
        let new = TempConfig::write(b"{\"routing\":{}}").expect("new");
        assert_eq!(
            diff_config_files(&invalid.0, old.path(), new.path()),
            Err(InspectionError::Invalid)
        );
        let failing = fake_kernel("#!/bin/sh\nexit 3\n");
        assert_eq!(
            probe_capabilities(&failing.0),
            Err(InspectionError::Failed { code: Some(3) })
        );
        let sleeping = fake_kernel("#!/bin/sh\nexec sleep 5\n");
        let started = std::time::Instant::now();
        assert_eq!(
            probe_capabilities_with_timeout(&sleeping.0, Duration::from_millis(120)),
            Err(InspectionError::Timeout)
        );
        assert!(started.elapsed() < Duration::from_secs(4));
        assert_eq!(
            query_status_with_timeout(&sleeping.0, config.path(), Duration::from_millis(120)),
            Err(InspectionError::Timeout)
        );
    }

    #[test]
    fn invalid_issue_fields_never_fall_through_to_raw_messages() {
        let schema = parse_config_schema(r#"{"properties":{"dns":{},"routing":{},"bad key":{}}}"#)
            .expect("schema");
        assert!(!schema.declares_top("bad key"));
    }

    #[test]
    fn real_v06_contract_is_optional_via_explicit_environment() {
        let Some(raw) = std::env::var_os("XUN_INSPECTION_CONTRACT_KERNEL") else {
            eprintln!("SKIP: 未设置 XUN_INSPECTION_CONTRACT_KERNEL，跳过真实内核扩展契约");
            return;
        };
        assert_real_kernel_contract(PathBuf::from(raw));
    }

    #[test]
    #[ignore = "由 kernel-smoke 指定已核对版本的固定内核"]
    fn pinned_kernel_contract() {
        let raw = std::env::var_os("XUN_INSPECTION_CONTRACT_KERNEL")
            .expect("kernel-smoke 必须指定 XUN_INSPECTION_CONTRACT_KERNEL");
        assert_real_kernel_contract(PathBuf::from(raw));
    }

    fn assert_real_kernel_contract(kernel: PathBuf) {
        assert!(
            kernel.is_file(),
            "XUN_INSPECTION_CONTRACT_KERNEL 不是文件: {}",
            kernel.display()
        );
        let caps = probe_capabilities(&kernel).expect("真实内核 capabilities");
        assert!(caps.has_command("config"));
        assert!(caps.has_command("validate"));
        assert!(caps.has_command("doctor"));
        assert!(caps.has_command("status"));
        assert!(caps.supports_config_schema());
        assert!(caps.supports_doctor());
        assert!(caps.supports_status());
        let schema = probe_config_schema(&kernel).expect("真实内核 config schema");
        assert!(schema.declares_top("dns"));
        assert!(schema.declares_top("routing"));
        assert!(schema.declares_routing("domainStrategy"));
        assert!(schema.declares_dns("servers"));

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let socks_port = listener.local_addr().expect("addr").port();
        let api_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind api");
        let api_port = api_listener.local_addr().expect("addr").port();
        drop(listener);
        drop(api_listener);
        let api_addr = format!("127.0.0.1:{api_port}");
        let config = |strategy: &str| {
            serde_json::json!({
                "log": {"loglevel": "info"},
                "inbounds": [{
                    "listen": "127.0.0.1",
                    "port": socks_port,
                    "protocol": "socks",
                    "tag": "socks-in",
                    "settings": {}
                }],
                "outbounds": [{
                    "protocol": "freedom",
                    "tag": "direct",
                    "settings": {}
                }],
                "api": {"listen": api_addr, "token": "contract-token"},
                "routing": {"domainStrategy": strategy},
                "shutdownGracePeriod": 5
            })
        };
        let old = TempConfig::write(
            serde_json::to_string(&config("AsIs"))
                .expect("json")
                .as_bytes(),
        )
        .expect("old config");
        let new = TempConfig::write(
            serde_json::to_string(&config("IPIfNonMatch"))
                .expect("json")
                .as_bytes(),
        )
        .expect("new config");
        let mut validate = Command::new(&kernel);
        validate
            .arg("-c")
            .arg(old.path())
            .args(["validate", "--json-v1"]);
        let result =
            capture::run(validate, crate::validate::VALIDATE_TIMEOUT).expect("真实内核 validate");
        assert!(result.success(), "真实内核 validate 失败");
        let verdict: Value = serde_json::from_str(&result.stdout).expect("validate JSON");
        assert_eq!(verdict["schema_version"], 1);
        assert_eq!(verdict["command"], "validate");
        assert_eq!(verdict["ok"], true);
        assert_eq!(verdict["valid"], true);
        let diff = diff_config_files(&kernel, old.path(), new.path()).expect("真实 diff");
        assert!(!diff.equal);
        let routing_impact = if cfg!(unix) {
            DiffImpact::Reloadable
        } else {
            DiffImpact::RestartRequired
        };
        assert_eq!(diff.impact, routing_impact);
        assert!(
            diff.changes
                .iter()
                .any(|change| change.path == "routing.domainStrategy")
        );
        let same = diff_config_files(&kernel, old.path(), old.path()).expect("真实同文件 diff");
        assert!(same.equal);
        assert_eq!(same.impact, DiffImpact::Unchanged);
        assert!(same.changes.is_empty());
        let doctor = run_doctor(&kernel, old.path()).expect("真实 doctor");
        assert!(!doctor.checks.is_empty());

        let running = TempConfig::write(
            serde_json::to_string(&config("AsIs"))
                .expect("json")
                .as_bytes(),
        )
        .expect("running config");
        let mut process = crate::KernelProcess::spawn(crate::SpawnSpec {
            kernel_path: kernel.clone(),
            config_path: running.path().to_path_buf(),
            api_addr: api_addr.clone(),
            bearer: Some("contract-token".to_owned()),
            log_level: "info".to_owned(),
            pidfile: None,
        })
        .expect("spawn 真实内核");
        process
            .wait_ready(Duration::from_secs(15))
            .expect("wait ready");
        let status = query_status(&kernel, running.path()).expect("真实 status");
        assert!(
            status.disk_matches_runtime.is_some()
                || status.reload_enabled.is_some()
                || status.restart_required.is_some()
        );
        process.stop(Duration::from_secs(5)).expect("stop");
    }
}
