use super::is_advanced;
use crate::data::DataStore;
use crate::probes::{
    ProbeService, ProbeState, ProbeStats, ReadingAge, RelativeTimeTick, dns_failed, dns_text,
    probe_summary, relative_label,
};
use crate::session::{KernelSession, Phase};
use crate::switch::SwitchFlow;
use crate::ui::accent::accent_primary;
use crate::ui::{
    CONTENT_INSET, IconName, Toasts, Typography, VisualRole, compact_button, icon, info_label,
    info_row, keyboard_focus, menu_item_surface, menu_popup, mono_family, motion, radius_tile,
    role_color, warning_color,
};
use nsh_base::{menu, menu_item, theme};
use nsh_core::prelude::*;
use std::time::Duration;
use xrz_core::connectivity::{DnsOutcome, PingOutcome, TcpOutcome, TunnelOutcome};
use xrz_model::settings::ProbeMode;

pub(super) fn fact_latency() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let probes = use_context::<ProbeService>().expect("ProbeService context 由 App 提供");
    let tick = use_context::<RelativeTimeTick>().expect("RelativeTimeTick context 由 App 提供");

    dynamic(move || {
        let (act_data, act_session, act_toasts, act_probes, act_flow) = (
            data.clone(),
            session.clone(),
            toasts.clone(),
            probes,
            flow.clone(),
        );
        let (mm_data, mm_toasts) = (data.clone(), toasts.clone());
        let node = data.current_node();
        let pending = flow
            .pending()
            .filter(|p| p.intent == crate::switch::SwitchIntent::Node);
        let switching = pending.is_some();
        let advanced = is_advanced(&data);

        let probe = node.as_ref().and_then(|n| probes.state_of(&n.id));
        let progress = node.as_ref().and_then(|n| probes.round_progress(&n.id));
        let stats = node.as_ref().and_then(|n| probes.stats_of(&n.id));
        let dns = node.as_ref().and_then(|n| probes.dns_of(&n.id));
        let age = probe
            .as_ref()
            .filter(|p| !matches!(p.state, ProbeState::Running(_)))
            .map(|p| p.at);
        let subdued = move || {
            tick.nonce();
            age.is_some_and(|at| ReadingAge::at(at) != ReadingAge::Recent)
        };
        let verdict: AnyElement = if let Some(pending) = pending {
            let nodes = data.nodes();
            let name = |id: &str| {
                nodes
                    .iter()
                    .find(|node| node.id == id)
                    .map(|n| n.name.as_str())
            };
            let route = match (
                pending.rollback_to.as_deref().and_then(name),
                name(&pending.target_id),
            ) {
                (Some(from), Some(to)) => format!("{from} → {to}"),
                (_, Some(to)) => format!("正在切换到 {to}"),
                _ => "正在切换节点".to_owned(),
            };
            text(route)
                .test_id("console-latency-verdict")
                .text_xs()
                .text_color(move || role_color(VisualRole::Warning))
                .into_element()
        } else {
            match probe.as_ref() {
                None => {
                    let has_node = node.is_some();
                    text(move || {
                        if has_node {
                            "未检测"
                        } else {
                            "未检测 · 先选择节点"
                        }
                    })
                    .test_id("console-latency-verdict")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
                    .into_element()
                }
                Some(probe) => match &probe.state {
                    ProbeState::Running(_) => {
                        let label = match progress {
                            Some((completed, total)) if total > 1 => {
                                format!("检测中… {completed}/{total}")
                            }
                            _ => "检测中…".to_owned(),
                        };
                        text(label)
                            .test_id("console-latency-verdict")
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                            .into_element()
                    }
                    ProbeState::Failed(reason) => text(format!("检测失败：{reason}"))
                        .test_id("console-latency-verdict")
                        .text_xs()
                        .max_w(px(420.0))
                        .text_color(move || {
                            if subdued() {
                                theme().muted_foreground
                            } else {
                                role_color(VisualRole::Destructive)
                            }
                        })
                        .into_element(),
                    ProbeState::Done(report) => {
                        let (title, role) = probe_summary(report);
                        text(title)
                            .test_id("console-latency-verdict")
                            .ui_section()
                            .text_color(move || {
                                if subdued() {
                                    theme().muted_foreground
                                } else {
                                    role_color(role)
                                }
                            })
                            .into_element()
                    }
                },
            }
        };

        let mut col = view().flex_col().gap_1().min_w_0().px(px(CONTENT_INSET));
        let label = info_label("连通检测").test_id("console-probe-label");
        if switching {
            return col.child(info_row(label, verdict)).into_element();
        }
        let running = probe
            .as_ref()
            .is_some_and(|p| matches!(p.state, ProbeState::Running(_)))
            || node.as_ref().is_some_and(|n| probes.is_inflight(&n.id));
        let enabled = node.is_some();
        let retry = probe.is_some() && !running;
        let multi_visible = advanced && node.is_some() && !running;
        let (multi_data, multi_session, multi_toasts, multi_probes, multi_flow) = (
            data.clone(),
            session.clone(),
            toasts.clone(),
            probes,
            flow.clone(),
        );
        let primary_label = if running {
            "取消检测"
        } else if retry {
            "重新检测"
        } else {
            "运行检测"
        };
        let act = view()
            .flex_row()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .when(advanced, |v| {
                v.child(dynamic(move || {
                    mode_menu(mm_data.clone(), mm_toasts.clone()).into_element()
                }))
            })
            .child(
                compact_button(
                    primary_label,
                    move || enabled,
                    move || {
                        let Some(node) = act_data.current_node() else {
                            return;
                        };
                        if act_probes.is_inflight(&node.id) {
                            act_probes.cancel_node(&node.id);
                            return;
                        }
                        let switching = act_flow.pending().is_some();
                        crate::probes::request(
                            &act_probes,
                            &node,
                            &act_session,
                            &act_data,
                            &act_toasts,
                            switching,
                        );
                    },
                )
                .when(retry, |b| {
                    b.flex_row_reverse().child(crate::ui::icon_dynamic(
                        IconName::Refresh,
                        14.0,
                        || theme().foreground,
                    ))
                }),
            )
            .when(multi_visible, move |v| {
                v.child(
                    compact_button(
                        "多轮检测",
                        || true,
                        move || {
                            let Some(node) = multi_data.current_node() else {
                                return;
                            };
                            let switching = multi_flow.pending().is_some();
                            crate::probes::request_rounds(
                                &multi_probes,
                                &node,
                                &multi_session,
                                &multi_data,
                                &multi_toasts,
                                switching,
                            );
                        },
                    )
                    .test_id("probe-multi"),
                )
            });
        col = col.child(info_row(label, act));
        if let Some(probe) = probe {
            let inline = probe.mode != ProbeMode::TunnelExit
                && matches!(&probe.state, ProbeState::Done(report)
                    if probe_summary(report).1 == VisualRole::Success)
                && dns.as_ref().is_none_or(|d| literal_family(d).is_some());
            let mut header = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .min_h(px(20.0))
                .child(view().flex_1().min_w(px(130.0)).child(verdict));
            let mut receipt = view().test_id("console-probe-receipt").flex_col().gap_1();
            let recorded_at = probe
                .recorded_at()
                .unwrap_or_else(|| "检测时间未知".to_owned());
            let mut target = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(crate::ui::latency::probe_target(probe.mode))
                        .test_id("probe-target")
                        .ui_hint()
                        .text_color(move || theme().muted_foreground),
                );
            if let Some(dns) = dns.as_ref() {
                target = target.child(dns_line(dns, subdued));
            }
            let below = if inline {
                header = header.child(target);
                None
            } else {
                Some(target)
            };
            if !running {
                let at = probe.at;
                header = header.child(
                    text(move || {
                        tick.nonce();
                        at.map(relative_label).unwrap_or_else(|| "时间未知".into())
                    })
                    .text_xs()
                    .tabular_nums()
                    .accessibility_description(recorded_at.clone())
                    .tooltip(crate::ui::reading_tooltip(recorded_at))
                    .text_color(move || theme().muted_foreground),
                );
            }
            receipt = receipt.child(header).child(below);
            if probe.mode != data.settings().probe.mode {
                receipt = receipt.child(
                    text("档位已更改，需重新检测")
                        .test_id("probe-mode-changed")
                        .ui_hint()
                        .text_color(warning_color),
                );
            }
            if !matches!(probe.state, ProbeState::Failed(_)) {
                receipt = receipt.child(layer_readings(&probe.state, &session.phase(), subdued));
                if let Some(stats) = stats.as_ref().filter(|stats| stats.total > 1) {
                    receipt = receipt.child(stats_readings(stats, subdued));
                }
            }
            col = col.child(receipt);
        } else if node.is_none() {
            col = col.child(verdict);
        }
        col.into_element()
    })
}

