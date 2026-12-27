use std::rc::Rc;
use std::time::Duration;

use nsh_base::{menu, menu_item, switch, theme};
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::nav::Nav;
use crate::probes::{
    ProbeService, ProbeState, ProbeStats, ReadingAge, RelativeTimeTick, dns_failed, dns_text,
    probe_summary, relative_label,
};
use crate::session::{KernelSession, Phase};
use crate::switch::SwitchFlow;
use crate::ui::accent::{accent_primary, accent_primary_foreground, accent_primary_hover};
use crate::ui::compact_height as compact;
use crate::ui::toast::clipboard_feedback;
use crate::ui::{
    CONTENT_INSET, IconName, SWITCH_GROUP, Toasts, Typography, VisualRole, card, compact_button,
    default_button, icon, info_label, info_row, keyboard_focus, menu_item_surface, menu_popup,
    mono_family, motion, primary_button, primary_focus, radius_tile, role_color, section_button,
    switch_thumb_color, switch_thumb_unavailable_color, switch_track_color,
    switch_track_focus_color, switch_track_hover_color, warning_color,
};
use xrz_core::connectivity::{DnsOutcome, PingOutcome, TcpOutcome, TunnelOutcome};
use xrz_model::{RoutingMode, settings::ProbeMode};

pub(super) const STAGE_MAIN_W: f32 = 568.0;
const BAND_PAD: f32 = 24.0;
const COMPACT_PAD: f32 = 8.0;
const STAGE_CENTER_HEIGHT: f32 = 385.0;
const STAGE_CENTER_HEIGHT_COMPACT: f32 = 248.0;
const CHOICES_GAP: f32 = 16.0;
const ROW_PAD: f32 = 10.0;
const COMPACT_ROW_PAD: f32 = 6.0;
const SWITCH_W: f32 = 100.0;
const SWITCH_H: f32 = 54.0;
const SWITCH_KNOB: f32 = 46.0;
const SWITCH_INSET: f32 = 4.0;

pub(super) fn band_pad() -> f32 {
    if compact() { COMPACT_PAD } else { BAND_PAD }
}

fn stage_top_pad(viewport: f32) -> f32 {
    let pad = band_pad();
    let base = if compact() {
        STAGE_CENTER_HEIGHT_COMPACT
    } else {
        STAGE_CENTER_HEIGHT
    };
    let free = (viewport - pad - stack_gap() - base) / 2.0;
    pad + free.max(0.0)
}

fn knob_travel() -> DefiniteLength {
    DefiniteLength::from(px(SWITCH_W - SWITCH_INSET * 2.0 - SWITCH_KNOB))
}

pub(super) fn row_pad() -> f32 {
    if compact() { COMPACT_ROW_PAD } else { ROW_PAD }
}

pub(super) fn stack_gap() -> f32 {
    if compact() { COMPACT_PAD } else { CHOICES_GAP }
}

pub fn stage(
    open_import: Rc<dyn Fn()>,
    stats_open: Signal<Option<bool>>,
    split: Memo<bool>,
) -> impl IntoElement {
    let viewport = signal(0.0);
    view()
        .test_id("console-stage")
        .h_full()
        .min_h_0()
        .flex_col()
        .pb(move || px(stack_gap()))
        .child(
            scroll()
                .test_id("console-stage-scroll")
                .flex_1()
                .min_h_0()
                .on_layout(move |frame: &Bounds<Points>| viewport.set(frame.size.height.0))
                .child(
                    view()
                        .w_full()
                        .min_h(move || px(viewport.get()))
                        .flex_col()
                        .items_center()
                        .pt(move || px(stage_top_pad(viewport.get())))
                        .pb(px(8.0))
                        .child(stage_main(open_import, stats_open, split)),
                ),
        )
        .child(
            view()
                .test_id("console-choices-slot")
                .flex_shrink_0()
                .w_full()
                .flex_row()
                .justify_center()
                .child(choices()),
        )
}

fn stage_main(
    open_import: Rc<dyn Fn()>,
    stats_open: Signal<Option<bool>>,
    split: Memo<bool>,
) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let profile_data = data.clone();
    let needs_first_node =
        computed(move || session.phase() == Phase::Stopped && profile_data.nodes().is_empty());
    #[cfg(not(target_arch = "wasm32"))]
    let advanced_data = data.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let meta_updater =
        use_context::<crate::updater::Updater>().expect("Updater context 由 App 提供");
    let unselected_data = data.clone();
    let unselected_nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    view()
        .flex_shrink(0.0)
        .flex_col()
        .items_center()
        .w_full()
        .max_w(px(STAGE_MAIN_W))
        .child(
            view()
                .test_id("console-connection-card")
                .w_full()
                .flex_col()
                .child(state_band())
                .child(
                    when(move || needs_first_node.get(), {
                        let open_import = open_import.clone();
                        move || {
                            let open_import = open_import.clone();
                            when(
                                move || !split.get(),
                                move || empty_guidance(open_import.clone()),
                            )
                        }
                    })
                    .otherwise(move || profile_surface(stats_open)),
                )
                .child({
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        when(
                            move || {
                                is_advanced(&advanced_data)
                                    || matches!(
                                        meta_updater.installed(),
                                        crate::updater::InstalledKernel::Unusable { .. }
                                    )
                            },
                            kernel_meta,
                        )
                        .into_element()
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        view().into_element()
                    }
                }),
        )
        .child(when(
            move || unselected_data.current_node().is_none() && !unselected_data.nodes().is_empty(),
            move || unselected_guidance(unselected_nav),
        ))
}

