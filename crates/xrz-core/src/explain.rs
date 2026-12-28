use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Deserialize;

use crate::capture;
use crate::text::{exit_code_text, io_reason, truncate_tail, with_detail};

pub const EXPLAIN_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    Tcp,
    Udp,
}

impl Network {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExplainRequest<'a> {
    pub to: &'a str,
    pub network: Network,
    pub resolve: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainOutcome {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub report: Option<ExplainReport>,
    pub json: String,
    pub output: String,
}

impl ExplainOutcome {
    pub fn failure_note(&self) -> String {
        if self.ok {
            return String::new();
        }
        let detail = self.output.trim();
        if self.timed_out {
            with_detail(
                format!("解释超时：内核未在 {} 秒内退出", EXPLAIN_TIMEOUT.as_secs()),
                detail,
            )
        } else if self.exit_code == Some(0) && self.report.is_none() {
            with_detail("解释输出无法解析（内核版本可能不兼容）".to_owned(), detail)
        } else if detail.is_empty() {
            format!("解释失败（退出码 {}）", exit_code_text(self.exit_code))
        } else {
            format!(
                "解释失败（退出码 {}）：{detail}",
                exit_code_text(self.exit_code)
            )
        }
    }
}

pub fn explain_route(
    kernel: &Path,
    config_path: &Path,
    request: ExplainRequest<'_>,
) -> ExplainOutcome {
    explain_route_with_timeout_and_protocol(kernel, config_path, request, EXPLAIN_TIMEOUT, None)
}

pub fn explain_route_with_protocol(
    kernel: &Path,
    config_path: &Path,
    request: ExplainRequest<'_>,
    protocol: Option<&str>,
) -> ExplainOutcome {
    explain_route_with_timeout_and_protocol(kernel, config_path, request, EXPLAIN_TIMEOUT, protocol)
}

pub fn explain_route_with_timeout(
    kernel: &Path,
    config_path: &Path,
    request: ExplainRequest<'_>,
    timeout: Duration,
) -> ExplainOutcome {
    explain_route_with_timeout_and_protocol(kernel, config_path, request, timeout, None)
}

pub fn explain_route_with_timeout_and_protocol(
    kernel: &Path,
    config_path: &Path,
    request: ExplainRequest<'_>,
    timeout: Duration,
    protocol: Option<&str>,
) -> ExplainOutcome {
    explain_route_cancellable(kernel, config_path, request, timeout, protocol, None)
}

pub fn explain_route_cancellable(
    kernel: &Path,
    config_path: &Path,
    request: ExplainRequest<'_>,
    timeout: Duration,
    protocol: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> ExplainOutcome {
    replay_with_inputs(
        kernel,
        config_path,
        request,
        timeout,
        ReplayInputs {
            protocol,
            ..Default::default()
        },
        cancel,
    )
}

#[derive(Clone, Copy, Default)]
pub struct ReplayInputs<'a> {
    pub protocol: Option<&'a str>,
    pub inbound: Option<&'a str>,
    pub source_port: Option<u16>,
    pub sniff_domain: Option<&'a str>,
}

pub fn replay_with_inputs(
    kernel: &Path,
    config_path: &Path,
    request: ExplainRequest<'_>,
    timeout: Duration,
    inputs: ReplayInputs<'_>,
    cancel: Option<&AtomicBool>,
) -> ExplainOutcome {
    let mut command = build_command(kernel, config_path, request, inputs.protocol);
    if let Some(tag) = inputs.inbound {
        command.arg("--inbound").arg(tag);
    }
    if let Some(port) = inputs.source_port {
        command.arg("--source").arg(format!("127.0.0.1:{port}"));
    }
    if let Some(domain) = inputs.sniff_domain {
        command.arg("--sniff-domain").arg(domain);
    }

    let captured = match capture::run_cancellable(command, timeout, cancel) {
        Ok(captured) => captured,
        Err(error) => {
            return ExplainOutcome {
                ok: false,
                exit_code: None,
                timed_out: false,
                report: None,
                json: String::new(),
                output: with_detail("无法运行内核解释".to_owned(), &io_reason(&error)),
            };
        }
    };

    outcome_from_captured(&captured)
}

fn build_command(
    kernel: &Path,
    config_path: &Path,
    request: ExplainRequest<'_>,
    protocol: Option<&str>,
) -> Command {
    let mut command = Command::new(kernel);
    command
        .arg("-c")
        .arg(config_path)
        .arg("explain")
        .arg("--to")
        .arg(request.to)
        .arg("--network")
        .arg(request.network.as_str());
    if let Some(protocol) = protocol {
        command.arg("--protocol").arg(protocol);
    }
    if request.resolve {
        command.arg("--resolve");
    }
    command.arg("--json");
    command
}

fn outcome_from_captured(captured: &capture::Captured) -> ExplainOutcome {
    let mut diagnostics = captured.merged();
    if let Some(wait_error) = &captured.wait_error {
        diagnostics = with_detail(wait_error.clone(), &diagnostics);
    }

    let parsed = (!captured.timed_out)
        .then(|| parse_report(&captured.stdout))
        .flatten();

    match parsed {
        Some(report) => ExplainOutcome {
            ok: captured.success(),
            exit_code: captured.exit_code(),
            timed_out: captured.timed_out,
            report: Some(report),
            json: captured.stdout.trim().to_owned(),
            output: if captured.success() {
                String::new()
            } else {
                truncate_tail(&diagnostics, 400)
            },
        },
        None => ExplainOutcome {
            ok: false,
            exit_code: captured.exit_code(),
            timed_out: captured.timed_out,
            report: None,
            json: String::new(),
            output: truncate_tail(&diagnostics, 400),
        },
    }
}

pub fn parse_report(stdout: &str) -> Option<ExplainReport> {
    serde_json::from_str(stdout.trim()).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExplainReport {
    pub input: ExplainInput,
    pub premises: ExplainPremises,
    #[serde(default)]
    pub rules: Vec<ExplainRule>,
    pub decision: ExplainDecision,
    pub certainty: ExplainCertainty,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExplainInput {
    pub inbound: String,
    pub to: String,
    pub network: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub sniff_domain: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExplainPremises {
    pub domain_strategy: String,
    pub dns: ExplainDnsPremise,
    pub sniffing: ExplainSniffPremise,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExplainDnsPremise {
    pub mode: String,
    #[serde(default)]
    pub resolved: Option<Vec<std::net::IpAddr>>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExplainSniffPremise {
    pub enabled: bool,
    #[serde(default)]
    pub dest_override: Vec<String>,
    pub route_only: bool,
    #[serde(default)]
    pub assumed_protocol: Option<String>,
    #[serde(default)]
    pub assumed_domain: Option<String>,
    #[serde(default)]
    pub assumed_no_hit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExplainRule {
    pub index: usize,
    pub summary: String,
    pub target: String,
    pub matched: bool,
    pub evaluated: bool,
    #[serde(default)]
    pub first_miss_dimension: Option<String>,
    #[serde(default)]
    pub dimensions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExplainDecision {
    pub outbound: String,
    #[serde(default)]
    pub outbound_type: Option<String>,
    #[serde(default)]
    pub balancer: Option<ExplainBalancer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExplainBalancer {
    pub name: String,
    pub strategy: String,
    #[serde(default)]
    pub candidates: Vec<String>,
    #[serde(default)]
    pub picked: Option<String>,
    pub reproducible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplainCertainty {
    Definitive,
    Assumption,
}

impl ExplainReport {
    pub fn matched_rule(&self) -> Option<&ExplainRule> {
        self.rules.iter().find(|rule| rule.matched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSUMPTION_JSON: &str = r#"{
      "input": {"inbound": "socks-in", "to": "example.com:443", "network": "tcp"},
      "premises": {
        "domain_strategy": "AsIs",
        "dns": {"mode": "no-resolve", "error": null},
        "sniffing": {"enabled": false, "dest_override": [], "route_only": false, "assumed_no_hit": false}
      },
      "rules": [
        {"index": 0, "summary": "domain: geosite:cn", "target": "direct", "matched": false,
         "evaluated": true, "first_miss_dimension": "domain", "dimensions": ["domain"]},
        {"index": 1, "summary": "domain: domain:example.com", "target": "proxy", "matched": true,
         "evaluated": true, "dimensions": ["domain"]}
      ],
      "decision": {"outbound": "proxy", "outbound_type": "vless"},
      "certainty": "assumption",
      "notes": ["sniffing is enabled on this inbound; no sniffed domain was assumed"],
      "unknown_future_key": {"ignored": true}
    }"#;

    #[test]
    fn parses_assumption_report_and_ignores_unknown_keys() {
        let report = parse_report(ASSUMPTION_JSON).expect("应解析成功");
        assert_eq!(report.certainty, ExplainCertainty::Assumption);
        assert_eq!(report.input.network, "tcp");
        assert_eq!(report.decision.outbound, "proxy");
        assert_eq!(report.decision.outbound_type.as_deref(), Some("vless"));
        assert_eq!(report.rules.len(), 2);
        assert_eq!(report.matched_rule().map(|r| r.index), Some(1));
        assert_eq!(
            report.rules[0].first_miss_dimension.as_deref(),
            Some("domain")
        );
        assert_eq!(report.premises.dns.mode, "no-resolve");
        assert!(report.premises.dns.resolved.is_none());
        assert_eq!(report.notes.len(), 1);
    }

    #[test]
    fn parses_definitive_report_with_resolved_addresses() {
        let json = r#"{
          "input": {"inbound": "socks-in", "to": "1.1.1.1:53", "network": "udp", "source": "127.0.0.1:5000"},
          "premises": {
            "domain_strategy": "AsIs",
            "dns": {"mode": "resolve", "resolved": ["1.1.1.1"], "error": null},
            "sniffing": {"enabled": true, "dest_override": ["tls"], "route_only": true}
          },
          "rules": [],
          "decision": {"outbound": "", "balancer": null},
          "certainty": "definitive",
          "notes": []
        }"#;
        let report = parse_report(json).expect("应解析成功");
        assert_eq!(report.certainty, ExplainCertainty::Definitive);
        assert!(report.rules.is_empty());
        assert!(report.matched_rule().is_none());
        assert_eq!(
            report.premises.dns.resolved.as_deref(),
            Some(&[std::net::IpAddr::from([1, 1, 1, 1])][..])
        );
        assert_eq!(report.decision.outbound, "");
        assert!(report.premises.sniffing.enabled);
        assert_eq!(report.premises.sniffing.dest_override, vec!["tls"]);
    }

    #[test]
    fn wait_error_is_kept_in_the_failure_note() {
        let captured = capture::Captured {
            status: None,
            timed_out: false,
            stdout: String::new(),
            stderr: String::new(),
            wait_error: Some("等待内核退出失败：管道断开".to_owned()),
        };
        let outcome = outcome_from_captured(&captured);
        assert!(!outcome.ok);
        assert!(outcome.failure_note().contains("管道断开"));
    }

    #[test]
    #[cfg(unix)]
    fn unparseable_output_with_zero_exit_is_not_ok() {
        use std::os::unix::process::ExitStatusExt;
        let captured = capture::Captured {
            status: Some(std::process::ExitStatus::from_raw(0)),
            timed_out: false,
            stdout: "not json".to_owned(),
            stderr: String::new(),
            wait_error: None,
        };
        let outcome = outcome_from_captured(&captured);
        assert!(!outcome.ok);
        assert!(outcome.report.is_none());
    }

    #[test]
    fn non_json_output_is_not_a_report() {
        assert!(parse_report("").is_none());
        assert!(parse_report("error: unknown inbound").is_none());
        assert!(parse_report("{}").is_none());
    }

    #[test]
    fn failure_note_carries_the_output_tail() {
        let failed = ExplainOutcome {
            ok: false,
            exit_code: Some(1),
            timed_out: false,
            report: None,
            json: String::new(),
            output: "error: invalid --to".to_owned(),
        };
        let note = failed.failure_note();
        assert!(note.contains('1'), "{note}");
        assert!(note.contains("invalid --to"), "{note}");
    }

    #[test]
    fn network_spellings_match_the_kernel_cli() {
        assert_eq!(Network::Tcp.as_str(), "tcp");
        assert_eq!(Network::Udp.as_str(), "udp");
        assert_eq!(Network::Tcp.label(), "TCP");
    }

    #[test]
    fn legacy_command_omits_protocol_and_protocol_replay_passes_it() {
        let request = ExplainRequest {
            to: "example.com:443",
            network: Network::Tcp,
            resolve: false,
        };
        let config = Path::new("config.json");
        let kernel = Path::new("xun");
        let legacy = build_command(kernel, config, request, None);
        let args: Vec<_> = legacy
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"explain".to_owned()), "{args:?}");
        assert!(!args.contains(&"--protocol".to_owned()), "{args:?}");

        let replay = build_command(kernel, config, request, Some("http"));
        let args: Vec<_> = replay
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let index = args
            .iter()
            .position(|arg| arg == "--protocol")
            .expect("应传入 --protocol");
        assert_eq!(args.get(index + 1).map(String::as_str), Some("http"));
        let tls = build_command(kernel, config, request, Some("tls"));
        let args: Vec<_> = tls
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let index = args
            .iter()
            .position(|arg| arg == "--protocol")
            .expect("应传入 --protocol");
        assert_eq!(args.get(index + 1).map(String::as_str), Some("tls"));
    }

    #[test]
    fn parses_sniffing_assumptions_and_uncertainty() {
        let json = r#"{
          "input": {
            "inbound": "socks-in",
            "to": "example.com:443",
            "network": "tcp",
            "protocol": "tls"
          },
          "premises": {
            "domain_strategy": "AsIs",
            "dns": {"mode": "no-resolve", "error": null},
            "sniffing": {
              "enabled": true,
              "dest_override": ["http", "tls"],
              "route_only": true,
              "assumed_protocol": "tls",
              "assumed_no_hit": false
            }
          },
          "rules": [],
          "decision": {"outbound": "fixed-1", "outbound_type": "vless"},
          "certainty": "assumption",
          "notes": []
        }"#;
        let report = parse_report(json).expect("应解析成功");
        assert_eq!(report.input.protocol.as_deref(), Some("tls"));
        assert!(report.premises.sniffing.enabled);
        assert!(report.premises.sniffing.route_only);
        assert_eq!(
            report.premises.sniffing.assumed_protocol.as_deref(),
            Some("tls")
        );
        assert!(!report.premises.sniffing.assumed_no_hit);
        assert_eq!(report.decision.outbound, "fixed-1");
    }
}
