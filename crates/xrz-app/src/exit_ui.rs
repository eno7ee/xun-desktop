use std::rc::Rc;

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::exit::{ExitFlow, ExitMachine, KernelStep, ProxyStep};
use crate::proxy::{ProxyOp, ProxyService};
use crate::session::KernelSession;
use crate::ui::{
    Typography, VisualRole, app_dialog_on_cancel, default_button, destructive_button, dialog_card,
    hairline, meta_text, micro_label_zh, primary_button, role_color,
};

struct Verdict {
    text: &'static str,
    detail: Option<String>,
    tone: VisualRole,
}

fn kernel_verdict(step: &KernelStep) -> Verdict {
    match step {
        KernelStep::Idle => Verdict {
            text: "等待开始",
            detail: None,
            tone: VisualRole::Muted,
        },
        KernelStep::Running { .. } => Verdict {
            text: "正在停止，等待宿主确认…",
            detail: Some("最长约 10 秒".to_owned()),
            tone: VisualRole::Muted,
        },
        KernelStep::Confirmed => Verdict {
            text: "已确认停止",
            detail: None,
            tone: VisualRole::Success,
        },
        KernelStep::Failed { reason, .. } => Verdict {
            text: "停止失败（可重试）",
            detail: Some(reason.clone()),
            tone: VisualRole::Destructive,
        },
        KernelStep::Unknown { reason, .. } => Verdict {
            text: "无法确认停止（可重试）",
            detail: Some(reason.clone()),
            tone: VisualRole::Warning,
        },
    }
}

fn proxy_verdict(step: &ProxyStep) -> Verdict {
    match step {
        ProxyStep::Idle => Verdict {
            text: "等待开始",
            detail: None,
            tone: VisualRole::Muted,
        },
        ProxyStep::Waiting { op, timed_out } => {
            let (waiting, timeout) = match op {
                ProxyOp::Checking => ("等待系统代理核对完成…", "等待系统代理核对超时"),
                ProxyOp::TurningOn => ("等待系统代理开启完成…", "等待系统代理开启超时"),
                ProxyOp::TurningOff | ProxyOp::ClearingWithoutSnapshot => ("等待系统代理关闭完成…", "等待系统代理关闭超时"),
                ProxyOp::RestoringAuto => ("等待系统代理自动还原完成…", "等待系统代理自动还原超时"),
                ProxyOp::UpdatingPrefs => ("等待代理设置更新完成…", "等待代理设置更新超时"),
                ProxyOp::ClearingLeftover => ("等待残留代理关闭完成…", "等待残留代理关闭超时"),
            };
            Verdict {
                text: if *timed_out { timeout } else { waiting },
                detail: timed_out.then(|| "结果未知。请等操作结束，核对系统设置后重试。".to_owned()),
                tone: if *timed_out { VisualRole::Warning } else { VisualRole::Muted },
            }
        }
        ProxyStep::Running { .. } => Verdict {
            text: "正在恢复原设置…",
            detail: Some("最长约 10 秒".to_owned()),
            tone: VisualRole::Muted,
        },
        ProxyStep::Unknown { reason } => Verdict {
            text: "无法确认恢复结果（可重试）",
            detail: Some(reason.clone()),
            tone: VisualRole::Warning,
        },
        ProxyStep::NotNeeded => Verdict {
            text: "无需恢复",
            detail: None,
            tone: VisualRole::Success,
        },
        ProxyStep::Restored => Verdict {
            text: "已恢复原设置",
            detail: None,
            tone: VisualRole::Success,
        },
        ProxyStep::MarkerOnly(reason) => Verdict {
            text: "无需修改系统代理",
            detail: Some(reason.clone()),
            tone: VisualRole::Warning,
        },
        ProxyStep::RestoredMarkerFailed(reason) => Verdict {
            text: "已恢复原设置",
            detail: Some(format!("状态标记保存失败：{reason}（可重试保存）")),
            tone: VisualRole::Warning,
        },
        ProxyStep::NoSnapshot => Verdict {
            text: "没有原始快照，未改动系统代理",
            detail: Some(
                "无法还原原设置。请返回应用检查遗留代理，或到系统设置核对，仅在确认属于本应用时手动关闭。".to_string(),
            ),
            tone: VisualRole::Warning,
        },
        ProxyStep::Superseded { marker_error } => Verdict {
            text: "系统代理已变化，未写回原设置",
            detail: match marker_error {
                Some(marker) => Some(format!("本应用已让位；接管记录保存失败：{marker}")),
                None => Some("本应用已让位，保留当前配置并清理了接管记录。".to_string()),
            },
            tone: VisualRole::Warning,
        },
        ProxyStep::Failed(reason) => Verdict {
            text: "恢复失败（可重试）",
            detail: Some(reason.clone()),
            tone: VisualRole::Destructive,
        },
    }
}

