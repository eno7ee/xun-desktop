#![allow(dead_code)]

use crate::{ProxyConfig, ProxyConflict, ProxySnapshot, SysProxyError, conflict_reason};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proto {
    Http,
    Https,
    Socks,
}

pub const PROTOS: [Proto; 3] = [Proto::Http, Proto::Https, Proto::Socks];

impl Proto {
    pub fn name(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks => "socks",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "http" => Some(Self::Http),
            "https" => Some(Self::Https),
            "socks" => Some(Self::Socks),
            _ => None,
        }
    }

    pub fn get_cmd(self) -> &'static str {
        match self {
            Self::Http => "-getwebproxy",
            Self::Https => "-getsecurewebproxy",
            Self::Socks => "-getsocksfirewallproxy",
        }
    }

    pub fn set_cmd(self) -> &'static str {
        match self {
            Self::Http => "-setwebproxy",
            Self::Https => "-setsecurewebproxy",
            Self::Socks => "-setsocksfirewallproxy",
        }
    }

    pub fn state_cmd(self) -> &'static str {
        match self {
            Self::Http => "-setwebproxystate",
            Self::Https => "-setsecurewebproxystate",
            Self::Socks => "-setsocksfirewallproxystate",
        }
    }
}

pub(crate) fn parse_services(output: &str) -> Vec<String> {
    output
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('*'))
        .map(str::to_string)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ProxyStatus {
    pub enabled: bool,
    pub server: String,
    pub port: u16,
}

fn parse_proxy_status(output: &str) -> Result<ProxyStatus, SysProxyError> {
    let invalid = || SysProxyError::Backend("无法确认 macOS 代理地址或端口，请核对系统设置".into());
    let field = |name: &str| {
        let mut values = output.lines().filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        });
        let first = values.next().ok_or_else(invalid)?;
        if values.any(|value| value != first) {
            return Err(invalid());
        }
        Ok(first)
    };
    let enabled = parse_enabled_field(output, "Enabled")?;
    let server = field("Server")?;
    let port = field("Port")?.parse().map_err(|_| invalid())?;
    if enabled && (server.is_empty() || port == 0) {
        return Err(invalid());
    }
    Ok(ProxyStatus {
        enabled,
        server: server.into(),
        port,
    })
}

pub(crate) fn parse_bypass_domains(output: &str) -> Vec<String> {
    if output.contains("aren't any") {
        return Vec::new();
    }
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateRow {
    Proxy {
        service: String,
        proto: Proto,
        enabled: bool,
        server: String,
        port: u16,
    },
    Bypass {
        service: String,
        domains: Vec<String>,
    },
    AutoProxy {
        service: String,
        enabled: bool,
    },
    AutoDiscovery {
        service: String,
        enabled: bool,
    },
}

pub fn serialize_state(rows: &[StateRow]) -> String {
    let mut out = String::new();
    for row in rows {
        match row {
            StateRow::Proxy {
                service,
                proto,
                enabled,
                server,
                port,
            } => {
                out.push_str(service);
                out.push('\t');
                out.push_str(proto.name());
                out.push('\t');
                out.push_str(if *enabled { "1" } else { "0" });
                out.push('\t');
                out.push_str(server);
                out.push('\t');
                out.push_str(&port.to_string());
            }
            StateRow::Bypass { service, domains } => {
                out.push_str(service);
                out.push('\t');
                out.push_str("BYPASS\t");
                out.push_str(&domains.join(","));
            }
            StateRow::AutoProxy { service, enabled } => {
                out.push_str(service);
                out.push('\t');
                out.push_str("AUTOPROXY\t");
                out.push_str(if *enabled { "1" } else { "0" });
            }
            StateRow::AutoDiscovery { service, enabled } => {
                out.push_str(service);
                out.push('\t');
                out.push_str("AUTODISCOVERY\t");
                out.push_str(if *enabled { "1" } else { "0" });
            }
        }
        out.push('\n');
    }
    out
}

pub fn deserialize_state(raw: &str) -> Vec<StateRow> {
    let mut rows = Vec::new();
    for line in raw.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            [service, proto, enabled, server, port] => {
                let Some(proto) = Proto::from_name(proto) else {
                    continue;
                };
                rows.push(StateRow::Proxy {
                    service: (*service).to_string(),
                    proto,
                    enabled: *enabled == "1",
                    server: (*server).to_string(),
                    port: port.parse().unwrap_or(0),
                });
            }
            [service, "BYPASS", domains] => {
                rows.push(StateRow::Bypass {
                    service: (*service).to_string(),
                    domains: domains
                        .split(',')
                        .filter(|d| !d.is_empty())
                        .map(str::to_string)
                        .collect(),
                });
            }
            [service, "AUTOPROXY", enabled] => {
                rows.push(StateRow::AutoProxy {
                    service: (*service).to_string(),
                    enabled: *enabled == "1",
                });
            }
            [service, "AUTODISCOVERY", enabled] => {
                rows.push(StateRow::AutoDiscovery {
                    service: (*service).to_string(),
                    enabled: *enabled == "1",
                });
            }
            _ => {}
        }
    }
    rows
}

pub(crate) fn rows_conflicts(rows: &[StateRow]) -> Vec<ProxyConflict> {
    let mut conflicts = Vec::new();
    if rows
        .iter()
        .any(|row| matches!(row, StateRow::AutoProxy { enabled: true, .. }))
    {
        conflicts.push(ProxyConflict::PacScript);
    }
    if rows
        .iter()
        .any(|row| matches!(row, StateRow::AutoDiscovery { enabled: true, .. }))
    {
        conflicts.push(ProxyConflict::AutoDiscovery);
    }
    conflicts
}

pub(crate) fn conflicts_from_state(raw: &str) -> Vec<ProxyConflict> {
    rows_conflicts(&deserialize_state(raw))
}

pub(crate) fn translate_bypass(bypass: &[String]) -> Vec<String> {
    bypass
        .iter()
        .map(|item| {
            if item == "<local>" {
                "*.local".to_string()
            } else {
                item.clone()
            }
        })
        .collect()
}

pub(crate) type Runner<'a> = &'a dyn Fn(&[&str]) -> Result<String, SysProxyError>;

const BYPASS_EMPTY: &str = "Empty";

fn parse_switch_value(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "yes" | "on" | "1" | "true" => Some(true),
        "no" | "off" | "0" | "false" => Some(false),
        _ => None,
    }
}

