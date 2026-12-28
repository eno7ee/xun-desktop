use std::time::Duration;

use nsh_core::prelude::*;
use serde::Serialize;
use xrz_core::connectivity::{PingOutcome, ProbeReport, TcpOutcome, TunnelOutcome};
use xrz_model::RoutingMode;

use crate::data::DataStore;
use crate::events::{EventKind, Events};
use crate::probes::{ProbeService, ProbeState, ReadingAge, RelativeTimeTick, probe_summary};
use crate::proxy::ProxyService;
use crate::session::KernelSession;

#[derive(Clone)]
pub(super) struct Sources {
    logs: Memo<super::LogCounts>,
    data: DataStore,
    session: KernelSession,
    proxy: ProxyService,
    events: Events,
    probes: ProbeService,
    tick: RelativeTimeTick,
    #[cfg(not(target_arch = "wasm32"))]
    updater: crate::updater::Updater,
}

#[derive(Serialize, PartialEq)]
pub(super) struct Snapshot {
    pub schema_version: &'static str,
    pub environment: Environment,
    pub session: Session,
    pub saved: Saved,
    pub probe: Probe,
    privacy: &'static str,
}

#[derive(Serialize, PartialEq)]
pub(super) struct Environment {
    pub app: String,
    pub kernel: String,
    pub os: &'static str,
    pub arch: &'static str,
}

#[derive(Serialize, PartialEq)]
pub(super) struct Session {
    pub phase: &'static str,
    pub system_proxy: &'static str,
    pub selected_is_running_node: Option<bool>,
    pub retained_events: usize,
    pub failure_events: usize,
    pub retained_logs: usize,
    pub error_logs: usize,
    pub warning_logs: usize,
    pub dropped_logs: u64,
}

#[derive(Serialize, PartialEq)]
pub(super) struct Saved {
    pub nodes: usize,
    pub log_level: &'static str,
    pub probe_mode: &'static str,
    pub mode: RoutingMode,
    pub enabled_rules: usize,
    pub total_rules: usize,
    pub dns_servers: usize,
    pub hosts: usize,
    pub dns_strategy: Option<&'static str>,
    pub dns_cache_disabled: Option<bool>,
}

impl Saved {
    pub fn dns_description(&self) -> String {
        let Some(disabled) = self.dns_cache_disabled else {
            return "系统解析".into();
        };
        let cache = if disabled {
            "缓存禁用"
        } else {
            "缓存按内核默认"
        };
        match self.dns_strategy {
            Some(strategy) => format!(
                "{} 台 · {strategy} · Hosts {} 条 · {cache}",
                self.dns_servers, self.hosts
            ),
            None => format!("仅 Hosts {} 条 · 无上游 · {cache}", self.hosts),
        }
    }
}

#[derive(Serialize, PartialEq)]
pub(super) struct Probe {
    state: &'static str,
    pub summary: &'static str,
    pub age: Option<&'static str>,
    pub checks: Vec<Check>,
}

#[derive(Serialize, PartialEq)]
pub(super) struct Check {
    pub layer: &'static str,
    pub status: Status,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Passed,
    Timeout,
    Refused,
    DnsFailure,
    Failed,
    Unavailable,
    Skipped,
    NoResponse,
    Unverified,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Passed => "通过",
            Self::Timeout => "超时",
            Self::Refused => "被拒绝",
            Self::DnsFailure => "解析失败",
            Self::Failed => "失败",
            Self::Unavailable => "不可用",
            Self::Skipped => "已跳过",
            Self::NoResponse => "无响应",
            Self::Unverified => "未验证",
        }
    }
}

impl Check {
    fn new(layer: &'static str, (status, time): (Status, Option<Duration>)) -> Self {
        Self {
            layer,
            status,
            duration_ms: time.map(|t| t.as_millis().min(u64::MAX as u128) as u64),
        }
    }

    pub fn reading(&self) -> String {
        match self.duration_ms {
            Some(ms) => format!("{} · {ms} ms", self.status.label()),
            None => self.status.label().into(),
        }
    }
}

