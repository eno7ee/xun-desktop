mod report;
mod snapshot;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use nsh_base::{alert_dialog, theme};
use nsh_core::prelude::*;
use xrz_core::logs::STDERR_PREFIX;
use xrz_model::LogLevel;
use xrz_model::settings::ProbeMode;

use crate::data::DataStore;
use crate::events::{EventKind, Events, SessionEvent};
use crate::session::KernelSession;
use crate::switch::SwitchFlow;

use super::shared::setting_group;
use crate::ui::accent::accent_primary;
use crate::ui::{
    IconName, Toasts, Typography, copy_with_toast, destructive_color, empty_state, footer_meta,
    mono_family, quiet_button, static_button, success_color, warning_color,
};

const LOG_CHOICES: [(LogLevel, &str); 4] = [
    (LogLevel::Debug, "调试"),
    (LogLevel::Info, "信息"),
    (LogLevel::Warning, "警告"),
    (LogLevel::Error, "错误"),
];

fn log_level_choices(value: Signal<LogLevel>) -> impl IntoElement {
    super::shared::choice_group(
        "记录级别",
        LOG_CHOICES,
        move || value.get(),
        move |level| value.set(level),
    )
}

fn probe_mode_choices(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let source = data.clone();
    crate::ui::radio_chips(
        "探测档位",
        [
            (ProbeMode::Full, ProbeMode::Full.label()),
            (ProbeMode::Quick, ProbeMode::Quick.label()),
            (ProbeMode::TunnelExit, ProbeMode::TunnelExit.label()),
        ],
        move || source.display_preferences().probe.mode,
        || true,
        move |mode| {
            data.request_preference(crate::data::Preference::Probe(mode), &toasts);
        },
    )
    .w(px(super::shared::CHOICE_WIDTH))
    .max_w(relative(1.0))
    .justify_between()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum DiagnosticTab {
    #[default]
    Overview,
    Events,
    Logs,
    Preferences,
}

use DiagnosticTab as Tab;
pub(super) use report::{
    CopySummary, PreviewReport, failure, probe_group, saved_group, session_group,
};

#[derive(Clone, Copy)]
pub(super) struct DiagnosticsDraft {
    tab: Signal<Tab>,
    failures_only: Signal<bool>,
    query: Signal<String>,
    level: Signal<LevelFilter>,
    log_level: Signal<LogLevel>,
    level_error: Signal<Option<String>>,
}

impl DiagnosticsDraft {
    pub(super) fn new() -> Self {
        let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
        Self {
            tab: signal(Tab::Overview),
            failures_only: signal(false),
            query: signal(String::new()),
            level: signal(LevelFilter::All),
            log_level: signal(untracked(|| data.settings()).log_level),
            level_error: signal(None),
        }
    }

    pub(super) fn log_level_changed(&self, settings: &xrz_model::Settings) -> bool {
        log_level_draft_changed(self.log_level.get(), settings.log_level)
    }

    pub(super) fn open(self, logs: bool) {
        self.tab.set(if logs { Tab::Logs } else { Tab::Overview });
    }
}

fn log_level_draft_changed(current: LogLevel, saved: LogLevel) -> bool {
    current != saved
}

pub fn diagnostics_section(draft: DiagnosticsDraft) -> impl IntoElement {
    view()
        .flex_1()
        .min_h_0()
        .flex_col()
        .gap_3()
        .child(workspace(draft))
        .child(save_preferences(draft))
}

pub(super) fn save_preferences(draft: DiagnosticsDraft) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");

    let DiagnosticsDraft {
        tab,
        log_level,
        level_error,
        ..
    } = draft;

    let save = {
        let (data, session, flow, toasts) =
            (data.clone(), session.clone(), flow.clone(), toasts.clone());
        move |receipt: super::shared::SaveReceipt| {
            let mut values = data.kernel_config();
            values.log_level = log_level.get();
            match crate::switch::apply_kernel_config(&data, &session, &flow, values) {
                Ok(result) => {
                    level_error.set(None);
                    receipt.complete("记录级别", result);
                }
                Err(message) => {
                    level_error.set(Some(message.clone()));
                    toasts.failure("设置保存失败", message);
                }
            }
        }
    };
    let level_dirty = {
        let data = data.clone();
        move || log_level_draft_changed(log_level.get(), data.settings().log_level)
    };
    let label = {
        let session = session.clone();
        let flow = flow.clone();
        move || {
            let plan = crate::switch::plan_config_apply(&session.phase(), flow.pending().is_some());
            if plan == crate::switch::ConfigApply::SaveAndRestart {
                "保存并重启内核"
            } else {
                "保存"
            }
        }
    };

    let dirty = computed(level_dirty);
    when(
        move || tab.get() == Tab::Preferences || dirty.get() || level_error.get().is_some(),
        move || {
            super::shared::save_bar(
                || true,
                label.clone(),
                save.clone(),
                super::shared::SaveError::AboveActions(level_error),
                move || dirty.get(),
                ("记录级别", move |data: &DataStore| {
                    log_level.set(data.settings().log_level)
                }),
            )
        },
    )
}

pub(super) fn workspace(draft: DiagnosticsDraft) -> impl IntoElement {
    prepare(draft);
    let toasts = use_context::<Toasts>().expect("Toasts");
    view()
        .flex_1()
        .min_h_0()
        .flex_col()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(tabs(draft))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(toasts.record_entry())
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(report::copy_summary())
                                .child(report::preview_report()),
                        ),
                ),
        )
        .child(preview_dialog())
        .child(content(draft, None))
}

#[derive(Clone)]
struct ReportState {
    source: snapshot::Sources,
    logs: LogsState,
    preview: report::Preview,
}

pub(super) fn prepare(draft: DiagnosticsDraft) {
    let session = use_context::<KernelSession>().expect("KernelSession");
    let logs = LogsState::from_session(session, draft.query, draft.level);
    let filtered = logs.filtered;
    let source = snapshot::Sources::new(computed(move || filtered.with(|lines| lines.retained)));
    let preview = report::Preview::new();
    provide_context(ReportState {
        source,
        logs,
        preview,
    });
}

pub(super) fn tabs(draft: DiagnosticsDraft) -> impl IntoElement {
    crate::ui::section_tabs(
        "诊断视图",
        draft.tab,
        [
            (Tab::Overview, "概览"),
            (Tab::Events, "事件"),
            (Tab::Logs, "日志"),
            (Tab::Preferences, "偏好"),
        ],
        4.0,
    )
}

pub(super) fn preview_dialog() -> impl IntoElement {
    let state = use_context::<ReportState>().expect("ReportState");
    state.preview.dialog(use_context().expect("Toasts"))
}

