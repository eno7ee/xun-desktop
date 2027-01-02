mod receipt;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod stability_tests;
use super::desktop::{ContentProps, StageProps};
use receipt::fact_latency;
use std::rc::Rc;

use nsh_base::{switch, theme};
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::nav::Nav;
use crate::session::{KernelSession, Phase, PortIssue};
use crate::switch::SwitchFlow;
use crate::ui::accent::{accent_primary, accent_primary_foreground, accent_primary_hover};
use crate::ui::compact_height as compact;
use crate::ui::toast::clipboard_feedback;
use crate::ui::{
    CONTENT_INSET, IconName, SWITCH_GROUP, Toasts, Typography, VisualRole, card, compact_button,
    compact_icon_button, default_button, info_label, info_row, mono_family, motion, primary_button,
    primary_focus, radius_tile, role_color, section_button, switch_thumb_color,
    switch_thumb_unavailable_color, switch_track_color, switch_track_focus_color,
    switch_track_hover_color, warning_color,
};
use xrz_model::RoutingMode;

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
const COMPACT_STATUS_WIDTH: f32 = 168.0;
pub(super) const FEEDBACK_HEIGHT: f32 = 72.0;

pub(super) fn band_pad() -> f32 {
    if compact() { COMPACT_PAD } else { BAND_PAD }
}

fn stage_top_pad(viewport: f32, content: f32) -> f32 {
    let pad = band_pad();
    let base = if compact() {
        STAGE_CENTER_HEIGHT_COMPACT
    } else {
        STAGE_CENTER_HEIGHT
    };
    let free = (viewport - pad - stack_gap() - base) / 2.0;
    (pad + free.max(0.0)).min((viewport - content - 9.0).max(0.0))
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

pub fn stage(stats_open: Signal<Option<bool>>, split: Memo<bool>) -> impl IntoElement {
    let viewport = signal(0.0);
    let measured = signal(0.0);
    let feedback_overflow = signal(0.0);
    let collapsed_height = signal(0.0);
    effect(move || {
        let height = measured.get() - feedback_overflow.get();
        if !stats_open.get_untracked().unwrap_or(false) {
            collapsed_height.set(height);
        }
    });
    let main = stage_main(stats_open, split, feedback_overflow)
        .on_layout(move |frame: &Bounds<Points>| measured.set(frame.size.height.0));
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
                        .pt(move || px(stage_top_pad(viewport.get(), collapsed_height.get())))
                        .pb(px(8.0))
                        .child(main),
                ),
        )
        .child(
            view()
                .test_id("console-choices-slot")
                .flex_shrink_0()
                .w_full()
                .flex_row()
                .justify_center()
                .child(
                    match use_context::<StageProps>().and_then(|p| p.choices.get()) {
                        Some(slot) => slot
                            .element()
                            .w_full()
                            .max_w(px(STAGE_MAIN_W))
                            .into_element(),
                        None => choices().into_element(),
                    },
                ),
        )
}