fn parse_enabled_field(output: &str, field: &str) -> Result<bool, SysProxyError> {
    let mut found = None;
    for line in output.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case(field) {
            continue;
        }
        let Some(parsed) = parse_switch_value(value) else {
            return Err(SysProxyError::Backend(format!(
                "无法识别 macOS 状态字段 {field}，请核对系统设置"
            )));
        };
        if found.is_some_and(|previous| previous != parsed) {
            return Err(SysProxyError::Backend(format!(
                "macOS 状态字段 {field} 存在冲突，请核对系统设置"
            )));
        }
        found = Some(parsed);
    }
    found.ok_or_else(|| {
        SysProxyError::Backend(format!(
            "macOS 输出缺少可识别的状态字段 {field}，请核对系统设置"
        ))
    })
}

pub(crate) fn parse_auto_proxy_enabled(output: &str) -> Result<bool, SysProxyError> {
    parse_enabled_field(output, "Enabled")
}

pub(crate) fn parse_auto_discovery_enabled(output: &str) -> Result<bool, SysProxyError> {
    if output.lines().any(|line| {
        line.split_once(':')
            .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case("Autodiscovery"))
    }) {
        return parse_enabled_field(output, "Autodiscovery");
    }
    let mut lines = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let Some(first) = lines.next() else {
        return Err(SysProxyError::Backend(
            "macOS 自动发现输出为空，未修改系统设置".to_owned(),
        ));
    };
    if lines.next().is_some() {
        return Err(SysProxyError::Backend(
            "无法识别 macOS 自动发现输出，未修改系统设置".to_owned(),
        ));
    }
    parse_switch_value(first).ok_or_else(|| {
        SysProxyError::Backend("无法识别 macOS 自动发现输出，未修改系统设置".to_owned())
    })
}

fn read_service_auto(run: Runner<'_>, service: &str) -> Result<(bool, bool), SysProxyError> {
    let proxy_output = run(&["-getautoproxyurl", service])?;
    let discovery_output = run(&["-getproxyautodiscovery", service])?;
    Ok((
        parse_auto_proxy_enabled(&proxy_output)?,
        parse_auto_discovery_enabled(&discovery_output)?,
    ))
}

fn conflicts_for_services(
    run: Runner<'_>,
    services: &[String],
) -> Result<Vec<ProxyConflict>, SysProxyError> {
    let mut conflicts = Vec::new();
    for service in services {
        let (auto_proxy, auto_discovery) = read_service_auto(run, service)?;
        if auto_proxy {
            conflicts.push(ProxyConflict::PacScript);
        }
        if auto_discovery {
            conflicts.push(ProxyConflict::AutoDiscovery);
        }
    }
    conflicts.sort();
    conflicts.dedup();
    Ok(conflicts)
}

pub(crate) fn conflicts(run: Runner<'_>) -> Result<Vec<ProxyConflict>, SysProxyError> {
    let services = discover_services(run)?;
    conflicts_for_services(run, &services)
}

fn reject_conflicts(run: Runner<'_>, services: &[String]) -> Result<(), SysProxyError> {
    if let Some(reason) = conflict_reason(&conflicts_for_services(run, services)?) {
        return Err(SysProxyError::Backend(reason));
    }
    Ok(())
}

pub(crate) fn snapshot(run: Runner<'_>) -> Result<ProxySnapshot, SysProxyError> {
    let services = discover_services(run)?;
    let mut rows = Vec::new();
    for service in &services {
        for proto in PROTOS {
            let output = run(&[proto.get_cmd(), service])?;
            let status = parse_proxy_status(&output)?;
            rows.push(StateRow::Proxy {
                service: service.clone(),
                proto,
                enabled: status.enabled,
                server: status.server,
                port: status.port,
            });
        }
        let output = run(&["-getproxybypassdomains", service])?;
        rows.push(StateRow::Bypass {
            service: service.clone(),
            domains: parse_bypass_domains(&output),
        });
        let (auto_proxy, auto_discovery) = read_service_auto(run, service)?;
        rows.push(StateRow::AutoProxy {
            service: service.clone(),
            enabled: auto_proxy,
        });
        rows.push(StateRow::AutoDiscovery {
            service: service.clone(),
            enabled: auto_discovery,
        });
    }
    Ok(ProxySnapshot::MacOs {
        enabled: rows
            .iter()
            .any(|row| matches!(row, StateRow::Proxy { enabled: true, .. })),
        state_raw: serialize_state(&rows),
    })
}

pub(super) fn sorted_domains(domains: &[String]) -> Vec<String> {
    let mut sorted = domains.to_vec();
    sorted.sort();
    sorted
}

fn verify_applied(
    run: Runner<'_>,
    services: &[String],
    resolved: &[(Proto, Option<(String, String)>)],
    domains: &[String],
) -> Result<(), SysProxyError> {
    for service in services {
        for (proto, addr) in resolved {
            let output = run(&[proto.get_cmd(), service])?;
            let status = parse_proxy_status(&output)?;
            match addr {
                Some((host, port)) => {
                    let port = port
                        .parse::<u16>()
                        .map_err(|_| SysProxyError::Backend(format!("入口地址端口无效：{port}")))?;
                    if !status.enabled || status.server != *host || status.port != port {
                        return Err(SysProxyError::Backend(format!(
                            "macOS 代理写入后回读不一致（{service} {}），未确认生效",
                            proto.name()
                        )));
                    }
                }
                None => {
                    if status.enabled {
                        return Err(SysProxyError::Backend(format!(
                            "macOS 未选择的协议仍为开启（{service} {}），未确认生效",
                            proto.name()
                        )));
                    }
                }
            }
        }
        let output = run(&["-getproxybypassdomains", service])?;
        if sorted_domains(&parse_bypass_domains(&output)) != sorted_domains(domains) {
            return Err(SysProxyError::Backend(format!(
                "macOS 绕过列表写入后回读不一致（{service}），未确认生效"
            )));
        }
        let (auto_proxy, auto_discovery) = read_service_auto(run, service)?;
        let mut conflicts = Vec::new();
        if auto_proxy {
            conflicts.push(ProxyConflict::PacScript);
        }
        if auto_discovery {
            conflicts.push(ProxyConflict::AutoDiscovery);
        }
        if let Some(reason) = conflict_reason(&conflicts) {
            return Err(SysProxyError::Backend(reason));
        }
    }
    Ok(())
}

fn verify_cleared(run: Runner<'_>, services: &[String]) -> Result<(), SysProxyError> {
    for service in services {
        for proto in PROTOS {
            let output = run(&[proto.get_cmd(), service])?;
            if parse_proxy_status(&output)?.enabled {
                return Err(SysProxyError::Backend(format!(
                    "macOS 代理关闭后回读仍为开启（{service} {}），未确认生效",
                    proto.name()
                )));
            }
        }
    }
    Ok(())
}