type Reading = (String, VisualRole);

fn measured(latency: Duration) -> Reading {
    (format!("{} ms", latency.as_millis()), VisualRole::Success)
}

fn icmp_reading(outcome: Option<&PingOutcome>, skipped: bool) -> Reading {
    match outcome {
        Some(PingOutcome::Reachable { avg: Some(rtt) }) => measured(*rtt),
        Some(PingOutcome::Reachable { avg: None }) => ("可达".into(), VisualRole::Success),
        Some(PingOutcome::Unavailable(_)) => ("无法检测".into(), VisualRole::Muted),
        Some(PingOutcome::NoResponse) => ("无响应".into(), VisualRole::Warning),
        Some(PingOutcome::Skipped) => ("—".into(), VisualRole::Muted),
        None if skipped => ("—".into(), VisualRole::Muted),
        None => ("…".into(), VisualRole::Active),
    }
}

fn tcp_reading(outcome: Option<&TcpOutcome>) -> Reading {
    match outcome {
        Some(TcpOutcome::Connected { rtt }) => measured(*rtt),
        Some(TcpOutcome::ResolveFailed(_)) => ("解析失败".into(), VisualRole::Destructive),
        Some(TcpOutcome::Refused) => ("被拒绝".into(), VisualRole::Destructive),
        Some(TcpOutcome::TimedOut) => ("超时".into(), VisualRole::Destructive),
        Some(TcpOutcome::Failed(_)) => ("连接失败".into(), VisualRole::Destructive),
        None => ("…".into(), VisualRole::Active),
    }
}