fn force_risks(machine: &ExitMachine, busy: bool) -> Vec<&'static str> {
    let mut risks = Vec::new();
    match machine.kernel() {
        KernelStep::Confirmed => {}
        KernelStep::Failed { .. } => {
            risks.push("内核仍在运行，退出后不再受本应用管理。");
        }
        KernelStep::Idle | KernelStep::Running { .. } => {
            risks.push("内核尚未确认停止，退出后不再受本应用管理。");
        }
        KernelStep::Unknown { .. } => {
            risks.push("内核可能仍在运行，退出后不再受本应用管理。");
        }
    }
    match machine.proxy() {
        ProxyStep::NotNeeded
        | ProxyStep::Restored
        | ProxyStep::Superseded { marker_error: None } => {}
        ProxyStep::RestoredMarkerFailed(_)
        | ProxyStep::MarkerOnly(_)
        | ProxyStep::Superseded {
            marker_error: Some(_),
        } => {
            risks.push("状态标记未保存；下次启动会重新检测系统代理状态。");
        }
        ProxyStep::NoSnapshot => {
            risks.push("没有原始代理快照；请到系统设置核对，仅在确认属于本应用时关闭代理。");
        }
        ProxyStep::Waiting { .. } => {
            risks.push("系统代理状态尚未确认。退出会丢失进程内保存的原设置；若仍使用本机代理，可能无法联网。请先核对系统设置，不要关闭其他程序的代理。");
        }
        ProxyStep::Failed(_)
        | ProxyStep::Idle
        | ProxyStep::Running { .. }
        | ProxyStep::Unknown { .. } => {
            risks.push("系统代理是否已还原尚未确认。退出会丢失进程内保存的原设置；若仍使用本机代理，可能无法联网。请先核对系统设置，不要关闭其他程序的代理。");
        }
    }
    if busy || machine.installing() {
        risks
            .push("内核安装或更新正在进行，强制退出可能中断文件替换。请在下次启动时核对内核版本。");
    }
    if risks.is_empty() {
        risks.push("清理尚未全部完成，退出后无法在本应用内继续处理。");
    }
    risks
}

fn results_title(machine: &ExitMachine) -> &'static str {
    if machine.can_proceed() {
        "清理完成，正在退出"
    } else if machine.install_timed_out() {
        "等待内核安装结束超时"
    } else if matches!(
        machine.kernel(),
        KernelStep::Failed { .. } | KernelStep::Unknown { .. }
    ) {
        "退出未完成"
    } else if matches!(machine.proxy(), ProxyStep::NoSnapshot) {
        "需要核对系统代理"
    } else if matches!(machine.proxy(), ProxyStep::RestoredMarkerFailed(_)) {
        "系统代理已还原，状态标记未保存"
    } else if machine.proxy().marker_pending() {
        "系统代理状态标记未保存"
    } else if machine.retryable() {
        "退出未完成"
    } else {
        "正在退出"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Props)]
pub struct ExitDialogProps {
    pub results: Prop<Option<Slot>>,
    pub confirmation: Prop<Option<Slot>>,
}

pub(crate) fn register(registry: &mut Registry) {
    registry
        .register::<ExitOverlay>()
        .register::<ExitSummary>()
        .register::<ExitChecks>()
        .register::<ExitActions>()
        .register::<ExitRisks>()
        .register::<ExitConfirmationActions>();
}

#[component]
pub fn ExitOverlay(props: ExitDialogProps) -> impl IntoElement {
    provide_context(props);
    exit_dialog(
        &use_context().expect("ExitFlow"),
        &use_context().expect("KernelSession"),
        &use_context().expect("ProxyService"),
        &use_context().expect("DataStore"),
    )
    .into_element()
}