fn state_band() -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let band = view()
        .test_id("console-state-band")
        .flex_shrink(0.0)
        .w_full()
        .flex_col()
        .gap_2()
        .px(px(CONTENT_INSET))
        .py(move || px(if compact() { 2.0 } else { 10.0 }))
        .child(state_block(session.clone(), data.clone()))
        .child(when(
            move || {
                matches!(
                    session.phase(),
                    Phase::Failed(_, Some(_)) | Phase::StopUnconfirmed(_)
                )
            },
            fail_line,
        ));
    #[cfg(not(target_arch = "wasm32"))]
    {
        let updater =
            use_context::<crate::updater::Updater>().expect("Updater context 由 App 提供");
        band.child(when(
            move || {
                matches!(
                    updater.installed(),
                    crate::updater::InstalledKernel::Missing
                )
            },
            kernel_missing_guidance,
        ))
    }
    #[cfg(target_arch = "wasm32")]
    {
        band
    }
}

pub(super) fn state_block(session: KernelSession, data: DataStore) -> impl IntoElement {
    let strip_session = session.clone();
    let step_session = session.clone();
    view()
        .test_id("console-state-block")
        .gap(|| px(if compact() { 4.0 } else { 8.0 }))
        .flex_col()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(|| px(if compact() { 12.0 } else { 8.0 }))
                .child(
                    view()
                        .w(|| {
                            if compact() {
                                Length::from(px(SWITCH_W))
                            } else {
                                Length::from(relative(1.0))
                            }
                        })
                        .items_center()
                        .child(big_switch(session.clone(), data)),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(crate::ui::micro_label_zh("内核"))
                        .child(phase_word(session.clone())),
                ),
        )
        .child(when(
            move || !compact() && matches!(session.phase(), Phase::Starting | Phase::Running),
            move || {
                view()
                    .w_full()
                    .max_w(px(280.0))
                    .self_center()
                    .flex_row()
                    .child(super::signal_strip::strip(strip_session.clone()))
            },
        ))
        .child(dynamic(move || {
            if matches!(step_session.phase(), Phase::StopUnconfirmed(_)) {
                let retry = step_session.clone();
                let ready = retry.clone();
                view()
                    .flex_row()
                    .justify_center()
                    .child(
                        compact_button(
                            "重试停止内核",
                            move || !ready.is_exiting() && ready.install_stage().is_none(),
                            move || retry.stop_kernel(),
                        )
                        .test_id("retry-kernel-stop"),
                    )
                    .into_element()
            } else if step_session.phase() == Phase::Starting
                && let Some(step) = step_session.start_step()
            {
                let cancel_session = step_session.clone();
                view()
                    .flex_row()
                    .justify_center()
                    .items_center()
                    .gap_2()
                    .child(
                        text(step.label())
                            .test_id("console-start-step")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .when(step_session.install_stage().is_none(), |v| {
                        v.child(compact_button(
                            "取消启动",
                            || true,
                            move || cancel_session.cancel_start(),
                        ))
                    })
                    .into_element()
            } else {
                view().into_element()
            }
        }))
}

fn profile_surface(stats_open: Signal<Option<bool>>) -> impl IntoElement {
    view()
        .test_id("console-profile")
        .w_full()
        .flex_col()
        .child(node_identity())
        .child(facts_group(stats_open))
}

fn collapsible_section(
    test_id: &'static str,
    head_id: &'static str,
    label: &'static str,
    override_open: Signal<Option<bool>>,
    default_open: impl Fn() -> bool + Copy + 'static,
    summary: impl Fn() -> AnyElement + Copy + 'static,
    body: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let open = move || override_open.get().unwrap_or_else(default_open);
    let hint = move || {
        SharedString::from(format!(
            "{label}分区，当前{}",
            if open() { "展开" } else { "收起" }
        ))
    };
    view()
        .test_id(test_id)
        .w_full()
        .flex_col()
        .child(
            section_button(|| 0.0)
                .test_id(head_id)
                .accessibility_label(move || Some(hint()))
                .expanded(move || Some(open()))
                .on_press(move || {
                    let next = !open();
                    override_open.set(Some(next));
                })
                .child(info_row(
                    info_label(label)
                        .test_id("console-ports-label")
                        .child(disclosure_indicator(open)),
                    when(move || !open(), summary),
                )),
        )
        .child(nsh_base::collapsible().open(open).content(body()))
}

fn disclosure_indicator(open: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
    let stroke = || {
        view()
            .absolute()
            .w(px(10.0))
            .h(px(1.5))
            .left(px(4.0))
            .top(px(8.25))
            .rounded_full()
            .bg(move || theme().foreground)
    };
    view()
        .test_id("console-disclosure-mark")
        .relative()
        .size(px(18.0))
        .flex_shrink_0()
        .rounded(move || px(radius_tile()))
        .bg(move || theme().muted)
        .child(stroke())
        .child(
            stroke()
                .rotate(move || deg(if open() { 0.0 } else { 90.0 }))
                .transition_transform()
                .duration(motion::reveal),
        )
}

fn select_indicator() -> impl IntoElement {
    view()
        .size(px(22.0))
        .rounded(move || px(radius_tile()))
        .bg(move || theme().muted)
        .items_center()
        .justify_center()
        .child(crate::ui::icon_dynamic(IconName::Select, 16.0, || {
            theme().foreground
        }))
}

#[cfg(not(target_arch = "wasm32"))]
fn kernel_missing_guidance() -> impl IntoElement {
    view()
        .test_id("console-kernel-missing")
        .flex_row()
        .justify_center()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            text("启动前需要安装内核")
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
        .child(kernel_maintenance_button(crate::ConnectionMenu::Install))
}

