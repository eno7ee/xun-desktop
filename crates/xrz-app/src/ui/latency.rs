use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::settings::ProbeMode;

use crate::probes::{LayerStats, NodeProbe, ProbeStats, ReadingAge, RelativeTimeTick};
use crate::ui::{VisualRole, mono_family, role_color};

const GOOD_BELOW_MS: u32 = 120;
const WARN_UP_TO_MS: u32 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LatencyBand {
    Good,
    Warn,
    Slow,
}

fn latency_band(lat_ms: u32) -> LatencyBand {
    if lat_ms < GOOD_BELOW_MS {
        LatencyBand::Good
    } else if lat_ms <= WARN_UP_TO_MS {
        LatencyBand::Warn
    } else {
        LatencyBand::Slow
    }
}

pub fn latency_role(lat_ms: u32) -> VisualRole {
    match latency_band(lat_ms) {
        LatencyBand::Good => VisualRole::Success,
        LatencyBand::Warn | LatencyBand::Slow => VisualRole::Warning,
    }
}

pub fn latency_grade(lat_ms: u32) -> &'static str {
    match latency_band(lat_ms) {
        LatencyBand::Good => "通过",
        LatencyBand::Warn => "偏慢",
        LatencyBand::Slow => "缓慢",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatencyCell {
    Untested,
    Probing,
    Value(u32),
    Unreachable,
    TimedOut,
    Failed,
}

pub fn latency_cell_text(cell: LatencyCell) -> &'static str {
    match cell {
        LatencyCell::Untested => "未检测",
        LatencyCell::Probing => "检测中",
        LatencyCell::Unreachable => "不通",
        LatencyCell::TimedOut => "超时",
        LatencyCell::Failed => "失败",
        LatencyCell::Value(_) => "",
    }
}

pub fn latency_cell_display(cell: LatencyCell) -> String {
    match cell {
        LatencyCell::Value(ms) => format!("{ms} ms"),
        other => latency_cell_text(other).to_owned(),
    }
}

pub fn latency_bar_ratio(lat_ms: u32) -> f32 {
    const FULL_SCALE_MS: f32 = 1000.0;
    let ms = lat_ms as f32;
    (ms.ln_1p() / FULL_SCALE_MS.ln_1p()).clamp(0.08, 1.0)
}

pub(crate) fn probe_target(mode: ProbeMode) -> String {
    use xrz_core::connectivity::{EXIT_PROBE_HOST, EXIT_PROBE_PORT};
    let label = mode.label();
    match mode {
        ProbeMode::Full | ProbeMode::Quick => format!("{label} · 目标：节点服务器"),
        ProbeMode::TunnelExit => {
            format!("{label} · TCP：节点服务器 · 隧道目标：{EXIT_PROBE_HOST}:{EXIT_PROBE_PORT}")
        }
    }
}

pub fn stats_summary(stats: &ProbeStats) -> String {
    format!(
        "{} 轮 · {} {}% · 分层超时 {} 次",
        stats.completed,
        stats.success_metric(),
        stats.success_rate(),
        stats.timeouts()
    )
}

pub fn layer_stats_text(label: &str, stats: &LayerStats) -> Option<String> {
    if stats.attempts == 0 {
        return None;
    }
    let mut parts = vec![format!(
        "{label} 成功 {}/{}",
        stats.successes, stats.attempts
    )];
    if let Some(median) = stats.median_ms() {
        parts.push(format!("中位 {median} ms"));
    }
    if let Some(jitter) = stats.jitter_ms() {
        parts.push(format!("波动 {jitter} ms"));
    }
    if stats.timeouts > 0 {
        parts.push(format!("超时 {}", stats.timeouts));
    }
    if stats.failures > 0 {
        parts.push(format!("失败 {}", stats.failures));
    }
    Some(parts.join(" · "))
}