pub fn exit_dialog(
    flow: &ExitFlow,
    session: &KernelSession,
    proxy: &ProxyService,
    data: &DataStore,
) -> impl IntoElement {
    let slots = use_context::<ExitDialogProps>();
    let open = flow.open_signal();
    let cancel_flow = flow.clone();
    let cancel_session = session.clone();
    let (body_flow, body_session, body_proxy, body_data) =
        (flow.clone(), session.clone(), proxy.clone(), data.clone());
    app_dialog_on_cancel(
        open,
        move || {
            if cancel_flow.confirming_force() {
                cancel_flow.cancel_force();
            } else {
                cancel_flow.cancel(&cancel_session);
            }
        },
        move || {
            let flow = body_flow.clone();
            let session = body_session.clone();
            let (proxy, data) = (body_proxy.clone(), body_data.clone());
            let (cond_flow, then_flow, else_flow) = (flow.clone(), flow.clone(), flow);
            view()
                .flex_1()
                .min_h_0()
                .flex_row()
                .justify_center()
                .items_center()
                .child(
                    dialog_card()
                        .test_id("exit-card")
                        .w(|| px((window().width.0 - 32.0).clamp(0.0, 520.0)))
                        .child(
                            when(
                                move || cond_flow.confirming_force(),
                                move || {
                                    if let Some(slot) =
                                        slots.as_ref().and_then(|s| s.confirmation.get())
                                    {
                                        return slot.element().min_h_0().into_element();
                                    }
                                    confirm_body(then_flow.clone()).into_element()
                                },
                            )
                            .otherwise(move || {
                                if let Some(slot) = slots.as_ref().and_then(|s| s.results.get()) {
                                    return slot.element().min_h_0().into_element();
                                }
                                results_body(
                                    else_flow.clone(),
                                    session.clone(),
                                    proxy.clone(),
                                    data.clone(),
                                )
                                .into_element()
                            }),
                        ),
                )
                .into_element()
        },
    )
}

fn results_body(
    flow: ExitFlow,
    session: KernelSession,
    proxy: ProxyService,
    data: DataStore,
) -> impl IntoElement {
    view()
        .min_h_0()
        .flex_col()
        .gap_3()
        .child(summary(flow.clone()))
        .child(checks(flow.clone()))
        .child(actions(flow, session, proxy, data))
}

#[component]
pub fn ExitSummary() -> impl IntoElement {
    summary(use_context().expect("ExitFlow"))
}

fn summary(flow: ExitFlow) -> impl IntoElement {
    let (title_flow, footer_flow) = (flow.clone(), flow);

    view()
        .min_h_0()
        .flex_col()
        .gap_3()
        .child(
            text(move || results_title(&title_flow.machine()).to_string())
                .ui_title()
                .text_color(move || theme().foreground),
        )
        .child(dynamic(move || {
            let machine = footer_flow.machine();
            let footer = if machine.can_proceed() {
                "两项均已确认或无需处理，正在结束进程…"
            } else if matches!(machine.proxy(), ProxyStep::NoSnapshot) {
                "没有原始快照，无法还原原设置。请核对系统代理，避免关闭其他程序的代理。"
            } else if machine.proxy().marker_pending() {
                "代理步骤仅重试保存状态标记，不会再次修改系统代理。"
            } else if machine.installing() {
                "正在等待内核安装完成或取消，文件处理结束后将继续退出。"
            } else {
                "内核与系统代理各自独立清理；两项完成前不会退出。"
            };
            meta_text(footer).into_element()
        }))
        .child(hairline())
}

#[component]
pub fn ExitChecks() -> impl IntoElement {
    checks(use_context().expect("ExitFlow"))
}

fn checks(flow: ExitFlow) -> impl IntoElement {
    let (kernel_flow, proxy_flow) = (flow.clone(), flow);
    scroll().min_h_0().child(
        view()
            .flex_col()
            .gap_3()
            .child(verdict_block("内核", move || {
                kernel_verdict(kernel_flow.machine().kernel())
            }))
            .child(hairline())
            .child(verdict_block("系统代理", move || {
                proxy_verdict(proxy_flow.machine().proxy())
            })),
    )
}

#[component]
pub fn ExitActions() -> impl IntoElement {
    actions(
        use_context().expect("ExitFlow"),
        use_context().expect("KernelSession"),
        use_context().expect("ProxyService"),
        use_context().expect("DataStore"),
    )
}

