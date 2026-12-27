use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::probe::{Socks5ProbeOutcome, probe_socks5};

pub const LAYER_TIMEOUT: Duration = Duration::from_secs(3);
pub const TOTAL_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RESOLVERS: usize = 4;
const RESOLVER_POLL: Duration = Duration::from_millis(10);
const PING_PROCESS_TIMEOUT: Duration = Duration::from_secs(4);
#[cfg(any(unix, windows))]
const PING_COUNT: &str = "3";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProbePlan {
    pub run_icmp: bool,
    pub tunnel_probes_exit: bool,
}

impl ProbePlan {
    pub fn tunnel_target(self, host: &str, port: u16) -> (&str, u16) {
        if self.tunnel_probes_exit {
            (EXIT_PROBE_HOST, EXIT_PROBE_PORT)
        } else {
            (host, port)
        }
    }
    pub const FULL: Self = Self {
        run_icmp: true,
        tunnel_probes_exit: false,
    };
    pub const QUICK: Self = Self {
        run_icmp: false,
        tunnel_probes_exit: false,
    };
    pub const TUNNEL_EXIT: Self = Self {
        run_icmp: false,
        tunnel_probes_exit: true,
    };
}

pub const EXIT_PROBE_HOST: &str = "www.gstatic.com";
pub const EXIT_PROBE_PORT: u16 = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PingOutcome {
    Reachable { avg: Option<Duration> },
    NoResponse,
    Unavailable(String),
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TcpOutcome {
    Connected { rtt: Duration },
    ResolveFailed(String),
    Refused,
    TimedOut,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelOutcome {
    Unverified,
    Connected { rtt: Duration },
    Rejected { reply: u8 },
    TimedOut,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsFamily {
    Resolved(Vec<IpAddr>),
    NoRecord,
    Skipped,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsOutcome {
    pub duration: Duration,
    pub ipv4: DnsFamily,
    pub ipv6: DnsFamily,
    pub failure: Option<String>,
}

impl DnsOutcome {
    pub fn failed(&self) -> bool {
        self.failure.is_some()
            || matches!(self.ipv4, DnsFamily::Failed(_))
            || matches!(self.ipv6, DnsFamily::Failed(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeReport {
    pub icmp: PingOutcome,
    pub tcp: TcpOutcome,
    pub tunnel: Option<TunnelOutcome>,
    pub tunnel_probes_exit: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Full,
    IcmpBlocked,
    PortClosed,
    TunnelMismatch,
    AddressUnreachable,
    TunnelNotApplicable,
    RouteUnverified,
    LayersAvailable,
    ExitUnreachable,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::RouteUnverified => "无法确认请求经目标节点转发，已跳过隧道检测",
            Self::Full => "全链路可用",
            Self::IcmpBlocked => "TCP 与隧道可用，ICMP 未确认",
            Self::PortClosed => "主机可达，但 TCP 连接未成功",
            Self::TunnelMismatch => "TCP 连接成功，隧道检测失败。请检查本地代理、网络和节点配置",
            Self::AddressUnreachable => "地址不可达：域名解析失败、服务器停机或网络不通",
            Self::TunnelNotApplicable => "内核未运行，先连接内核再检测隧道层",
            Self::LayersAvailable => "TCP 与隧道可用（该档位未检测 ICMP）",
            Self::ExitUnreachable => {
                "端口可达，但经隧道访问公共端点失败：检查节点配置、网络或出口侧"
            }
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::RouteUnverified => "目标隧道未验证",
            Self::Full => "全链路可用",
            Self::IcmpBlocked => "ICMP 未确认",
            Self::PortClosed => "端口不可达",
            Self::TunnelMismatch => "隧道检测失败",
            Self::AddressUnreachable => "地址不可达",
            Self::TunnelNotApplicable => "隧道未检测",
            Self::LayersAvailable => "链路可用 · 未检测 ICMP",
            Self::ExitUnreachable => "隧道出口不可达",
        }
    }
}

impl ProbeReport {
    pub fn verdict(&self) -> Verdict {
        if self.tunnel.is_none() {
            return Verdict::TunnelNotApplicable;
        }
        let icmp_ok = matches!(self.icmp, PingOutcome::Reachable { .. });
        let icmp_skipped = self.icmp == PingOutcome::Skipped;
        let tcp_ok = matches!(self.tcp, TcpOutcome::Connected { .. });
        if !tcp_ok {
            return match self.tcp {
                TcpOutcome::Refused => Verdict::PortClosed,
                TcpOutcome::ResolveFailed(_) => Verdict::AddressUnreachable,
                _ if icmp_ok => Verdict::PortClosed,
                _ => Verdict::AddressUnreachable,
            };
        }
        match self.tunnel {
            Some(TunnelOutcome::Unverified) => Verdict::RouteUnverified,
            Some(TunnelOutcome::Connected { .. }) => {
                if icmp_ok {
                    Verdict::Full
                } else if icmp_skipped {
                    Verdict::LayersAvailable
                } else {
                    Verdict::IcmpBlocked
                }
            }
            Some(_) => {
                if self.tunnel_probes_exit {
                    Verdict::ExitUnreachable
                } else {
                    Verdict::TunnelMismatch
                }
            }
            None => Verdict::TunnelNotApplicable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerEvent {
    Dns(DnsOutcome),
    Icmp(PingOutcome),
    Tcp(TcpOutcome),
    Tunnel(TunnelOutcome),
    Progress { completed: usize, total: usize },
    Round(ProbeReport),
    Done(ProbeReport),
}

pub fn probe_streaming(
    host: &str,
    port: u16,
    socks_port: Option<u16>,
    plan: ProbePlan,
    events: Sender<LayerEvent>,
) -> ProbeReport {
    probe_streaming_cancellable(
        host,
        port,
        socks_port,
        plan,
        events,
        Arc::new(AtomicBool::new(false)),
    )
}

pub fn probe_streaming_cancellable(
    host: &str,
    port: u16,
    socks_port: Option<u16>,
    plan: ProbePlan,
    events: Sender<LayerEvent>,
    cancel: Arc<AtomicBool>,
) -> ProbeReport {
    use std::sync::mpsc::{RecvTimeoutError, channel};

    enum Layer {
        Dns(DnsOutcome),
        Icmp(PingOutcome),
        Tcp(TcpOutcome),
        Tunnel(TunnelOutcome),
    }

    let (tunnel_host, tunnel_port) = plan.tunnel_target(host, port);
    let run_icmp = plan.run_icmp;

    let (sender, receiver) = channel::<Layer>();
    let mut pending = 0usize;
    if run_icmp {
        pending += 1;
        let sender = sender.clone();
        let host = host.to_owned();
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            if cancelled(&cancel) {
                let _ = sender.send(Layer::Icmp(PingOutcome::NoResponse));
                return;
            }
            let outcome = ping_cancellable(&host, PING_PROCESS_TIMEOUT, cancel.clone());
            if cancelled(&cancel) {
                let _ = sender.send(Layer::Icmp(PingOutcome::NoResponse));
                return;
            }
            let _ = sender.send(Layer::Icmp(outcome));
        });
    }
    {
        pending += 1;
        let sender = sender.clone();
        let host = host.to_owned();
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            if cancelled(&cancel) {
                let _ = sender.send(Layer::Tcp(TcpOutcome::TimedOut));
                return;
            }
            let (dns, outcome) =
                probe_tcp_with_dns(&host, port, LAYER_TIMEOUT, Some(cancel.as_ref()));
            if cancelled(&cancel) {
                let _ = sender.send(Layer::Tcp(TcpOutcome::TimedOut));
                return;
            }
            let _ = sender.send(Layer::Dns(dns));
            let _ = sender.send(Layer::Tcp(outcome));
        });
    }
    if let Some(socks_port) = socks_port {
        pending += 1;
        let sender = sender.clone();
        let tunnel_host = tunnel_host.to_owned();
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            if cancelled(&cancel) {
                let _ = sender.send(Layer::Tunnel(TunnelOutcome::TimedOut));
                return;
            }
            let outcome = tunnel(socks_port, &tunnel_host, tunnel_port, LAYER_TIMEOUT);
            if cancelled(&cancel) {
                let _ = sender.send(Layer::Tunnel(TunnelOutcome::TimedOut));
                return;
            }
            let _ = sender.send(Layer::Tunnel(outcome));
        });
    }
    drop(sender);

    let mut report = ProbeReport {
        tunnel_probes_exit: plan.tunnel_probes_exit,
        icmp: if run_icmp {
            PingOutcome::Unavailable("检测线程未返回结果".to_owned())
        } else {
            PingOutcome::Skipped
        },
        tcp: TcpOutcome::TimedOut,
        tunnel: socks_port.map(|_| TunnelOutcome::TimedOut),
    };
    let deadline = Instant::now() + TOTAL_TIMEOUT;
    while pending > 0 {
        if cancelled(&cancel) {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match receiver.recv_timeout(remaining.min(Duration::from_millis(50))) {
            Ok(_) if cancelled(&cancel) => break,
            Ok(Layer::Dns(outcome)) => {
                let _ = events.send(LayerEvent::Dns(outcome));
                continue;
            }
            Ok(Layer::Icmp(outcome)) => {
                report.icmp = outcome;
                let _ = events.send(LayerEvent::Icmp(report.icmp.clone()));
            }
            Ok(Layer::Tcp(outcome)) => {
                report.tcp = outcome;
                let _ = events.send(LayerEvent::Tcp(report.tcp.clone()));
            }
            Ok(Layer::Tunnel(outcome)) => {
                report.tunnel = Some(outcome);
                let _ = events.send(LayerEvent::Tunnel(
                    report.tunnel.clone().expect("刚赋值的隧道层结果必有值"),
                ));
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
        pending -= 1;
    }
    if !cancelled(&cancel) {
        let _ = events.send(LayerEvent::Done(report.clone()));
    }
    report
}

fn cancelled(flag: &AtomicBool) -> bool {
    flag.load(Ordering::Relaxed)
}

pub fn ping(host: &str, timeout: Duration) -> PingOutcome {
    ping_with_cancel(host, timeout, None)
}

fn ping_cancellable(host: &str, timeout: Duration, cancel: Arc<AtomicBool>) -> PingOutcome {
    ping_with_cancel(host, timeout, Some(cancel))
}

fn ping_with_cancel(host: &str, timeout: Duration, cancel: Option<Arc<AtomicBool>>) -> PingOutcome {
    let started = Instant::now();
    if !is_probable_host(host) {
        return PingOutcome::Unavailable("目标地址不合法：应为 IP 或域名".to_owned());
    }
    let command = ping_command(host);
    let captured = match crate::capture::run_cancellable(command, timeout, cancel.as_deref()) {
        Ok(captured) => captured,
        Err(error) => {
            return PingOutcome::Unavailable(crate::text::io_reason(&error));
        }
    };
    if cancel.as_deref().is_some_and(cancelled) {
        return PingOutcome::NoResponse;
    }
    let text = captured.merged();
    let received = parse_received(&text);
    if captured.timed_out || received == Some(0) || text.contains("100% packet loss") {
        return PingOutcome::NoResponse;
    }
    let elapsed = started.elapsed();
    if let Some(avg) = parse_avg(&text) {
        return PingOutcome::Reachable {
            avg: Some(avg.min(elapsed)),
        };
    }
    if captured.success() || received.unwrap_or(0) > 0 {
        PingOutcome::Reachable { avg: None }
    } else {
        PingOutcome::NoResponse
    }
}

fn is_probable_host(host: &str) -> bool {
    if host.is_empty() || host.chars().any(char::is_whitespace) || host.starts_with('-') {
        return false;
    }
    let bare = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    if bare.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    host.len() <= 253
        && !host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || label.starts_with('-')
                || label.ends_with('-')
        })
}

#[cfg(not(any(unix, windows)))]
fn ping_command(_: &str) -> std::process::Command {
    std::process::Command::new("ping")
}

#[cfg(any(unix, windows))]
fn ping_command(host: &str) -> std::process::Command {
    let mut command = std::process::Command::new("ping");
    #[cfg(windows)]
    let args = ["-n", PING_COUNT, "-w", "1000", host];
    #[cfg(target_os = "macos")]
    let args = ["-c", PING_COUNT, "-W", "1000", host];
    #[cfg(all(unix, not(target_os = "macos")))]
    let args = ["-c", PING_COUNT, "-W", "1", host];
    command.args(args);
    command
}

fn parse_received(text: &str) -> Option<u32> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        for marker in ["received", "已接收"] {
            let Some(pos) = lower.find(marker) else {
                continue;
            };
            let after = &lower[pos + marker.len()..];
            if let Some((_, value)) = after.split_once('=')
                && let Some(value) = leading_u32(value)
            {
                return Some(value);
            }
            if let Some(value) = lower[..pos]
                .split_whitespace()
                .rev()
                .find_map(|token| token.parse().ok())
            {
                return Some(value);
            }
        }
    }
    None
}

fn leading_u32(text: &str) -> Option<u32> {
    let digits: String = text
        .trim()
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

fn parse_avg(text: &str) -> Option<Duration> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let marked = lower.contains("rtt")
            || lower.contains("round-trip")
            || lower.contains("average")
            || line.contains("平均");
        if !marked {
            continue;
        }
        let Some(tail) = line
            .split_once('=')
            .or_else(|| line.split_once('＝'))
            .map(|(_, tail)| tail)
        else {
            continue;
        };
        let numbers = numbers_in(tail);
        let candidate = if tail.contains('/') {
            numbers.get(1).copied()
        } else {
            numbers.last().copied()
        };
        let Some(value) = candidate else {
            continue;
        };
        return Some(Duration::from_secs_f64(value / 1000.0));
    }
    None
}

fn numbers_in(text: &str) -> Vec<f64> {
    let mut numbers = Vec::new();
    let mut token = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            token.push(ch);
        } else if !token.is_empty() {
            if let Ok(value) = token.parse() {
                numbers.push(value);
            }
            token.clear();
        }
    }
    if !token.is_empty()
        && let Ok(value) = token.parse()
    {
        numbers.push(value);
    }
    numbers
}