pub fn stats_failures(stats: &ProbeStats) -> Option<String> {
    let mut items = Vec::new();
    for (label, layer) in [
        ("ICMP", &stats.icmp),
        ("TCP", &stats.tcp),
        ("隧道", &stats.tunnel),
    ] {
        for (reason, count) in &layer.failure_reasons {
            items.push(format!("{label} {reason}×{count}"));
        }
    }
    if items.is_empty() {
        None
    } else {
        Some(format!("分层失败：{}", items.join(" · ")))
    }
}

pub fn latency_column(cell: impl Fn() -> LatencyCell + 'static) -> impl IntoElement {
    column(cell, || ReadingAge::Recent, || None)
}

pub(crate) fn probe_column(probe: impl Fn() -> Option<NodeProbe> + 'static) -> impl IntoElement {
    let tick = use_context::<RelativeTimeTick>().expect("RelativeTimeTick");
    let reading = computed(probe);
    column(
        move || reading.with(|p| crate::probes::latency_cell(p.as_ref())),
        move || {
            tick.nonce();
            reading.with(|p| p.as_ref().map_or(ReadingAge::Recent, NodeProbe::age))
        },
        move || reading.with(|p| probe_layer_label(p.as_ref())),
    )
}

fn probe_layer_label(probe: Option<&NodeProbe>) -> Option<(&'static str, VisualRole)> {
    use crate::probes::ProbeState;
    use xrz_core::connectivity::{TcpOutcome, TunnelOutcome};
    let ProbeState::Done(report) = &probe?.state else {
        return None;
    };
    if !matches!(report.tcp, TcpOutcome::Connected { .. }) {
        return None;
    }
    match &report.tunnel {
        None | Some(TunnelOutcome::Unverified) => Some(("TCP", VisualRole::Muted)),
        Some(
            TunnelOutcome::TimedOut | TunnelOutcome::Rejected { .. } | TunnelOutcome::Failed(_),
        ) => Some(("隧道失败", VisualRole::Destructive)),
        Some(TunnelOutcome::Connected { .. }) => None,
    }
}

