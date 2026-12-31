use crate::data::DataStore;
use crate::session::{KernelSession, Phase};
use crate::switch::SwitchFlow;
use crate::ui::{
    CONTENT_INSET, IconName, Toasts, Typography, default_button, icon, preference_switch,
    radius_card, warning_color,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::RoutingMode;

pub(crate) fn leftover_banner(proxy: crate::proxy::ProxyService) -> impl IntoElement {
    let visible = proxy.clone();
    when(
        move || {
            visible.pending() != Some(crate::proxy::ProxyOp::Checking)
                && (visible.leftover() || visible.unreadable() || visible.marker_failed())
        },
        move || leftover_actions(proxy.clone()),
    )
}

fn leftover_actions(proxy: crate::proxy::ProxyService) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow");
    let toasts = use_context::<Toasts>().expect("Toasts");
    dynamic(move || {
        let clearing = proxy.leftover() && !proxy.needs_leftover_recheck();
        let (message, action) = if proxy.marker_failed() {
            ("本机状态标记尚未保存。重试只更新标记。", "重试保存标记")
        } else if proxy.leftover_changed() {
            (
                "当前代理与上次写入不一致，未修改系统设置。请在系统设置中核对后重新检查。",
                "重新检查",
            )
        } else if proxy.needs_leftover_recheck() {
            (
                "遗留标记待处理。重新检查确认系统代理已关闭后，只清除本机标记。",
                "重新检查",
            )
        } else if proxy.unreadable() {
            (
                "未能确认系统代理状态。请在系统设置中核对，再重新检查。",
                "重新检查",
            )
        } else if proxy.matches_last_write() {
            (
                "当前代理与上次写入一致。关闭前会再次核对，无法恢复接管前的设置。",
                "关闭当前系统代理",
            )
        } else {
            (
                "检测到遗留代理，可能属于其他程序。关闭会停用当前系统代理，无法恢复旧设置。",
                "关闭当前系统代理",
            )
        };
        let ready = proxy.clone();
        let session = session.clone();
        let flow = flow.clone();
        let proxy = proxy.clone();
        let data = data.clone();
        let toasts = toasts.clone();
        let enabled =
            move || ready.pending().is_none() && flow.pending().is_none() && !session.is_exiting();
        let check = enabled.clone();
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .p_3()
            .rounded(|| px(radius_card()))
            .bg(|| warning_color().opacity(0.12))
            .child(icon(IconName::Shield, 14.0, warning_color()))
            .child(
                text(message)
                    .ui_hint()
                    .text_color(|| theme().foreground)
                    .flex_1()
                    .min_w_0(),
            )
            .child(default_button(action, enabled, move || {
                if !check() {
                    return;
                }
                if clearing && proxy.leftover() && !proxy.marker_failed() && !proxy.unreadable() {
                    proxy.restore_leftover(&toasts);
                } else {
                    proxy.recheck(&data, &toasts);
                }
            }))
            .into_element()
    })
}