#[cfg(not(target_arch = "wasm32"))]
fn kernel_maintenance_button(kind: crate::ConnectionMenu) -> impl IntoElement {
    let nav = use_context::<Nav>().expect("Nav");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow");
    let updater = use_context::<crate::updater::Updater>().expect("Updater");
    let allowed = move || {
        !nav.sharing()
            && !flow.configuration_busy(&session)
            && !updater.busy()
            && crate::current_connection_menu(&session, &updater) == kind
    };
    let label = if kind == crate::ConnectionMenu::Install {
        "前往安装…"
    } else {
        kind.label()
    };
    compact_button(label, allowed.clone(), move || {
        if allowed() {
            nav.open_settings_at(crate::nav::SettingsSection::Kernel);
        }
    })
}

fn empty_guidance(open_import: Rc<dyn Fn()>) -> impl IntoElement {
    view()
        .test_id("console-empty-guidance")
        .w_full()
        .p_4()
        .flex_col()
        .items_center()
        .gap_2()
        .child(
            text("添加第一个节点")
                .test_id("console-empty-line")
                .ui_heading()
                .text_color(move || theme().foreground),
        )
        .child(primary_button("导入节点…", || true, move || open_import()))
}

fn unselected_guidance(nav: Nav) -> impl IntoElement {
    view()
        .test_id("console-unselected-guidance")
        .mt(px(12.0))
        .flex_col()
        .items_center()
        .gap_2()
        .child(
            text("启动前请选择节点")
                .test_id("console-unselected-line")
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
        .child(default_button(
            "选择节点…",
            || true,
            move || nav.request_quick_switch(),
        ))
}

fn is_advanced(data: &DataStore) -> bool {
    data.console_view() == xrz_model::ConsoleView::Advanced
}

fn big_switch(session: KernelSession, data: DataStore) -> impl IntoElement {
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let pending_flow = flow.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let unavailable = {
        let updater =
            use_context::<crate::updater::Updater>().expect("Updater context 由 App 提供");
        let session = session.clone();
        let data = data.clone();
        Rc::new(move || {
            session.phase() != Phase::Running
                && (data.current_node().is_none() || updater.start_blocker().is_some())
        })
    };
    #[cfg(target_arch = "wasm32")]
    let unavailable = {
        let session = session.clone();
        let data = data.clone();
        Rc::new(move || session.phase() != Phase::Running && data.current_node().is_none())
    };
    let press_session = session.clone();
    let press_data = data;
    let disabled_session = session.clone();
    let for_disabled = unavailable.clone();
    let for_thumb = unavailable.clone();
    let for_focus_disabled = unavailable.clone();
    let track = session.clone();
    let track_hover = session.clone();
    let track_focus = session.clone();
    let focus_flow = flow.clone();
    let knob_bg = session.clone();
    let knob_tx = session.clone();
    let checked = session;
    switch()
        .test_id("console-bigswitch")
        .checked(move || checked.phase() == Phase::Running)
        .disabled(move || pending_flow.configuration_busy(&disabled_session) || for_disabled())
        .transition_transform()
        .duration(motion::feedback)
        .active(motion::press_compact)
        .accessibility_label("本地内核")
        .on_change(move |checked: &bool| {
            if flow.configuration_busy(&press_session) || unavailable() {
                return;
            }
            match (*checked, press_session.phase()) {
                (false, Phase::Running) => press_session.stop_kernel(),
                (true, Phase::Stopped | Phase::Failed(..)) => {
                    crate::session::connect_current(&press_session, &press_data)
                }
                _ => {}
            }
        })
        .track_style(|s| {
            s.w(px(SWITCH_W))
                .h(px(SWITCH_H))
                .p(px(SWITCH_INSET))
                .rounded_full()
                .bg(move || big_track_color(&track, false))
                .group_hover_named(SWITCH_GROUP, |s| {
                    s.bg(move || big_track_color(&track_hover, true))
                })
                .group_focus_visible_named(SWITCH_GROUP, move |s| {
                    s.bg(move || {
                        if focus_flow.configuration_busy(&track_focus) || for_focus_disabled() {
                            big_track_color(&track_focus, false)
                        } else if track_focus.phase() == Phase::Running {
                            primary_focus()
                        } else {
                            switch_track_focus_color()
                        }
                    })
                })
                .transition_colors()
                .duration(motion::settle)
        })
        .thumb_style(|s| {
            s.size(px(SWITCH_KNOB))
                .rounded_full()
                .bg(move || {
                    if for_thumb() {
                        switch_thumb_unavailable_color()
                    } else if knob_bg.phase() == Phase::Running {
                        accent_primary_foreground()
                    } else {
                        switch_thumb_color()
                    }
                })
                .translate_x(move || {
                    if matches!(knob_tx.phase(), Phase::Running | Phase::Starting) {
                        knob_travel()
                    } else {
                        DefiniteLength::from(px(0.0))
                    }
                })
                .transition_transform()
                .duration(motion::settle)
        })
}

fn big_track_color(session: &KernelSession, hovered: bool) -> AdaptiveColor {
    match session.phase() {
        Phase::Running if hovered => accent_primary_hover(),
        Phase::Running => accent_primary(),
        Phase::Starting | Phase::Stopping => {
            warning_color().opacity(if hovered { 0.55 } else { 0.4 })
        }
        Phase::Failed(..) | Phase::StopUnconfirmed(_) => {
            role_color(VisualRole::Destructive).opacity(if hovered { 0.42 } else { 0.3 })
        }
        Phase::Stopped if hovered => switch_track_hover_color(),
        Phase::Stopped => switch_track_color(),
    }
}

fn phase_word(session: KernelSession) -> impl IntoElement {
    let color_session = session.clone();
    text(move || {
        if session.recovering() {
            "正在恢复上次会话…"
        } else {
            session.phase().label()
        }
    })
    .test_id("console-phase-word")
    .ui_status()
    .text_color(move || stage_phase_color(&color_session.phase()))
}

fn stage_phase_color(phase: &Phase) -> AdaptiveColor {
    match phase {
        Phase::Running => role_color(VisualRole::Success),
        Phase::Starting | Phase::Stopping => role_color(VisualRole::Warning),
        Phase::Failed(..) | Phase::StopUnconfirmed(_) => role_color(VisualRole::Destructive),
        Phase::Stopped => theme().muted_foreground,
    }
}

fn fail_line() -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    let for_phase = session.clone();
    view()
        .flex_col()
        .items_center()
        .gap_1()
        .child(
            text(move || match for_phase.phase() {
                Phase::Failed(_, Some(message)) | Phase::StopUnconfirmed(message) => message,
                _ => String::new(),
            })
            .test_id("console-fail-line")
            .text_sm()
            .max_w(px(420.0))
            .text_center()
            .text_color(move || role_color(VisualRole::Destructive)),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .justify_center()
                .gap_2()
                .child(dynamic(move || {
                    let Some(issue) = session.port_issue() else {
                        return view().into_element();
                    };
                    let label = match issue {
                        crate::session::PortIssue::Socks(_) => "检查 SOCKS5 端口…",
                        crate::session::PortIssue::Http(_) => "检查 HTTP 端口…",
                        crate::session::PortIssue::Unknown => "检查入站端口…",
                    };
                    compact_button(label, || true, move || nav.repair_port(issue))
                        .test_id("repair-port")
                        .into_element()
                }))
                .child(default_button(
                    "查看诊断…",
                    || true,
                    move || {
                        nav.open_settings_at(crate::nav::SettingsSection::Diagnostics);
                    },
                )),
        )
}

