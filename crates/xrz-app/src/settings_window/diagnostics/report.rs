use super::Tab;
use super::snapshot::{Check, Snapshot, Sources, Status};
use crate::session::{KernelSession, Phase};
use crate::settings_window::shared::{fact_line, form_dialog, setting_group};
use crate::ui::{self, IconName, Toasts, Typography, VisualRole, copy_with_toast, save_private};
use nsh_base::theme;
use nsh_core::prelude::*;
use std::fmt::Write;

impl Snapshot {
    fn markdown(&self) -> String {
        let env = &self.environment;
        let session = &self.session;
        let saved = &self.saved;
        let probe = &self.probe;
        let mut out = format!(
            "# XUN Desktop · 脱敏诊断 v{}\n\n\
             - 环境：{} {} · 应用 {} · 内核 {}\n\
             - 内核：{} · 系统代理：{}\n\
             - 近期事件：{} 条，其中失败 {} 条\n\
             - 日志：保留 {} 行（错误 {}、警告 {}），丢弃 {} 行\n\n\
             ## 已保存配置\n\n\
             - 节点：{} 个 · {} · 规则启用 {}/{}\n\
             - DNS：{}\n\
             - 记录级别：{} · 探测偏好：{}\n\n\
             ## 所选节点上次检测\n\n",
            self.schema_version,
            env.os,
            env.arch,
            env.app,
            env.kernel,
            session.phase,
            session.system_proxy,
            session.retained_events,
            session.failure_events,
            session.retained_logs,
            session.error_logs,
            session.warning_logs,
            session.dropped_logs,
            saved.nodes,
            saved.mode.label(),
            saved.enabled_rules,
            saved.total_rules,
            saved.dns_description(),
            saved.log_level,
            saved.probe_mode,
        );
        if let Some(stats) = &probe.stats {
            for line in stats.lines() {
                let _ = writeln!(out, "- {line}");
            }
            out.push('\n');
        }
        let description = probe.description();
        if !description.is_empty() {
            let _ = write!(out, "{description} · ");
        }
        out.push_str(probe.summary);
        if let Some(same) = session.selected_is_running_node {
            out.push_str(if same {
                " · 与运行节点标识一致"
            } else {
                " · 与运行节点不同"
            });
        }
        if !probe.checks.is_empty() {
            out.push_str("\n\n| 检测项 | 结果 |\n|---|---|");
            for check in &probe.checks {
                let _ = write!(out, "\n| {} | {} |", check.layer, check.reading());
            }
        }
        out.push_str("\n\n仅含本地状态摘要；不含原始日志、事件正文、节点名、地址、路径或凭据。");
        out
    }
}

#[component]
pub fn CopySummary() -> impl IntoElement {
    let source = use_context::<super::ReportState>()
        .expect("ReportState")
        .source;
    let toasts = use_context::<Toasts>().expect("Toasts");
    ui::compact_button(
        "复制给 AI",
        || true,
        move || copy_with_toast(&toasts, source.capture().markdown(), "已复制脱敏摘要"),
    )
    .test_id("copy-agent-summary")
}

#[component]
pub fn PreviewReport() -> impl IntoElement {
    let state = use_context::<super::ReportState>().expect("ReportState");
    let toasts = use_context::<Toasts>().expect("Toasts");
    ui::quiet_button("预览报告…", move || {
        state.preview.show(&state.source, &toasts)
    })
}

#[derive(Clone, Copy)]
pub(super) struct Preview {
    open: Signal<bool>,
    documents: Stored<(String, String)>,
}

impl Preview {
    pub fn new() -> Self {
        Self {
            open: signal(false),
            documents: stored(Default::default()),
        }
    }

    pub fn show(self, source: &Sources, toasts: &Toasts) {
        let snapshot = source.capture();
        let Ok(json) = serde_json::to_string_pretty(&snapshot) else {
            toasts.failure("无法生成报告", "请重新打开诊断后重试");
            return;
        };
        self.documents.replace((snapshot.markdown(), json));
        self.open.set(true);
    }