fn verify_restored(run: Runner<'_>, rows: &[StateRow]) -> Result<(), SysProxyError> {
    for row in rows {
        match row {
            StateRow::Proxy {
                service,
                proto,
                enabled,
                server,
                port,
            } => {
                let output = run(&[proto.get_cmd(), service])?;
                let status = parse_proxy_status(&output)?;
                if status.enabled != *enabled {
                    return Err(SysProxyError::Backend(format!(
                        "macOS 代理还原后回读开关不一致（{service} {}），未确认生效",
                        proto.name()
                    )));
                }
                if (*enabled || !server.is_empty())
                    && (status.server != *server || status.port != *port)
                {
                    return Err(SysProxyError::Backend(format!(
                        "macOS 代理还原后回读地址不一致（{service} {}），未确认生效",
                        proto.name()
                    )));
                }
            }
            StateRow::Bypass { service, domains } => {
                let output = run(&["-getproxybypassdomains", service])?;
                if sorted_domains(&parse_bypass_domains(&output)) != sorted_domains(domains) {
                    return Err(SysProxyError::Backend(format!(
                        "macOS 绕过列表还原后回读不一致（{service}），未确认生效"
                    )));
                }
            }
            StateRow::AutoProxy { .. } | StateRow::AutoDiscovery { .. } => {}
        }
    }
    Ok(())
}

type Resolved = Vec<(Proto, Option<(String, String)>)>;

fn resolve_config(config: &ProxyConfig) -> Result<(Resolved, Vec<String>), SysProxyError> {
    let entries = [
        (Proto::Http, config.http.as_deref()),
        (Proto::Https, config.https.as_deref()),
        (Proto::Socks, config.socks.as_deref()),
    ];
    if entries.iter().all(|(_, addr)| addr.is_none()) {
        return Err(SysProxyError::Backend(
            "代理配置为空：至少需要一个入口地址".to_string(),
        ));
    }
    let mut resolved = Vec::with_capacity(entries.len());
    for (proto, addr) in entries {
        match addr {
            Some(addr) => {
                let (host, port) = split_host_port(addr)?;
                resolved.push((proto, Some((host.to_owned(), port))));
            }
            None => resolved.push((proto, None)),
        }
    }
    Ok((resolved, translate_bypass(&config.bypass)))
}