fn tunnel_reading(outcome: Option<&TunnelOutcome>, applicable: bool) -> Reading {
    match outcome {
        Some(TunnelOutcome::Unverified) => ("未验证".into(), VisualRole::Warning),
        Some(TunnelOutcome::Connected { rtt }) => measured(*rtt),
        Some(TunnelOutcome::Rejected { .. }) => ("被拒绝".into(), VisualRole::Destructive),
        Some(TunnelOutcome::TimedOut) => ("超时".into(), VisualRole::Destructive),
        Some(TunnelOutcome::Failed(_)) => ("隧道失败".into(), VisualRole::Destructive),
        None if applicable => ("…".into(), VisualRole::Active),
        None => ("未运行".into(), VisualRole::Muted),
    }
}

pub(super) fn layer_readings(
    state: &ProbeState,
    phase: &Phase,
    subdued: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let readings = match state {
        ProbeState::Running(partial) => [
            icmp_reading(partial.icmp.as_ref(), partial.icmp_skipped),
            tcp_reading(partial.tcp.as_ref()),
            if !partial.tunnel_applicable && phase.may_have_process() {
                ("未检测".into(), VisualRole::Muted)
            } else {
                tunnel_reading(partial.tunnel.as_ref(), partial.tunnel_applicable)
            },
        ],
        ProbeState::Done(report) => [
            icmp_reading(Some(&report.icmp), false),
            tcp_reading(Some(&report.tcp)),
            if phase.may_have_process() && report.tunnel.is_none() {
                ("未检测".into(), VisualRole::Muted)
            } else {
                tunnel_reading(report.tunnel.as_ref(), false)
            },
        ],
        ProbeState::Failed(_) => return view().into_element(),
    };
    let explanations = match state {
        ProbeState::Done(report) => {
            let mut details = crate::probes::layer_details(report);
            if !phase.may_have_process() && report.tunnel.is_none() {
                details[2] = "不适用（内核未运行）".into();
            } else if matches!(phase, Phase::StopUnconfirmed(_)) && report.tunnel.is_none() {
                details[2] = "未检测（内核停止未确认）".into();
            }
            Some(details)
        }
        _ => None,
    };
    let mut row = view().test_id("console-rtt-bar").flex_row();
    for (index, ((label, hint), (value, role))) in [
        ("ICMP", "主机回应"),
        ("TCP", "端口握手"),
        ("隧道", "隧道建立"),
    ]
    .into_iter()
    .zip(readings)
    .enumerate()
    {
        let tint = move || {
            if subdued() {
                theme().muted_foreground
            } else {
                role_color(role)
            }
        };
        let rail = |visible: bool| {
            view()
                .flex_1()
                .h(crate::ui::stroke_width)
                .when(visible, |v| v.bg(|| theme().muted_foreground.opacity(0.28)))
        };
        let marker = match role {
            VisualRole::Destructive => crate::ui::icon_dynamic(IconName::Clear, 14.0, tint),
            VisualRole::Muted => view()
                .size(px(8.0))
                .rounded_full()
                .border(crate::ui::stroke_width)
                .border_color(tint),
            _ => view()
                .size(px(8.0))
                .rounded_full()
                .bg(tint)
                .transition_colors()
                .duration(motion::feedback),
        };
        let marker = if role == VisualRole::Active && !reduce_motion() {
            marker.bind_motion(&motion().entering(motion::notice_entry()))
        } else {
            marker
        };
        let description = match &explanations {
            Some(items) => items[index].clone(),
            None if role == VisualRole::Active => format!("{hint}：检测中"),
            None if index == 0 && matches!(state, ProbeState::Running(p) if p.icmp_skipped) => {
                "该档位未检测 ICMP".to_owned()
            }
            None => format!("{hint}：{value}"),
        };
        row = row.child(
            view()
                .flex_1()
                .min_w_0()
                .items_center()
                .tooltip(crate::ui::reading_tooltip(description.clone()))
                .child(
                    view()
                        .w_full()
                        .h(px(14.0))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(rail(index > 0))
                        .child(
                            view()
                                .size(px(14.0))
                                .items_center()
                                .justify_center()
                                .child(marker),
                        )
                        .child(rail(index < 2)),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .child(
                            text(label)
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            text(value)
                                .test_id(["probe-icmp", "probe-tcp", "probe-tunnel"][index])
                                .accessibility_description(format!("{label}：{description}"))
                                .text_xs()
                                .whitespace_nowrap()
                                .tabular_nums()
                                .font_family(mono_family)
                                .text_color(move || {
                                    if !subdued() && role == VisualRole::Success {
                                        theme().foreground
                                    } else {
                                        tint()
                                    }
                                }),
                        ),
                ),
        );
    }
    row.into_element()
}