    pub fn dialog(self, toasts: Toasts) -> impl IntoElement {
        let close = move || self.open.set(false);
        let owner = nsh_core::element::reactive::Owner::current();
        form_dialog(
            self.open,
            || "脱敏诊断报告",
            640.0,
            move || {
                let (markdown, json) = self.documents.get();
                let as_json = signal(false);
                let document = computed(move || {
                    if as_json.get() {
                        (json.clone(), "json")
                    } else {
                        (markdown.clone(), "md")
                    }
                });
                let start = element_ref();
                let body = text(move || document.get().0)
                    .element_ref(&start)
                    .test_id("diagnostic-preview")
                    .ui_data()
                    .text_color(|| theme().foreground)
                    .select_text();
                let copy_toasts = toasts.clone();
                let save_toasts = toasts.clone();
                let copy = move || {
                    let (report, _) = document.get();
                    owner.run(|| copy_with_toast(&copy_toasts, report, "已复制脱敏诊断报告"));
                    close();
                };
                let save = move || {
                    let toasts = save_toasts.clone();
                    let (report, extension) = document.get();
                    close();
                    owner.run(|| {
                        spawn(async move {
                            save_private(
                                &toasts,
                                file_dialog()
                                    .title("导出脱敏诊断报告")
                                    .file_name(format!("xun-desktop-diagnostics.{extension}"))
                                    .button_label("导出"),
                                report.into_bytes(),
                                "报告导出失败",
                                |_| "已导出脱敏诊断报告".to_owned(),
                            )
                            .await;
                        });
                    });
                };
                let format = ui::segmented_choice(
                    "报告格式",
                    [(false, "Markdown", "Markdown"), (true, "JSON", "JSON")],
                    move || as_json.get(),
                    || true,
                    move |selected| {
                        as_json.set(selected);
                        start.reveal(
                            nsh_core::RevealOptions::default()
                                .vertical(nsh_core::ScrollAlignment::Start)
                                .animated(false),
                        );
                    },
                );
                let actions = ui::dialog_actions()
                    .child(view().mr(auto()).child(format))
                    .child(ui::default_button("取消", || true, close))
                    .child(ui::default_button("导出报告…", || true, save))
                    .child(ui::primary_button("复制报告", || true, copy));
                (body.into_element(), actions)
            },
        )
    }
}

fn reading_style(status: Status, recent: bool) -> (IconName, VisualRole) {
    let (glyph, role) = match status {
        Status::Passed => (IconName::Check, VisualRole::Success),
        Status::Unavailable | Status::Skipped | Status::Unverified => {
            (IconName::Info, VisualRole::Muted)
        }
        Status::NoResponse => (IconName::Info, VisualRole::Warning),
        Status::Timeout | Status::Refused | Status::DnsFailure | Status::Failed => {
            (IconName::Clear, VisualRole::Destructive)
        }
    };
    (glyph, if recent { role } else { VisualRole::Muted })
}

fn reading(check: &Check, recent: bool) -> View {
    let (glyph, role) = reading_style(check.status, recent);
    view()
        .flex_col()
        .flex_1()
        .min_w(px(116.0))
        .items_center()
        .gap_1()
        .child(ui::icon(glyph, 20.0, ui::role_color(role)))
        .child(
            text(check.layer)
                .ui_label()
                .text_color(|| theme().foreground),
        )
        .child(
            text(check.reading())
                .ui_data()
                .text_color(|| theme().muted_foreground),
        )
}

fn current_failure(session: KernelSession) -> impl IntoElement {
    dynamic(move || {
        let phase = session.phase();
        let title = phase.label();
        let reason = match phase {
            Phase::Failed(_, Some(reason)) | Phase::StopUnconfirmed(reason) => reason,
            _ => return None,
        };
        Some(setting_group(
            title,
            "",
            vec![
                text(reason)
                    .test_id("diagnostic-kernel-failure")
                    .ui_label()
                    .text_color(|| theme().foreground)
                    .select_text()
                    .into_element(),
            ],
        ))
    })
}