pub(super) fn content(
    draft: DiagnosticsDraft,
    render: Option<Renderer<DiagnosticTab>>,
) -> impl IntoElement {
    let source = use_context::<ReportState>().expect("ReportState").source;
    provide_context(report::Overview(computed(move || {
        (draft.tab.get() == Tab::Overview).then(|| source.capture())
    })));
    dynamic(move || {
        let tab = draft.tab.get();
        if let Some(render) = &render {
            return render
                .render("diagnostics", tab)
                .flex_1()
                .min_h_0()
                .into_element();
        }
        match tab {
            Tab::Overview => super::shared::section_scroll(vec![
                failure().into_element(),
                probe_group().into_element(),
                session_group(draft).into_element(),
                saved_group().into_element(),
            ])
            .into_element(),
            Tab::Events => events_view(draft).into_element(),
            Tab::Logs => {
                let logs = use_context::<ReportState>().expect("ReportState").logs;
                logs_card(logs, log_menu()).into_element()
            }
            Tab::Preferences => preferences_view(draft).into_element(),
        }
    })
}

pub(super) fn events_view(draft: DiagnosticsDraft) -> impl IntoElement {
    events_section(use_context().expect("Events"), draft.failures_only)
}

pub(super) fn preferences_view(draft: DiagnosticsDraft) -> impl IntoElement {
    preferences(
        use_context().expect("DataStore"),
        use_context().expect("Toasts"),
        draft.log_level,
    )
}