fn column(
    cell: impl Fn() -> LatencyCell + 'static,
    age: impl Fn() -> ReadingAge + 'static,
    layer: impl Fn() -> Option<(&'static str, VisualRole)> + 'static,
) -> impl IntoElement {
    let cell = computed(cell);
    let age = computed(age);
    let layer = computed(layer);
    let tint = move || match cell.get() {
        _ if age.get() != ReadingAge::Recent => theme().muted_foreground,
        LatencyCell::Value(_) if layer.get().is_some() => role_color(layer.get().unwrap().1),
        LatencyCell::Value(ms) => role_color(latency_role(ms)),
        LatencyCell::Unreachable | LatencyCell::TimedOut | LatencyCell::Failed => {
            role_color(VisualRole::Destructive)
        }
        LatencyCell::Probing | LatencyCell::Untested => theme().muted_foreground,
    };
    view()
        .test_id("node-latency")
        .flex_col()
        .items_end()
        .gap(px(3.0))
        .flex_shrink_0()
        .min_w(px(56.0))
        .child(
            text(move || latency_cell_display(cell.get()))
                .text_xs()
                .font_family(mono_family)
                .tabular_nums()
                .text_right()
                .text_color(tint),
        )
        .child(dynamic(move || {
            let age = age.get();
            if age != ReadingAge::Recent {
                return text(age.label())
                    .text_xs()
                    .text_color(|| theme().muted_foreground)
                    .into_element();
            }
            if let Some((label, role)) = layer.get() {
                return text(label)
                    .text_xs()
                    .text_color(move || role_color(role))
                    .into_element();
            }
            let mut track = view().h(px(6.0));
            if let LatencyCell::Value(ms) = cell.get() {
                track = track.child(super::dot_matrix::ruler(
                    9,
                    5.0,
                    move || latency_bar_ratio(ms),
                    tint,
                ));
            }
            track.into_element()
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tcp_reading_distinguishes_unverified_and_failed_tunnel() {
        use crate::probes::ProbeState;
        use std::time::{Duration, SystemTime};
        use xrz_core::connectivity::{PingOutcome, ProbeReport, TcpOutcome, TunnelOutcome};
        let mut probe = NodeProbe {
            mode: ProbeMode::Quick,
            at: Some(SystemTime::now()),
            state: ProbeState::Done(ProbeReport {
                tunnel_probes_exit: false,
                icmp: PingOutcome::Skipped,
                tcp: TcpOutcome::Connected {
                    rtt: Duration::from_millis(42),
                },
                tunnel: None,
            }),
        };
        assert_eq!(
            probe_layer_label(Some(&probe)),
            Some(("TCP", VisualRole::Muted))
        );
        assert_eq!(
            crate::probes::latency_cell(Some(&probe)),
            LatencyCell::Value(42)
        );
        if let ProbeState::Done(report) = &mut probe.state {
            report.tunnel = Some(TunnelOutcome::TimedOut);
        }
        assert_eq!(
            probe_layer_label(Some(&probe)),
            Some(("隧道失败", VisualRole::Destructive))
        );
        assert_eq!(
            crate::probes::latency_cell(Some(&probe)),
            LatencyCell::Value(42)
        );
    }

    #[test]
    fn bar_ratio_grows_with_latency_and_stays_bounded() {
        assert!(latency_bar_ratio(20) < latency_bar_ratio(120));
        assert!(latency_bar_ratio(120) < latency_bar_ratio(600));
        assert!((0.0..=1.0).contains(&latency_bar_ratio(0)));
        assert!((0.0..=1.0).contains(&latency_bar_ratio(u32::MAX)));
        assert!(latency_bar_ratio(0) >= 0.08, "零延迟也应有可见起点");
    }

    #[test]
    fn latency_role_thresholds_match_plan_scale() {
        assert_eq!(latency_role(0), VisualRole::Success);
        assert_eq!(latency_role(119), VisualRole::Success);
        assert_eq!(latency_role(120), VisualRole::Warning);
        assert_eq!(latency_role(300), VisualRole::Warning);
        assert_eq!(latency_role(301), VisualRole::Warning);
        assert_eq!(latency_role(u32::MAX), VisualRole::Warning);
    }

    #[test]
    fn stats_text_summarizes_success_median_jitter_timeouts_and_layer_failures() {
        use std::time::Duration;
        use xrz_core::connectivity::{PingOutcome, ProbeReport, TcpOutcome};
        let mut stats = ProbeStats {
            total: 3,
            ..ProbeStats::default()
        };
        for tcp_ms in [20, 40] {
            stats.record(&ProbeReport {
                tunnel_probes_exit: false,
                icmp: PingOutcome::Reachable {
                    avg: Some(Duration::from_millis(10)),
                },
                tcp: TcpOutcome::Connected {
                    rtt: Duration::from_millis(tcp_ms),
                },
                tunnel: None,
            });
        }
        stats.record(&ProbeReport {
            tunnel_probes_exit: false,
            icmp: PingOutcome::Unavailable("缺少 ping".to_owned()),
            tcp: TcpOutcome::TimedOut,
            tunnel: None,
        });
        assert_eq!(
            stats_summary(&stats),
            "3 轮 · TCP 成功率 67% · 分层超时 1 次"
        );
        assert_eq!(
            layer_stats_text("ICMP", &stats.icmp).as_deref(),
            Some("ICMP 成功 2/3 · 中位 10 ms · 波动 0 ms · 失败 1")
        );
        assert_eq!(
            layer_stats_text("TCP", &stats.tcp).as_deref(),
            Some("TCP 成功 2/3 · 中位 30 ms · 波动 20 ms · 超时 1")
        );
        assert_eq!(layer_stats_text("隧道", &stats.tunnel), None);
        assert_eq!(
            stats_failures(&stats).as_deref(),
            Some("分层失败：ICMP 无法执行×1")
        );
    }
}