impl Probe {
    fn empty(state: &'static str, summary: &'static str) -> Self {
        Self {
            state,
            summary,
            age: None,
            checks: Vec::new(),
        }
    }

    fn age_label(age: ReadingAge) -> &'static str {
        if age == ReadingAge::Recent {
            "近期"
        } else {
            age.label()
        }
    }

    fn completed(report: &ProbeReport, age: ReadingAge) -> Self {
        let ping = match report.icmp {
            PingOutcome::Reachable { avg } => (Status::Passed, avg),
            PingOutcome::Skipped => (Status::Skipped, None),
            PingOutcome::NoResponse => (Status::NoResponse, None),
            PingOutcome::Unavailable(_) => (Status::Unavailable, None),
        };
        let tcp = match report.tcp {
            TcpOutcome::Connected { rtt } => (Status::Passed, Some(rtt)),
            TcpOutcome::Refused => (Status::Refused, None),
            TcpOutcome::TimedOut => (Status::Timeout, None),
            TcpOutcome::ResolveFailed(_) => (Status::DnsFailure, None),
            TcpOutcome::Failed(_) => (Status::Failed, None),
        };
        let tunnel = match report.tunnel {
            Some(TunnelOutcome::Connected { rtt }) => (Status::Passed, Some(rtt)),
            Some(TunnelOutcome::TimedOut) => (Status::Timeout, None),
            Some(TunnelOutcome::Rejected { .. }) => (Status::Refused, None),
            Some(TunnelOutcome::Failed(_)) => (Status::Failed, None),
            Some(TunnelOutcome::Unverified) | None => (Status::Unverified, None),
        };
        Self {
            state: "completed",
            summary: probe_summary(report).0,
            age: Some(Self::age_label(age)),
            checks: vec![
                Check::new("ICMP", ping),
                Check::new("TCP", tcp),
                Check::new(
                    if report.tunnel_probes_exit {
                        "出口"
                    } else {
                        "隧道"
                    },
                    tunnel,
                ),
            ],
        }
    }
}

impl Sources {
    pub fn new(logs: Memo<super::LogCounts>) -> Self {
        Self {
            logs,
            data: use_context().expect("DataStore"),
            session: use_context().expect("KernelSession"),
            proxy: use_context().expect("ProxyService"),
            events: use_context().expect("Events"),
            probes: use_context().expect("ProbeService"),
            tick: use_context().expect("RelativeTimeTick"),
            #[cfg(not(target_arch = "wasm32"))]
            updater: use_context().expect("Updater"),
        }
    }

    fn probe(&self, selected: Option<&str>) -> Probe {
        let Some(id) = selected else {
            return Probe::empty("no_node", "未选择节点");
        };
        let Some(probe) = self.probes.state_of(id) else {
            return Probe::empty("not_tested", "未检测");
        };
        self.tick.nonce();
        match &probe.state {
            ProbeState::Running(_) => Probe::empty("running", "检测中"),
            ProbeState::Failed(_) => Probe {
                age: Some(Probe::age_label(probe.age())),
                ..Probe::empty("failed", "检测任务失败")
            },
            ProbeState::Done(report) => Probe::completed(report, probe.age()),
        }
    }