fn node_identity() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let press_data = data.clone();
    let editor = use_context::<crate::import_dialog::EditSession>().expect("EditSession");
    dynamic(move || {
        let node = session.display_node(&press_data);
        let switchable = !press_data.nodes().is_empty();
        let show_switch_label = press_data.nodes().len() > 1 && !is_advanced(&press_data);
        let switching = flow.switching_target().is_some();
        let has_node = node.is_some();
        let name = node
            .as_ref()
            .map(|n| n.name.clone())
            .unwrap_or_else(|| "未选择".to_owned());
        let active = session.running_node().filter(|running| {
            node.as_ref()
                .is_some_and(|saved| running.id == saved.id && !running.same_target(saved))
                && flow.pending().is_none()
        });
        let fixed_pending = active.is_none()
            && flow.pending().is_none()
            && session.running_launch().is_some_and(|launch| {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let settings = press_data.settings();
                    let nodes = press_data.nodes();
                    xrz_model::fixed_outbounds_changed(
                        &settings.routing,
                        nodes.as_slice(),
                        &launch.config,
                    )
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = &launch;
                    false
                }
            });
        let displayed = active.as_ref().or(node.as_ref());
        let address = displayed.map(xrz_model::Node::endpoint).unwrap_or_default();
        let tags = displayed
            .map(crate::ui::protocol_summary)
            .unwrap_or_default();
        let label_name = name.clone();

        let mut meta = view()
            .justify_center()
            .px(px(CONTENT_INSET))
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .min_w_0();
        if !address.is_empty() {
            meta = meta.child(copy_address_chip(address, &toasts));
        }
        if !tags.is_empty() {
            meta = meta.child(
                text(tags)
                    .text_xs()
                    .font_family(mono_family)
                    .letter_spacing(px(0.25))
                    .text_color(move || theme().muted_foreground),
            );
        }
        if let Some(target) = data.unsaved_choice() {
            let (data, session, flow, toasts) =
                (data.clone(), session.clone(), flow.clone(), toasts.clone());
            let ready = !flow.configuration_busy(&session);
            meta = meta
                .child(text("节点选择未保存").ui_hint().text_color(warning_color))
                .child(
                    compact_button(
                        "重试保存",
                        move || ready,
                        move || flow.retry_choice(&data, &session, &toasts, &target),
                    )
                    .test_id("node-retry-choice"),
                );
        }
        let mut header = view()
            .w_full()
            .flex_row()
            .justify_center()
            .items_center()
            .gap_2()
            .child(
                text(name.clone())
                    .tooltip(crate::ui::reading_tooltip(name))
                    .test_id("console-node-name")
                    .text_center()
                    .flex_shrink(1.0)
                    .min_w_0()
                    .number_of_lines(1u32)
                    .text_overflow(nsh_core::EllipsizeMode::Middle)
                    .font_weight(FontWeight(500))
                    .text_size(|| px(if compact() { 16.0 } else { 18.0 }))
                    .text_color(move || {
                        if has_node {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    }),
            );
        if switching {
            let label = if session.restoration().is_some() {
                "正在恢复原节点…"
            } else if session.phase() == Phase::Running {
                "正在校验配置…"
            } else {
                "切换中…"
            };
            header = header.child(crate::ui::status_label(label, warning_color));
        }
        if let Some(id) = node.as_ref().map(|n| n.id.clone()) {
            header = header.child(dynamic(move || {
                let Some(label) = editor.receipt(&id) else {
                    return view().into_element();
                };
                text(label)
                    .text_xs()
                    .flex_shrink_0()
                    .text_color(crate::ui::success_color)
                    .into_element()
            }));
        }
        let header = if has_node && press_data.nodes().len() == 1 {
            let edit_node = node.clone();
            section_button(|| if compact() { 0.0 } else { 4.0 })
                .mx(px(0.0))
                .px(px(CONTENT_INSET))
                .test_id("console-node-edit")
                .accessibility_label(move || {
                    SharedString::from(format!("编辑节点，当前 {label_name}"))
                })
                .on_press(move || {
                    if let Some(node) = &edit_node {
                        editor.begin(node);
                    }
                })
                .child(header)
                .into_element()
        } else if switchable {
            header = header
                .when(show_switch_label, |v| {
                    v.child(
                        text("切换节点")
                            .ui_hint()
                            .text_color(move || theme().muted_foreground),
                    )
                })
                .child(select_indicator());
            crate::quick_switch::anchored(
                section_button(|| if compact() { 0.0 } else { 4.0 })
                    .mx(px(0.0))
                    .px(px(CONTENT_INSET))
                    .test_id("console-node-switch")
                    .hover(|s| s.bg(move || theme().accent))
                    .accessibility_label(move || {
                        SharedString::from(format!("切换节点，当前 {label_name}"))
                    })
                    .child(header),
            )
            .into_element()
        } else {
            header.px(px(CONTENT_INSET)).into_element()
        };
        let pending = if active.is_some() {
            let new_target = node
                .as_ref()
                .map(xrz_model::Node::endpoint)
                .unwrap_or_default();
            Some(
                if new_target == displayed.map(xrz_model::Node::endpoint).unwrap_or_default() {
                    "连接参数已保存，尚未生效".to_string()
                } else {
                    format!("待生效地址：{new_target}")
                },
            )
        } else if fixed_pending {
            Some("固定出口配置已保存，尚未生效".to_owned())
        } else {
            None
        };
        view()
            .test_id("console-node-id")
            .w_full()
            .min_w_0()
            .flex_col()
            .gap(px(2.0))
            .pt(move || px(if compact() { 6.0 } else { 4.0 }))
            .pb(move || px(if compact() { 4.0 } else { 0.0 }))
            .child(header)
            .child(meta)
            .when(pending.is_some(), |v| {
                let (data, session, flow, toasts) =
                    (data.clone(), session.clone(), flow.clone(), toasts.clone());
                let pending = pending.clone().unwrap_or_default();
                v.child(
                    view()
                        .test_id("node-pending-change")
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .pt_2()
                        .child(text(pending).ui_hint().text_color(warning_color))
                        .child(compact_button(
                            "重启并应用",
                            {
                                let (flow, session) = (flow.clone(), session.clone());
                                move || flow.switch_blocker(&session).is_none()
                            },
                            move || crate::switch::reapply_node(&data, &session, &flow, &toasts),
                        )),
                )
            })
            .into_element()
    })
}