fn probe_action() -> impl IntoElement {
    let data = use_context::<crate::data::DataStore>().expect("DataStore");
    let probes = use_context::<crate::probes::ProbeService>().expect("ProbeService");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let flow = use_context::<crate::switch::SwitchFlow>().expect("SwitchFlow");
    let toasts = use_context::<Toasts>().expect("Toasts");
    let settings = data.clone();
    let selected = computed(move || settings.current_node().map(|node| node.id));
    let running =
        computed(move || selected.with(|id| id.as_ref().is_some_and(|id| probes.is_inflight(id))));
    let target = data.clone();
    let busy = flow.clone();
    let exiting = session.clone();
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(move || {
                if selected.get().is_none() {
                    return "请先在控制台选择节点".to_owned();
                }
                format!(
                    "下次检测：{}",
                    ui::latency::probe_target(target.display_preferences().probe.mode)
                )
            })
            .ui_hint()
            .text_color(|| theme().muted_foreground)
            .flex_1()
            .min_w_0(),
        )
        .child(
            ui::compact_button(
                move || {
                    if running.get() {
                        "取消检测"
                    } else {
                        "检测所选节点"
                    }
                },
                move || {
                    selected.get().is_some()
                        && !exiting.is_exiting()
                        && (running.get() || busy.pending().is_none())
                },
                move || {
                    let Some(node) = data.current_node() else {
                        return;
                    };
                    if running.get() {
                        probes.cancel_node(&node.id);
                    } else {
                        crate::probes::request(
                            &probes,
                            &node,
                            &session,
                            &data,
                            &toasts,
                            flow.pending().is_some(),
                        );
                    }
                },
            )
            .test_id("diagnostic-probe-action"),
        )
}

pub(in crate::settings_window) fn failure() -> impl IntoElement {
    current_failure(use_context().expect("KernelSession"))
}

#[derive(Clone, Copy)]
pub(super) struct Overview(pub(super) Memo<Option<Snapshot>>);

impl Overview {
    fn with<T: Default>(self, read: impl FnOnce(&Snapshot) -> T) -> T {
        self.0
            .with(|snapshot| snapshot.as_ref().map(read).unwrap_or_default())
    }
}

pub(in crate::settings_window) fn probe_group() -> impl IntoElement {
    let snapshot = use_context::<Overview>().expect("Overview");
    setting_group(
        "所选节点",
        "上次检测",
        vec![
            dynamic(move || {
                snapshot.0.with(|snapshot| {
                    let Some(s) = snapshot else {
                        return view();
                    };
                    let probe = &s.probe;
                    let mut panel = view().test_id("diagnostic-probe").flex_col().gap_3();
                    if let Some(stats) = &probe.stats {
                        panel = panel.child(
                            view()
                                .flex_col()
                                .gap_1()
                                .test_id("diagnostic-stats")
                                .children(
                                    stats.lines().into_iter().map(|line| text(line).ui_hint()),
                                ),
                        );
                    }
                    panel = panel.child(fact_line(
                        IconName::Nodes,
                        probe.summary,
                        probe.description(),
                    ));
                    if s.session.selected_is_running_node == Some(false) {
                        panel = panel.child(
                            text("所选节点与运行节点不同")
                                .ui_hint()
                                .text_color(ui::warning_color),
                        );
                    }
                    if !probe.checks.is_empty() {
                        panel = panel.child(
                            view().flex_row().flex_wrap().gap_2().children(
                                probe
                                    .checks
                                    .iter()
                                    .map(|c| reading(c, probe.age == Some("近期"))),
                            ),
                        );
                    }
                    panel
                })
            })
            .into_element(),
            probe_action().into_element(),
        ],
    )
}