fn log_menu() -> impl IntoElement {
    let ReportState {
        source,
        logs,
        preview,
    } = use_context().expect("ReportState");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let toasts = use_context::<Toasts>().expect("Toasts");
    let filtered = logs.filtered;

    let copy = {
        let toasts = toasts.clone();
        move || {
            let lines = filtered.with(|f| {
                f.indices
                    .iter()
                    .map(|&index| strip_ansi(&f.lines[index]))
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            if lines.is_empty() {
                toasts.info("没有可复制的日志");
                return;
            }
            let count = lines.lines().count();
            copy_with_toast(
                &toasts,
                lines,
                format!("已复制 {count} 行，内容可能包含敏感信息"),
            );
        }
    };
    let clear = {
        move || {
            let session = session.clone();
            spawn(async move {
                let answer = alert_dialog()
                    .title("清空日志？")
                    .description("包括筛选未显示的日志。清空后无法恢复。")
                    .cancel("cancel", "取消")
                    .destructive("clear", "清空")
                    .show()
                    .await;
                if matches!(answer, Ok(result) if result.action.as_deref() == Some("clear")) {
                    session.clear_logs();
                }
            });
        }
    };

    logs_actions(
        copy,
        clear,
        move || preview.show(&source, &toasts),
        move || !logs.query.get().trim().is_empty() || logs.level.get() != LevelFilter::All,
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, PropEnum)]
pub enum DiagnosticField {
    #[default]
    Search,
    Level,
    Actions,
    Dropped,
    Lines,
    Footer,
    EventFilter,
    EventList,
    LogPreference,
    ProbePreference,
}

#[derive(Clone, Debug, PartialEq, Props)]
pub struct DiagnosticRowProps {
    pub field: Prop<DiagnosticField>,
}

#[component]
pub fn DiagnosticRow(props: DiagnosticRowProps) -> impl IntoElement {
    let draft = use_context::<super::SettingsDrafts>()
        .expect("SettingsDrafts")
        .diagnostics;
    let logs = use_context::<ReportState>().expect("ReportState").logs;
    use DiagnosticField::*;
    match props.field.get_untracked() {
        Search => search_input(logs.query).into_element(),
        Level => level_chips(logs.level).into_element(),
        Actions => log_menu().into_element(),
        Dropped => dropped_banner(logs).into_element(),
        Lines => logs_body(logs).into_element(),
        Footer => logs_footer(logs).into_element(),
        EventFilter => event_filter(draft.failures_only).into_element(),
        EventList => event_list(use_context().expect("Events"), draft.failures_only).into_element(),
        LogPreference => log_preference(draft.log_level),
        ProbePreference => probe_preference(
            use_context().expect("DataStore"),
            use_context().expect("Toasts"),
        ),
    }
}

fn preferences(data: DataStore, toasts: Toasts, log_level: Signal<LogLevel>) -> impl IntoElement {
    super::shared::section_scroll(vec![
        setting_group(
            "日志与探测",
            "记录级别 · 重启内核生效",
            vec![
                log_preference(log_level),
                crate::ui::hairline().into_element(),
                probe_preference(data, toasts),
            ],
        )
        .into_element(),
    ])
}

fn log_preference(log_level: Signal<LogLevel>) -> AnyElement {
    super::shared::setting_row_dynamic_hint(
        "记录级别",
        log_level_choices(log_level),
        when(
            move || log_level.get() == LogLevel::Debug,
            || {
                text("调试日志可能含域名")
                    .ui_hint()
                    .text_color(warning_color)
            },
        )
        .into_element(),
    )
    .into_element()
}

fn probe_preference(data: DataStore, toasts: Toasts) -> AnyElement {
    let detail_data = data.clone();
    super::shared::setting_row_dynamic_hint(
        "探测档位",
        probe_mode_choices(data, toasts),
        text(move || detail_data.display_preferences().probe.mode.detail())
            .ui_hint()
            .text_color(|| theme().muted_foreground)
            .into_element(),
    )
    .into_element()
}

#[derive(Clone)]
struct LogsState {
    query: Signal<String>,
    level: Signal<LevelFilter>,
    dismissed: Signal<Option<u64>>,
    epoch: Memo<u64>,
    filtered: Memo<Rc<FilteredLogs>>,
    lines: Rc<dyn Fn() -> Rc<Vec<String>>>,
    dropped: Rc<dyn Fn() -> u64>,
}

impl LogsState {
    fn from_session(
        session: KernelSession,
        query: Signal<String>,
        level: Signal<LevelFilter>,
    ) -> Self {
        let for_epoch = session.clone();
        let for_lines = session.clone();
        let lines: Rc<dyn Fn() -> Rc<Vec<String>>> = Rc::new(move || for_lines.log_lines());
        let epoch = computed(move || for_epoch.log_epoch());
        let dropped: Rc<dyn Fn() -> u64> = Rc::new(move || session.logs_dropped());
        Self {
            query,
            level,
            dismissed: signal(None),
            epoch,
            filtered: filtered_logs(query, level, lines.clone(), epoch, dropped.clone()),
            lines,
            dropped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LevelFilter {
    #[default]
    All,
    Info,
    Warn,
    Error,
}

impl LevelFilter {
    fn matches(self, level: LineLevel) -> bool {
        match self {
            LevelFilter::All => true,
            LevelFilter::Info => level == LineLevel::Info,
            LevelFilter::Warn => level == LineLevel::Warn,
            LevelFilter::Error => level == LineLevel::Error,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineLevel {
    Info,
    Warn,
    Error,
}

fn body_level(body: &str) -> LineLevel {
    split_level(body)
        .map(|(_, level, _)| level)
        .unwrap_or(LineLevel::Info)
}

fn split_level(body: &str) -> Option<(&str, LineLevel, &str)> {
    let body = body.strip_prefix(STDERR_PREFIX).unwrap_or(body);
    let (word, level) = if body.starts_with("ERROR ") {
        ("ERROR", LineLevel::Error)
    } else if body.starts_with("WARN ") {
        ("WARN", LineLevel::Warn)
    } else if body.starts_with("INFO ") {
        ("INFO", LineLevel::Info)
    } else if body.starts_with("DEBUG ") {
        ("DEBUG", LineLevel::Info)
    } else if body.starts_with("TRACE ") {
        ("TRACE", LineLevel::Info)
    } else {
        return None;
    };
    Some((word, level, &body[word.len()..]))
}

struct IndexedLog {
    level: LineLevel,
    time: Option<String>,
    text: String,
}

impl IndexedLog {
    fn parse(line: &str, zone: &jiff::tz::TimeZone) -> Self {
        let clean = strip_ansi(line);
        let (time, level) = match split_time_in(&clean, zone) {
            Some((time, body)) => (Some(time), body_level(&body)),
            None => (None, body_level(&clean)),
        };
        Self {
            level,
            time,
            text: clean.to_lowercase(),
        }
    }

    fn matches(&self, needle: &str, level: LevelFilter) -> bool {
        level.matches(self.level)
            && (needle.is_empty()
                || self.text.contains(needle)
                || self.time.as_ref().is_some_and(|time| time.contains(needle)))
    }
}

#[derive(Default)]
struct LogIndex {
    epoch: u64,
    dropped: u64,
    lines: Rc<Vec<String>>,
    rows: VecDeque<IndexedLog>,
}

impl LogIndex {
    fn update(&mut self, epoch: u64, dropped: u64, lines: Rc<Vec<String>>) {
        if epoch == self.epoch && dropped == self.dropped && Rc::ptr_eq(&lines, &self.lines) {
            return;
        }
        let removed = dropped
            .saturating_sub(self.dropped)
            .min(self.rows.len() as u64) as usize;
        if epoch == self.epoch
            && dropped >= self.dropped
            && lines.starts_with(&self.lines[removed..])
        {
            self.rows.drain(..removed);
        } else {
            self.rows.clear();
        }
        let added = &lines[self.rows.len()..];
        self.rows.extend(
            added
                .iter()
                .map(|line| IndexedLog::parse(line, crate::clock::system_zone())),
        );
        self.epoch = epoch;
        self.dropped = dropped;
        self.lines = lines;
    }

    fn filter(&self, needle: &str, level: LevelFilter) -> FilteredLogs {
        let mut result = FilteredLogs {
            retained: LogCounts {
                lines: self.rows.len(),
                dropped: self.dropped,
                ..Default::default()
            },
            lines: self.lines.clone(),
            dropped: self.dropped,
            indices: Vec::new(),
            errors: 0,
            warns: 0,
        };
        for (index, row) in self.rows.iter().enumerate() {
            match row.level {
                LineLevel::Error => result.retained.errors += 1,
                LineLevel::Warn => result.retained.warns += 1,
                LineLevel::Info => {}
            }
            if row.matches(needle, level) {
                result.indices.push(index);
                match row.level {
                    LineLevel::Error => result.errors += 1,
                    LineLevel::Warn => result.warns += 1,
                    LineLevel::Info => {}
                }
            }
        }
        result
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct LogCounts {
    lines: usize,
    dropped: u64,
    errors: usize,
    warns: usize,
}

#[derive(PartialEq)]
struct FilteredLogs {
    retained: LogCounts,
    lines: Rc<Vec<String>>,
    dropped: u64,
    indices: Vec<usize>,
    errors: usize,
    warns: usize,
}

impl FilteredLogs {
    fn new_count(&self, baseline: u64) -> usize {
        let first = baseline.saturating_sub(self.dropped);
        self.indices.len()
            - self
                .indices
                .partition_point(|&index| (index as u64) < first)
    }

    fn get(&self, index: usize) -> Option<&String> {
        self.indices.get(index).map(|&i| &self.lines[i])
    }
}

fn filtered_logs(
    query: Signal<String>,
    level: Signal<LevelFilter>,
    lines: Rc<dyn Fn() -> Rc<Vec<String>>>,
    epoch: Memo<u64>,
    dropped: Rc<dyn Fn() -> u64>,
) -> Memo<Rc<FilteredLogs>> {
    let index = RefCell::new(LogIndex::default());
    computed(move || {
        let needle = query.get().trim().to_lowercase();
        let mut index = index.borrow_mut();
        index.update(epoch.get(), dropped(), lines());
        Rc::new(index.filter(&needle, level.get()))
    })
}

fn logs_card(state: LogsState, menu: impl IntoElement) -> impl IntoElement {
    super::shared::group_surface()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(logs_header(state.clone(), menu))
        .child(dropped_banner(state.clone()))
        .child(
            view()
                .test_id("diagnostics-log-body")
                .flex_1()
                .min_h_0()
                .child(logs_body(state.clone())),
        )
        .child(logs_footer(state))
}

fn event_filter(failures_only: Signal<bool>) -> impl IntoElement {
    crate::ui::segmented_choice(
        "事件筛选",
        [(false, "全部", "全部"), (true, "仅异常", "仅异常")],
        move || failures_only.get(),
        || true,
        move |only| failures_only.set(only),
    )
}

fn events_section(events: Events, failures_only: Signal<bool>) -> impl IntoElement {
    view()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(crate::ui::micro_label_zh("本次会话"))
                .child(event_filter(failures_only)),
        )
        .child(super::shared::section_scroll(vec![
            event_list(events, failures_only).into_element(),
        ]))
}

fn event_list(events: Events, failures_only: Signal<bool>) -> impl IntoElement {
    let list = events.list();
    dynamic(move || {
        let failures = failures_only.get();
        let rows = list.with(|items| {
            items
                .iter()
                .rev()
                .filter(|e| !failures || e.kind == EventKind::Failure)
                .cloned()
                .collect::<Vec<_>>()
        });
        if rows.is_empty() {
            return empty_state(
                Some(IconName::Logs),
                if failures {
                    "暂无异常事件"
                } else {
                    "暂无会话事件"
                },
                "",
                None,
            )
            .into_element();
        }
        super::shared::group_surface()
            .flex_col()
            .p(px(crate::ui::CONTENT_INSET))
            .gap_2()
            .children(rows.into_iter().map(event_row))
            .into_element()
    })
}

fn event_row(event: SessionEvent) -> impl IntoElement {
    let (glyph, tint) = match event.kind {
        EventKind::Info => (IconName::Info, theme().muted_foreground),
        EventKind::Success => (IconName::Check, success_color()),
        EventKind::Failure => (IconName::Clear, destructive_color()),
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            text(event.at)
                .font_family(mono_family)
                .text_xs()
                .flex_shrink_0()
                .text_color(move || theme().muted_foreground),
        )
        .child(crate::ui::icon(glyph, 14.0, tint))
        .child(
            text(event.kind.word())
                .text_xs()
                .flex_shrink_0()
                .text_color(move || tint),
        )
        .child(
            text(event.text)
                .text_xs()
                .min_w_0()
                .text_color(move || theme().foreground),
        )
}

fn logs_header(state: LogsState, menu: impl IntoElement) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .px(px(crate::ui::CONTENT_INSET))
        .py_3()
        .flex_shrink_0()
        .child(search_input(state.query))
        .child(level_chips(state.level))
        .child(menu)
}

fn logs_actions(
    copy: impl Fn() + 'static,
    clear: impl Fn() + 'static,
    preview: impl Fn() + 'static,
    filtered: impl Fn() -> bool + 'static,
) -> impl IntoElement {
    let open = signal(false);
    let owner = nsh_core::element::reactive::Owner::current();
    let action = move |run: Rc<dyn Fn()>| {
        move || {
            open.set(false);
            owner.run(|| run());
        }
    };
    let copy = Rc::new(copy);
    let clear = Rc::new(clear);
    let preview = Rc::new(preview);
    view()
        .child(
            crate::ui::small_icon_button("日志操作", move || open.set(true))
                .has_popup(true)
                .expanded(move || open.get())
                .w(px(32.0))
                .child(crate::ui::icon_dynamic(IconName::Ellipsis, 16.0, || {
                    theme().foreground
                })),
        )
        .child(super::shared::form_dialog(
            open,
            || "日志操作",
            400.0,
            move || {
                let scope = if filtered() {
                    "复制保留日志中的筛选结果（可能含敏感信息）"
                } else {
                    "复制已保留的日志（可能含敏感信息）"
                };
                let body = view()
                    .flex_col()
                    .gap_2()
                    .child(static_button("脱敏诊断报告…", action(preview.clone())))
                    .child(static_button(scope, action(copy.clone())));
                let footer = crate::ui::dialog_actions()
                    .child(view().mr(auto()).child(crate::ui::destructive_button(
                        "清空日志",
                        || true,
                        action(clear.clone()),
                    )))
                    .child(static_button("取消", move || open.set(false)));
                (body.into_element(), footer)
            },
        ))
}

fn level_chips(level: Signal<LevelFilter>) -> impl IntoElement {
    crate::ui::radio_chips(
        "日志过滤",
        [
            (LevelFilter::All, "全部"),
            (LevelFilter::Info, "信息"),
            (LevelFilter::Warn, "警告"),
            (LevelFilter::Error, "错误"),
        ],
        move || level.get(),
        || true,
        move |filter| level.set(filter),
    )
}

fn dropped_banner(state: LogsState) -> impl IntoElement {
    let st = state.clone();
    let for_button = state;
    dynamic(move || {
        let dropped = (st.dropped)();
        if dropped == 0 || st.dismissed.get() == Some(st.epoch.get()) {
            return view().into_element();
        }
        view()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px(px(crate::ui::CONTENT_INSET))
            .py_2()
            .flex_shrink_0()
            .bg(move || warning_color().opacity(0.08))
            .child(
                text(format!("内核输出超过保留上限，最早 {dropped} 行未保留"))
                    .text_xs()
                    .text_color(warning_color),
            )
            .child(quiet_button("知道了", move || {
                for_button.dismissed.set(Some(for_button.epoch.get()))
            }))
            .into_element()
    })
}

fn logs_body(state: LogsState) -> impl IntoElement {
    let st = state;
    let empty = computed(move || st.filtered.with(|f| f.indices.is_empty()));
    dynamic(move || {
        if empty.get() {
            if (st.lines)().is_empty() {
                empty_state(Some(IconName::File), "暂无日志", "", None).into_element()
            } else {
                let for_reset = st.clone();
                let reset = move || {
                    for_reset.query.set(String::new());
                    for_reset.level.set(LevelFilter::All);
                };
                empty_state(
                    Some(IconName::Search),
                    "无匹配日志",
                    "",
                    static_button("清空筛选", reset).into_element(),
                )
                .into_element()
            }
        } else {
            let _reading_scope = (st.epoch.get(), st.query.get(), st.level.get());
            list_area(st.clone()).into_element()
        }
    })
}

fn search_input(query: Signal<String>) -> impl IntoElement {
    crate::ui::text_field(query, "搜索日志", "搜索日志")
        .test_id("log-search")
        .min_w(px(120.0))
}

fn logs_footer_text(visible: usize, errors: usize, warns: usize, dropped: u64) -> String {
    let mut out = format!("{visible} 行日志 · {errors} 错误 · {warns} 警告");
    if dropped > 0 {
        out.push_str(&format!(" · 已丢弃 {dropped} 行"));
    }
    out
}

fn logs_footer(state: LogsState) -> impl IntoElement {
    let st = state;
    dynamic(move || {
        let lines = st.filtered.get();
        if lines.indices.is_empty() {
            return view().into_element();
        }
        view()
            .px(px(crate::ui::CONTENT_INSET))
            .py_2()
            .flex_shrink_0()
            .child(footer_meta(logs_footer_text(
                lines.indices.len(),
                lines.errors,
                lines.warns,
                lines.dropped,
            )))
            .into_element()
    })
}

const LOG_ROW_H: f32 = 18.0;

const TIME_COL_W: f32 = 92.0;

fn list_area(state: LogsState) -> impl IntoElement {
    let filtered = state.filtered;
    let for_items = state.filtered;
    let query = state.query;
    let at_end = signal(true);
    let baseline = signal(untracked(|| {
        (state.dropped)() + (state.lines)().len() as u64
    }));
    let list_ref = element_ref();
    let lines = state.lines.clone();
    let dropped = state.dropped.clone();
    effect(move || {
        if at_end.get() {
            baseline.set(dropped() + lines().len() as u64);
        }
    });
    view()
        .relative()
        .flex_1()
        .min_h_0()
        .child(
            scroll().horizontal().flex_1().min_h_0().child(
                list(
                    move || filtered.with(|f| f.indices.len()),
                    move |at| {
                        let line = computed(move || {
                            for_items
                                .with(|f| f.get(at.index()).cloned())
                                .unwrap_or_default()
                        });
                        log_line(line, query)
                    },
                )
                .test_id("log-list")
                .follow_end(px(48.0))
                .initial_scroll_at_end()
                .estimated_item_size(px(LOG_ROW_H))
                .flex_1()
                .element_ref(&list_ref)
                .on_viewable_items_change(move |v: &ViewableItems| {
                    let total = filtered.with(|f| f.indices.len());
                    let at = v.viewable.is_some_and(|(_, last)| last + 1 >= total);
                    at_end.set(at);
                }),
            ),
        )
        .child(follow_pill(state, at_end, baseline, list_ref))
}

fn follow_pill(
    state: LogsState,
    at_end: Signal<bool>,
    baseline: Signal<u64>,
    list_ref: ElementRef,
) -> impl IntoElement {
    let filtered = state.filtered;
    dynamic(move || {
        if at_end.get() || filtered.with(|f| f.indices.is_empty()) {
            return view().into_element();
        }
        let new_count = filtered.with(|f| f.new_count(baseline.get()));
        let label = if new_count > 0 {
            format!("↓ {new_count} 行新日志")
        } else {
            "↓ 回到底部".to_owned()
        };
        crate::ui::primary_button(label, || true, move || list_ref.scroll_to_end(false))
            .absolute()
            .bottom(px(16.0))
            .right(px(16.0))
            .into_element()
    })
}

fn log_line(line: Memo<String>, query: Signal<String>) -> impl IntoElement {
    view()
        .flex_row()
        .gap_2()
        .px(px(crate::ui::CONTENT_INSET))
        .app_class("whitespace-nowrap")
        .child(dynamic(move || {
            let line = line.get();
            let clean = strip_ansi(&line);
            let clean = clean.as_ref();
            let needle = query.get().trim().to_lowercase();
            let (time, body) = match split_time(clean) {
                Some((time, message)) => (Some(time), message),
                None => (None, clean.to_owned()),
            };
            match (time, split_level(&body)) {
                (Some(time), Some((word, level, rest))) => {
                    grid_row(&time, Some((word, level)), rest, &needle).into_element()
                }
                (Some(time), None) => grid_row(&time, None, &body, &needle).into_element(),
                (None, Some((word, level, rest))) => {
                    lead_row(word, level, rest, &needle).into_element()
                }
                (None, None) => plain_row(&body, &needle).into_element(),
            }
        }))
}

fn level_word_color(level: LineLevel) -> AdaptiveColor {
    match level {
        LineLevel::Error => destructive_color(),
        LineLevel::Warn => warning_color(),
        LineLevel::Info => theme().muted_foreground,
    }
}

fn level_dot(level: Option<LineLevel>) -> impl IntoElement {
    let mut slot = view().w(px(8.0)).flex_shrink_0().flex_row().items_center();
    if let Some(level @ (LineLevel::Error | LineLevel::Warn)) = level {
        let color = match level {
            LineLevel::Error => destructive_color(),
            _ => warning_color(),
        };
        slot = slot.child(
            view()
                .w(px(8.0))
                .h(px(8.0))
                .rounded_full()
                .flex_shrink_0()
                .bg(move || color),
        );
    }
    slot.into_element()
}

fn grid_row(
    time: &str,
    level: Option<(&str, LineLevel)>,
    rest: &str,
    needle: &str,
) -> impl IntoElement {
    let row = view()
        .flex_row()
        .gap_2()
        .child(level_dot(level.map(|(_, l)| l)))
        .child(
            text(time.to_owned())
                .text_xs()
                .font_family(mono_family)
                .text_color(move || theme().muted_foreground)
                .flex_shrink_0()
                .w(px(TIME_COL_W)),
        );
    match level {
        Some((word, l)) => row.child(
            view()
                .flex_row()
                .gap_0()
                .child(
                    text(word.to_owned())
                        .text_xs()
                        .font_family(mono_family)
                        .text_color(move || level_word_color(l)),
                )
                .child(message_text(rest.to_owned(), needle.to_owned())),
        ),
        None => row.child(message_text(rest.to_owned(), needle.to_owned())),
    }
}

fn lead_row(word: &str, level: LineLevel, rest: &str, needle: &str) -> impl IntoElement {
    view()
        .flex_row()
        .gap_2()
        .child(level_dot(Some(level)))
        .child(
            view()
                .flex_row()
                .gap_0()
                .child(
                    text(word.to_owned())
                        .text_xs()
                        .font_family(mono_family)
                        .text_color(move || level_word_color(level)),
                )
                .child(message_text(rest.to_owned(), needle.to_owned())),
        )
}

fn plain_row(body: &str, needle: &str) -> impl IntoElement {
    view()
        .flex_row()
        .gap_2()
        .child(message_text(body.to_owned(), needle.to_owned()))
}

fn message_text(rest: String, needle: String) -> impl IntoElement {
    let spans = highlight_spans(&rest, &needle);
    view()
        .flex_row()
        .gap_0()
        .children(spans.into_iter().map(|(seg, hit)| {
            let cell = view().flex_row().child(
                text(seg)
                    .text_xs()
                    .font_family(mono_family)
                    .text_color(move || theme().foreground),
            );
            if hit {
                cell.rounded(px(2.0))
                    .bg(move || accent_primary().opacity(0.25))
            } else {
                cell
            }
        }))
}

fn highlight_spans(rest: &str, needle: &str) -> Vec<(String, bool)> {
    if needle.is_empty() {
        return vec![(rest.to_owned(), false)];
    }
    let lower = rest.to_lowercase();
    if lower.len() != rest.len()
        || (!rest.is_ascii()
            && lower
                .chars()
                .map(char::len_utf8)
                .ne(rest.chars().map(char::len_utf8)))
    {
        return vec![(rest.to_owned(), false)];
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut pos = 0usize;
    while let Some(found) = lower[pos..].find(needle) {
        let at = pos + found;
        let end = at + needle.len();
        if at > start {
            out.push((rest[start..at].to_owned(), false));
        }
        out.push((rest[at..end].to_owned(), true));
        start = end;
        pos = end;
        if out.len() >= 15 {
            break;
        }
    }
    if start < rest.len() {
        out.push((rest[start..].to_owned(), false));
    }
    out
}

fn split_time(line: &str) -> Option<(String, String)> {
    split_time_in(line, crate::clock::system_zone())
}

fn split_time_in(line: &str, zone: &jiff::tz::TimeZone) -> Option<(String, String)> {
    let (head, body) = match line.strip_prefix(STDERR_PREFIX) {
        Some(rest) => (STDERR_PREFIX, rest),
        None => ("", line),
    };
    let bytes = body.as_bytes();
    if bytes.len() < 24
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'.'
    {
        return None;
    }
    let digits = bytes[20..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if !(3..=9).contains(&digits) || bytes.get(20 + digits) != Some(&b'Z') {
        return None;
    }
    let message = format!("{head}{}", body[21 + digits..].trim_start());
    let at = body[..21 + digits].parse::<jiff::Timestamp>().ok()?;
    let local = at.to_zoned(zone.clone());
    let time = format!(
        "{:02}:{:02}:{:02}.{:03}",
        local.hour(),
        local.minute(),
        local.second(),
        local.millisecond()
    );
    Some((time, message))
}

fn strip_ansi(raw: &str) -> std::borrow::Cow<'_, str> {
    if !raw.contains('\x1b') {
        return std::borrow::Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            for f in chars.by_ref() {
                if f.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::time::Duration;

    fn card_state(lines: Vec<String>, dropped: u64) -> LogsState {
        let query = signal(String::new());
        let level = signal(LevelFilter::All);
        let lines_rc = Rc::new(lines);
        let lines: Rc<dyn Fn() -> Rc<Vec<String>>> = Rc::new(move || lines_rc.clone());
        let dropped: Rc<dyn Fn() -> u64> = Rc::new(move || dropped);
        let epoch = computed(|| 0);
        let filtered = filtered_logs(query, level, lines.clone(), epoch, dropped.clone());
        LogsState {
            query,
            level,
            dismissed: signal(None),
            epoch,
            filtered,
            lines,
            dropped,
        }
    }

    fn card_fixture(lines: Vec<String>, dropped: u64) -> impl IntoElement {
        logs_card(
            card_state(lines, dropped),
            logs_actions(|| {}, || {}, || {}, || false),
        )
    }

    #[test]
    fn log_level_draft_only_flags_a_level_change() {
        assert!(!log_level_draft_changed(LogLevel::Info, LogLevel::Info));
        assert!(log_level_draft_changed(LogLevel::Warning, LogLevel::Info));
        assert!(log_level_draft_changed(LogLevel::Debug, LogLevel::Error));
    }

    #[test]
    fn footer_counts_dropped_lines_only_when_nonzero() {
        assert_eq!(
            logs_footer_text(120, 0, 3, 0),
            "120 行日志 · 0 错误 · 3 警告"
        );
        assert_eq!(
            logs_footer_text(120, 2, 3, 48),
            "120 行日志 · 2 错误 · 3 警告 · 已丢弃 48 行"
        );
    }

    #[test]
    fn level_classification_requires_leading_level_word() {
        let line_level = |line: &str| IndexedLog::parse(line, crate::clock::system_zone()).level;
        assert_eq!(
            line_level("2026-11-14T11:49:13.791Z  INFO x: y"),
            LineLevel::Info
        );
        assert_eq!(
            line_level("[stderr] 2026-11-14T11:49:13.791Z ERROR x: y"),
            LineLevel::Error
        );
        assert_eq!(line_level("WARN boot degraded"), LineLevel::Warn);
        assert_eq!(line_level("INFO x: see WARN docs"), LineLevel::Info);
        assert_eq!(line_level("XUN v0.4.0 — Be the wind."), LineLevel::Info);
    }

    #[test]
    fn split_level_extracts_word_and_rest() {
        assert_eq!(
            split_level("WARN something"),
            Some(("WARN", LineLevel::Warn, " something"))
        );
        assert_eq!(
            split_level("[stderr] ERROR x: y"),
            Some(("ERROR", LineLevel::Error, " x: y"))
        );
        assert_eq!(
            split_level("DEBUG detail"),
            Some(("DEBUG", LineLevel::Info, " detail"))
        );
        assert!(split_level("xun started").is_none());
    }

    #[test]
    fn highlight_spans_segments_matches() {
        assert_eq!(highlight_spans("abc", ""), vec![("abc".to_owned(), false)]);
        assert_eq!(
            highlight_spans("a WARN b warn c", "warn"),
            vec![
                ("a ".to_owned(), false),
                ("WARN".to_owned(), true),
                (" b ".to_owned(), false),
                ("warn".to_owned(), true),
                (" c".to_owned(), false),
            ]
        );
        assert_eq!(highlight_spans("abc", "İ"), vec![("abc".to_owned(), false)]);
    }

    #[test]
    fn highlight_requires_matching_unicode_boundaries_even_when_total_lengths_agree() {
        let line = "İ中İK";
        assert_eq!(line.len(), line.to_lowercase().len());
        assert_eq!(highlight_spans(line, "中"), [(line.to_owned(), false)]);
        assert_eq!(
            highlight_spans("错误É", "é"),
            [("错误".to_owned(), false), ("É".to_owned(), true)]
        );
    }

    #[component]
    fn PopulatedLogsFixture() -> impl IntoElement {
        card_fixture(
            vec![
                "INFO first line".into(),
                "\x1b[31mWARN\x1b[0m second line".into(),
            ],
            0,
        )
    }

    #[component]
    fn LevelFixture() -> impl IntoElement {
        card_fixture(
            vec![
                "INFO alpha".into(),
                "WARN beta".into(),
                "ERROR gamma".into(),
            ],
            0,
        )
    }

    #[component]
    fn DroppedFixture() -> impl IntoElement {
        card_fixture(vec!["INFO alpha".into()], 48)
    }

    #[component]
    fn EmptyLogsFixture() -> impl IntoElement {
        card_fixture(Vec::new(), 0)
    }

    #[component]
    fn LogsActionsFixture() -> impl IntoElement {
        nsh_core::element::desktop::window().id("main").content(|| {
            let copied = signal(0_u32);
            let cleared = signal(0_u32);
            view()
                .flex_col()
                .child(text(move || format!("复制次数 {}", copied.get())))
                .child(text(move || format!("清空次数 {}", cleared.get())))
                .child(logs_actions(
                    move || copied.update(|count| *count += 1),
                    move || cleared.update(|count| *count += 1),
                    || {},
                    || false,
                ))
        })
    }

    #[component]
    fn LogSelectionPrototype() -> impl IntoElement {
        let mut column = nsh_base::DataTableColumn::default();
        column.key = "line".into();
        let lines = [
            strip_ansi("INFO first line").into_owned(),
            strip_ansi("\x1b[31mWARN\x1b[0m second line").into_owned(),
            strip_ansi("ERROR third line").into_owned(),
        ];
        nsh_base::data_table()
            .h(px(200.0))
            .w(px(500.0))
            .cell_selectable(true)
            .cell_range_selectable(true)
            .columns(vec![column])
            .data(nsh_base::DataTableRows::new(lines.len()).texts("line", lines))
    }

    #[test]
    fn log_selection_prototype_copies_only_selected_sanitized_rows() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<LogSelectionPrototype>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("INFO first line", Duration::from_secs(10))?;
        app.press("text:INFO first line")?;
        app.press_key("shift+down")?;
        app.press_key("mod+c")?;
        assert_eq!(
            app.screen().clipboard(),
            Some("INFO first line\nWARN second line")
        );
        Ok(())
    }

    #[test]
    fn log_actions_escape_closes_without_action_and_reopens() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<LogsActionsFixture>());
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[日志操作]", Duration::from_secs(10))?;
        app.press("role:button[日志操作]")?;
        app.wait_for_within(
            "复制已保留的日志（可能含敏感信息）",
            Duration::from_secs(10),
        )?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "复制已保留的日志（可能含敏感信息）",
            Duration::from_secs(10),
        )?;
        assert!(app.screen().matches("复制次数 0")?);
        assert!(app.screen().matches("清空次数 0")?);
        app.press("role:button[日志操作]")?;
        app.wait_for_within(
            "复制已保留的日志（可能含敏感信息）",
            Duration::from_secs(10),
        )?;
        app.press_key("tab")?;
        app.press_key("enter")?;
        app.wait_for_within("复制次数 1", Duration::from_secs(10))?;
        assert!(app.screen().matches("清空次数 0")?);
        Ok(())
    }

    #[test]
    fn search_filters_and_clear_button_restores_logs() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<PopulatedLogsFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("INFO", Duration::from_secs(10))?;
        app.wait_for_within("WARN", Duration::from_secs(10))?;
        assert!(!app.screen().matches("text:行新日志")?);

        app.type_text("id:log-search", " warn ")?;
        app.wait_for_within("WARN", Duration::from_secs(10))?;
        assert!(!app.screen().matches("text:INFO")?);
        assert!(app.screen().matches("text:1 行日志 · 0 错误 · 1 警告")?);

        app.clear("id:log-search")?;
        app.type_text("id:log-search", "not found")?;
        app.wait_for_within("无匹配日志", Duration::from_secs(10))?;
        app.wait_for_within("role:button[清空筛选]", Duration::from_secs(10))?;
        app.press("role:button[清空筛选]")?;
        app.wait_for_within("INFO", Duration::from_secs(10))?;
        app.wait_for_within("WARN", Duration::from_secs(10))?;
        assert_eq!(app.screen().input_text("id:log-search")?, Some(""));
        assert!(!app.screen().matches("text:无匹配日志")?);
        assert!(app.screen().matches("text:2 行日志 · 0 错误 · 1 警告")?);
        Ok(())
    }

    #[test]
    fn level_chips_narrow_and_reset() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<LevelFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("INFO", Duration::from_secs(10))?;
        app.press("role:radio[日志过滤：错误]")?;
        app.wait_for_within("ERROR", Duration::from_secs(10))?;
        assert!(!app.screen().matches("text:INFO")?);
        assert!(app.screen().matches("text:1 行日志 · 1 错误 · 0 警告")?);

        app.press("role:radio[日志过滤：全部]")?;
        app.wait_for_within("INFO", Duration::from_secs(10))?;
        assert!(app.screen().matches("text:3 行日志 · 1 错误 · 1 警告")?);
        Ok(())
    }

    #[test]
    fn dropped_banner_shows_and_dismisses() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<DroppedFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within(
            "内核输出超过保留上限，最早 48 行未保留",
            Duration::from_secs(10),
        )?;
        app.press("role:button[知道了]")?;
        assert!(
            !app.screen()
                .matches("text:内核输出超过保留上限，最早 48 行未保留")?
        );
        assert!(
            app.screen()
                .matches("text:1 行日志 · 0 错误 · 0 警告 · 已丢弃 48 行")?
        );
        Ok(())
    }

    #[test]
    fn empty_logs_remain_empty_when_searching() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<EmptyLogsFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("暂无日志", Duration::from_secs(10))?;
        app.type_text("id:log-search", "missing")?;
        app.wait_for_within("暂无日志", Duration::from_secs(10))?;
        assert!(!app.screen().matches("role:button[清空筛选]")?);
        Ok(())
    }

    #[test]
    fn search_matches_displayed_local_time_and_clean_original() {
        let zone = jiff::tz::TimeZone::fixed(jiff::tz::Offset::constant(8));
        let line = "[stderr] 2026-11-14T19:49:13.791056Z \x1b[31mWARN\x1b[0m message";
        let row = IndexedLog::parse(line, &zone);
        for needle in ["03:49:13.791", "19:49:13.791056", "warn message"] {
            assert!(row.matches(needle, LevelFilter::Warn));
            assert!(!row.matches(needle, LevelFilter::Error));
        }
        assert!(!row.matches("04:49", LevelFilter::All));
        assert!(!row.matches("31m", LevelFilter::All));
    }

    #[test]
    fn full_tail_preserves_reading_position_and_follows_new_rows() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<RotatingLogsFixture>()))
            .map_err(|error| error.to_string())?;
        let timeout = Duration::from_secs(10);
        app.wait_for_within("id:log-list", timeout)?;
        for dropped in 1..=2 {
            app.scroll("id:log-list", px(-420.0))?;
            app.wait_for_within("↓ 回到底部", timeout)?;
            app.press("追加重复行")?;
            app.wait_for_within(&format!("text:/已丢弃 {dropped} 行/"), timeout)?;
            app.wait_for_within("↓ 1 行新日志", timeout)?;
            app.press("↓ 1 行新日志")?;
            app.wait_for_gone("↓ 1 行新日志", timeout)?;
            assert!(!app.screen().matches("↓ 回到底部")?);
        }
        Ok(())
    }

    #[component]
    fn RotatingLogsFixture() -> impl IntoElement {
        use crate::session::KernelEvent;

        let session = KernelSession::start();
        let mut lines = vec!["INFO repeated".to_owned(); 2000];
        lines[0] = "INFO first".into();
        session.apply(KernelEvent::Logs {
            lines,
            dropped_total: 0,
        });
        let state = LogsState::from_session(
            session.clone(),
            signal(String::new()),
            signal(LevelFilter::All),
        );
        view()
            .size_full()
            .flex_col()
            .child(quiet_button("追加重复行", move || {
                session.apply(KernelEvent::Logs {
                    lines: vec!["INFO repeated".into()],
                    dropped_total: 0,
                });
            }))
            .child(logs_card(
                state,
                logs_actions(|| {}, || {}, || {}, || false),
            ))
    }

    #[test]
    fn log_index_reuses_retained_rows_and_handles_gaps() {
        let mut index = LogIndex::default();
        let warn = "\x1b[31mWARN\x1b[0m Äpfel";
        index.update(0, 0, Rc::new(vec!["INFO first".into(), warn.into()]));
        let retained = index.rows[1].text.as_ptr();
        let lines = Rc::new(vec![warn.into(), "ERROR next".into()]);
        index.update(0, 1, lines.clone());
        assert_eq!(index.rows[0].text.as_ptr(), retained);
        let matches = index.filter("äpfel", LevelFilter::All);
        assert!(Rc::ptr_eq(&matches.lines, &lines));
        assert_eq!(matches.get(0).map(String::as_str), Some(warn));
        assert_eq!((matches.warns, matches.errors), (1, 0));
        assert_eq!((matches.retained.warns, matches.retained.errors), (1, 1));
        let all = index.filter("", LevelFilter::All);
        assert_eq!((all.warns, all.errors), (1, 1));
        index.update(0, 2, Rc::new(vec![warn.into(), "INFO next".into()]));
        let all = index.filter("", LevelFilter::All);
        assert_eq!((all.warns, all.errors), (1, 0));
    }

    #[test]
    fn log_filter_resets_after_clear_and_restart() {
        use crate::session::{KernelEvent, Phase};

        let runtime = nsh_core::element::reactive::Runtime::default();
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let session = KernelSession::start();
            let state = LogsState::from_session(
                session.clone(),
                signal(" Same ".to_owned()),
                signal(LevelFilter::All),
            );
            let append = |line: &str| {
                session.apply(KernelEvent::Logs {
                    lines: vec![line.into()],
                    dropped_total: 0,
                });
            };
            append("WARN same");
            assert_eq!(state.filtered.get().warns, 1);
            session.clear_logs();
            assert!(state.filtered.get().indices.is_empty());
            append("ERROR same");
            assert_eq!(state.filtered.get().errors, 1);
            session.apply(KernelEvent::StateChanged(Phase::Starting));
            append("INFO other");
            assert!(state.filtered.get().indices.is_empty());
            state.query.set(String::new());
            let all = state.filtered.get();
            assert_eq!(all.indices, [0]);
            assert_eq!((all.warns, all.errors), (0, 0));
        });
    }

    #[test]
    fn full_tail_counts_only_new_matching_rows_even_when_identical() {
        let mut index = LogIndex::default();
        let mut lines = Rc::new(vec!["WARN repeated".to_owned(); 2000]);
        index.update(0, 1, lines.clone());
        let matches = index.filter("repeat", LevelFilter::Warn);
        assert_eq!(matches.new_count(2000), 1);
        Rc::make_mut(&mut lines)[1998] = "INFO repeated".into();
        Rc::make_mut(&mut lines)[1999] = "WARN other".into();
        index.update(0, 3, lines.clone());
        let matches = index.filter("repeat", LevelFilter::Warn);
        assert_eq!(matches.new_count(2000), 1);
        let all = index.filter("", LevelFilter::All);
        assert_eq!(all.new_count(2000), 3);
        assert_eq!(all.new_count(2003), 0);
        index.update(0, 6000, lines);
        assert_eq!(index.filter("", LevelFilter::All).new_count(2003), 2000);
    }

    #[test]
    fn split_time_formats_local_and_folds_prefix() {
        let (time, message) =
            split_time("2026-11-14T11:49:13.791056Z  INFO xray_proxy::server: Inbound listening")
                .expect("可解析行应分栏");
        let (hms, ms) = time.split_once('.').expect("时间列含毫秒");
        assert_eq!(hms.len(), 8);
        assert_eq!(ms, "791");
        assert_eq!(message, "INFO xray_proxy::server: Inbound listening");
    }

    #[test]
    fn split_time_handles_stderr_prefix_and_unparsable_lines() {
        let (time, message) =
            split_time("[stderr] 2026-11-14T11:49:13.791Z INFO x: y").expect("stderr 行可分栏");
        assert!(time.ends_with(".791"));
        assert_eq!(message, "[stderr] INFO x: y");
        assert!(split_time("XUN v0.4.0 — Be the wind.").is_none());
    }
}