pub(crate) fn applied_snapshot(
    run: Runner<'_>,
    config: &ProxyConfig,
) -> Result<ProxySnapshot, SysProxyError> {
    let (resolved, domains) = resolve_config(config)?;
    let snapshot = snapshot(run)?;
    let ProxySnapshot::MacOs { state_raw, .. } = &snapshot else {
        return Err(SysProxyError::Backend(
            "macOS 回读结果不是当前平台快照".to_string(),
        ));
    };
    let rows = deserialize_state(state_raw);
    if rows.is_empty() {
        return Err(SysProxyError::Backend(
            "macOS 代理写入后没有可核对的服务状态，未确认生效".to_string(),
        ));
    }
    for row in &rows {
        match row {
            StateRow::Proxy {
                proto,
                enabled,
                server,
                port,
                ..
            } => {
                let expected = resolved
                    .iter()
                    .find(|(candidate, _)| candidate == proto)
                    .and_then(|(_, addr)| addr.as_ref());
                match expected {
                    Some((host, port_text)) => {
                        let expected_port = port_text.parse::<u16>().map_err(|_| {
                            SysProxyError::Backend(format!("入口地址端口无效：{port_text}"))
                        })?;
                        if !*enabled || server != host || *port != expected_port {
                            return Err(SysProxyError::Backend(
                                "macOS 代理写入后回读与配置不一致，未确认生效".to_string(),
                            ));
                        }
                    }
                    None => {
                        if *enabled {
                            return Err(SysProxyError::Backend(
                                "macOS 未选择的代理协议仍为开启，未确认生效".to_string(),
                            ));
                        }
                    }
                }
            }
            StateRow::Bypass {
                domains: actual, ..
            } => {
                if sorted_domains(actual) != sorted_domains(&domains) {
                    return Err(SysProxyError::Backend(
                        "macOS 绕过列表写入后回读与配置不一致，未确认生效".to_string(),
                    ));
                }
            }
            StateRow::AutoProxy { enabled: true, .. }
            | StateRow::AutoDiscovery { enabled: true, .. } => {
                return Err(SysProxyError::Backend(
                    "macOS 代理写入后回读检测到 PAC 或自动发现已启用，未确认生效".to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok(snapshot)
}

pub(crate) fn apply(run: Runner<'_>, config: &ProxyConfig) -> Result<(), SysProxyError> {
    let (resolved, domains) = resolve_config(config)?;
    let services = discover_services(run)?;
    if services.is_empty() {
        return Err(SysProxyError::Backend(
            "没有可用的 macOS 网络服务，未修改系统设置".to_string(),
        ));
    }
    reject_conflicts(run, &services)?;
    let mut first_error = None;
    for service in &services {
        for (proto, addr) in &resolved {
            match addr {
                Some((host, port)) => {
                    remember(
                        &mut first_error,
                        set_proxy_and_state(run, service, *proto, host, port, true),
                    );
                }
                None => remember(
                    &mut first_error,
                    run(&[proto.state_cmd(), service, "off"]).map(|_| ()),
                ),
            }
        }
        remember(&mut first_error, set_bypass(run, service, &domains));
    }
    finish(first_error)?;
    verify_applied(run, &services, &resolved, &domains)
}

pub(crate) fn clear(run: Runner<'_>) -> Result<(), SysProxyError> {
    let services = discover_services(run)?;
    reject_conflicts(run, &services)?;
    let mut first_error = None;
    for service in &services {
        for proto in PROTOS {
            remember(
                &mut first_error,
                run(&[proto.state_cmd(), service, "off"]).map(|_| ()),
            );
        }
    }
    finish(first_error)?;
    verify_cleared(run, &services)
}

pub(crate) fn restore(run: Runner<'_>, snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
    let state_raw = match snapshot {
        ProxySnapshot::MacOs { state_raw, .. } => state_raw,
        _ => {
            return Err(SysProxyError::Backend(
                "快照格式与当前平台不符：期望 macOS 网络服务快照".to_string(),
            ));
        }
    };
    let rows = deserialize_state(state_raw);
    if rows.iter().any(|row| {
        matches!(
            row,
            StateRow::AutoProxy { enabled: true, .. }
                | StateRow::AutoDiscovery { enabled: true, .. }
        )
    }) {
        return Err(SysProxyError::Backend(
            "macOS 快照包含已启用的 PAC 或自动发现状态，未改写系统设置".to_string(),
        ));
    }
    if !rows
        .iter()
        .any(|row| matches!(row, StateRow::Proxy { .. } | StateRow::Bypass { .. }))
    {
        return Ok(());
    }
    let services = discover_services(run)?;
    reject_conflicts(run, &services)?;
    let mut first_error = None;
    for row in &rows {
        match row {
            StateRow::Proxy {
                service,
                proto,
                enabled,
                server,
                port,
            } => {
                let port = port.to_string();
                if !enabled && server.is_empty() {
                    remember(
                        &mut first_error,
                        run(&[proto.state_cmd(), service, "off"]).map(|_| ()),
                    );
                    continue;
                }
                remember(
                    &mut first_error,
                    set_proxy_and_state(run, service, *proto, server, &port, *enabled),
                );
            }
            StateRow::Bypass { service, domains } => {
                remember(&mut first_error, set_bypass(run, service, domains));
            }
            StateRow::AutoProxy { .. } | StateRow::AutoDiscovery { .. } => {}
        }
    }
    finish(first_error)?;
    verify_restored(run, &rows)
}

pub(crate) fn discover_services(run: Runner<'_>) -> Result<Vec<String>, SysProxyError> {
    let output = run(&["-listallnetworkservices"])?;
    Ok(parse_services(&output))
}

fn set_bypass(run: Runner<'_>, service: &str, domains: &[String]) -> Result<(), SysProxyError> {
    if domains.is_empty() {
        run(&["-setproxybypassdomains", service, BYPASS_EMPTY])?;
    } else {
        let mut args: Vec<&str> = Vec::with_capacity(domains.len() + 2);
        args.push("-setproxybypassdomains");
        args.push(service);
        args.extend(domains.iter().map(String::as_str));
        run(&args)?;
    }
    Ok(())
}

fn set_proxy_and_state(
    run: Runner<'_>,
    service: &str,
    proto: Proto,
    server: &str,
    port: &str,
    state: bool,
) -> Result<(), SysProxyError> {
    run(&[proto.set_cmd(), service, server, port])?;
    run(&[proto.state_cmd(), service, if state { "on" } else { "off" }]).map(|_| ())
}

fn remember(first: &mut Option<SysProxyError>, result: Result<(), SysProxyError>) {
    if let Err(error) = result
        && first.is_none()
    {
        *first = Some(error);
    }
}

fn finish(first_error: Option<SysProxyError>) -> Result<(), SysProxyError> {
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub(crate) fn split_host_port(addr: &str) -> Result<(&str, String), SysProxyError> {
    let Some((host, port)) = addr.rsplit_once(':') else {
        return Err(SysProxyError::Backend(format!("入口地址缺少端口：{addr}")));
    };
    if host.is_empty() || port.parse::<u16>().is_err() {
        return Err(SysProxyError::Backend(format!("入口地址格式无效：{addr}")));
    }
    Ok((host, port.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_parse_skips_header_and_disabled() {
        let output = "An asterisk (*) denotes that a network service is disabled.\nWi-Fi\n*USB 10/100/1000 LAN\nThunderbolt Bridge\n\n";
        assert_eq!(
            parse_services(output),
            vec!["Wi-Fi".to_string(), "Thunderbolt Bridge".to_string()]
        );
    }

    #[test]
    fn proxy_status_parses_enabled_fields() {
        let output =
            "Enabled: Yes\nServer: 127.0.0.1\nPort: 10809\nAuthenticated Proxy Enabled: 0\n";
        let status = parse_proxy_status(output).unwrap();
        assert!(status.enabled);
        assert_eq!(status.server, "127.0.0.1");
        assert_eq!(status.port, 10809);
    }

    #[test]
    fn invalid_proxy_status_never_confirms_a_disabled_proxy() {
        for output in [
            "",
            "Enabled: No\n",
            "Enabled: Unknown\nServer: \nPort: 0\n",
            "Enabled: Yes\nEnabled: No\nServer: old\nPort: 1\n",
            "Enabled: No\nServer: old\nPort: invalid\n",
            "Enabled: Yes\nServer: \nPort: 0\n",
        ] {
            assert!(parse_proxy_status(output).is_err(), "{output}");
        }
        assert!(
            !parse_proxy_status("Enabled: No\nServer: \nPort: 0\n")
                .unwrap()
                .enabled
        );
        let fake = FakeRun::new(&["Wi-Fi"]);
        fake.set_unknown_output("-getwebproxy");
        assert!(snapshot(&fake.runner()).is_err());
        let off = ProxySnapshot::MacOs {
            enabled: false,
            state_raw: serialize_state(&[row("Wi-Fi", Proto::Http, false, "", 0)]),
        };
        assert!(restore(&fake.runner(), &off).is_err());
    }

    #[test]
    fn bypass_domains_parse_list_and_empty_hint() {
        assert_eq!(
            parse_bypass_domains("127.0.0.1\nlocalhost\n*.local\n"),
            vec![
                "127.0.0.1".to_string(),
                "localhost".to_string(),
                "*.local".to_string()
            ]
        );
        assert_eq!(
            parse_bypass_domains("There aren't any bypass domains set for Wi-Fi.\n"),
            Vec::<String>::new()
        );
        assert_eq!(parse_bypass_domains(""), Vec::<String>::new());
    }

    #[test]
    fn state_rows_round_trip() {
        let rows = vec![
            StateRow::Proxy {
                service: "Wi-Fi".to_string(),
                proto: Proto::Http,
                enabled: true,
                server: "127.0.0.1".to_string(),
                port: 10809,
            },
            StateRow::Proxy {
                service: "Wi-Fi".to_string(),
                proto: Proto::Socks,
                enabled: false,
                server: String::new(),
                port: 0,
            },
            StateRow::Bypass {
                service: "Wi-Fi".to_string(),
                domains: vec!["127.0.0.1".to_string(), "*.local".to_string()],
            },
            StateRow::AutoProxy {
                service: "Wi-Fi".to_string(),
                enabled: false,
            },
            StateRow::AutoDiscovery {
                service: "Wi-Fi".to_string(),
                enabled: true,
            },
        ];
        let raw = serialize_state(&rows);
        assert_eq!(deserialize_state(&raw), rows);
    }

    #[test]
    fn auto_proxy_and_discovery_parsers_require_explicit_switch_values() {
        assert_eq!(
            parse_auto_proxy_enabled("URL: http://pac.test/p.pac\nEnabled: Yes\n"),
            Ok(true)
        );
        assert_eq!(
            parse_auto_proxy_enabled("URL: http://pac.test/p.pac\nEnabled: No\n"),
            Ok(false)
        );
        assert_eq!(
            parse_auto_discovery_enabled("Autodiscovery: On\n"),
            Ok(true)
        );
        assert_eq!(
            parse_auto_discovery_enabled("Autodiscovery: Off\n"),
            Ok(false)
        );
        assert_eq!(parse_auto_discovery_enabled("On\n"), Ok(true));
        assert!(parse_auto_proxy_enabled("").is_err());
        assert!(parse_auto_proxy_enabled("URL: http://pac.test/p.pac\n").is_err());
        assert!(parse_auto_proxy_enabled("Enabled: Unknown\n").is_err());
        assert!(parse_auto_proxy_enabled("Enabled: Yes\nEnabled: No\n").is_err());
        assert!(parse_auto_discovery_enabled("").is_err());
        assert!(parse_auto_discovery_enabled("Autodiscovery: Unknown\n").is_err());
        assert!(parse_auto_discovery_enabled("Autodiscovery: Off\nAutodiscovery: On\n").is_err());
        assert!(parse_auto_discovery_enabled("garbage\n").is_err());
        assert_eq!(
            conflicts_from_state("Wi-Fi\tAUTOPROXY\t1\nWi-Fi\tAUTODISCOVERY\t1\n"),
            vec![ProxyConflict::PacScript, ProxyConflict::AutoDiscovery]
        );
    }

    #[test]
    fn deserialize_skips_malformed_lines() {
        let raw = "garbage line\nWi-Fi\thttp\t1\t127.0.0.1\t10809\nWi-Fi\tunknown\t1\ta\t1\n";
        assert_eq!(
            deserialize_state(raw),
            vec![StateRow::Proxy {
                service: "Wi-Fi".to_string(),
                proto: Proto::Http,
                enabled: true,
                server: "127.0.0.1".to_string(),
                port: 10809,
            }]
        );
    }

    #[test]
    fn bypass_local_maps_to_wildcard_local() {
        let translated = translate_bypass(&[
            "localhost".to_string(),
            "127.*".to_string(),
            "<local>".to_string(),
        ]);
        assert_eq!(
            translated,
            vec![
                "localhost".to_string(),
                "127.*".to_string(),
                "*.local".to_string()
            ]
        );
    }

    #[test]
    fn host_port_splits_and_rejects_malformed() {
        assert_eq!(
            split_host_port("127.0.0.1:10808").unwrap(),
            ("127.0.0.1", "10808".to_string())
        );
        assert!(split_host_port("127.0.0.1").is_err());
        assert!(split_host_port(":99999").is_err());
    }

    #[derive(Clone, Default)]
    struct MockProxy {
        enabled: bool,
        server: String,
        port: u16,
    }

    #[derive(Clone)]
    struct MockService {
        name: &'static str,
        http: MockProxy,
        https: MockProxy,
        socks: MockProxy,
        bypass: Vec<String>,
        auto_proxy: bool,
        auto_discovery: bool,
    }

    impl MockService {
        fn new(name: &'static str) -> Self {
            Self {
                name,
                http: MockProxy {
                    enabled: true,
                    server: "127.0.0.1".to_string(),
                    port: 10809,
                },
                https: MockProxy::default(),
                socks: MockProxy::default(),
                bypass: Vec::new(),
                auto_proxy: false,
                auto_discovery: false,
            }
        }

        fn proxy(&self, proto: Proto) -> &MockProxy {
            match proto {
                Proto::Http => &self.http,
                Proto::Https => &self.https,
                Proto::Socks => &self.socks,
            }
        }

        fn proxy_mut(&mut self, proto: Proto) -> &mut MockProxy {
            match proto {
                Proto::Http => &mut self.http,
                Proto::Https => &mut self.https,
                Proto::Socks => &mut self.socks,
            }
        }
    }

    struct FakeRun {
        state: std::cell::RefCell<Vec<MockService>>,
        calls: std::cell::RefCell<Vec<Vec<String>>>,
        fail_on: Option<&'static str>,
        unknown_output: std::cell::Cell<Option<&'static str>>,
    }

    impl FakeRun {
        fn new(services: &[&'static str]) -> Self {
            Self {
                state: std::cell::RefCell::new(
                    services.iter().map(|name| MockService::new(name)).collect(),
                ),
                calls: std::cell::RefCell::new(Vec::new()),
                fail_on: None,
                unknown_output: std::cell::Cell::new(None),
            }
        }

        fn set_unknown_output(&self, command: &'static str) {
            self.unknown_output.set(Some(command));
        }

        fn failing_on(services: &[&'static str], command: &'static str) -> Self {
            Self {
                fail_on: Some(command),
                ..Self::new(services)
            }
        }

        fn set_auto_proxy(&self, name: &str, enabled: bool) {
            let mut state = self.state.borrow_mut();
            let service = state
                .iter_mut()
                .find(|service| service.name == name)
                .expect("服务存在");
            service.auto_proxy = enabled;
        }

        fn set_auto_discovery(&self, name: &str, enabled: bool) {
            let mut state = self.state.borrow_mut();
            let service = state
                .iter_mut()
                .find(|service| service.name == name)
                .expect("服务存在");
            service.auto_discovery = enabled;
        }

        fn run(&self, args: &[&str]) -> Result<String, SysProxyError> {
            self.calls
                .borrow_mut()
                .push(args.iter().map(|arg| (*arg).to_string()).collect());
            if self.fail_on == args.first().copied() {
                return Err(SysProxyError::Backend(format!(
                    "注入失败：{}",
                    args.first().unwrap_or(&"")
                )));
            }
            let command = args.first().copied().unwrap_or("");
            let service_name = args.get(1).copied().unwrap_or("");
            let mut state = self.state.borrow_mut();
            if command == "-listallnetworkservices" {
                let mut text =
                    "An asterisk (*) denotes that a network service is disabled.\n".to_string();
                for service in state.iter() {
                    text.push_str(service.name);
                    text.push('\n');
                }
                return Ok(text);
            }
            let service = state
                .iter_mut()
                .find(|service| service.name == service_name)
                .ok_or_else(|| SysProxyError::Backend(format!("未知服务：{service_name}")))?;
            if self.unknown_output.get() == Some(command) {
                return Ok(match command {
                    "-getautoproxyurl" => "URL: http://pac.test/proxy.pac\n".to_string(),
                    "-getproxyautodiscovery" => "Autodiscovery: Unknown\n".to_string(),
                    _ => "Unknown\n".to_string(),
                });
            }
            let output = match command {
                "-getwebproxy" | "-getsecurewebproxy" | "-getsocksfirewallproxy" => {
                    let proto = match command {
                        "-getwebproxy" => Proto::Http,
                        "-getsecurewebproxy" => Proto::Https,
                        _ => Proto::Socks,
                    };
                    let proxy = service.proxy(proto);
                    format!(
                        "Enabled: {}\nServer: {}\nPort: {}\n",
                        if proxy.enabled { "Yes" } else { "No" },
                        proxy.server,
                        proxy.port
                    )
                }
                "-getproxybypassdomains" => {
                    if service.bypass.is_empty() {
                        "There aren't any bypass domains set for the service.\n".to_string()
                    } else {
                        service.bypass.join("\n")
                    }
                }
                "-getautoproxyurl" => {
                    if service.auto_proxy {
                        "URL: http://pac.test/proxy.pac\nEnabled: Yes\n".to_string()
                    } else {
                        "URL: \nEnabled: No\n".to_string()
                    }
                }
                "-getproxyautodiscovery" => {
                    if service.auto_discovery {
                        "Autodiscovery: On\n".to_string()
                    } else {
                        "Autodiscovery: Off\n".to_string()
                    }
                }
                "-setwebproxy" | "-setsecurewebproxy" | "-setsocksfirewallproxy" => {
                    let proto = match command {
                        "-setwebproxy" => Proto::Http,
                        "-setsecurewebproxy" => Proto::Https,
                        _ => Proto::Socks,
                    };
                    let host = args.get(2).copied().unwrap_or("");
                    let port = args
                        .get(3)
                        .and_then(|value| value.parse::<u16>().ok())
                        .unwrap_or(0);
                    let proxy = service.proxy_mut(proto);
                    proxy.server = host.to_string();
                    proxy.port = port;
                    String::new()
                }
                "-setwebproxystate" | "-setsecurewebproxystate" | "-setsocksfirewallproxystate" => {
                    let proto = match command {
                        "-setwebproxystate" => Proto::Http,
                        "-setsecurewebproxystate" => Proto::Https,
                        _ => Proto::Socks,
                    };
                    service.proxy_mut(proto).enabled = args.get(2).copied() == Some("on");
                    String::new()
                }
                "-setproxybypassdomains" => {
                    let domains: Vec<String> = args
                        .iter()
                        .skip(2)
                        .filter(|domain| **domain != "Empty")
                        .map(|domain| (*domain).to_string())
                        .collect();
                    service.bypass = domains;
                    String::new()
                }
                _ => String::new(),
            };
            Ok(output)
        }

        fn runner(&self) -> impl Fn(&[&str]) -> Result<String, SysProxyError> + '_ {
            move |args| self.run(args)
        }

        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.borrow().clone()
        }

        fn commands(&self) -> Vec<String> {
            self.calls()
                .into_iter()
                .filter_map(|args| args.first().cloned())
                .collect()
        }
    }

    fn row(service: &str, proto: Proto, enabled: bool, server: &str, port: u16) -> StateRow {
        StateRow::Proxy {
            service: service.to_string(),
            proto,
            enabled,
            server: server.to_string(),
            port,
        }
    }

    #[test]
    fn snapshot_reads_every_service_protocol_and_bypass() {
        let fake = FakeRun::new(&["Wi-Fi"]);
        let snapshot = snapshot(&fake.runner()).expect("快照成功");
        let ProxySnapshot::MacOs { enabled, state_raw } = snapshot else {
            panic!("macOS 快照必须是 MacOs 变体");
        };
        assert!(enabled, "任一协议开启就应标记启用");
        assert_eq!(
            fake.commands(),
            vec![
                "-listallnetworkservices",
                "-getwebproxy",
                "-getsecurewebproxy",
                "-getsocksfirewallproxy",
                "-getproxybypassdomains",
                "-getautoproxyurl",
                "-getproxyautodiscovery",
            ]
        );
        let rows = deserialize_state(&state_raw);
        assert_eq!(
            rows.len(),
            6,
            "一个服务应产生 3 协议 + 1 bypass + 2 自动配置行"
        );
        assert_eq!(rows[0], row("Wi-Fi", Proto::Http, true, "127.0.0.1", 10809));
        assert_eq!(rows[1], row("Wi-Fi", Proto::Https, false, "", 0));
        assert!(matches!(rows[3], StateRow::Bypass { .. }));
        assert_eq!(
            rows[4],
            StateRow::AutoProxy {
                service: "Wi-Fi".to_string(),
                enabled: false,
            }
        );
        assert_eq!(
            rows[5],
            StateRow::AutoDiscovery {
                service: "Wi-Fi".to_string(),
                enabled: false,
            }
        );
    }

    #[test]
    fn apply_keeps_unselected_https_off_and_translates_bypass() {
        let fake = FakeRun::new(&["Wi-Fi"]);
        let config = ProxyConfig {
            http: Some("127.0.0.1:10809".to_string()),
            bypass: vec!["<local>".to_string()],
            ..ProxyConfig::default()
        };
        apply(&fake.runner(), &config).expect("应用成功");
        let calls = fake.calls();
        assert!(
            calls.contains(&vec![
                "-setwebproxy".to_string(),
                "Wi-Fi".to_string(),
                "127.0.0.1".to_string(),
                "10809".to_string(),
            ]),
            "HTTP 入口应写入：{calls:?}"
        );
        assert!(
            calls.contains(&vec![
                "-setsecurewebproxystate".to_string(),
                "Wi-Fi".to_string(),
                "off".to_string(),
            ]),
            "HTTPS 未选中应关闭：{calls:?}"
        );
        assert!(
            calls.contains(&vec![
                "-setsocksfirewallproxystate".to_string(),
                "Wi-Fi".to_string(),
                "off".to_string(),
            ]),
            "未接管的 SOCKS 应关掉：{calls:?}"
        );
        assert!(
            calls.contains(&vec![
                "-setproxybypassdomains".to_string(),
                "Wi-Fi".to_string(),
                "*.local".to_string(),
            ]),
            "绕过列表应翻译后写入：{calls:?}"
        );
    }

    #[test]
    fn protocols_are_independent_on_both_backends() {
        for mask in 1..8 {
            let addr = |bit| (mask & bit != 0).then(|| "127.0.0.1:10809".to_owned());
            let cfg = ProxyConfig {
                http: addr(1),
                https: addr(2),
                socks: addr(4),
                bypass: vec![],
            };
            let fake = FakeRun::new(&["Wi-Fi"]);
            apply(&fake.runner(), &cfg).unwrap();
            let win = crate::encode_proxy_server(&cfg).unwrap();
            for (i, proto) in PROTOS.iter().enumerate() {
                let on = mask & (1 << i) != 0;
                assert!(fake.calls().iter().any(
                    |call| call == &[proto.state_cmd(), "Wi-Fi", if on { "on" } else { "off" }]
                ));
                assert_eq!(
                    win.split(';')
                        .any(|part| part.starts_with(&format!("{}=", proto.name()))),
                    on
                );
            }
        }
    }
    #[test]
    fn apply_rejects_malformed_address_before_any_write() {
        let fake = FakeRun::new(&["Wi-Fi"]);
        let config = ProxyConfig {
            http: Some("127.0.0.1".to_string()),
            ..ProxyConfig::default()
        };
        apply(&fake.runner(), &config).expect_err("缺端口应被拒");
        assert!(fake.calls().is_empty(), "校验失败不得执行任何命令");
    }

    #[test]
    fn apply_continues_after_failure_and_returns_first_error() {
        let fake = FakeRun::failing_on(&["Wi-Fi", "Thunderbolt"], "-setwebproxy");
        let config = ProxyConfig {
            https: Some("127.0.0.1:10809".to_string()),
            http: Some("127.0.0.1:10809".to_string()),
            socks: Some("127.0.0.1:10808".to_string()),
            ..ProxyConfig::default()
        };
        let error = apply(&fake.runner(), &config).expect_err("注入失败应上报");
        assert!(error.to_string().contains("注入失败"), "{error}");
        let calls = fake.calls();
        assert!(
            calls.contains(&vec![
                "-setsecurewebproxy".to_string(),
                "Thunderbolt".to_string(),
                "127.0.0.1".to_string(),
                "10809".to_string(),
            ]),
            "第二个服务的 HTTPS 写入仍应尝试：{calls:?}"
        );
        assert!(
            calls.contains(&vec![
                "-setproxybypassdomains".to_string(),
                "Thunderbolt".to_string(),
                "Empty".to_string(),
            ]),
            "失败后仍应完成绕过列表：{calls:?}"
        );
    }

    #[test]
    fn clear_only_turns_states_off_and_verifies_readback() {
        let fake = FakeRun::new(&["Wi-Fi", "Thunderbolt"]);
        clear(&fake.runner()).expect("关闭成功");
        let calls = fake.calls();
        let state_calls: Vec<_> = calls
            .iter()
            .filter(|args| {
                args.first()
                    .is_some_and(|command| command.starts_with("-set"))
            })
            .collect();
        assert_eq!(state_calls.len(), 3 * 2, "每服务只应有 3 条状态命令");
        assert!(state_calls.iter().all(|args| {
            args.len() == 3
                && args[2] == "off"
                && !args[1].is_empty()
                && args[0].starts_with("-set")
                && args[0].ends_with("state")
        }));
        assert!(
            calls
                .iter()
                .any(|args| args.first().map(String::as_str) == Some("-getwebproxy")),
            "关闭后应回读核对：{calls:?}"
        );
    }

    #[test]
    fn restore_writes_back_proxy_rows_and_bypass() {
        let rows = vec![
            row("Wi-Fi", Proto::Http, true, "10.0.0.1", 8888),
            row("Wi-Fi", Proto::Socks, false, "10.0.0.2", 1080),
            StateRow::Bypass {
                service: "Wi-Fi".to_string(),
                domains: vec!["localhost".to_string()],
            },
        ];
        let snapshot = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: serialize_state(&rows),
        };
        let fake = FakeRun::new(&["Wi-Fi"]);
        restore(&fake.runner(), &snapshot).expect("还原成功");
        let calls = fake.calls();
        assert!(calls.contains(&vec![
            "-setwebproxy".to_string(),
            "Wi-Fi".to_string(),
            "10.0.0.1".to_string(),
            "8888".to_string(),
        ]));
        assert!(calls.contains(&vec![
            "-setwebproxystate".to_string(),
            "Wi-Fi".to_string(),
            "on".to_string(),
        ]));
        assert!(calls.contains(&vec![
            "-setsocksfirewallproxy".to_string(),
            "Wi-Fi".to_string(),
            "10.0.0.2".to_string(),
            "1080".to_string(),
        ]));
        assert!(calls.contains(&vec![
            "-setsocksfirewallproxystate".to_string(),
            "Wi-Fi".to_string(),
            "off".to_string(),
        ]));
        assert!(calls.contains(&vec![
            "-setproxybypassdomains".to_string(),
            "Wi-Fi".to_string(),
            "localhost".to_string(),
        ]));
    }

    #[test]
    fn restore_without_rows_does_not_clear_anything() {
        let fake = FakeRun::new(&["Wi-Fi"]);
        let snapshot = ProxySnapshot::MacOs {
            enabled: false,
            state_raw: "garbage\n".to_string(),
        };
        restore(&fake.runner(), &snapshot).expect("无可还原内容视为成功");
        assert!(
            fake.calls().is_empty(),
            "空快照不得执行任何系统命令：{:?}",
            fake.calls()
        );
    }

    #[test]
    fn restore_rejects_foreign_snapshot_without_writing() {
        let fake = FakeRun::new(&["Wi-Fi"]);
        let snapshot = ProxySnapshot::Windows {
            enabled: true,
            server_raw: Some("127.0.0.1:10809".to_string()),
            bypass_raw: None,
        };
        restore(&fake.runner(), &snapshot).expect_err("跨平台快照应被拒");
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn restore_skips_set_cmd_for_never_enabled_rows() {
        let rows = vec![
            row("Wi-Fi", Proto::Http, true, "10.0.0.1", 8888),
            row("Wi-Fi", Proto::Https, false, "", 0),
            row("Wi-Fi", Proto::Socks, false, "10.0.0.2", 1080),
            StateRow::Bypass {
                service: "Wi-Fi".to_string(),
                domains: vec!["localhost".to_string()],
            },
        ];
        let snapshot = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: serialize_state(&rows),
        };
        let fake = FakeRun::new(&["Wi-Fi"]);
        restore(&fake.runner(), &snapshot).expect("还原成功");
        let calls = fake.calls();
        assert!(
            calls.contains(&vec![
                "-setwebproxy".to_string(),
                "Wi-Fi".to_string(),
                "10.0.0.1".to_string(),
                "8888".to_string(),
            ]),
            "启用行的地址应写回：{calls:?}"
        );
        assert!(
            calls.contains(&vec![
                "-setsocksfirewallproxy".to_string(),
                "Wi-Fi".to_string(),
                "10.0.0.2".to_string(),
                "1080".to_string(),
            ]),
            "关闭但有值的行地址应原样写回：{calls:?}"
        );
        assert!(
            !calls
                .iter()
                .any(|args| args.first() == Some(&"-setsecurewebproxy".to_string())),
            "空服务器行不得执行 set_cmd（networksetup 会拒绝）：{calls:?}"
        );
        assert!(
            calls.contains(&vec![
                "-setsecurewebproxystate".to_string(),
                "Wi-Fi".to_string(),
                "off".to_string(),
            ]),
            "空服务器行只关开关：{calls:?}"
        );
    }

    #[test]
    fn restore_continues_after_one_failing_row() {
        let rows = vec![
            row("Wi-Fi", Proto::Http, true, "10.0.0.1", 8888),
            row("Wi-Fi", Proto::Socks, true, "10.0.0.2", 1080),
        ];
        let snapshot = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: serialize_state(&rows),
        };
        let fake = FakeRun::failing_on(&["Wi-Fi"], "-setwebproxy");
        let error = restore(&fake.runner(), &snapshot).expect_err("注入失败应上报");
        assert!(error.to_string().contains("注入失败"), "{error}");
        assert!(
            fake.calls().contains(&vec![
                "-setsocksfirewallproxy".to_string(),
                "Wi-Fi".to_string(),
                "10.0.0.2".to_string(),
                "1080".to_string(),
            ]),
            "其余行仍应写回：{:?}",
            fake.calls()
        );
    }

    #[test]
    fn pac_and_autodiscovery_conflicts_block_writes_and_keep_system_state() {
        for auto_proxy in [true, false] {
            let fake = FakeRun::new(&["Wi-Fi"]);
            if auto_proxy {
                fake.set_auto_proxy("Wi-Fi", true);
            } else {
                fake.set_auto_discovery("Wi-Fi", true);
            }
            let expected = if auto_proxy {
                ProxyConflict::PacScript
            } else {
                ProxyConflict::AutoDiscovery
            };
            assert_eq!(conflicts(&fake.runner()).unwrap(), vec![expected]);
            let config = ProxyConfig {
                http: Some("127.0.0.1:10809".to_string()),
                ..ProxyConfig::default()
            };
            let error = apply(&fake.runner(), &config).expect_err("冲突时不得接管");
            assert!(error.to_string().contains("未修改系统设置"), "{error}");
            assert!(clear(&fake.runner()).is_err(), "冲突时不得关闭自动代理");
            let snapshot = ProxySnapshot::MacOs {
                enabled: true,
                state_raw: serialize_state(&[row("Wi-Fi", Proto::Http, true, "10.0.0.1", 8888)]),
            };
            assert!(restore(&fake.runner(), &snapshot).is_err());
            assert!(
                !fake.calls().iter().any(|args| {
                    args.first()
                        .is_some_and(|command| command.starts_with("-set"))
                }),
                "冲突识别后不得执行任何写入：{:?}",
                fake.calls()
            );
        }
    }

    #[test]
    fn unknown_auto_state_blocks_reads_and_writes() {
        let config = ProxyConfig {
            http: Some("127.0.0.1:10809".to_string()),
            ..ProxyConfig::default()
        };
        let snapshot_before = ProxySnapshot::MacOs {
            enabled: true,
            state_raw: serialize_state(&[row("Wi-Fi", Proto::Http, true, "10.0.0.1", 8888)]),
        };
        for command in ["-getautoproxyurl", "-getproxyautodiscovery"] {
            let fake = FakeRun::new(&["Wi-Fi"]);
            fake.set_unknown_output(command);
            assert!(conflicts(&fake.runner()).is_err(), "{command}");
            assert!(snapshot(&fake.runner()).is_err(), "{command}");
            assert!(apply(&fake.runner(), &config).is_err(), "{command}");
            assert!(clear(&fake.runner()).is_err(), "{command}");
            assert!(
                restore(&fake.runner(), &snapshot_before).is_err(),
                "{command}"
            );
            assert!(
                !fake.calls().iter().any(|args| {
                    args.first()
                        .is_some_and(|command| command.starts_with("-set"))
                }),
                "{command} 未知状态不得写入：{:?}",
                fake.calls()
            );
        }
    }

    #[test]
    fn restore_refuses_snapshot_with_enabled_auto_proxy_without_commands() {
        let fake = FakeRun::new(&["Wi-Fi"]);
        let snapshot = ProxySnapshot::MacOs {
            enabled: false,
            state_raw: serialize_state(&[
                StateRow::AutoProxy {
                    service: "Wi-Fi".to_string(),
                    enabled: true,
                },
                row("Wi-Fi", Proto::Http, true, "10.0.0.1", 8888),
            ]),
        };
        let error = restore(&fake.runner(), &snapshot).expect_err("不得改写 PAC 状态");
        assert!(error.to_string().contains("PAC"), "{error}");
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn apply_reports_readback_mismatch() {
        let fake = FakeRun::failing_on(&["Wi-Fi"], "-getwebproxy");
        let config = ProxyConfig {
            http: Some("127.0.0.1:10809".to_string()),
            ..ProxyConfig::default()
        };
        let error = apply(&fake.runner(), &config).expect_err("回读失败不得宣称成功");
        assert!(error.to_string().contains("注入失败"), "{error}");
    }

    #[test]
    fn applied_snapshot_requires_exact_configuration_and_no_conflicts() {
        let fake = FakeRun::new(&["Wi-Fi"]);
        let config = ProxyConfig {
            http: Some("127.0.0.1:10809".to_string()),
            bypass: vec!["<local>".to_string()],
            ..ProxyConfig::default()
        };
        apply(&fake.runner(), &config).expect("写入成功");
        let applied = applied_snapshot(&fake.runner(), &config).expect("回读应匹配");
        assert_eq!(applied.conflicts(), Vec::new());
        let other = ProxyConfig {
            socks: Some("127.0.0.1:10808".to_string()),
            ..config.clone()
        };
        assert!(applied_snapshot(&fake.runner(), &other).is_err());
        fake.set_auto_proxy("Wi-Fi", true);
        assert!(applied_snapshot(&fake.runner(), &config).is_err());
    }
}