pub(in crate::settings_window) fn session_group(
    draft: super::DiagnosticsDraft,
) -> impl IntoElement {
    let tab = draft.tab;
    let snapshot = use_context::<Overview>().expect("Overview");
    setting_group(
        "本次会话",
        "",
        vec![
            fact_line(IconName::Kernel, "内核", move || {
                snapshot.with(|s| format!("{} · {}", s.environment.kernel, s.session.phase))
            })
            .into_element(),
            fact_line(IconName::Plug, "系统代理", move || {
                snapshot.with(|s| s.session.system_proxy)
            })
            .into_element(),
            when(
                move || snapshot.with(|s| s.session.error_logs > 0 || s.session.warning_logs > 0),
                move || {
                    fact_line(IconName::Logs, "保留日志", move || {
                        snapshot.with(|s| {
                            format!(
                                "错误 {} · 警告 {}",
                                s.session.error_logs, s.session.warning_logs
                            )
                        })
                    })
                },
            )
            .into_element(),
            ui::hairline().into_element(),
            view()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .child(ui::compact_button(
                    move || {
                        snapshot.with(|s| {
                            if s.session.failure_events == 0 {
                                return format!("事件 {}", s.session.retained_events);
                            }
                            format!(
                                "事件 {} · 失败 {}",
                                s.session.retained_events, s.session.failure_events
                            )
                        })
                    },
                    || true,
                    move || tab.set(Tab::Events),
                ))
                .child(ui::compact_button(
                    move || {
                        snapshot.with(|s| {
                            if s.session.dropped_logs == 0 {
                                return format!("日志 {} 行", s.session.retained_logs);
                            }
                            format!(
                                "日志 {} 行 · 丢弃 {}",
                                s.session.retained_logs, s.session.dropped_logs
                            )
                        })
                    },
                    || true,
                    move || tab.set(Tab::Logs),
                ))
                .into_element(),
        ],
    )
}

pub(in crate::settings_window) fn saved_group() -> impl IntoElement {
    let snapshot = use_context::<Overview>().expect("Overview");
    setting_group(
        "已保存配置",
        "",
        vec![
            fact_line(IconName::Routing, "分流", move || {
                snapshot.with(|s| {
                    format!(
                        "{} · 启用 {}/{}",
                        s.saved.mode.label(),
                        s.saved.enabled_rules,
                        s.saved.total_rules
                    )
                })
            })
            .into_element(),
            fact_line(IconName::Panels, "DNS", move || {
                snapshot.with(|s| s.saved.dns_description())
            })
            .into_element(),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long_reason() -> String {
        format!("{}最后一行", "启动配置不可用\n".repeat(40))
    }

    #[component]
    fn FailureFixture() -> impl IntoElement {
        nsh_core::element::desktop::window().id("main").content(|| {
            let session = KernelSession::start();
            session.fail(&long_reason());
            scroll()
                .test_id("failure-scroll")
                .flex_1()
                .child(current_failure(session))
        })
    }

    #[test]
    fn full_reason_can_be_read_to_the_last_line_at_large_type() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;
        let mut config = EngineConfig::new(Root::of::<FailureFixture>());
        config.environment.font_scale = 1.4;
        config.viewport = Size::new(Points(560.), Points(480.));
        let mut app = Headless::start(config).map_err(|err| err.to_string())?;
        let detail = "id:diagnostic-kernel-failure";
        app.wait_for(detail)?;
        assert_eq!(app.screen().match_texts(detail)?, [long_reason()]);
        app.scroll("id:failure-scroll", px(10000.0))?;
        app.settle();
        let nodes = app.screen().layout_nodes();
        let bounds = nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some("diagnostic-kernel-failure"))
            .unwrap()
            .bounds;
        assert!(bounds.origin.y.0 < 0.);
        assert!((0.0..=480.0).contains(&(bounds.origin.y.0 + bounds.size.height.0)));
        Ok(())
    }

    #[test]
    fn diagnostic_symbols_distinguish_results_and_mute_old_readings() {
        for (status, glyph, role) in [
            (Status::Passed, IconName::Check, VisualRole::Success),
            (Status::NoResponse, IconName::Info, VisualRole::Warning),
            (Status::Skipped, IconName::Info, VisualRole::Muted),
            (Status::Unavailable, IconName::Info, VisualRole::Muted),
            (Status::Unverified, IconName::Info, VisualRole::Muted),
            (Status::Refused, IconName::Clear, VisualRole::Destructive),
            (Status::Timeout, IconName::Clear, VisualRole::Destructive),
            (Status::DnsFailure, IconName::Clear, VisualRole::Destructive),
            (Status::Failed, IconName::Clear, VisualRole::Destructive),
        ] {
            assert_eq!(
                reading_style(status, true),
                (glyph, role),
                "{}",
                status.label()
            );
            assert_eq!(
                reading_style(status, false),
                (glyph, VisualRole::Muted),
                "{}",
                status.label()
            );
        }
    }
}