fn literal_family(outcome: &DnsOutcome) -> Option<&'static str> {
    use xrz_core::connectivity::DnsFamily;
    if dns_failed(outcome) {
        return None;
    }
    match (&outcome.ipv4, &outcome.ipv6) {
        (DnsFamily::Resolved(_), DnsFamily::Skipped) => Some("IPv4"),
        (DnsFamily::Skipped, DnsFamily::Resolved(_)) => Some("IPv6"),
        _ => None,
    }
}

fn dns_line(outcome: &DnsOutcome, subdued: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
    let summary = dns_text(outcome);
    let failed = dns_failed(outcome);
    text(literal_family(outcome).unwrap_or(&summary).to_owned())
        .accessibility_description(summary.clone())
        .tooltip(crate::ui::reading_tooltip(summary))
        .test_id("probe-dns")
        .text_xs()
        .font_family(mono_family)
        .text_color(move || {
            if !subdued() && failed {
                role_color(VisualRole::Destructive)
            } else {
                theme().muted_foreground
            }
        })
}

fn stats_readings(
    stats: &ProbeStats,
    subdued: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let summary = crate::ui::latency::stats_summary(stats);
    let rows = [
        (
            "probe-stats-icmp",
            crate::ui::latency::layer_stats_text("ICMP", &stats.icmp),
        ),
        (
            "probe-stats-tcp",
            crate::ui::latency::layer_stats_text("TCP", &stats.tcp),
        ),
        (
            "probe-stats-tunnel",
            crate::ui::latency::layer_stats_text("隧道", &stats.tunnel),
        ),
    ];
    let mut block = view()
        .test_id("console-probe-stats")
        .flex_col()
        .gap(px(2.0))
        .child(
            text(summary)
                .test_id("probe-stats-summary")
                .text_xs()
                .font_family(mono_family)
                .text_color(move || {
                    if subdued() {
                        theme().muted_foreground
                    } else {
                        theme().foreground
                    }
                }),
        );
    for (test_id, row) in rows {
        if let Some(row) = row {
            block = block.child(
                text(row)
                    .test_id(test_id)
                    .text_xs()
                    .font_family(mono_family)
                    .text_color(move || {
                        if subdued() {
                            theme().muted_foreground
                        } else {
                            theme().foreground
                        }
                    }),
            );
        }
    }
    if let Some(failures) = crate::ui::latency::stats_failures(stats) {
        block = block.child(
            text(failures)
                .test_id("probe-stats-failures")
                .text_xs()
                .font_family(mono_family)
                .text_color(move || {
                    if subdued() {
                        theme().muted_foreground
                    } else {
                        role_color(VisualRole::Destructive)
                    }
                }),
        );
    }
    block
}