fn stage_main(
    stats_open: Signal<Option<bool>>,
    split: Memo<bool>,
    feedback_overflow: Signal<f32>,
) -> View {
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
                .child(state_band(feedback_overflow))
                .child(
                    when(
                        move || needs_first_node.get(),
                        move || when(move || !split.get(), empty_guidance),
                    )
                    .otherwise(move || {
                        match use_context::<StageProps>().and_then(|p| p.profile.get()) {
                            Some(slot) => slot.element().w_full().into_element(),
                            None => profile_surface(stats_open).into_element(),
                        }
                    }),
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

fn feedback_height() -> f32 {
    if compact() {
        crate::ui::COMPACT_CONTROL_HEIGHT
    } else {
        FEEDBACK_HEIGHT
    }
}

fn state_band(overflow: Signal<f32>) -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    #[cfg(not(target_arch = "wasm32"))]
    let missing = {
        let updater = use_context::<crate::updater::Updater>().expect("Updater");
        let phase = session.clone();
        computed(move || {
            !phase.phase().may_have_process()
                && matches!(
                    updater.installed(),
                    crate::updater::InstalledKernel::Missing
                )
        })
    };
    #[cfg(target_arch = "wasm32")]
    let missing = computed(|| false);
    let phase = session.clone();
    let failed = computed(move || {
        !missing.get() && matches!(phase.phase(), Phase::Failed(..) | Phase::StopUnconfirmed(_))
    });
    let feedback = feedback_slot(session.clone(), move || failed.get() || missing.get())
        .on_layout(move |frame: &Bounds<Points>| {
            overflow.set((frame.size.height.0 - feedback_height()).max(0.0));
        })
        .child(when(move || failed.get(), failure_actions));
    #[cfg(not(target_arch = "wasm32"))]
    let feedback = feedback.child(when(move || missing.get(), kernel_missing_guidance));
    view()
        .test_id("console-state-band")
        .flex_shrink(0.0)
        .w_full()
        .flex_col()
        .px(px(CONTENT_INSET))
        .py(move || px(if compact() { 0.0 } else { 4.0 }))
        .child(state_block(session, data, feedback))
}

pub(super) fn private_state_block(session: KernelSession, data: DataStore) -> impl IntoElement {
    let phase = session.clone();
    let retry = session.clone();
    let unconfirmed = computed(move || matches!(phase.phase(), Phase::StopUnconfirmed(_)));
    let feedback = feedback_slot(session.clone(), move || unconfirmed.get()).child(when(
        move || unconfirmed.get(),
        move || view().items_center().child(retry_stop(retry.clone())),
    ));
    state_block(session, data, feedback)
}

fn state_block(session: KernelSession, data: DataStore, feedback: View) -> impl IntoElement {
    let controls = match use_context::<StageProps>().and_then(|p| p.controls.get()) {
        Some(slot) => slot.element().w_full().into_element(),
        None => view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(|| px(if compact() { 12.0 } else { 8.0 }))
            .child(toggle_control(session.clone(), data))
            .child(status_control(session))
            .into_element(),
    };
    view()
        .test_id("console-state-block")
        .gap_1()
        .flex_col()
        .child(controls)
        .child(feedback)
}

fn toggle_control(session: KernelSession, data: DataStore) -> impl IntoElement {
    view()
        .w(|| {
            if compact() {
                Length::from(px(SWITCH_W))
            } else {
                Length::from(relative(1.0))
            }
        })
        .items_center()
        .child(big_switch(session, data))
}

fn status_control(session: KernelSession) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .min_w(|| px(if compact() { COMPACT_STATUS_WIDTH } else { 0.0 }))
        .gap_2()
        .child(crate::ui::micro_label_zh("内核"))
        .child(phase_word(session))
}

fn feedback_slot(session: KernelSession, has_actions: impl Fn() -> bool + 'static) -> View {
    let strip = session.clone();
    let phase = session.clone();
    let with_actions = computed(move || phase.phase() == Phase::Starting || has_actions());
    let phase = session.clone();
    view()
        .test_id("console-state-feedback")
        .min_h(|| px(feedback_height()))
        .justify_center()
        .items_center()
        .gap_1()
        .child(when(
            || !compact(),
            move || {
                view()
                    .w_full()
                    .max_w(px(280.0))
                    .flex_row()
                    .child(super::signal_strip::strip(strip.clone(), with_actions))
            },
        ))
        .child(when(
            move || phase.phase() == Phase::Starting && phase.start_step().is_some(),
            move || {
                let step = session.clone();
                let installing = session.clone();
                let cancel = session.clone();
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        text(move || step.start_step().map_or("", |s| s.label()))
                            .test_id("console-start-step")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(when(
                        move || installing.install_stage().is_none(),
                        move || {
                            let cancel = cancel.clone();
                            compact_button("取消启动", || true, move || cancel.cancel_start())
                                .test_id("cancel-kernel-start")
                        },
                    ))
            },
        ))
}