pub fn sysproxy_choice() -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let proxy =
        use_context::<crate::proxy::ProxyService>().expect("ProxyService context 由 App 提供");
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let hint_proxy = proxy.clone();
    let nav = use_context::<crate::nav::Nav>();
    let active = {
        let proxy = proxy.clone();
        computed(move || proxy.active())
    };
    let unconfirmed = {
        let proxy = proxy.clone();
        computed(move || proxy.takeover_unconfirmed())
    };
    let restore = {
        let proxy = proxy.clone();
        computed(move || proxy.pending().is_none() && !proxy.blocked() && unconfirmed.get())
    };
    let enabled = {
        let (proxy, session, flow) = (proxy.clone(), session.clone(), flow.clone());
        computed(move || proxy.can_toggle(&session, flow.pending().is_some()))
    };
    let change = {
        let (proxy, session, data) = (proxy.clone(), session.clone(), data.clone());
        move |checked| {
            if !enabled.get() {
                return;
            }
            if checked {
                proxy.turn_on(&session, &data, &toasts);
            } else {
                proxy.turn_off(&session, &data, &toasts);
            }
        }
    };
    view()
        .test_id("console-sysproxy-choice")
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(CONTENT_INSET))
        .py(move || px(super::stage::row_pad()))
        .bg(move || theme().card)
        .child(icon(IconName::Shield, 16.0, theme().muted_foreground))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .flex_col()
                .items_start()
                .gap(px(2.0))
                .child(
                    text("系统代理")
                        .ui_section()
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(move || sysproxy_sub(&session, &proxy, &data, &flow))
                        .test_id("console-sysproxy-sub")
                        .ui_hint()
                        .text_color(move || {
                            if restore.get() {
                                warning_color()
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(proxy_scope())
        .child(dynamic(move || {
            let change = change.clone();
            if hint_proxy.pending().is_none() && hint_proxy.port_hint().is_some() {
                crate::ui::compact_button(
                    "本地端口",
                    move || nav.is_some(),
                    move || {
                        if let Some(nav) = nav {
                            nav.open_settings_at(crate::nav::SettingsSection::Network);
                        }
                    },
                )
                .test_id("open-local-ports")
                .into_element()
            } else if restore.get() && !hint_proxy.missing_snapshot() {
                let label = if hint_proxy.needs_recovery() {
                    "重试还原"
                } else {
                    "核对并还原"
                };
                crate::ui::compact_button(label, move || enabled.get(), move || change(false))
                    .into_element()
            } else {
                preference_switch(
                    "系统代理",
                    move || active.get() && !unconfirmed.get(),
                    move || enabled.get() && !unconfirmed.get(),
                    change,
                )
                .into_element()
            }
        }))
}

fn proxy_scope() -> impl IntoElement {
    nsh_ui::popover()
        .placement(Placement::Top)
        .align(Align::End)
        .trigger(
            crate::ui::small_icon_button("适用范围", || {}).child(crate::ui::icon_dynamic(
                IconName::Info,
                16.0,
                || theme().muted_foreground,
            )),
        )
        .child(
            text("开启后，仅遵循系统代理且未绕过的流量会交给本机内核。")
                .ui_hint()
                .text_color(|| theme().popover_foreground),
        )
}

fn sysproxy_sub(
    session: &KernelSession,
    proxy: &crate::proxy::ProxyService,
    data: &DataStore,
    flow: &SwitchFlow,
) -> String {
    if let Some(op) = proxy.pending() {
        if proxy.timed_out() {
            return "结果未知 · 仍在等待，请核对系统代理设置".to_owned();
        }
        return op.hint().to_owned();
    }
    if let Some(hint) = proxy.aggregate_hint() {
        return hint;
    }
    if let Some(hint) = proxy.port_hint() {
        return hint.to_owned();
    }
    if proxy.unreadable() {
        return "状态未知 · 请核对系统设置".to_owned();
    }
    if proxy.needs_leftover_recheck() {
        return "遗留标记待处理 · 请重新检查".to_owned();
    }
    if proxy.leftover() {
        return "检测到遗留代理 · 未由本次会话接管".to_owned();
    }
    if proxy.missing_snapshot() {
        return "没有原快照 · 关闭将直接停用当前系统代理，无法还原".to_owned();
    }
    if proxy.marker_failed() && !proxy.active() {
        return "未接管 · 状态标记待保存".to_owned();
    }
    if proxy.needs_recovery() {
        return "状态未确认 · 请重试还原原有设置".to_owned();
    }
    if proxy.state_blocked() {
        return "正在还原…".to_owned();
    }
    if proxy.checking_capability() && !proxy.active() {
        return if proxy.slow_capability() {
            "系统代理可用性核对较慢，仍在等待".to_owned()
        } else {
            "正在核对系统代理可用性…".to_owned()
        };
    }
    if flow.pending().is_some() {
        return "正在切换 · 流量去向待确认".to_owned();
    }
    if session.phase() != Phase::Running {
        return if proxy.active() {
            "待还原 · 可关闭开关重试"
        } else {
            "未开启 · 启动内核后可开启"
        }
        .to_owned();
    }
    let route = match data.settings().routing.mode {
        RoutingMode::Direct => "直连",
        RoutingMode::Rules => "按规则分流",
        RoutingMode::Global => "经当前节点",
    };
    if proxy.active() {
        format!("已开启 · {route}")
    } else {
        format!("未开启 · 开启后{route}")
    }
}