#[cfg(test)]
mod event_section_tests {
    use super::*;
    use nsh_base::button;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn EventsFixture() -> impl IntoElement {
        let events = Events::new();
        let one = events;
        let six = events;
        view()
            .size_full()
            .flex_col()
            .gap_4()
            .child(
                button()
                    .on_press(move || one.record(EventKind::Success, "已连接 · 测试节点"))
                    .child(text("记录一条")),
            )
            .child(
                button()
                    .on_press(move || {
                        for n in 1..=6 {
                            six.record(EventKind::Info, format!("事件 {n}"));
                        }
                    })
                    .child(text("记录六条")),
            )
            .child(
                button()
                    .on_press(move || events.record(EventKind::Failure, "连接失败"))
                    .child(text("记录异常")),
            )
            .child(events_section(events, signal(false)))
    }

    #[test]
    fn events_show_empty_state_and_filter_failures_without_losing_history() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<EventsFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("记录一条", Duration::from_secs(10))?;
        assert_eq!(app.screen().count("暂无会话事件"), Ok(1));
        app.press("记录一条")?;
        app.wait_for_within("已连接 · 测试节点", Duration::from_secs(10))?;
        app.wait_for_within("本次会话", Duration::from_secs(10))?;
        app.press("记录六条")?;
        app.wait_for_within("事件 6", Duration::from_secs(10))?;
        assert_eq!(app.screen().count("事件 1"), Ok(1), "事件段应全量渲染");
        app.press("label:事件筛选：仅异常")?;
        app.wait_for_within("暂无异常事件", Duration::from_secs(5))?;
        app.press("记录异常")?;
        app.wait_for_within("连接失败", Duration::from_secs(5))?;
        assert_eq!(app.screen().count("事件 1"), Ok(0));
        app.press("label:事件筛选：全部")?;
        app.wait_for_within("事件 1", Duration::from_secs(5))?;
        Ok(())
    }
}