fn mode_menu(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let trigger_data = data.clone();
    let label_data = data.clone();
    let mut m = menu_popup(menu().offset(px(4.0)).align(Align::End), Some(220.0)).trigger(
        view()
            .test_id("console-probe-mode")
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .h_8()
            .rounded(move || px(radius_tile()))
            .focus_visible(keyboard_focus)
            .hover(|s| s.bg(move || theme().accent))
            .role(AccessibilityRole::Button)
            .label(move || {
                SharedString::from(format!(
                    "探测档位，当前 {}",
                    label_data.settings().probe.mode.label()
                ))
            })
            .child(
                text(move || trigger_data.settings().probe.mode.label())
                    .ui_hint()
                    .text_color(move || theme().muted_foreground),
            )
            .child(icon(IconName::ChevronDown, 12.0, theme().muted_foreground)),
    );
    for mode in [ProbeMode::Full, ProbeMode::Quick, ProbeMode::TunnelExit] {
        let data = data.clone();
        let toasts = toasts.clone();
        m = m.child(two_line_item(
            Some(data.settings().probe.mode == mode),
            move || Some(mode.detail().into()),
            move || {
                if let Err(error) = data.set_probe_mode(mode) {
                    toasts.failure("保存探测档位失败", error);
                }
            },
            mode.label(),
            move || mode.detail().to_owned(),
        ));
    }
    m
}

fn two_line_item(
    checked: Option<bool>,
    description: impl Fn() -> Option<String> + 'static,
    on_select: impl Fn() + 'static,
    label: &'static str,
    detail: impl Fn() -> String + 'static,
) -> nsh_base::MenuItemElement {
    menu_item_surface(menu_item())
        .checked(checked)
        .role(Some(AccessibilityRole::MenuItemRadio))
        .accessibility_description(move || description().map(SharedString::from))
        .on_select(on_select)
        .child(
            view()
                .flex_row()
                .items_start()
                .gap_2()
                .child(
                    view()
                        .w(px(14.0))
                        .h(px(20.0))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .when(checked == Some(true), |v| {
                            v.child(crate::ui::icon_dynamic(
                                IconName::Check,
                                14.0,
                                accent_primary,
                            ))
                        }),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .flex_col()
                        .gap_0()
                        .child(text(label).text_sm().text_color(move || theme().foreground))
                        .child(
                            text(detail)
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
}

#[cfg(any(test, not(target_arch = "wasm32")))]
#[cfg(test)]
mod reading_tests {
    use super::*;

    #[test]
    fn icmp_without_a_duration_does_not_imply_failure() {
        assert_eq!(
            icmp_reading(Some(&PingOutcome::Reachable { avg: None }), false),
            ("可达".into(), VisualRole::Success)
        );
        assert_eq!(
            icmp_reading(Some(&PingOutcome::Skipped), false),
            ("—".into(), VisualRole::Muted)
        );
        assert_eq!(
            icmp_reading(Some(&PingOutcome::Unavailable("ping".into())), false),
            ("无法检测".into(), VisualRole::Muted)
        );
    }
}