fn address_part(value: String) -> Text {
    text(value)
        .text_xs()
        .font_family(mono_family)
        .tabular_nums()
        .underline()
        .text_decoration_dotted()
        .text_decoration_color(|| theme().muted_foreground)
        .underline_offset(px(2.0))
        .text_color(|| theme().foreground)
}

fn address_copy(
    for_copy: String,
    subject: &'static str,
    toasts: &Toasts,
) -> (impl Fn() + 'static, Signal<Option<ClipboardWrite>>) {
    let copied = signal(None);
    let request = signal(0u64);
    let toasts = toasts.clone();
    let copy = move || {
        let attempt = request.get_untracked() + 1;
        request.set(attempt);
        let toasts = toasts.clone();
        let for_copy = for_copy.clone();
        spawn(async move {
            let outcome = set_clipboard_text(for_copy).await;
            if request.get_untracked() != attempt {
                return;
            }
            copied.set(Some(outcome));
            let written = format!("已复制{subject}");
            let feedback = clipboard_feedback(outcome, &written);
            if outcome == ClipboardWrite::Failed {
                toasts.failure("复制失败", feedback);
                return;
            }
            announce_for_accessibility(feedback.to_owned());
            timer(motion::ACKNOWLEDGE).await;
            if request.get_untracked() == attempt {
                copied.set(None);
            }
        });
    };
    (copy, copied)
}

fn copy_address_chip(address: String, toasts: &Toasts) -> impl IntoElement {
    let label = format!("复制节点地址 {address}");
    let (copy, copied) = address_copy(address.clone(), "节点地址", toasts);
    let (host, port) = address.rsplit_once(':').expect("节点地址带端口");
    let host = host.to_owned();
    let port = format!(":{port}");
    nsh_base::button()
        .test_id("console-node-addr")
        .min_w_0()
        .max_w(relative(1.0))
        .flex_shrink(1.0)
        .flex_row()
        .items_center()
        .gap_1()
        .py_1()
        .rounded(move || px(radius_tile()))
        .focus_visible(keyboard_focus)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.bg(move || theme().accent.opacity(0.7)))
        .transition_colors()
        .duration(motion::feedback)
        .on_press(copy)
        .accessibility_label(label)
        .child(
            view()
                .min_w_0()
                .flex_shrink(1.0)
                .flex_row()
                .tooltip(crate::ui::reading_tooltip(address))
                .child(address_part(host).min_w_0().flex_shrink(1.0).truncate())
                .child(
                    address_part(port)
                        .flex_shrink_0()
                        .test_id("console-node-port"),
                ),
        )
        .child(crate::ui::icons::copy_indicator(copied))
}

fn facts_group(stats_open: Signal<Option<bool>>) -> impl IntoElement {
    let ports = local_ports();
    view()
        .test_id("console-facts")
        .w_full()
        .flex_col()
        .gap_1()
        .child(fact_latency())
        .child(super::traffic_tape::panel())
        .child(collapsible_section(
            "console-section-stats",
            "console-section-stats-head",
            "本地端口",
            stats_open,
            || false,
            move || port_summary(ports),
            move || fact_ports(ports),
        ))
}