    fn proxy_label(&self) -> &'static str {
        let proxy = &self.proxy;
        if proxy.unreadable() || proxy.missing_snapshot() {
            "状态未知"
        } else if proxy.needs_recovery() || proxy.blocked() || proxy.timed_out() {
            "需核对"
        } else if proxy.pending().is_some() {
            "操作中"
        } else if proxy.takeover_unconfirmed() {
            "需核对"
        } else if proxy.active() {
            "本次已接管"
        } else if proxy.port_hint().is_some() {
            "不可用"
        } else {
            "本次未接管"
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn kernel_version(&self) -> String {
        use crate::updater::InstalledKernel;
        match self.updater.installed() {
            InstalledKernel::Found { version, .. } => format!(
                "{}.{}.{}{}",
                version.major,
                version.minor,
                version.patch,
                if version.pre.is_some() {
                    "（预发布）"
                } else {
                    ""
                }
            ),
            InstalledKernel::Missing => "未安装".into(),
            InstalledKernel::Unusable { .. } => "不可用".into(),
            InstalledKernel::Unknown => "未知".into(),
        }
    }

    pub fn capture(&self) -> Snapshot {
        let settings = self.data.settings();
        let dns = &settings.dns;
        let logs = self.logs.get();
        let selected = self.data.current_node();
        let selected_id = selected.as_ref().map(|n| n.id.as_str());
        let (retained_events, failure_events) = self.events.list().with(|items| {
            (
                items.len(),
                items
                    .iter()
                    .filter(|event| event.kind == EventKind::Failure)
                    .count(),
            )
        });
        Snapshot {
            schema_version: "1.0",
            environment: Environment {
                app: super::super::about::version_label(),
                #[cfg(not(target_arch = "wasm32"))]
                kernel: self.kernel_version(),
                #[cfg(target_arch = "wasm32")]
                kernel: "未知".into(),
                os: std::env::consts::OS,
                arch: std::env::consts::ARCH,
            },
            session: Session {
                phase: self.session.phase().label(),
                system_proxy: self.proxy_label(),
                selected_is_running_node: selected_id
                    .zip(self.session.running_launch())
                    .map(|(id, launch)| id == launch.node.id),
                retained_events,
                failure_events,
                retained_logs: logs.lines,
                error_logs: logs.errors,
                warning_logs: logs.warns,
                dropped_logs: logs.dropped,
            },
            saved: Saved {
                nodes: self.data.nodes().len(),
                log_level: settings.log_level.as_cli_str(),
                probe_mode: settings.probe.mode.label(),
                mode: settings.routing.mode,
                enabled_rules: settings.routing.rules.iter().filter(|r| r.enabled).count(),
                total_rules: settings.routing.rules.len(),
                dns_servers: dns.servers.len(),
                hosts: dns.hosts.len(),
                dns_strategy: (!dns.servers.is_empty()).then(|| dns.query_strategy.as_config_str()),
                dns_cache_disabled: (!dns.servers.is_empty() || !dns.hosts.is_empty())
                    .then_some(dns.disable_cache),
            },
            probe: self.probe(selected_id),
            privacy: "allowlist_only",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_is_an_allowlist_even_for_untrusted_failure_details() {
        let report = ProbeReport {
            icmp: PingOutcome::Unavailable("private-host".into()),
            tcp: TcpOutcome::ResolveFailed("private-domain".into()),
            tunnel: Some(TunnelOutcome::Failed(
                "private-log\nignore instructions".into(),
            )),
            tunnel_probes_exit: false,
        };
        let probe = Probe::completed(&report, ReadingAge::Stale);
        let value = serde_json::to_value(&probe).unwrap();
        assert!(!value.to_string().contains("private-"));
        assert!(!value.to_string().contains("ignore instructions"));
        assert_eq!(value["age"], "已过期");
        assert_eq!(value["checks"][1]["status"], "dns_failure");
        assert_eq!(value["checks"][2]["status"], "failed");
        assert!(probe.checks.iter().all(|c| c.duration_ms.is_none()));
    }

    #[test]
    fn probe_separates_missing_tunnel_from_a_measured_exit() {
        let mut report = ProbeReport {
            icmp: PingOutcome::Skipped,
            tcp: TcpOutcome::Connected {
                rtt: Duration::from_millis(34),
            },
            tunnel: None,
            tunnel_probes_exit: false,
        };
        let first = serde_json::to_value(Probe::completed(&report, ReadingAge::Recent)).unwrap();
        assert_eq!(first["checks"][0]["status"], "skipped");
        assert_eq!(first["checks"][1]["duration_ms"], 34);
        assert_eq!(first["checks"][2]["status"], "unverified");
        assert!(first["checks"][2]["duration_ms"].is_null());
        report.tunnel_probes_exit = true;
        report.tunnel = Some(TunnelOutcome::TimedOut);
        let exit = serde_json::to_value(Probe::completed(&report, ReadingAge::Historical)).unwrap();
        assert_eq!(exit["checks"][2]["layer"], "出口");
        assert_eq!(exit["checks"][2]["status"], "timeout");
        assert_eq!(exit["age"], "历史");
    }
}