fn actions(
    flow: ExitFlow,
    session: KernelSession,
    proxy: ProxyService,
    data: DataStore,
) -> impl IntoElement {
    let (retry_cond, retry_then) = (flow.clone(), flow.clone());
    let (cancel_cond, cancel_then) = (flow.clone(), flow.clone());
    let (force_cond, force_then) = (flow.clone(), flow);
    let (retry_session, retry_proxy, retry_data) = (session.clone(), proxy, data);
    let cancel_session = session;
    crate::ui::dialog_actions()
        .child(when(
            move || force_cond.machine().force_available(),
            move || {
                view()
                    .mr(auto())
                    .child(destructive_button("仍然退出", || true, {
                        let flow = force_then.clone();
                        move || flow.ask_force()
                    }))
            },
        ))
        .child(when(move || !cancel_cond.machine().can_proceed(), {
            let flow = cancel_then;
            move || {
                default_button("返回应用", || true, {
                    let flow = flow.clone();
                    let session = cancel_session.clone();
                    move || flow.cancel(&session)
                })
            }
        }))
        .child(when(
            move || retry_cond.machine().retryable(),
            move || {
                primary_button("重试", || true, {
                    let flow = retry_then.clone();
                    let (session, proxy, data) = (
                        retry_session.clone(),
                        retry_proxy.clone(),
                        retry_data.clone(),
                    );
                    move || flow.retry(&session, &proxy, &data)
                })
            },
        ))
}

fn confirm_body(flow: ExitFlow) -> impl IntoElement {
    view()
        .min_h_0()
        .flex_col()
        .gap_3()
        .child(
            text("仍然退出？")
                .ui_title()
                .text_color(move || theme().foreground),
        )
        .child(meta_text("以下状态会保留；退出应用后无法再自动处理："))
        .child(risks(flow.clone()))
        .child(confirmation_actions(flow))
}

#[component]
pub fn ExitRisks() -> impl IntoElement {
    risks(use_context().expect("ExitFlow"))
}

fn risks(risks_flow: ExitFlow) -> impl IntoElement {
    scroll().min_h_0().flex_shrink(1.0).child(dynamic(move || {
        let risks = force_risks(&risks_flow.machine(), risks_flow.busy());
        view()
            .flex_col()
            .gap_2()
            .children(
                risks
                    .into_iter()
                    .map(|risk| text(risk).text_sm().text_color(move || theme().foreground)),
            )
            .into_element()
    }))
}

#[component]
pub fn ExitConfirmationActions() -> impl IntoElement {
    confirmation_actions(use_context().expect("ExitFlow"))
}

fn confirmation_actions(force_flow: ExitFlow) -> impl IntoElement {
    let cancel_flow = force_flow.clone();
    crate::ui::dialog_actions()
        .child(default_button(
            "取消",
            || true,
            move || cancel_flow.cancel_force(),
        ))
        .child(destructive_button(
            "仍然退出",
            || true,
            move || force_flow.force_exit(),
        ))
}