fn fact_latency() -> impl IntoElement {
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
            let mut header = view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .min_h(px(20.0))
                .child(view().flex_1().min_w_0().child(verdict));
            let mut receipt = view().test_id("console-probe-receipt").flex_col().gap_1();
            let recorded_at = probe
                .recorded_at()
                .unwrap_or_else(|| "检测时间未知".to_owned());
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
            receipt = receipt.child(header).child(target);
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

fn layer_readings(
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

fn dns_line(outcome: &DnsOutcome, subdued: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
    let summary = dns_text(outcome);
    let failed = dns_failed(outcome);
    text(summary)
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
fn uptime_text(secs: Option<u64>) -> String {
    match secs {
        None => "读取中…".to_owned(),
        Some(secs) if secs >= 3600 => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
        Some(secs) if secs >= 60 => format!("{}m {:02}s", secs / 60, secs % 60),
        Some(secs) => format!("{secs}s"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Listener {
    Listening,
    Inactive,
    Unknown,
    Failed,
}

impl Listener {
    fn label(self) -> &'static str {
        match self {
            Self::Listening => "监听中",
            Self::Inactive => "未监听",
            Self::Unknown => "监听状态未知",
            Self::Failed => "绑定失败",
        }
    }

    fn dot(self) -> impl IntoElement {
        let role = match self {
            Self::Listening => VisualRole::Success,
            Self::Inactive => VisualRole::Muted,
            Self::Unknown => VisualRole::Warning,
            Self::Failed => VisualRole::Destructive,
        };
        view()
            .size(px(8.0))
            .rounded_full()
            .flex_shrink_0()
            .bg(move || role_color(role))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LocalPorts {
    socks: (u16, Listener),
    http: (u16, Listener),
    unidentified_failure: bool,
}

fn local_ports() -> Memo<LocalPorts> {
    use crate::session::PortIssue;
    let session = use_context::<KernelSession>().expect("KernelSession");
    let data = use_context::<DataStore>().expect("DataStore");
    computed(move || {
        let settings = data.settings();
        let issue = session.port_issue();
        let phase = session.phase();
        let endpoint = |configured, live: Option<u16>, failure| {
            if matches!(phase, Phase::Stopping | Phase::StopUnconfirmed(_)) {
                (live.unwrap_or(configured), Listener::Unknown)
            } else if let Some(port) = live.filter(|_| phase == Phase::Running) {
                (port, Listener::Listening)
            } else if issue == Some(failure) {
                (configured, Listener::Failed)
            } else {
                (configured, Listener::Inactive)
            }
        };
        LocalPorts {
            socks: endpoint(
                settings.socks_port,
                session.socks_port(),
                PortIssue::Socks(settings.socks_port),
            ),
            http: endpoint(
                settings.http_port,
                session.http_port(),
                PortIssue::Http(settings.http_port),
            ),
            unidentified_failure: issue == Some(PortIssue::Unknown),
        }
    })
}

fn port_summary(ports: Memo<LocalPorts>) -> AnyElement {
    dynamic(move || {
        let ports = ports.get();
        let states = [ports.socks.1, ports.http.1];
        let (status, label) = if states.contains(&Listener::Unknown) {
            (Listener::Unknown, Listener::Unknown.label())
        } else if ports.unidentified_failure || states.contains(&Listener::Failed) {
            (Listener::Failed, "端口异常")
        } else {
            match states.iter().filter(|s| **s == Listener::Listening).count() {
                2 => (Listener::Listening, "2 个监听中"),
                1 => (Listener::Listening, "1 个监听中"),
                _ => (Listener::Inactive, "未监听"),
            }
        };
        view()
            .test_id("console-section-summary")
            .flex_row()
            .items_center()
            .gap_2()
            .child(status.dot())
            .child(
                text(label)
                    .ui_hint()
                    .tabular_nums()
                    .text_color(|| theme().muted_foreground),
            )
            .into_element()
    })
    .into_element()
}

fn fact_ports(ports: Memo<LocalPorts>) -> AnyElement {
    let toasts = use_context::<Toasts>().expect("Toasts");
    dynamic(move || {
        let ports = ports.get();
        view()
            .px(px(CONTENT_INSET))
            .pt_2()
            .pb_2()
            .flex_row()
            .gap_2()
            .child(listen_chip("SOCKS", ports.socks, &toasts))
            .child(listen_chip("HTTP", ports.http, &toasts))
            .into_element()
    })
    .into_element()
}

fn listen_chip(
    protocol: &'static str,
    (port, status): (u16, Listener),
    toasts: &Toasts,
) -> impl IntoElement {
    let address = format!("127.0.0.1:{port}");
    let label = format!("复制 {protocol} 地址 {address}，{}", status.label());
    let hint = format!("{address} · {} · 点击复制", status.label());
    let (copy, copied) = address_copy(address, "本地地址", toasts);
    crate::ui::small_action(copy)
        .test_id(if protocol == "SOCKS" {
            "port-socks"
        } else {
            "port-http"
        })
        .accessibility_label(label)
        .tooltip(crate::ui::reading_tooltip(hint).placement(Placement::Top))
        .flex_1()
        .min_w_0()
        .min_h(px(36.0))
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .child(status.dot())
        .child(
            text(protocol)
                .text_xs()
                .min_w(px(44.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(port.to_string())
                .flex_1()
                .whitespace_nowrap()
                .font_family(mono_family)
                .tabular_nums()
                .ui_label()
                .text_color(|| theme().foreground),
        )
        .child(crate::ui::icons::copy_indicator(copied))
}

#[cfg(not(target_arch = "wasm32"))]
fn kernel_meta() -> impl IntoElement {
    let updater = use_context::<crate::updater::Updater>().expect("Updater context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let installed = updater.clone();
    let running = session.clone();
    when(
        move || {
            running.phase() == Phase::Running
                || !matches!(
                    installed.installed(),
                    crate::updater::InstalledKernel::Unknown
                        | crate::updater::InstalledKernel::Missing
                )
        },
        move || {
            let updater = updater.clone();
            let session = session.clone();
            let version_line = session.clone();
            let problem = updater.clone();
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px(px(CONTENT_INSET))
                .pb_2()
                .child(when(
                    {
                        let updater = updater.clone();
                        move || {
                            !matches!(
                                updater.installed(),
                                crate::updater::InstalledKernel::Unknown
                                    | crate::updater::InstalledKernel::Missing
                            )
                        }
                    },
                    move || {
                        let updater = updater.clone();
                        text(move || {
                            let installed = updater.installed();
                            match &installed {
                                crate::updater::InstalledKernel::Found { version, .. } => {
                                    format!("XUN v{version}")
                                }
                                crate::updater::InstalledKernel::Unusable { .. } => {
                                    crate::updater::describe_installed(&installed)
                                }
                                crate::updater::InstalledKernel::Missing
                                | crate::updater::InstalledKernel::Unknown => String::new(),
                            }
                        })
                        .test_id("console-kernel-meta")
                        .text_size(px(crate::ui::TYPE_MICRO))
                        .font_family(mono_family)
                        .letter_spacing(px(0.2))
                        .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(when(
                    move || {
                        matches!(
                            problem.installed(),
                            crate::updater::InstalledKernel::Unusable { .. }
                        )
                    },
                    || kernel_maintenance_button(crate::ConnectionMenu::InspectProblem),
                ))
                .child(when(move || version_line.phase() == Phase::Running, {
                    move || {
                        let line = session.clone();
                        text(move || format!("已运行 {}", uptime_text(line.uptime_secs())))
                            .test_id("console-kernel-uptime")
                            .text_size(px(crate::ui::TYPE_MICRO))
                            .font_family(mono_family)
                            .letter_spacing(px(0.2))
                            .text_color(move || theme().muted_foreground)
                    }
                }))
        },
    )
}

fn choices() -> impl IntoElement {
    let proxy =
        use_context::<crate::proxy::ProxyService>().expect("ProxyService context 由 App 提供");
    view()
        .test_id("console-choices")
        .w_full()
        .max_w(px(STAGE_MAIN_W))
        .flex_col()
        .gap_1()
        .child(super::system_proxy::leftover_banner(proxy))
        .child(
            card()
                .w_full()
                .flex_col()
                .overflow_hidden()
                .child(routing_choice())
                .child(crate::ui::divider())
                .child(super::sysproxy_choice()),
        )
}

fn routing_choice() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");

    let sub_data = data.clone();
    let sub_flow = flow.clone();
    let mode_data = data.clone();
    let mode_flow = flow.clone();
    let busy_flow = flow.clone();
    let busy_session = session.clone();
    let warning_session = session.clone();
    let checking = signal(false);
    let modes = crate::ui::segmented_choice(
        "分流",
        [
            (RoutingMode::Global, "全局", "全局代理"),
            (RoutingMode::Rules, "规则", "规则模式"),
            (RoutingMode::Direct, "直连", "直连"),
        ],
        move || match mode_flow.pending().map(|p| p.intent) {
            Some(crate::switch::SwitchIntent::Routing { previous, .. }) => previous,
            _ => mode_data.settings().routing.mode,
        },
        move || !checking.get() && !busy_flow.configuration_busy(&busy_session),
        move |mode| {
            if checking.get()
                || flow.configuration_busy(&session)
                || data.settings().routing.mode == mode
            {
                return;
            }
            if mode != RoutingMode::Rules {
                apply_routing_mode(&data, &session, &flow, &toasts, mode);
                return;
            }
            let mut candidate = data.kernel_config();
            candidate.routing.mode = mode;
            let (data, session, flow, toasts) =
                (data.clone(), session.clone(), flow.clone(), toasts.clone());
            checking.set(true);
            spawn(async move {
                let result =
                    crate::switch::verify_candidate(&data, &session, &flow, &candidate).await;
                checking.set(false);
                match result {
                    Ok(_) => apply_routing_mode(&data, &session, &flow, &toasts, mode),
                    Err(reason) => toasts.failure("分流切换失败", reason),
                }
            });
        },
    );

    view()
        .test_id("console-routing-choice")
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(CONTENT_INSET))
        .py(move || px(row_pad()))
        .child(crate::ui::icon_dynamic(IconName::Routing, 16.0, || {
            theme().muted_foreground
        }))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(text("分流").ui_section().text_color(|| theme().foreground))
                        .child(crate::ui::quiet_button("编辑规则…", move || {
                            nav.open_settings_at(crate::nav::SettingsSection::Routing)
                        })),
                )
                .child(dynamic(move || {
                    let (mut caption, applying) = if checking.get() {
                        ("正在校验规则…".to_owned(), true)
                    } else {
                        routing_caption(&sub_data, &sub_flow)
                    };
                    if !applying && warning_session.phase() == Phase::Running {
                        caption.push_str(" · 切换将重启内核");
                    }
                    text(caption)
                        .test_id("console-routing-sub")
                        .ui_hint()
                        .tabular_nums()
                        .text_color(move || {
                            if applying {
                                warning_color()
                            } else {
                                theme().muted_foreground
                            }
                        })
                        .into_element()
                })),
        )
        .child(
            view()
                .test_id("console-routing-segments")
                .flex_shrink_0()
                .child(modes),
        )
}

fn routing_caption(data: &DataStore, flow: &SwitchFlow) -> (String, bool) {
    let routing = data.settings().routing;
    let applying = flow
        .pending()
        .is_some_and(|p| matches!(p.intent, crate::switch::SwitchIntent::Routing { .. }));
    let base = match routing.mode {
        RoutingMode::Rules => {
            let mut block = 0;
            let mut direct = 0;
            let mut proxy_n = 0;
            for rule in routing.active_rules() {
                match rule.action {
                    xrz_model::RuleAction::Block => block += 1,
                    xrz_model::RuleAction::Direct => direct += 1,
                    xrz_model::RuleAction::Proxy => proxy_n += 1,
                }
            }
            let mut summary = format!("{} 条规则", block + direct + proxy_n);
            for (action, count) in [("拦截", block), ("直连", direct), ("代理", proxy_n)] {
                if count > 0 {
                    summary.push_str(&format!(" · {action} {count}"));
                }
            }
            summary
        }
        other => other.detail().to_owned(),
    };
    let caption = if applying {
        format!("正在切换到{}，等待内核确认…", routing.mode.label())
    } else {
        base
    };
    (caption, applying)
}

fn apply_routing_mode(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    toasts: &Toasts,
    mode: RoutingMode,
) {
    use crate::switch::{ConfigApply, SwitchIntent, plan_config_apply};
    if flow.configuration_busy(session) {
        return;
    }
    let previous = data.settings().routing.mode;
    if previous == mode {
        return;
    }
    if let Err(error) = data.set_routing_mode(mode) {
        toasts.failure("保存分流档位失败", error);
        return;
    }
    if plan_config_apply(&session.phase(), flow.pending().is_some()) == ConfigApply::SaveOnly {
        toasts.info(format!("分流已切换 · {}，下次连接时生效", mode.label()));
        return;
    }
    let intent = SwitchIntent::Routing {
        previous,
        applied: mode,
    };
    if let Err(message) = flow.restart(data, session, intent) {
        if let Err(error) = data.set_routing_mode(previous) {
            toasts.failure(
                "分流切换失败，且档位还原失败",
                format!("{message}；还原失败：{error}"),
            );
            return;
        }
        toasts.failure(format!("分流切换失败 · {}", mode.label()), message);
    }
}

pub(crate) fn format_rate(bytes_per_sec: f64) -> String {
    if bytes_per_sec >= 1024.0 * 1024.0 {
        format!("{:.1} MiB/s", bytes_per_sec / (1024.0 * 1024.0))
    } else if bytes_per_sec >= 1024.0 {
        format!("{:.1} KiB/s", bytes_per_sec / 1024.0)
    } else {
        format!("{bytes_per_sec:.0} B/s")
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} GiB", b / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MiB", b / (1024.0 * 1024.0))
    } else if b >= 1024.0 {
        format!("{:.1} KiB", b / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod section_keyboard_tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;

    #[component]
    fn UnconfirmedFixture() -> impl IntoElement {
        nsh_core::element::desktop::window().id("main").content(|| {
            let session = KernelSession::start();
            session.apply(crate::session::KernelEvent::StateChanged(
                Phase::StopUnconfirmed("进程可能仍在运行".into()),
            ));
            provide_context(crate::updater::Updater::new(session.exit_gate()));
            let phase = session.phase();
            provide_context(session);
            provide_context(DataStore::open_in(
                &std::env::temp_dir().join(xrz_model::Node::new_id()),
            ));
            provide_context(SwitchFlow::new());
            provide_context(Nav::new());
            let report = ProbeState::Done(xrz_core::connectivity::ProbeReport {
                icmp: PingOutcome::Skipped,
                tcp: TcpOutcome::Refused,
                tunnel: None,
                tunnel_probes_exit: false,
            });
            view()
                .flex_col()
                .child(state_band())
                .child(port_summary(local_ports()))
                .child(layer_readings(&report, &phase, || false))
        })
    }

    #[test]
    fn unconfirmed_stop_has_a_dedicated_retry_without_a_selected_node() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<UnconfirmedFixture>()))
            .map_err(|error| error.to_string())?;
        let wait = Duration::from_secs(5);
        app.wait_for_within("停止未确认", wait)?;
        app.wait_for_within("进程可能仍在运行", wait)?;
        app.wait_for_within("监听状态未知", wait)?;
        app.wait_for_within("text:未检测", wait)?;
        assert_eq!(app.screen().count("text:未运行")?, 0);
        assert!(!app.screen().enabled("id:console-bigswitch")?);
        app.press("role:button[重试停止内核]")?;
        app.wait_for_within("停止中", wait)?;
        app.wait_for_gone("id:retry-kernel-stop", wait)?;
        assert_eq!(app.screen().count("已停止")?, 0);
        Ok(())
    }

    #[component]
    fn SectionFixture() -> impl IntoElement {
        nsh_core::element::desktop::window().id("main").content(|| {
            view().child(collapsible_section(
                "section",
                "section-head",
                "测试",
                signal(None),
                || false,
                || text("摘要").into_element(),
                || text("内容").into_element(),
            ))
        })
    }

    #[test]
    fn tab_enter_and_space_toggle_section() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<SectionFixture>());
        config.environment.os = nsh_core::platform::Os::Windows;
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for_within("id:section-head", Duration::from_secs(10))?;
        app.press_key("tab")?;
        app.press_key("enter")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:section-head")?
                .expanded,
            Some(true)
        );
        assert_eq!(app.screen().count("text:内容")?, 1);
        app.press_key("space")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:section-head")?
                .expanded,
            Some(false)
        );
        assert_eq!(app.screen().count("text:内容")?, 0);
        Ok(())
    }
}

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

#[cfg(test)]
mod uptime_tests {
    use super::uptime_text;

    #[test]
    fn uptime_reads_in_human_units_and_never_invents_numbers() {
        assert_eq!(uptime_text(None), "读取中…");
        assert_eq!(uptime_text(Some(9)), "9s");
        assert_eq!(uptime_text(Some(90)), "1m 30s");
        assert_eq!(uptime_text(Some(3_725)), "1h 02m");
    }
}