pub fn resolve_dns(host: &str) -> DnsOutcome {
    resolve_endpoints(host, 0, LAYER_TIMEOUT, None).0
}

fn resolve_endpoints(
    host: &str,
    port: u16,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> (DnsOutcome, Vec<SocketAddr>) {
    let started = Instant::now();
    let bare = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = bare.parse::<IpAddr>() {
        let (ipv4, ipv6) = match ip {
            IpAddr::V4(_) => (DnsFamily::Resolved(vec![ip]), DnsFamily::Skipped),
            IpAddr::V6(_) => (DnsFamily::Skipped, DnsFamily::Resolved(vec![ip])),
        };
        return (
            DnsOutcome {
                duration: started.elapsed(),
                ipv4,
                ipv6,
                failure: None,
            },
            vec![SocketAddr::new(ip, port)],
        );
    }
    static ACTIVE: OnceLock<Arc<AtomicUsize>> = OnceLock::new();
    let host = host.to_owned();
    let result = bounded_resolve(
        ACTIVE.get_or_init(|| Arc::new(AtomicUsize::new(0))).clone(),
        MAX_RESOLVERS,
        timeout.saturating_sub(started.elapsed()),
        cancel,
        move || {
            (host.as_str(), port)
                .to_socket_addrs()
                .map(|addrs| addrs.collect())
        },
    );
    match result {
        Ok(addrs) => {
            let duration = started.elapsed();
            let endpoints = addrs;
            let dns = dns_from_addresses(endpoints.iter().map(SocketAddr::ip), duration);
            (dns, endpoints)
        }
        Err(error) => {
            let duration = started.elapsed();
            let detail = crate::text::io_reason(&error);
            (
                DnsOutcome {
                    duration,
                    ipv4: DnsFamily::Failed(detail.clone()),
                    ipv6: DnsFamily::Failed(detail),
                    failure: Some(
                        match error.kind() {
                            ErrorKind::TimedOut => "域名解析超时",
                            ErrorKind::Interrupted => "检测已取消",
                            _ => "本地解析器查不到这个域名",
                        }
                        .to_owned(),
                    ),
                },
                Vec::new(),
            )
        }
    }
}

struct ResolverPermit(Arc<AtomicUsize>);

impl Drop for ResolverPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

fn bounded_resolve<F>(
    active: Arc<AtomicUsize>,
    limit: usize,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
    resolver: F,
) -> std::io::Result<Vec<SocketAddr>>
where
    F: FnOnce() -> std::io::Result<Vec<SocketAddr>> + Send + 'static,
{
    let started = Instant::now();
    let check = || {
        if cancel.is_some_and(cancelled) {
            Err(std::io::Error::from(ErrorKind::Interrupted))
        } else if started.elapsed() >= timeout {
            Err(std::io::Error::from(ErrorKind::TimedOut))
        } else {
            Ok(())
        }
    };
    loop {
        check()?;
        let count = active.load(Ordering::Relaxed);
        if count < limit
            && active
                .compare_exchange_weak(count, count + 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        {
            break;
        }
        std::thread::sleep(RESOLVER_POLL.min(timeout.saturating_sub(started.elapsed())));
    }
    let permit = ResolverPermit(active);
    check()?;
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new().spawn(move || {
        let _permit = permit;
        let _ = sender.send(resolver());
    })?;
    loop {
        check()?;
        match receiver.recv_timeout(RESOLVER_POLL.min(timeout.saturating_sub(started.elapsed()))) {
            Ok(result) => return result,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err(std::io::Error::other("解析线程异常退出"));
            }
        }
    }
}

fn dns_from_addresses(ips: impl Iterator<Item = IpAddr>, duration: Duration) -> DnsOutcome {
    let mut ipv4 = Vec::new();
    let mut ipv6 = Vec::new();
    for ip in ips {
        match ip {
            IpAddr::V4(_) => {
                if !ipv4.contains(&ip) {
                    ipv4.push(ip);
                }
            }
            IpAddr::V6(_) => {
                if !ipv6.contains(&ip) {
                    ipv6.push(ip);
                }
            }
        }
    }
    if ipv4.is_empty() && ipv6.is_empty() {
        return DnsOutcome {
            duration,
            ipv4: DnsFamily::NoRecord,
            ipv6: DnsFamily::NoRecord,
            failure: Some("域名没有可用地址".to_owned()),
        };
    }
    DnsOutcome {
        duration,
        ipv4: if ipv4.is_empty() {
            DnsFamily::NoRecord
        } else {
            DnsFamily::Resolved(ipv4)
        },
        ipv6: if ipv6.is_empty() {
            DnsFamily::NoRecord
        } else {
            DnsFamily::Resolved(ipv6)
        },
        failure: None,
    }
}

pub fn connect_tcp(host: &str, port: u16, timeout: Duration) -> TcpOutcome {
    probe_tcp_with_dns(host, port, timeout, None).1
}

pub fn connect_tcp_with_dns(host: &str, port: u16, timeout: Duration) -> (DnsOutcome, TcpOutcome) {
    probe_tcp_with_dns(host, port, timeout, None)
}

fn probe_tcp_with_dns(
    host: &str,
    port: u16,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> (DnsOutcome, TcpOutcome) {
    let started = Instant::now();
    let (dns, endpoints) = resolve_endpoints(host, port, timeout, cancel);
    if cancel.is_some_and(cancelled) {
        return (dns, TcpOutcome::Failed("检测已取消".to_owned()));
    }
    if endpoints.is_empty() {
        let reason = dns
            .failure
            .clone()
            .unwrap_or_else(|| "域名没有可用地址".to_owned());
        return (dns, TcpOutcome::ResolveFailed(reason));
    }
    let mut last = TcpOutcome::TimedOut;
    let mut endpoints = endpoints.into_iter();
    while let Some(addr) = endpoints.next() {
        if cancel.is_some_and(cancelled) {
            return (dns, TcpOutcome::Failed("检测已取消".to_owned()));
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            break;
        }
        let budget = if endpoints.len() > 0 {
            remaining / 2
        } else {
            remaining
        };
        let connect_started = Instant::now();
        match TcpStream::connect_timeout(&addr, budget.max(Duration::from_nanos(1))) {
            Ok(_) => {
                return (
                    dns,
                    TcpOutcome::Connected {
                        rtt: connect_started.elapsed(),
                    },
                );
            }
            Err(error) => {
                last = classify_tcp_error(error);
            }
        }
    }
    (dns, last)
}

fn classify_tcp_error(error: std::io::Error) -> TcpOutcome {
    match error.kind() {
        ErrorKind::ConnectionRefused => TcpOutcome::Refused,
        ErrorKind::TimedOut | ErrorKind::WouldBlock => TcpOutcome::TimedOut,
        _ => TcpOutcome::Failed(crate::text::io_reason(&error)),
    }
}

pub fn tunnel(socks_port: u16, host: &str, port: u16, timeout: Duration) -> TunnelOutcome {
    let proxy = format!("127.0.0.1:{socks_port}");
    match probe_socks5(&proxy, host, port, timeout) {
        Socks5ProbeOutcome::Connected { roundtrip } => TunnelOutcome::Connected { rtt: roundtrip },
        Socks5ProbeOutcome::HandshakeOkConnectFailed { reply, .. } => {
            TunnelOutcome::Rejected { reply }
        }
        Socks5ProbeOutcome::HandshakeOk { .. } => {
            TunnelOutcome::Failed("CONNECT 未发出".to_owned())
        }
        Socks5ProbeOutcome::HandshakeRejected { .. } => {
            TunnelOutcome::Failed("本地入站拒绝了无认证连接方式".to_owned())
        }
        Socks5ProbeOutcome::BadResponse(why) => TunnelOutcome::Failed(why.to_owned()),
        Socks5ProbeOutcome::Io(error) => match error.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => TunnelOutcome::TimedOut,
            ErrorKind::ConnectionRefused => TunnelOutcome::Failed("连接被拒绝".to_owned()),
            _ => TunnelOutcome::Failed("网络错误，未能建立隧道".to_owned()),
        },
    }
}

pub fn reply_detail(reply: u8) -> &'static str {
    match reply {
        0x01 => "一般故障",
        0x02 => "规则不允许连接",
        0x03 => "网络不可达",
        0x04 => "主机不可达",
        0x05 => "连接被拒绝",
        0x06 => "TTL 过期",
        0x07 => "命令不支持",
        0x08 => "地址类型不支持",
        _ => "未知回执",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    const LINUX: &str = "\
PING example.com (93.184.216.34) 56(84) bytes of data.
64 bytes from 93.184.216.34: icmp_seq=1 ttl=56 time=10.123 ms
64 bytes from 93.184.216.34: icmp_seq=2 ttl=56 time=11.456 ms
64 bytes from 93.184.216.34: icmp_seq=3 ttl=56 time=12.789 ms

--- example.com ping statistics ---
3 packets transmitted, 3 received, 0% packet loss, time 2003ms
rtt min/avg/max/mdev = 10.123/11.456/12.789/1.333 ms
";

    const MACOS: &str = "\
PING example.com (93.184.216.34): 56 data bytes
64 bytes from 93.184.216.34: icmp_seq=0 ttl=56 time=10.123 ms
64 bytes from 93.184.216.34: icmp_seq=1 ttl=56 time=11.456 ms

--- example.com ping statistics ---
3 packets transmitted, 3 packets received, 0.0% packet loss
round-trip min/avg/max/stddev = 10.123/11.456/12.789/1.333 ms
";

    const WINDOWS_EN: &str = "\
Pinging example.com [93.184.216.34] with 32 bytes of data:
Reply from 93.184.216.34: bytes=32 time=10ms TTL=56
Reply from 93.184.216.34: bytes=32 time=11ms TTL=56

Ping statistics for 93.184.216.34:
    Packets: Sent = 3, Received = 3, Lost = 0 (0% loss),
Approximate round trip times in milli-seconds:
    Minimum = 10ms, Maximum = 12ms, Average = 11ms
";

    const WINDOWS_ZH: &str = "\
正在 Ping example.com [93.184.216.34] 具有 32 字节的数据:
来自 93.184.216.34 的回复: 字节=32 时间=10ms TTL=56
来自 93.184.216.34 的回复: 字节=32 时间=11ms TTL=56

93.184.216.34 的 Ping 统计信息:
    数据包: 已发送 = 3，已接收 = 3，丢失 = 0 (0% 丢失)，
往返行程的估计时间(以毫秒为单位):
    最短 = 10ms，最长 = 12ms，平均 = 11ms
";

    fn avg_ms(text: &str) -> u128 {
        parse_avg(text).expect("应解析出平均延迟").as_millis()
    }

    #[test]
    fn ping_average_is_parsed_for_all_platform_fixtures() {
        assert_eq!(avg_ms(LINUX), 11);
        assert_eq!(avg_ms(MACOS), 11);
        assert_eq!(avg_ms(WINDOWS_EN), 11);
        assert_eq!(avg_ms(WINDOWS_ZH), 11);
    }

    #[test]
    fn keyword_line_without_equals_does_not_abort_avg_parsing() {
        let text = "\
PING example.com (93.184.216.34) 56(84) bytes of data.
Round-trip statistics:
rtt min/avg/max/mdev = 10.0/12.3/14.0/1.0 ms
";
        assert_eq!(parse_avg(text).map(|d| d.as_millis()), Some(12));
        let blank_tail = "Average = ms\n平均 = 11ms\n";
        assert_eq!(parse_avg(blank_tail).map(|d| d.as_millis()), Some(11));
    }

    #[test]
    fn host_shape_validation_accepts_literals_and_hostnames_only() {
        for host in [
            "127.0.0.1",
            "::1",
            "2001:db8::1",
            "[2001:db8::1]",
            "example.com",
            "a-b.example.co",
            "WWW.Example.COM",
        ] {
            assert!(is_probable_host(host), "{host} 应判定为合法主机");
        }
        for host in [
            "",
            "-c999999",
            "-6",
            "exa mple.com",
            "exa\tmple.com",
            "-example.com",
            "example-.com",
            "example.com.",
            "exam_ple.com",
            "[example.com]",
        ] {
            assert!(!is_probable_host(host), "{host} 应判定为非法主机");
        }
        assert!(!is_probable_host(&format!("{}.com", "a".repeat(64))));
        assert!(is_probable_host(&format!("{}.com", "a".repeat(63))));
        let long_total = "a.".repeat(126) + "ab";
        assert_eq!(long_total.len(), 254);
        assert!(!is_probable_host(&long_total));
    }

    #[test]
    fn ping_refuses_to_execute_a_host_shaped_like_flags() {
        let outcome = ping("-c999999", Duration::from_secs(1));
        assert!(
            matches!(outcome, PingOutcome::Unavailable(_)),
            "形状不合法的地址应拒执行并如实报不可用：{outcome:?}"
        );
    }

    #[test]
    fn received_count_handles_unix_and_windows_shapes() {
        assert_eq!(parse_received(LINUX), Some(3));
        assert_eq!(parse_received(MACOS), Some(3));
        assert_eq!(parse_received(WINDOWS_EN), Some(3));
        assert_eq!(parse_received(WINDOWS_ZH), Some(3));
    }

    #[test]
    fn tcp_connects_to_a_local_listener_then_reports_not_connected() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        assert!(matches!(
            connect_tcp("127.0.0.1", port, Duration::from_secs(1)),
            TcpOutcome::Connected { .. }
        ));
        drop(listener);
        let outcome = connect_tcp("127.0.0.1", port, Duration::from_secs(1));
        assert!(
            matches!(outcome, TcpOutcome::Refused | TcpOutcome::TimedOut),
            "关闭端口应报告拒绝或超时，实际 {outcome:?}"
        );
    }

    #[test]
    fn tcp_error_classification_is_deterministic() {
        assert_eq!(
            classify_tcp_error(std::io::Error::from(ErrorKind::ConnectionRefused)),
            TcpOutcome::Refused
        );
        assert_eq!(
            classify_tcp_error(std::io::Error::from(ErrorKind::TimedOut)),
            TcpOutcome::TimedOut
        );
        assert_eq!(
            classify_tcp_error(std::io::Error::from(ErrorKind::WouldBlock)),
            TcpOutcome::TimedOut
        );
        assert!(matches!(
            classify_tcp_error(std::io::Error::from(ErrorKind::ConnectionAborted)),
            TcpOutcome::Failed(_)
        ));
    }

    #[test]
    fn resolution_failure_is_not_reported_as_timeout() {
        assert!(matches!(
            connect_tcp("no-such-host.invalid", 443, Duration::from_secs(1)),
            TcpOutcome::ResolveFailed(_)
        ));
    }

    #[test]
    fn verdict_follows_the_combination_table() {
        let reachable = PingOutcome::Reachable {
            avg: Some(Duration::from_millis(10)),
        };
        let connected = TcpOutcome::Connected {
            rtt: Duration::from_millis(20),
        };
        let tunnel_ok = Some(TunnelOutcome::Connected {
            rtt: Duration::from_millis(200),
        });
        let report = |icmp, tcp, tunnel: Option<TunnelOutcome>| ProbeReport {
            tunnel_probes_exit: false,
            icmp,
            tcp,
            tunnel,
        };
        assert_eq!(
            report(reachable.clone(), connected.clone(), tunnel_ok.clone()).verdict(),
            Verdict::Full
        );
        assert_eq!(
            report(PingOutcome::NoResponse, connected.clone(), tunnel_ok).verdict(),
            Verdict::IcmpBlocked
        );
        assert_eq!(
            report(reachable.clone(), connected.clone(), None).verdict(),
            Verdict::TunnelNotApplicable
        );
        assert_eq!(
            report(
                reachable.clone(),
                connected.clone(),
                Some(TunnelOutcome::TimedOut)
            )
            .verdict(),
            Verdict::TunnelMismatch
        );
        assert_eq!(
            report(
                reachable,
                TcpOutcome::Refused,
                Some(TunnelOutcome::Rejected { reply: 0x05 })
            )
            .verdict(),
            Verdict::PortClosed
        );
        assert_eq!(
            report(
                PingOutcome::NoResponse,
                TcpOutcome::TimedOut,
                Some(TunnelOutcome::TimedOut)
            )
            .verdict(),
            Verdict::AddressUnreachable
        );
        assert_eq!(
            report(
                PingOutcome::Unavailable("缺少 ping".to_owned()),
                TcpOutcome::Refused,
                Some(TunnelOutcome::Rejected { reply: 0x05 })
            )
            .verdict(),
            Verdict::PortClosed
        );
    }

    #[test]
    fn skipped_icmp_narrows_the_verdict_instead_of_blaming_icmp() {
        let connected = TcpOutcome::Connected {
            rtt: Duration::from_millis(20),
        };
        let tunnel_ok = Some(TunnelOutcome::Connected {
            rtt: Duration::from_millis(200),
        });
        let report = |exit: bool, icmp_skipped, tcp, tunnel: Option<TunnelOutcome>| ProbeReport {
            tunnel_probes_exit: exit,
            icmp: if icmp_skipped {
                PingOutcome::Skipped
            } else {
                PingOutcome::NoResponse
            },
            tcp,
            tunnel,
        };
        let quick = report(false, true, connected.clone(), tunnel_ok.clone());
        assert_eq!(quick.verdict(), Verdict::LayersAvailable);
        let exit = report(true, true, connected.clone(), tunnel_ok);
        assert_eq!(exit.verdict(), Verdict::LayersAvailable);
        let exit_fail = report(true, true, connected, Some(TunnelOutcome::TimedOut));
        assert_eq!(exit_fail.verdict(), Verdict::ExitUnreachable);
    }

    #[test]
    fn streaming_reports_each_layer_then_the_done_summary() {
        use std::sync::mpsc::channel;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let (events, receiver) = channel();
        let report = probe_streaming("127.0.0.1", port, None, ProbePlan::QUICK, events);
        assert_eq!(report.icmp, PingOutcome::Skipped);
        assert!(report.tunnel.is_none());
        let mut seen_done = false;
        let mut saw_tcp_landing = false;
        for event in receiver.try_iter() {
            match event {
                LayerEvent::Tcp(outcome) => {
                    saw_tcp_landing = true;
                    assert!(
                        matches!(outcome, TcpOutcome::Connected { .. } | TcpOutcome::Refused),
                        "本地监听口应可建连或随关闭回落：{outcome:?}"
                    );
                }
                LayerEvent::Done(done) => {
                    seen_done = true;
                    assert_eq!(done, report, "Done 汇总与返回值一致");
                }
                LayerEvent::Dns(_) => {}
                LayerEvent::Icmp(_)
                | LayerEvent::Tunnel(_)
                | LayerEvent::Progress { .. }
                | LayerEvent::Round(_) => {
                    panic!("快速档不应有 ICMP/隧道/轮次事件")
                }
            }
        }
        assert!(saw_tcp_landing, "TCP 层应先于 Done 落地");
        assert!(seen_done, "事件流必须以 Done 收尾");
    }

    #[test]
    fn dns_separates_ipv4_and_ipv6_and_keeps_absent_families_explicit() {
        let v4: IpAddr = "192.0.2.1".parse().expect("ipv4");
        let v6: IpAddr = "2001:db8::1".parse().expect("ipv6");
        let dual = dns_from_addresses([v4, v6, v4].into_iter(), Duration::from_millis(12));
        assert_eq!(dual.ipv4, DnsFamily::Resolved(vec![v4]));
        assert_eq!(dual.ipv6, DnsFamily::Resolved(vec![v6]));
        assert_eq!(dual.duration, Duration::from_millis(12));
        assert!(!dual.failed());
        let only_v4 = dns_from_addresses([v4].into_iter(), Duration::from_millis(3));
        assert_eq!(only_v4.ipv6, DnsFamily::NoRecord);
        let empty = dns_from_addresses(std::iter::empty(), Duration::from_millis(4));
        assert_eq!(empty.ipv4, DnsFamily::NoRecord);
        assert_eq!(empty.ipv6, DnsFamily::NoRecord);
        assert_eq!(empty.failure.as_deref(), Some("域名没有可用地址"));
    }

    #[test]
    fn bounded_resolution_limits_stalled_workers_and_releases_capacity() {
        use std::sync::mpsc::channel;

        let active = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let result = bounded_resolve(
            active.clone(),
            1,
            Duration::from_millis(50),
            None,
            move || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(Vec::new())
            },
        );
        entered_rx.recv().unwrap();
        assert_eq!(result.unwrap_err().kind(), ErrorKind::TimedOut);
        assert_eq!(active.load(Ordering::Acquire), 1);
        for _ in 0..3 {
            let result =
                bounded_resolve(active.clone(), 1, Duration::from_millis(20), None, || {
                    panic!("饱和时不得启动解析线程")
                });
            assert_eq!(result.unwrap_err().kind(), ErrorKind::TimedOut);
            assert_eq!(active.load(Ordering::Acquire), 1);
        }
        release_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        while active.load(Ordering::Acquire) != 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(active.load(Ordering::Acquire), 0);
        let expected = vec!["[::1]:80".parse().unwrap(), "127.0.0.1:80".parse().unwrap()];
        let addresses = expected.clone();
        assert_eq!(
            bounded_resolve(active, 1, Duration::from_secs(1), None, move || Ok(
                addresses
            ))
            .unwrap(),
            expected
        );
    }

    #[test]
    fn bounded_resolution_stops_waiting_on_cancellation() {
        use std::sync::mpsc::channel;

        let active = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let worker_active = active.clone();
        let worker_cancel = cancel.clone();
        let waiter = std::thread::spawn(move || {
            bounded_resolve(
                worker_active,
                1,
                Duration::from_secs(5),
                Some(&worker_cancel),
                move || {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(Vec::new())
                },
            )
        });
        entered_rx.recv().unwrap();
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            waiter.join().unwrap().unwrap_err().kind(),
            ErrorKind::Interrupted
        );
        assert_eq!(active.load(Ordering::Acquire), 1);
        release_tx.send(()).unwrap();
    }

    #[test]
    fn dns_literal_skips_resolver_and_reports_matching_family() {
        let v4 = resolve_dns("127.0.0.1");
        let parsed = "127.0.0.1".parse::<IpAddr>().expect("ip");
        assert_eq!(v4.ipv4, DnsFamily::Resolved(vec![parsed]));
        assert_eq!(v4.ipv6, DnsFamily::Skipped);
        assert!(!v4.failed());
        let v6 = resolve_dns("[2001:db8::1]");
        assert_eq!(v6.ipv4, DnsFamily::Skipped);
        assert!(matches!(v6.ipv6, DnsFamily::Resolved(_)));
    }

    #[test]
    fn tcp_report_exposes_dns_duration_and_connect_rtt() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let (dns, tcp) = connect_tcp_with_dns("127.0.0.1", port, Duration::from_secs(1));
        assert!(!dns.failed());
        assert!(matches!(tcp, TcpOutcome::Connected { .. }));
    }

    #[test]
    fn cancellable_streaming_stops_without_done_after_cancel() {
        use std::sync::mpsc::channel;
        let cancel = Arc::new(AtomicBool::new(true));
        let (events, receiver) = channel();
        let _ = probe_streaming_cancellable("127.0.0.1", 1, None, ProbePlan::FULL, events, cancel);
        assert!(
            receiver
                .try_iter()
                .all(|event| !matches!(event, LayerEvent::Done(_)))
        );
    }
}