fn retry_stop(session: KernelSession) -> impl IntoElement {
    let ready = session.clone();
    compact_button(
        "重试停止内核",
        move || !ready.is_exiting() && ready.install_stage().is_none(),
        move || session.stop_kernel(),
    )
    .test_id("retry-kernel-stop")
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
    summary: impl Fn() -> AnyElement + Copy + 'static,
    action: impl Fn() -> AnyElement + 'static,
    body: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let open = move || override_open.get().unwrap_or(false);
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
            view()
                .flex_row()
                .items_center()
                .child(
                    section_button(|| 0.0)
                        .flex_1()
                        .min_w_0()
                        .test_id(head_id)
                        .accessibility_label(move || Some(hint()))
                        .expandable(true)
                        .expanded(open)
                        .on_press(move |_: &nsh_ui::PressEvent| {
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
                .child(when(move || !open(), action)),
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
fn kernel_missing_guidance() -> AnyElement {
    if let Some(slot) = use_context::<StageProps>().and_then(|p| p.missing.get()) {
        return slot.element().w_full().into_element();
    }
    view()
        .test_id("console-kernel-missing")
        .flex_row()
        .justify_center()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            text("未安装内核")
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
        .child(install_button())
        .into_element()
}

#[cfg(not(target_arch = "wasm32"))]
fn install_button() -> impl IntoElement {
    kernel_maintenance_button(crate::ConnectionMenu::Install)
        .flex_row_reverse()
        .child(crate::ui::icon_dynamic(IconName::Kernel, 16.0, || {
            theme().muted_foreground
        }))
}

#[cfg(not(target_arch = "wasm32"))]
fn kernel_maintenance_button(kind: crate::ConnectionMenu) -> nsh_ui::ButtonElement {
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

fn first_node_button() -> impl IntoElement {
    let editor = use_context::<crate::import_dialog::EditSession>().expect("EditSession");
    primary_button("导入节点…", || true, move || editor.begin_import())
}

#[component]
pub fn ImportNodeButton() -> impl IntoElement {
    first_node_button()
}

fn empty_guidance() -> AnyElement {
    if let Some(slot) = use_context::<StageProps>().and_then(|p| p.first_node.get()) {
        return slot.element().w_full().into_element();
    }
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
        .child(first_node_button())
        .into_element()
}

fn unselected_guidance(nav: Nav) -> AnyElement {
    if let Some(slot) = use_context::<StageProps>().and_then(|p| p.unselected.get()) {
        return slot.element().w_full().into_element();
    }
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
        .child(select_node_button(nav))
        .into_element()
}

fn select_node_button(nav: Nav) -> impl IntoElement {
    default_button("选择节点…", || true, move || nav.request_quick_switch())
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

fn failure_actions() -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    let data = use_context::<DataStore>().expect("DataStore");
    dynamic(move || {
        let mut row = view()
            .test_id("console-failure-actions")
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_2();
        let retry = matches!(session.phase(), Phase::StopUnconfirmed(_));
        let issue = session.port_issue_for(&data.settings());
        if retry {
            row = row
                .child(crate::ui::meta_text("进程可能仍在运行"))
                .child(retry_stop(session.clone()));
        } else if let Some(issue) = issue {
            let label = match issue {
                PortIssue::Socks(_) => "检查 SOCKS5 端口…",
                PortIssue::Http(_) => "检查 HTTP 端口…",
                PortIssue::Unknown => "检查入站端口…",
            };
            row = row.child(
                compact_icon_button(label, IconName::Plug, false, move || nav.repair_port(issue))
                    .test_id("repair-port"),
            );
        }
        row.child(compact_icon_button(
            "查看诊断…",
            IconName::Logs,
            retry || issue.is_some(),
            move || {
                nav.open_settings_at(crate::nav::SettingsSection::Diagnostics);
            },
        ))
    })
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
                    .tooltip(crate::ui::hover_tooltip(name))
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
                .on_press(move |_: &nsh_ui::PressEvent| {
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
    crate::ui::button_shell()
        .test_id("console-node-addr")
        .px_2()
        .min_w_0()
        .max_w(relative(1.0))
        .flex_shrink(1.0)
        .flex_row()
        .items_center()
        .gap_1()
        .py_1()
        .rounded(move || px(radius_tile()))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.bg(move || theme().accent.opacity(0.7)))
        .transition_colors()
        .duration(motion::feedback)
        .on_press(move |_: &nsh_ui::PressEvent| copy())
        .accessibility_label(label)
        .child(
            view()
                .min_w_0()
                .flex_shrink(1.0)
                .flex_row()
                .tooltip(crate::ui::hover_tooltip(address))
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
    view()
        .test_id("console-facts")
        .w_full()
        .flex_col()
        .gap_1()
        .child(fact_latency())
        .child(super::traffic_tape::panel())
        .child(port_section(stats_open))
}

fn port_section(stats_open: Signal<Option<bool>>) -> impl IntoElement {
    let ports = local_ports();
    let nav = use_context::<Nav>().expect("Nav");
    collapsible_section(
        "console-section-stats",
        "console-section-stats-head",
        "本地端口",
        stats_open,
        move || port_summary(ports),
        move || port_edit(ports, nav),
        move || fact_ports(ports),
    )
}

pub(super) fn register(registry: &mut Registry) {
    registry
        .register::<KernelToggle>()
        .register::<KernelStatus>()
        .register::<ChooseNode>()
        .register::<InstallKernel>()
        .register::<CurrentNode>()
        .register::<ProbeReceipt>()
        .register::<TrafficTape>()
        .register::<LocalListeners>()
        .register::<ProxyWarning>()
        .register::<ChoiceCard>()
        .register::<RoutingChoice>()
        .register::<ChoiceDivider>()
        .register::<SystemProxyChoice>();
}

#[component]
pub fn KernelToggle() -> impl IntoElement {
    toggle_control(
        use_context().expect("KernelSession"),
        use_context().expect("DataStore"),
    )
}

#[component]
pub fn KernelStatus() -> impl IntoElement {
    status_control(use_context().expect("KernelSession"))
}

#[component]
pub fn ChooseNode() -> impl IntoElement {
    select_node_button(use_context().expect("Nav"))
}

#[component]
pub fn InstallKernel() -> impl IntoElement {
    #[cfg(not(target_arch = "wasm32"))]
    {
        install_button()
    }
    #[cfg(target_arch = "wasm32")]
    {
        view().hidden()
    }
}

#[component]
pub fn CurrentNode() -> impl IntoElement {
    node_identity()
}

#[component]
pub fn ProbeReceipt() -> impl IntoElement {
    fact_latency()
}

#[component]
pub fn TrafficTape() -> impl IntoElement {
    super::traffic_tape::panel()
}

#[component]
pub fn LocalListeners() -> impl IntoElement {
    port_section(
        use_context::<super::PortDisclosure>()
            .expect("PortDisclosure")
            .0,
    )
}

#[component]
pub fn ProxyWarning() -> impl IntoElement {
    super::system_proxy::leftover_banner(use_context().expect("ProxyService"))
}

#[component]
pub fn ChoiceCard(props: ContentProps) -> impl IntoElement {
    card()
        .w_full()
        .flex_col()
        .overflow_hidden()
        .child(props.children)
}

#[component]
pub fn RoutingChoice() -> impl IntoElement {
    routing_control()
}

#[component]
pub fn ChoiceDivider() -> impl IntoElement {
    crate::ui::divider()
}

#[component]
pub fn SystemProxyChoice() -> impl IntoElement {
    super::sysproxy_choice()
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
    issue: Option<PortIssue>,
}

fn local_ports() -> Memo<LocalPorts> {
    let session = use_context::<KernelSession>().expect("KernelSession");
    let data = use_context::<DataStore>().expect("DataStore");
    computed(move || {
        let settings = data.settings();
        let issue = session.port_issue_for(&settings);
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
            issue,
        }
    })
}

pub(super) fn local_port_menu(nav: Option<Nav>) -> impl IntoElement {
    let ports = local_ports();
    let toasts = use_context::<Toasts>().expect("Toasts");
    nsh_ui::popover()
        .placement(Placement::Top)
        .align(Align::End)
        .trigger(compact_button("本地端口", || true, || {}).test_id("local-port-options"))
        .child(
            view()
                .flex_col()
                .gap_2()
                .child(dynamic(move || {
                    let ports = ports.get();
                    view().flex_col().gap_2().children(
                        [("SOCKS5", ports.socks), ("HTTP", ports.http)].map(
                            |(protocol, (port, status))| {
                                let address = format!("127.0.0.1:{port}");
                                let label =
                                    format!("复制 {protocol} 地址 {address}，{}", status.label());
                                let (copy, copied) =
                                    address_copy(address.clone(), "本地地址", &toasts);
                                crate::ui::small_action(copy)
                                    .accessibility_label(label)
                                    .flex_col()
                                    .items_start()
                                    .child(
                                        text(format!("{protocol} · {} · 点击复制", status.label()))
                                            .ui_hint()
                                            .text_color(|| theme().muted_foreground),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                text(address)
                                                    .font_family(mono_family)
                                                    .ui_label()
                                                    .text_color(|| theme().popover_foreground),
                                            )
                                            .child(crate::ui::icons::copy_indicator(copied)),
                                    )
                            },
                        ),
                    )
                }))
                .child(
                    compact_button(
                        "修改端口",
                        move || nav.is_some(),
                        move || {
                            if let Some(nav) = nav.filter(|nav| !nav.sharing()) {
                                match ports.get_untracked().issue {
                                    Some(issue @ (PortIssue::Http(_) | PortIssue::Socks(_))) => {
                                        nav.repair_port(issue)
                                    }
                                    _ => nav.open_settings_at(crate::nav::SettingsSection::Network),
                                }
                            }
                        },
                    )
                    .test_id("open-local-ports"),
                ),
        )
}

fn port_edit(ports: Memo<LocalPorts>, nav: Nav) -> AnyElement {
    dynamic(move || {
        let issue = ports.get().issue?;
        let label = match issue {
            PortIssue::Http(_) => "修改 HTTP 端口",
            PortIssue::Socks(_) => "修改 SOCKS5 端口",
            PortIssue::Unknown => return None,
        };
        let side = || {
            px(if compact() {
                24.0
            } else {
                crate::ui::COMPACT_CONTROL_HEIGHT
            })
        };
        Some(
            crate::ui::small_icon_button(label, move || nav.repair_port(issue))
                .test_id("edit-failed-port")
                .mr(px(CONTENT_INSET))
                .w(side)
                .h(side)
                .child(crate::ui::icon_dynamic(IconName::Edit, 16.0, || {
                    theme().muted_foreground
                })),
        )
    })
    .into_element()
}

fn port_summary(ports: Memo<LocalPorts>) -> AnyElement {
    dynamic(move || {
        let ports = ports.get();
        let states = [ports.socks.1, ports.http.1];
        let (status, label) = if states.contains(&Listener::Unknown) {
            (Listener::Unknown, Listener::Unknown.label().to_owned())
        } else if let Some(issue) = ports.issue {
            let label = match issue {
                PortIssue::Http(port) => format!("HTTP {port} 绑定失败"),
                PortIssue::Socks(port) => format!("SOCKS5 {port} 绑定失败"),
                PortIssue::Unknown => "绑定失败".to_owned(),
            };
            (Listener::Failed, label)
        } else {
            match states.iter().filter(|s| **s == Listener::Listening).count() {
                2 => (Listener::Listening, "2 个监听中".to_owned()),
                1 => (Listener::Listening, "1 个监听中".to_owned()),
                _ => (Listener::Inactive, "未监听".to_owned()),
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
        .tooltip(crate::ui::action_tooltip(hint))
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
                        .text_xs()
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
                            .text_xs()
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
                .child(routing_control())
                .child(crate::ui::divider())
                .child(super::sysproxy_choice()),
        )
}

fn routing_control() -> impl IntoElement {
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
        RoutingMode::Rules => format!(
            "{} 条规则 · 其余{}",
            routing.active_rules().count(),
            routing.default_outbound.label()
        ),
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
    use crate::probes::ProbeState;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::time::Duration;
    use xrz_core::connectivity::{PingOutcome, TcpOutcome};

    #[component]
    fn UnconfirmedFixture() -> impl IntoElement {
        nsh_core::element::desktop::window().id("main").content(|| {
            let session = KernelSession::start();
            session.apply(crate::session::KernelEvent::StateChanged(
                Phase::StopUnconfirmed("进程可能仍在运行".into()),
            ));
            provide_context(crate::updater::Updater::with_initial(
                session.exit_gate(),
                crate::updater::InstalledKernel::Unknown,
            ));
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
                .child(state_band(signal(0.)))
                .child(port_summary(local_ports()))
                .child(receipt::layer_readings(&report, &phase, || false))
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
                || text("摘要").into_element(),
                || view().into_element(),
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