fn verdict_block(label: &'static str, verdict: impl Fn() -> Verdict + 'static) -> impl IntoElement {
    let verdict: Rc<dyn Fn() -> Verdict> = Rc::new(verdict);
    let for_text = Rc::clone(&verdict);
    let for_color = Rc::clone(&verdict);
    let nav = use_context::<crate::nav::Nav>();
    let for_detail_cond = Rc::clone(&verdict);
    let for_detail = Rc::clone(&verdict);
    view()
        .flex_col()
        .gap_1()
        .child(micro_label_zh(label))
        .child(
            text(move || for_text().text.to_string())
                .ui_label()
                .text_color(move || role_color(for_color().tone)),
        )
        .child(when(
            move || !nav.is_some_and(|n| n.sharing()) && for_detail_cond().detail.is_some(),
            move || {
                let verdict = Rc::clone(&for_detail);
                text(move || verdict().detail.unwrap_or_default())
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded(kernel: KernelStep, proxy: ProxyStep) -> ExitMachine {
        ExitMachine::seeded(kernel, proxy)
    }

    #[test]
    fn kernel_verdict_tones_follow_certainty() {
        let failed = kernel_verdict(&KernelStep::Failed {
            request: 0,
            reason: "命令通道已断开".into(),
        });
        assert_eq!(failed.tone, VisualRole::Destructive);
        assert_eq!(failed.detail.as_deref(), Some("命令通道已断开"));
        let unknown = kernel_verdict(&KernelStep::Unknown {
            request: 3,
            reason: "等待停止确认超时（10 秒）；仍在接收迟到结果".into(),
        });
        assert_eq!(unknown.tone, VisualRole::Warning);
    }

    #[test]
    fn proxy_verdicts_keep_marker_failure_separate() {
        let restored = proxy_verdict(&ProxyStep::Restored);
        let marker = proxy_verdict(&ProxyStep::RestoredMarkerFailed("磁盘满".into()));
        assert_eq!(marker.text, restored.text, "标记失败不掩盖已还原");
        assert_eq!(marker.tone, VisualRole::Warning);
        assert!(marker.detail.unwrap_or_default().contains("磁盘满"));
        let no_snapshot = proxy_verdict(&ProxyStep::NoSnapshot);
        assert!(no_snapshot.detail.is_some(), "无快照必须给出人工处置路径");
        let failed = proxy_verdict(&ProxyStep::Failed("写注册表失败".into()));
        assert_eq!(failed.tone, VisualRole::Destructive);
    }

    #[test]
    fn pending_proxy_feedback_names_the_operation_before_and_after_timeout() {
        for (op, action) in [
            (ProxyOp::Checking, "核对"),
            (ProxyOp::TurningOn, "开启"),
            (ProxyOp::TurningOff, "关闭"),
            (ProxyOp::RestoringAuto, "自动还原"),
            (ProxyOp::UpdatingPrefs, "设置更新"),
            (ProxyOp::ClearingLeftover, "残留代理关闭"),
            (ProxyOp::ClearingWithoutSnapshot, "关闭"),
        ] {
            let waiting = proxy_verdict(&ProxyStep::Waiting {
                op,
                timed_out: false,
            });
            let timeout = proxy_verdict(&ProxyStep::Waiting {
                op,
                timed_out: true,
            });
            assert!(waiting.text.starts_with("等待"));
            assert!(waiting.text.contains(action));
            assert!(timeout.text.contains(action));
            assert!(timeout.text.contains("超时"));
            assert!(timeout.detail.unwrap().contains("重试"));
            if op == ProxyOp::Checking {
                for text in [waiting.text, timeout.text] {
                    assert!(!text.contains("还原") && !text.contains("恢复"));
                }
            }
        }
    }

    #[test]
    fn force_risk_does_not_assume_ownership_after_failure_or_timeout() {
        for step in [
            ProxyStep::Waiting {
                op: ProxyOp::Checking,
                timed_out: true,
            },
            ProxyStep::Failed("无法确认归属".into()),
            ProxyStep::Unknown {
                reason: "操作超时".into(),
            },
        ] {
            let risks = force_risks(&seeded(KernelStep::Confirmed, step), false);
            assert_eq!(risks.len(), 1);
            assert!(risks[0].contains("尚未确认"));
            assert!(risks[0].contains("核对系统设置"));
            assert!(!risks[0].contains("系统代理仍指向本机"));
        }
    }

    #[test]
    fn force_risks_only_list_applicable_consequences() {
        let running = |request| KernelStep::Running {
            request,
            deadline: std::time::Instant::now(),
        };
        let failed_kernel = || KernelStep::Failed {
            request: 1,
            reason: "注入".into(),
        };
        let unknown_kernel = || KernelStep::Unknown {
            request: 2,
            reason: "超时".into(),
        };
        let count = |kernel, proxy, busy| force_risks(&seeded(kernel, proxy), busy).len();

        assert_eq!(count(KernelStep::Confirmed, ProxyStep::Restored, false), 1);
        assert_eq!(
            count(
                KernelStep::Confirmed,
                ProxyStep::Failed("注入".into()),
                false
            ),
            1
        );
        assert_eq!(count(running(1), ProxyStep::NotNeeded, false), 1);
        assert_eq!(count(unknown_kernel(), ProxyStep::NotNeeded, false), 1);
        assert_eq!(
            count(
                KernelStep::Confirmed,
                ProxyStep::RestoredMarkerFailed("注入".into()),
                false
            ),
            1
        );
        assert_eq!(count(unknown_kernel(), ProxyStep::NoSnapshot, false), 2);
        assert_eq!(
            count(failed_kernel(), ProxyStep::Failed("注入".into()), false),
            2
        );
        assert_eq!(
            count(
                failed_kernel(),
                ProxyStep::Running {
                    deadline: std::time::Instant::now()
                },
                false
            ),
            2
        );
        assert_eq!(
            count(
                KernelStep::Confirmed,
                ProxyStep::Failed("注入".into()),
                true
            ),
            2
        );
    }
}
