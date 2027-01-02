use std::{cell::Cell, rc::Rc, time::Duration};

use crate::ui::error_records::{RecordId, RecordOutcome, RecordStore};
use crate::ui::{IconName, Typography, icon_dynamic, motion, radius_card};
use nsh_base::{
    Anchor, ToastManager, ToastMotion, ToastOptions, ToastTransitionStatus, alert_dialog, theme,
    toast, toast_stack,
};
use nsh_core::prelude::*;
use nsh_core::time::{Instant, now};

#[derive(Debug, Clone, PartialEq, Props)]
pub struct ErrorRecordsProps {
    pub header: Prop<Option<Slot>>,
}

#[component]
pub fn ErrorRecords(props: ErrorRecordsProps) -> impl IntoElement {
    provide_context(props);
    use_context::<Toasts>()
        .expect("Toasts")
        .record_panel()
        .into_element()
}

#[component]
pub fn CloseRecords() -> impl IntoElement {
    let open = use_context::<Toasts>().expect("Toasts").open;
    super::icon_button("关闭", IconName::Clear, move || open.set(false))
}

#[derive(Clone)]
struct ToastPayload {
    title: String,
    positive: Option<bool>,
    record: Option<RecordId>,
    action: Option<ToastAction>,
    count: u64,
    window: u64,
}

#[derive(Clone)]
struct ToastAction {
    label: &'static str,
    run: Rc<dyn Fn()>,
}

impl std::fmt::Debug for ToastPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToastPayload")
            .field("title", &self.title)
            .field("positive", &self.positive)
            .field("count", &self.count)
            .field("record", &self.record)
            .field("window", &self.window)
            .field("action", &self.action.as_ref().map(|a| a.label))
            .finish()
    }
}

impl PartialEq for ToastPayload {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title
            && self.positive == other.positive
            && self.count == other.count
            && self.record == other.record
            && self.window == other.window
            && match (&self.action, &other.action) {
                (Some(a), Some(b)) => a.label == b.label && Rc::ptr_eq(&a.run, &b.run),
                (None, None) => true,
                _ => false,
            }
    }
}

#[derive(Clone, PartialEq)]
struct RecordSummary {
    id: RecordId,
    title: String,
    count: u64,
    viewed: bool,
}

impl RecordSummary {
    fn status(&self) -> String {
        let viewed = if self.viewed {
            "已查看"
        } else {
            "未查看"
        };
        format!("{viewed} · {}", count_label(self.count))
    }
}

#[derive(Clone)]
pub struct Toasts {
    manager: Stored<ToastManager<u64, ToastPayload>>,
    next_id: Stored<Option<u64>>,
    shown: Signal<Vec<(u64, ToastPayload, ToastTransitionStatus)>>,
    expanded_windows: Rc<Cell<usize>>,
    records: Stored<RecordStore>,
    summaries: Signal<Vec<RecordSummary>>,
    overflow: Signal<bool>,
    missed_toasts: Signal<Vec<String>>,
    displaced_toasts: Signal<Vec<String>>,
    accounted_displacements: Stored<Vec<u64>>,
    open: Signal<bool>,
    pinned: Signal<Option<(RecordId, u64)>>,
    window: u64,
    next_window: Rc<Cell<u64>>,
    schedule_owner: Owner,
    schedule_enabled: Rc<Cell<bool>>,
    schedule_pending: Rc<Cell<bool>>,
}

#[derive(Clone, Copy)]
struct RecordDialog {
    selected: Signal<Option<(RecordId, u64)>>,
    notice: Signal<Option<&'static str>>,
}

const VISIBLE_LIMIT: usize = 3;
const TOAST_LIMIT: usize = 8;
const DEFAULT_TIMEOUT: Duration = Duration::from_millis(2500);
const FAILURE_TIMEOUT: Duration = Duration::from_secs(8);
const TICK: Duration = Duration::from_millis(100);
const SUMMARY_CHARS: usize = 100;
const MISSED_TOAST_LIMIT: usize = 5;

fn failure_matches(existing: &ToastPayload, incoming: &ToastPayload) -> bool {
    existing.positive == Some(false)
        && incoming.positive == Some(false)
        && existing.title == incoming.title
        && existing.window == incoming.window
        && existing.action.as_ref().map(|a| a.label) == incoming.action.as_ref().map(|a| a.label)
}

fn window_toasts(
    shown: &[(u64, ToastPayload, ToastTransitionStatus)],
    window: u64,
) -> Vec<(u64, ToastPayload, ToastTransitionStatus)> {
    shown
        .iter()
        .filter(|(_, payload, _)| payload.window == window)
        .cloned()
        .collect()
}

fn enqueue_toast(
    manager: &mut ToastManager<u64, ToastPayload>,
    next_id: &mut Option<u64>,
    payload: ToastPayload,
    at: Instant,
) -> bool {
    let failure = payload.positive == Some(false);
    let options = ToastOptions::timeout(Some(if failure {
        FAILURE_TIMEOUT
    } else if payload.action.is_some() {
        Duration::from_secs(6)
    } else {
        DEFAULT_TIMEOUT
    }));
    if failure {
        let duplicate = manager
            .iter()
            .find(|(_, value, _)| failure_matches(value, &payload))
            .map(|(id, value, status)| {
                let count = if status == ToastTransitionStatus::Ending {
                    0
                } else {
                    value.count
                };
                (*id, count)
            });
        if let Some((id, count)) = duplicate {
            let mut merged = payload;
            merged.count = count.saturating_add(1);
            manager.push(id, merged, options, at);
            return true;
        }
    }
    if manager.len() >= TOAST_LIMIT {
        return false;
    }
    let Some(id) = *next_id else {
        return false;
    };
    *next_id = id.checked_add(1);
    manager.push(id, payload, options, at);
    true
}

fn visible_toasts(
    manager: &ToastManager<u64, ToastPayload>,
) -> Vec<(u64, ToastPayload, ToastTransitionStatus)> {
    let mut counts: Vec<(u64, usize)> = Vec::new();
    let mut visible = Vec::new();
    for (id, payload, status) in manager.iter().rev() {
        let window = payload.window;
        let count = match counts.iter_mut().find(|(seen, _)| *seen == window) {
            Some((_, count)) => {
                *count += 1;
                *count
            }
            None => {
                counts.push((window, 1));
                1
            }
        };
        if count <= VISIBLE_LIMIT {
            visible.push((*id, payload.clone(), status));
        }
    }
    visible.reverse();
    visible
}

fn displaced_toasts(
    manager: &ToastManager<u64, ToastPayload>,
    previous: &[(u64, ToastPayload, ToastTransitionStatus)],
    current: &[(u64, ToastPayload, ToastTransitionStatus)],
    accounted: &mut Vec<u64>,
) -> Vec<String> {
    accounted.retain(|id| manager.get(id).is_some());
    let mut titles = Vec::new();
    for (id, payload, _) in previous {
        if manager.iter().any(|(mounted_id, _, status)| {
            mounted_id == id && status != ToastTransitionStatus::Ending
        }) && !current.iter().any(|item| item.0 == *id)
            && !accounted.contains(id)
        {
            accounted.push(*id);
            titles.push(payload.title.clone());
        }
    }
    titles
}

fn remember_missed_toast(titles: &mut Vec<String>, title: &str) {
    if titles.len() == MISSED_TOAST_LIMIT {
        titles.remove(0);
    }
    titles.push(short_title(title));
}

fn short_title(title: &str) -> String {
    let mut chars = title.chars();
    let prefix: String = chars.by_ref().take(SUMMARY_CHARS).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

pub(crate) fn clipboard_feedback(outcome: ClipboardWrite, written: &str) -> &str {
    match outcome {
        ClipboardWrite::Written => written,
        ClipboardWrite::Requested => "已发送复制请求",
        ClipboardWrite::Failed => "复制失败，请重试",
    }
}

pub fn copy_with_toast(toasts: &Toasts, text: impl Into<String>, ok_title: impl Into<String>) {
    let text = text.into();
    let ok_title = ok_title.into();
    let toasts = toasts.clone();
    spawn(async move {
        let outcome = set_clipboard_text(text).await;
        if outcome == ClipboardWrite::Failed {
            toasts.failure("复制失败", "剪贴板被其他程序占用或不可用，可重试");
            return;
        }
        toasts.info(clipboard_feedback(outcome, &ok_title));
    });
}

impl Toasts {
    pub fn new() -> Self {
        Self {
            manager: stored(ToastManager::new(ToastMotion::sonner())),
            next_id: stored(Some(0)),
            shown: signal(Vec::new()),
            expanded_windows: Rc::default(),
            records: stored(RecordStore::new()),
            summaries: signal(Vec::new()),
            overflow: signal(false),
            missed_toasts: signal(Vec::new()),
            displaced_toasts: signal(Vec::new()),
            accounted_displacements: stored(Vec::new()),
            open: signal(false),
            pinned: signal(None),
            window: 0,
            next_window: Rc::new(Cell::new(1)),
            schedule_owner: Owner::current(),
            schedule_enabled: Rc::new(Cell::new(false)),
            schedule_pending: Rc::new(Cell::new(false)),
        }
    }

    pub fn info(&self, title: impl Into<String>) {
        self.push(ToastPayload {
            title: short_title(&title.into()),
            positive: None,
            record: None,
            action: None,
            count: 1,
            window: self.window,
        });
    }

    pub fn success(&self, title: impl Into<String>) {
        self.push(ToastPayload {
            title: short_title(&title.into()),
            positive: Some(true),
            record: None,
            action: None,
            count: 1,
            window: self.window,
        });
    }

    pub fn success_with_action(
        &self,
        title: impl Into<String>,
        label: &'static str,
        run: impl Fn() + 'static,
    ) {
        self.push(ToastPayload {
            title: short_title(&title.into()),
            positive: Some(true),
            record: None,
            action: Some(ToastAction {
                label,
                run: Rc::new(run),
            }),
            count: 1,
            window: self.window,
        });
    }

    pub fn failure(&self, title: impl Into<String>, detail: impl Into<String>) {
        self.failure_payload(title.into(), detail.into(), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn failure_with_retry(
        &self,
        title: &str,
        detail: String,
        retry: impl Fn() + 'static,
    ) {
        self.failure_payload(
            title.into(),
            detail,
            Some(ToastAction {
                label: "重试保存",
                run: Rc::new(retry),
            }),
        );
    }

    fn failure_payload(&self, title: String, detail: String, action: Option<ToastAction>) {
        let summary = short_title(&title);
        let outcome = self.records.with(|records| records.record(title, detail));
        let record = match outcome {
            RecordOutcome::Added(id) | RecordOutcome::Merged(id) => Some(id),
            RecordOutcome::NotSaved => None,
        };
        self.sync_records();
        self.push(ToastPayload {
            title: summary,
            positive: Some(false),
            record,
            action,
            count: 1,
            window: self.window,
        });
    }

    fn sync_records(&self) {
        let (summaries, overflow): (Vec<RecordSummary>, bool) = self.records.with(|records| {
            (
                records
                    .entries()
                    .iter()
                    .map(|entry| RecordSummary {
                        id: entry.id,
                        title: short_title(&entry.title),
                        count: entry.count,
                        viewed: entry.viewed,
                    })
                    .collect(),
                records.overflow(),
            )
        });

        self.summaries.set(summaries);
        self.overflow.set(overflow);
    }

    fn push(&self, payload: ToastPayload) {
        let title = payload.title.clone();
        let pushed = self.next_id.with(|next| {
            self.manager
                .with(|manager| enqueue_toast(manager, next, payload, now()))
        });
        if pushed {
            self.sync();
            self.schedule();
        } else {
            self.missed_toasts
                .update(|titles| remember_missed_toast(titles, &title));
        }
    }

    fn schedule(&self) {
        if !self.schedule_enabled.get() || self.schedule_pending.replace(true) {
            return;
        }
        let handle = self.clone();
        self.schedule_owner.run(|| {
            set_timeout(TICK, move || handle.tick());
        });
    }

    fn tick(&self) {
        self.schedule_pending.set(false);
        let changed = self.manager.with(|manager| {
            manager
                .advance(now(), self.expanded_windows.get() > 0)
                .changed
        });
        if changed {
            self.sync();
        }
        if self.manager.with(|manager| !manager.is_empty()) {
            self.schedule();
        }
    }

    fn sync(&self) {
        let previous = self.shown.get();
        let (current, displaced) = self.manager.with(|manager| {
            let current = visible_toasts(manager);
            let displaced = self
                .accounted_displacements
                .with(|accounted| displaced_toasts(manager, &previous, &current, accounted));
            (current, displaced)
        });
        if !displaced.is_empty() {
            self.displaced_toasts.update(|titles| {
                for title in displaced {
                    remember_missed_toast(titles, &title);
                }
            });
        }
        self.shown.set(current);
    }

    pub(crate) fn for_window(&self) -> Self {
        let window = self.next_window.get();
        self.next_window.set(window.saturating_add(1));
        Self {
            open: signal(false),
            pinned: signal(None),
            window,
            ..self.clone()
        }
    }

    pub fn open_records(&self) {
        self.pinned.set(None);
        self.open.set(true);
    }

    pub(crate) fn close_records(&self) {
        self.open.try_set(false);
        self.pinned.try_set(None);
    }

    pub fn has_records(&self) -> bool {
        self.summaries.with(|entries| !entries.is_empty())
            || self.overflow.get()
            || self.missed_toasts.with(|titles| !titles.is_empty())
            || self.displaced_toasts.with(|titles| !titles.is_empty())
    }

    pub fn record_entry(&self) -> impl IntoElement {
        let handle = self.clone();
        let summaries = self.summaries;
        let available = self.clone();
        let shown = self.shown;
        let window = self.window;
        when(
            move || available.has_records(),
            move || {
                let open = handle.clone();
                let unread = computed(move || {
                    summaries.with(|entries| entries.iter().filter(|e| !e.viewed).count())
                });
                let tint = icon_dynamic(IconName::ErrorRecord, 16.0, move || {
                    if unread.get() != 0 {
                        crate::ui::destructive_color()
                    } else {
                        theme().muted_foreground
                    }
                });
                let press = move || open.open_records();
                super::buttons::button_shell()
                    .test_id("error-record-entry")
                    .accessibility_label("错误记录…")
                    .on_press(move |_: &nsh_ui::PressEvent| press())
                    .flex_shrink_0()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h_8()
                    .rounded(move || theme().radius)
                    .hover(|s| s.bg(move || theme().accent.opacity(0.55)))
                    .transition_colors()
                    .duration(motion::feedback)
                    .child(tint)
                    .child(when(
                        move || {
                            shown.with(|items| {
                                !items.iter().any(|(_, toast, _)| toast.window == window)
                            })
                        },
                        || {
                            text("错误记录")
                                .text_sm()
                                .text_color(move || theme().muted_foreground)
                        },
                    ))
                    .child(when(
                        move || unread.get() != 0,
                        move || {
                            text(move || unread.get().to_string())
                                .text_xs()
                                .text_color(crate::ui::destructive_color)
                        },
                    ))
                    .into_element()
            },
        )
    }

    pub fn record_panel(&self) -> impl IntoElement {
        let handle = self.clone();
        super::app_dialog_named(
            self.open,
            || "错误记录".to_owned(),
            move || handle.record_card().into_element(),
        )
    }

    fn record_card(&self) -> impl IntoElement {
        let summaries = self.summaries;
        let target = self.pinned.get_untracked();
        let pinned = target.map(|(id, _)| id);
        let dialog = RecordDialog {
            selected: signal(target),
            notice: signal(None),
        };
        let rows = self.clone();
        let clear = self.clone();
        let open = self.open;
        let notice = dialog.notice;
        let missed = self.missed_toasts;
        let displaced = self.displaced_toasts;
        let height = signal(0.0);
        let body = view()
            .w_full()
            .gap_3()
            .on_layout(move |bounds: &Bounds<Points>| height.set(bounds.size.height.0))
            .child(when(
                move || notice.get().is_some(),
                move || {
                    text(move || notice.get().unwrap_or_default())
                        .text_color(super::destructive_color)
                },
            ))
            .child(when(
                move || summaries.with(Vec::is_empty),
                || {
                    text("暂无错误记录")
                        .ui_hint()
                        .text_color(|| theme().muted_foreground)
                },
            ))
            .child(each(
                move || {
                    let mut entries = summaries.get();
                    if let Some(id) = pinned
                        && let Some(index) = entries.iter().position(|e| e.id == id)
                    {
                        entries[..=index].rotate_right(1);
                    }
                    entries
                },
                |entry| entry.id,
                move |entry, _| rows.record_row(dialog, entry).into_element(),
            ))
            .child(when(
                move || missed.with(|titles| !titles.is_empty()),
                move || {
                    view()
                        .items_start()
                        .gap_2()
                        .child(text("部分短通知未显示，最近的标题："))
                        .child(text(move || missed.with(|titles| titles.join("\n"))))
                        .child(action("清除未显示通知的标题", move || {
                            missed.set(Vec::new());
                        }))
                },
            ))
            .child(when(
                move || displaced.with(|titles| !titles.is_empty()),
                move || {
                    view()
                        .items_start()
                        .gap_2()
                        .child(text("部分短通知被挤出可见栈，可能未看到；最近的标题："))
                        .child(text(move || displaced.with(|titles| titles.join("\n"))))
                        .child(action("清除被挤出通知的标题", move || {
                            displaced.set(Vec::new());
                        }))
                },
            ));
        view()
            .size_full()
            .items_center()
            .justify_center()
            .px_4()
            .child(
                super::dialog_card()
                    .test_id("error-record-card")
                    .w_full()
                    .max_w(px(560.0))
                    .child(
                        if let Some(slot) =
                            use_context::<ErrorRecordsProps>().and_then(|props| props.header.get())
                        {
                            slot.element().w_full().into_element()
                        } else {
                            view()
                                .gap_3()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            text("错误记录")
                                                .ui_heading()
                                                .flex_1()
                                                .text_color(|| theme().foreground),
                                        )
                                        .child(super::icon_button(
                                            "关闭",
                                            IconName::Clear,
                                            move || open.set(false),
                                        )),
                                )
                                .child(
                                    text("记录仅在本次运行期间保留，详情可能包含敏感信息。")
                                        .ui_hint()
                                        .text_color(|| theme().muted_foreground),
                                )
                                .into_element()
                        },
                    )
                    .child(when(self.overflow, || {
                        text("部分新错误详情未保存，无法查看完整详情。")
                            .test_id("record-overflow")
                            .ui_hint()
                            .text_color(crate::ui::destructive_color)
                    }))
                    .child(super::hairline())
                    .child(
                        scroll()
                            .test_id("error-record-scroll")
                            .h(move || px(height.get()))
                            .flex_shrink(1.0)
                            .min_h_0()
                            .child(body),
                    )
                    .child(when(
                        move || summaries.with(|entries| entries.iter().any(|e| e.viewed)),
                        move || {
                            let h = clear.clone();
                            super::dialog_actions().child(super::compact_button(
                                "清除已查看记录",
                                || true,
                                move || {
                                    h.records.with(|records| {
                                        records.clear_viewed();
                                    });
                                    dialog.notice.set(None);
                                    dialog.selected.set(None);
                                    h.sync_records();
                                },
                            ))
                        },
                    )),
            )
    }

    fn record_row(
        &self,
        dialog: RecordDialog,
        entry: ReadSignal<RecordSummary>,
    ) -> impl IntoElement {
        let selected = dialog.selected;
        let expanded = computed(move || entry.with(|e| selected.get() == Some((e.id, e.count))));
        let remove = self.clone();
        let details = self.clone();
        view()
            .gap_2()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        view()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .label(move || {
                                entry.with(|e| {
                                    SharedString::from(format!("{} · {}", e.title, e.status()))
                                })
                            })
                            .child(
                                text(move || entry.with(|e| e.title.clone()))
                                    .ui_section()
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                text(move || entry.with(RecordSummary::status))
                                    .ui_hint()
                                    .text_color(move || {
                                        if entry.with(|e| e.viewed) {
                                            theme().muted_foreground
                                        } else {
                                            super::accent::accent_primary()
                                        }
                                    }),
                            ),
                    )
                    .child(super::compact_button(
                        move || {
                            if expanded.get() {
                                "收起详情"
                            } else {
                                "查看详情"
                            }
                        },
                        || true,
                        move || {
                            let e = entry.get();
                            selected.set((!expanded.get_untracked()).then_some((e.id, e.count)));
                        },
                    ))
                    .child(super::compact_button(
                        "移除",
                        || true,
                        move || remove.remove_record(dialog, entry.get().id),
                    )),
            )
            .child(when(
                move || expanded.get(),
                move || details.detail_view(dialog),
            ))
    }

    fn detail_view(&self, dialog: RecordDialog) -> AnyElement {
        let Some((id, count)) = dialog.selected.get() else {
            return view().into_element();
        };
        let detail = self.records.with(|records| {
            records
                .entries()
                .iter()
                .find(|entry| entry.id == id && entry.count == count)
                .map(|entry| (entry.title.clone(), entry.detail.clone()))
        });
        let Some((title, detail)) = detail else {
            return text("该记录已移除。").into_element();
        };
        let handle = self.clone();
        let layout_handled = Rc::new(Cell::new(false));
        view()
            .test_id("error-record-detail")
            .rounded(|| px(super::radius_tile()))
            .bg(|| theme().muted)
            .p_3()
            .gap_2()
            .on_layout(move |bounds: &Bounds<Points>| {
                if bounds.size.width.0 <= 0.0
                    || bounds.size.height.0 <= 0.0
                    || layout_handled.get()
                    || !handle.open.get()
                    || dialog.selected.get() != Some((id, count))
                {
                    return;
                }
                layout_handled.set(true);
                let marked = handle
                    .records
                    .with(|records| records.mark_viewed_if_current(id, count));
                if marked {
                    handle.dismiss_record(id);
                    dialog.notice.set(None);
                } else {
                    dialog.notice.set(Some(if count == u64::MAX {
                        "错误次数已达到上限，无法安全标记已查看。"
                    } else {
                        "记录已变化或已移除，请重新打开详情。"
                    }));
                    dialog.selected.set(None);
                }
                handle.sync_records();
            })
            .when(short_title(&title) != title, |v| {
                v.child(text(title).ui_label().text_color(|| theme().foreground))
            })
            .child(text(detail).text_sm().text_color(|| theme().foreground))
            .into_element()
    }

    fn remove_record(&self, dialog: RecordDialog, id: RecordId) {
        let snapshot = self.records.with(|records| {
            records
                .entries()
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| (entry.count, entry.viewed, short_title(&entry.title)))
        });
        match snapshot {
            None => dialog.notice.set(Some("记录已移除，请重新打开错误详情。")),
            Some((count, true, _)) => self.remove_confirmed(dialog, id, count),
            Some((count, false, title)) => {
                let handle = self.clone();
                spawn(async move {
                    let answer = alert_dialog()
                        .title(format!("移除 {title}？"))
                        .description("移除后将无法查看此记录的完整详情。")
                        .cancel("cancel", "取消")
                        .destructive("remove", "移除")
                        .show()
                        .await;
                    match answer {
                        Ok(result) if result.action.as_deref() == Some("remove") => {
                            handle.remove_confirmed(dialog, id, count);
                        }
                        Ok(_) => {}
                        Err(_) => dialog.notice.set(Some("无法打开移除确认，请重试。")),
                    }
                });
            }
        }
    }

    fn remove_confirmed(&self, dialog: RecordDialog, id: RecordId, count: u64) {
        let removed = self
            .records
            .with(|records| records.remove_if_current(id, count));
        if removed {
            dialog.notice.set(None);
            if dialog
                .selected
                .get()
                .is_some_and(|(selected_id, _)| selected_id == id)
            {
                dialog.selected.set(None);
            }
        } else {
            dialog.notice.set(Some(if count == u64::MAX {
                "错误次数已达到上限，无法安全移除记录。"
            } else {
                "记录已变化或已移除，请重新检查后重试。"
            }));
        }
        self.sync_records();
    }

    pub fn mount(&self) -> impl IntoElement {
        self.mount_stack(Anchor::BottomCenter)
    }

    pub(crate) fn mount_in_toolbar(&self) -> impl IntoElement {
        self.mount_stack(Anchor::TopLeft)
    }

    pub(crate) fn mount_in_header(&self) -> impl IntoElement {
        self.mount_stack(Anchor::TopRight)
    }

    fn mount_stack(&self, placement: Anchor) -> impl IntoElement {
        self.schedule_enabled.set(true);
        if !self.manager.with(|manager| manager.is_empty()) {
            self.schedule();
        }
        let expanded = Rc::new(Cell::new(false));
        let count = self.expanded_windows.clone();
        let set_expanded = move |next: bool| {
            if expanded.replace(next) != next {
                count.set(if next {
                    count.get() + 1
                } else {
                    count.get() - 1
                });
            }
        };
        let release = set_expanded.clone();
        cleanup(move || release(false));
        let stack_handle = self.clone();
        let stack = toast_stack().close_on_escape(false).placement(placement);
        let stack = match placement {
            Anchor::TopLeft => stack.absolute().top_0().left_0().w_full(),
            Anchor::TopRight => stack
                .absolute()
                .top(px(-6.0))
                .right(px(0.0))
                .w(px(384.0))
                .max_w(relative(0.72)),
            _ => stack
                .absolute()
                .self_center()
                .bottom(move || px(if super::compact_height() { 8.0 } else { 24.0 }))
                .w(px(360.0))
                .max_w(relative(0.95)),
        };
        let shown = self.shown;
        let window = self.window;
        stack
            .on_expanded_change(move |next: &bool| set_expanded(*next))
            .child(each(
                move || shown.with(|items| window_toasts(items, window)),
                |(id, _, _)| *id,
                move |item, _| {
                    let dismiss = stack_handle.clone();
                    let open = stack_handle.clone();
                    let close = stack_handle.clone();
                    let surface = toast()
                        .test_id("notification-toast")
                        .transition_status(move || item.get().2)
                        .accessibility_label(move || {
                            (!cfg!(target_arch = "wasm32"))
                                .then(|| item.get().1.title.clone().into())
                        })
                        .on_dismiss_request(move || dismiss.dismiss(item.get().0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .rounded(move || px(radius_card()))
                        .px_3()
                        .py_1()
                        .bg(move || theme().card)
                        .shadow_sm();
                    crate::window_chrome::overlay_glass(surface)
                        .transition_opacity()
                        .ease_out()
                        .duration(motion::settle)
                        .starting_class("opacity-0")
                        .ending_class("opacity-0")
                        .child(status_dot(move || item.get().1.positive))
                        .child(
                            text(move || status_word(item.get().1.positive))
                                .text_xs()
                                .flex_shrink_0()
                                .text_color(move || status_tint(item.get().1.positive)),
                        )
                        .child(
                            text(move || item.get().1.title.clone())
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(when(
                            move || item.get().1.count > 1,
                            move || {
                                text(move || format!("×{}", item.get().1.count))
                                    .text_xs()
                                    .flex_shrink_0()
                                    .font_family(crate::ui::mono_family)
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(when(
                            move || {
                                item.get().1.positive == Some(false)
                                    && item.get().1.record.is_none()
                            },
                            || {
                                text("详情未保存")
                                    .ui_hint()
                                    .text_color(super::warning_color)
                            },
                        ))
                        .child(when(
                            move || item.get().1.action.is_some(),
                            move || {
                                action(
                                    move || {
                                        item.get()
                                            .1
                                            .action
                                            .as_ref()
                                            .map_or_else(SharedString::default, |a| {
                                                SharedString::from(a.label)
                                            })
                                    },
                                    move || {
                                        let run =
                                            item.get().1.action.as_ref().map(|a| a.run.clone());
                                        if let Some(run) = run {
                                            run();
                                        }
                                    },
                                )
                            },
                        ))
                        .child(when(
                            move || {
                                let payload = item.get().1;
                                payload.positive == Some(false)
                                    && payload.record.is_some()
                                    && (placement != Anchor::TopLeft || payload.action.is_none())
                            },
                            move || {
                                let h = open.clone();
                                action("查看记录…", move || {
                                    let record = item.get().1.record;
                                    let snapshot = h.summaries.with(|summaries| {
                                        summaries
                                            .iter()
                                            .find(|e| Some(e.id) == record)
                                            .map(|e| (e.id, e.count))
                                    });
                                    h.dismiss(item.get().0);
                                    h.pinned.set(snapshot);
                                    h.open.set(true);
                                })
                            },
                        ))
                        .child(super::icon_button(
                            "关闭通知",
                            IconName::Clear,
                            move || close.dismiss(item.get().0),
                        ))
                },
            ))
    }

    fn dismiss_record(&self, record: RecordId) {
        let changed = self.manager.with(|manager| {
            let ids: Vec<_> = manager
                .iter()
                .filter_map(|(id, payload, _)| (payload.record == Some(record)).then_some(*id))
                .collect();
            let mut changed = false;
            for id in ids {
                changed |= manager.dismiss(&id, now());
            }
            changed
        });
        if changed {
            self.sync();
        }
    }

    fn dismiss(&self, id: u64) {
        self.manager.with(|m| m.dismiss(&id, now()));
        self.sync();
    }
}

impl Default for Toasts {
    fn default() -> Self {
        Self::new()
    }
}

fn action(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    super::small_action(on_press)
        .child(text(label).text_sm().text_color(move || theme().foreground))
}

fn status_tint(positive: Option<bool>) -> AdaptiveColor {
    match positive {
        Some(true) => crate::ui::success_color(),
        Some(false) => crate::ui::destructive_color(),
        None => theme().muted_foreground,
    }
}

fn status_word(positive: Option<bool>) -> &'static str {
    match positive {
        Some(true) => "成功",
        Some(false) => "失败",
        None => "提示",
    }
}

fn status_dot(positive: impl Fn() -> Option<bool> + 'static) -> impl IntoElement {
    view()
        .w(px(8.0))
        .h(px(8.0))
        .rounded_full()
        .flex_shrink_0()
        .bg(move || status_tint(positive()))
}

fn count_label(count: u64) -> String {
    if count == u64::MAX {
        "次数已达上限".to_owned()
    } else {
        format!("{count} 次")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::{DialogAnswer, Headless};
    use std::time::{Duration, SystemTime};

    fn record_race_app() -> Result<Headless, String> {
        let mut config = EngineConfig::new(Root::of::<RecordRaceFixture>());
        config.clock = nsh_core::time::Clock::manual(SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.pause_clock()?;
        Ok(app)
    }

    #[test]
    fn repeated_failure_restarts_the_timeout_without_sticking() {
        let motion = ToastMotion::sonner();
        let mut manager = ToastManager::new(motion);
        let mut next = Some(0);
        let start = Instant::now();
        let failure = ToastPayload {
            title: "检查更新失败".into(),
            positive: Some(false),
            record: None,
            action: None,
            count: 1,
            window: 0,
        };
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            failure.clone(),
            start
        ));
        manager.advance(start + motion.duration, false);
        let repeat = start + Duration::from_secs(7);
        assert!(enqueue_toast(&mut manager, &mut next, failure, repeat));
        let presented = repeat + motion.duration;
        manager.advance(presented, false);
        assert!(
            manager
                .advance(presented + Duration::from_secs(2), false)
                .ending
                .is_empty()
        );
        assert_eq!(
            manager
                .advance(presented + Duration::from_secs(8), false)
                .ending,
            vec![0]
        );
    }

    #[test]
    fn failure_toasts_merge_by_title() {
        let mut manager = ToastManager::new(ToastMotion::sonner());
        let mut next = Some(0u64);
        let failure = |title: &str| ToastPayload {
            title: title.to_owned(),
            positive: Some(false),
            record: None,
            action: None,
            count: 1,
            window: 0,
        };
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            failure("复制失败"),
            now()
        ));
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            failure("复制失败"),
            now()
        ));
        assert_eq!(manager.len(), 1, "同题失败通知合并为一条");
        assert_eq!(manager.iter().next().unwrap().1.count, 2);
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            failure("其他失败"),
            now()
        ));
        assert_eq!(manager.len(), 2, "不同标题不合并");
        assert_eq!(next, Some(2), "合并不消耗新 id，新条目消耗一个");

        let mut info_manager = ToastManager::new(ToastMotion::sonner());
        let mut info_next = Some(0u64);
        let info = ToastPayload {
            title: "复制失败".to_owned(),
            positive: None,
            record: None,
            action: None,
            count: 1,
            window: 0,
        };
        assert!(enqueue_toast(
            &mut info_manager,
            &mut info_next,
            info.clone(),
            now()
        ));
        assert!(enqueue_toast(
            &mut info_manager,
            &mut info_next,
            info,
            now()
        ));
        assert_eq!(info_manager.len(), 2, "非失败态不合并");
    }

    #[component]
    fn WindowRecordFixture() -> impl IntoElement {
        let main = Toasts::new();
        let settings = main.for_window();
        let report = main.clone();
        let other = settings.clone();
        view()
            .flex_1()
            .child(action("模拟失败", move || {
                report.failure("共享错误", "详细原因")
            }))
            .child(action("设置中查看", move || other.open_records()))
            .child(main.record_panel())
            .child(settings.record_panel())
            .child(main.mount())
            .child(text(move || {
                format!("主窗 {} 设置 {}", main.open.get(), settings.open.get())
            }))
    }

    #[test]
    fn record_dialog_is_local_but_viewed_status_is_shared() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<WindowRecordFixture>()))
            .map_err(|e| e.to_string())?;
        app.set_viewport(Size::new(Points(960.), Points(680.)))?;
        app.wait_for_within("模拟失败", Duration::from_secs(5))?;
        app.press("模拟失败")?;
        app.press("查看记录…")?;
        app.wait_for_within("详细原因", Duration::from_secs(5))?;
        assert!(
            app.screen().matches("主窗 true 设置 false")?,
            "{:?}",
            app.screen().texts()
        );
        let nodes = app.screen().layout_nodes();
        let bounds = |id: &str| {
            nodes
                .iter()
                .find(|n| n.test_id.as_deref() == Some(id))
                .unwrap()
                .bounds
        };
        let card = bounds("error-record-card");
        let detail = bounds("error-record-detail");
        let viewport = bounds("error-record-scroll");
        assert!(
            card.size.width.0 <= 560. && card.size.height.0 < 340.,
            "{card:?}"
        );
        assert!(
            (card.origin.x.0 * 2. + card.size.width.0 - 960.).abs() <= 1.,
            "{card:?}"
        );
        assert!(
            (card.origin.y.0 * 2. + card.size.height.0 - 680.).abs() <= 1.,
            "{card:?}"
        );
        assert!(
            detail.size.height.0 > 0.
                && detail.origin.y.0 + detail.size.height.0
                    <= viewport.origin.y.0 + viewport.size.height.0 + 1.,
            "{detail:?} {viewport:?}"
        );
        app.press_key("escape")?;
        app.wait_for_gone("详细原因", Duration::from_secs(3))?;
        app.press("设置中查看")?;
        app.wait_for_within("label:共享错误 · 已查看 · 1 次", Duration::from_secs(5))?;
        assert!(app.screen().matches("主窗 false 设置 true")?);
        assert!(!app.screen().matches("详细原因")?);
        Ok(())
    }

    #[component]
    fn RecordFixture() -> impl IntoElement {
        let toasts = Toasts::new();
        let produce = toasts.clone();
        let inform = toasts.clone();
        view()
            .flex_1()
            .child(action("产生错误", move || {
                produce.failure("测试错误", "完整详情")
            }))
            .child(action("产生提示", move || inform.info("短提示")))
            .child(toasts.record_entry())
            .child(toasts.record_panel())
            .child(toasts.mount())
    }

    #[test]
    fn expiring_notifications_keep_unread_error_details() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<RecordFixture>());
        config.clock = nsh_core::time::Clock::manual(SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.pause_clock()?;
        app.wait_for_within("产生错误", Duration::from_secs(10))?;
        app.press("role:button[产生错误]")?;
        app.press("role:button[产生提示]")?;
        app.run_for(Duration::from_millis(2400))?;
        assert!(app.screen().matches("短提示")?);
        app.run_for(Duration::from_secs(1))?;
        assert!(!app.screen().matches("短提示")?);
        assert!(app.screen().matches("role:button[查看记录…]")?);
        app.run_for(Duration::from_secs(6))?;
        assert!(!app.screen().matches("id:notification-toast")?);
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("label:测试错误 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[查看详情]")?;
        app.wait_for_within("完整详情", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn record_survives_toast_and_unviewed_removal_requires_confirmation() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<RecordFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("产生错误", Duration::from_secs(10))?;
        app.press("role:button[产生错误]")?;
        app.press("role:button[关闭通知]")?;
        app.wait_for_gone("id:notification-toast", Duration::from_secs(2))?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("label:测试错误 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.answer_dialogs_myself();
        app.press("role:button[移除]")?;
        assert!(app.pending_dialog().is_some(), "移除未查看记录应先确认");
        app.answer_dialog(DialogAnswer::Press("取消".into()))?;
        app.wait_for_within("label:测试错误 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[查看详情]")?;
        app.wait_for_within("完整详情", Duration::from_secs(10))?;
        app.wait_for_within("label:测试错误 · 已查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[关闭]")?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("label:测试错误 · 已查看 · 1 次", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn reopened_recurrence_is_unviewed_until_detail_is_laid_out() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<RecordFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("产生错误", Duration::from_secs(10))?;
        app.press("role:button[产生错误]")?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("label:测试错误 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[查看详情]")?;
        app.wait_for_within("label:测试错误 · 已查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[关闭]")?;
        app.press("role:button[产生错误]")?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("label:测试错误 · 未查看 · 2 次", Duration::from_secs(10))?;
        app.press("role:button[查看详情]")?;
        app.wait_for_within("完整详情", Duration::from_secs(10))?;
        app.wait_for_within("label:测试错误 · 已查看 · 2 次", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn viewing_from_menu_only_dismisses_the_corresponding_failure() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<RecordFixture>()))
            .map_err(|e| e.to_string())?;
        app.wait_for_within("产生错误", Duration::from_secs(5))?;
        app.press("产生提示")?;
        app.press("产生错误")?;
        app.press("role:button[错误记录…]")?;
        app.press("role:button[查看详情]")?;
        app.wait_for_within("label:测试错误 · 已查看 · 1 次", Duration::from_secs(2))?;
        app.press("role:button[关闭]")?;
        app.wait_for_gone("role:button[查看记录…]", Duration::from_secs(2))?;
        assert!(app.screen().matches("短提示")?);
        Ok(())
    }

    #[test]
    fn viewing_failure_dismisses_toast_but_keeps_record_accessible() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<RecordFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("产生错误", Duration::from_secs(10))?;
        app.press("role:button[产生错误]")?;
        app.press("role:button[查看记录…]")?;
        app.wait_for_within("完整详情", Duration::from_secs(10))?;
        app.wait_for_within("label:测试错误 · 已查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[收起详情]")?;
        app.wait_for_gone("完整详情", Duration::from_secs(2))?;
        app.press("role:button[关闭]")?;
        app.wait_for_gone("label:测试错误 · 已查看 · 1 次", Duration::from_secs(2))?;
        app.wait_for_gone("id:notification-toast", Duration::from_secs(2))?;
        app.press("role:button[错误记录…]")?;
        app.press("role:button[查看详情]")?;
        app.wait_for_within("完整详情", Duration::from_secs(10))?;
        Ok(())
    }

    #[component]
    fn RecordRaceFixture() -> impl IntoElement {
        let toasts = Toasts::new();
        let recurrence = toasts.clone();
        let capacity = toasts.clone();
        let burst = toasts.clone();
        view()
            .flex_1()
            .child(action("安排复发", move || {
                recurrence.failure("原始错误", "原始详情");
                let h = recurrence.clone();
                set_timeout(Duration::from_secs(3), move || {
                    h.failure("原始错误", "原始详情")
                });
            }))
            .child(action("安排回收", move || {
                capacity.failure("原始错误", "原始详情");
                for i in 1..100 {
                    capacity.failure(format!("填充错误 {i}"), "填充详情");
                }
                let h = capacity.clone();
                set_timeout(Duration::from_secs(3), move || {
                    h.failure("新记录", "新详情")
                });
            }))
            .child(action("填满通知", move || {
                for i in 0..=TOAST_LIMIT {
                    burst.failure(format!("突发错误 {i}"), "详情");
                }
            }))
            .child(toasts.record_entry())
            .child(toasts.record_panel())
    }

    #[component]
    fn MissedToastFixture() -> impl IntoElement {
        let toasts = Toasts::new();
        let burst = toasts.clone();
        let again = toasts.clone();
        view()
            .flex_1()
            .child(action("产生满载", move || {
                for i in 0..TOAST_LIMIT {
                    burst.info(format!("已有通知 {i}"));
                }
                for i in 0..6 {
                    burst.success(format!("未显示 {i}"));
                }
                burst.failure("已保存错误", "完整详情");
                burst.failure("未保存错误", "x".repeat(1024 * 1024 + 1));
            }))
            .child(action("再次产生通知", move || {
                again.info("再次未显示")
            }))
            .child(toasts.record_entry())
            .child(toasts.record_panel())
    }

    #[test]
    fn missed_toasts_are_shown_and_clearable_without_clearing_record_overflow() -> Result<(), String>
    {
        let mut app = Headless::start(EngineConfig::new(Root::of::<MissedToastFixture>()))
            .map_err(|error| error.to_string())?;
        app.set_viewport(Size::new(Points(390.0), Points(844.0)))?;
        app.wait_for_within("产生满载", Duration::from_secs(10))?;
        app.press("role:button[产生满载]")?;
        app.wait_for_within("role:button[错误记录…]", Duration::from_secs(10))?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("部分短通知未显示，最近的标题：", Duration::from_secs(10))?;
        app.wait_for_within(
            "部分短通知被挤出可见栈，可能未看到；最近的标题：",
            Duration::from_secs(10),
        )?;
        app.wait_for_within(
            "未显示 3\n未显示 4\n未显示 5\n已保存错误\n未保存错误",
            Duration::from_secs(10),
        )?;
        app.wait_for_within("label:已保存错误 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.wait_for_within(
            "部分新错误详情未保存，无法查看完整详情。",
            Duration::from_secs(10),
        )?;
        app.press("role:button[清除未显示通知的标题]")?;
        app.wait_for_gone("部分短通知未显示，最近的标题：", Duration::from_secs(3))?;
        app.wait_for_within(
            "部分新错误详情未保存，无法查看完整详情。",
            Duration::from_secs(10),
        )?;
        app.wait_for_within("label:已保存错误 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[关闭]")?;
        app.press("role:button[再次产生通知]")?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("再次未显示", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn missed_toast_titles_are_bounded_and_keep_only_recent_unicode_summaries() {
        let mut titles = Vec::new();
        for i in 0..MISSED_TOAST_LIMIT + 2 {
            remember_missed_toast(&mut titles, &i.to_string());
        }
        assert_eq!(titles, vec!["2", "3", "4", "5", "6"]);
        remember_missed_toast(&mut titles, &"错".repeat(SUMMARY_CHARS + 1));
        assert_eq!(titles.len(), MISSED_TOAST_LIMIT);
        assert_eq!(titles[4], format!("{}…", "错".repeat(SUMMARY_CHARS)));
    }

    #[test]
    fn error_is_recorded_even_when_toast_capacity_is_full() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<RecordRaceFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("填满通知", Duration::from_secs(10))?;
        app.press("role:button[填满通知]")?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("label:突发错误 8 · 未查看 · 1 次", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn removal_conflict_belongs_only_to_the_open_dialog() -> Result<(), String> {
        let mut app = record_race_app()?;
        app.answer_dialogs_myself();
        app.wait_for("安排复发")?;
        app.press("安排复发")?;
        app.press("role:button[错误记录…]")?;
        app.press("role:button[移除]")?;
        app.run_for(Duration::from_secs(3))?;
        app.answer_dialog(DialogAnswer::Press("移除".into()))?;
        let conflict = "记录已变化或已移除，请重新检查后重试。";
        app.wait_for(conflict)?;
        app.press("role:button[关闭]")?;
        app.wait_for_gone(conflict, Duration::from_secs(5))?;
        app.press("role:button[错误记录…]")?;
        app.wait_for("label:原始错误 · 未查看 · 2 次")?;
        assert!(!app.screen().matches(conflict)?);
        Ok(())
    }

    #[test]
    fn recurrence_while_detail_open_refreshes_on_same_row() -> Result<(), String> {
        let mut app = record_race_app()?;
        app.wait_for_within("安排复发", Duration::from_secs(10))?;
        app.press("role:button[安排复发]")?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("label:原始错误 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[查看详情]")?;
        app.wait_for_within("label:原始错误 · 已查看 · 1 次", Duration::from_secs(10))?;
        app.run_for(Duration::from_millis(2999))?;
        assert!(app.screen().matches("label:原始错误 · 已查看 · 1 次")?);
        assert!(!app.screen().matches("label:原始错误 · 未查看 · 2 次")?);
        app.run_for(Duration::from_millis(1))?;
        app.wait_for_within("label:原始错误 · 未查看 · 2 次", Duration::from_secs(10))?;
        app.press("role:button[查看详情]")?;
        app.wait_for_within("label:原始错误 · 已查看 · 2 次", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn reclaimed_selected_record_removes_detail_from_panel() -> Result<(), String> {
        let mut app = record_race_app()?;
        app.wait_for_within("安排回收", Duration::from_secs(10))?;
        app.press("role:button[安排回收]")?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within("label:原始错误 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.press("role:button[查看详情] >> nth=0")?;
        app.wait_for_within("原始详情", Duration::from_secs(10))?;
        let nodes = app.screen().layout_nodes();
        let viewport = nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some("error-record-scroll"))
            .unwrap();
        assert!(
            viewport.bounds.size.height.0 > 0. && viewport.bounds.size.height.0 < 520.,
            "{:?}",
            viewport.bounds
        );
        assert!(
            viewport
                .scroll
                .as_ref()
                .unwrap()
                .content_size
                .unwrap()
                .height
                > viewport.bounds.size.height
        );
        app.wait_for_within("label:原始错误 · 已查看 · 1 次", Duration::from_secs(10))?;
        app.run_for(Duration::from_millis(2999))?;
        assert!(app.screen().matches("原始详情")?);
        assert!(!app.screen().matches("label:新记录 · 未查看 · 1 次")?);
        app.run_for(Duration::from_millis(1))?;
        app.wait_for_within("label:新记录 · 未查看 · 1 次", Duration::from_secs(10))?;
        app.wait_for_gone("原始详情", Duration::from_secs(3))?;
        Ok(())
    }

    #[test]
    fn toast_capacity_uses_fresh_ids_and_exhaustion_never_wraps() {
        let mut manager = ToastManager::new(ToastMotion::sonner());
        let mut next = Some(0);
        let at = Instant::now();
        let payload = ToastPayload {
            title: "通知".into(),
            positive: None,
            record: None,
            action: None,
            count: 1,
            window: 0,
        };
        for id in 0..TOAST_LIMIT as u64 {
            assert!(enqueue_toast(&mut manager, &mut next, payload.clone(), at));
            assert_eq!(next, Some(id + 1));
        }
        let before = visible_toasts(&manager);
        assert!(!enqueue_toast(&mut manager, &mut next, payload.clone(), at));
        assert_eq!(manager.len(), TOAST_LIMIT);
        assert_eq!(visible_toasts(&manager), before);
        assert_eq!(next, Some(TOAST_LIMIT as u64));
        manager.dismiss(&0, at);
        manager.advance(at + Duration::from_secs(10), false);
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            payload.clone(),
            at + Duration::from_secs(10)
        ));
        assert_eq!(next, Some(TOAST_LIMIT as u64 + 1));
        let mut empty = ToastManager::new(ToastMotion::sonner());
        let mut last = Some(u64::MAX);
        assert!(enqueue_toast(&mut empty, &mut last, payload.clone(), at));
        assert_eq!(last, None);
        assert!(!enqueue_toast(&mut empty, &mut last, payload, at));
    }

    #[test]
    fn failure_toasts_expire_after_short_ones() {
        let motion = ToastMotion::sonner();
        let mut manager = ToastManager::new(motion);
        let mut next = Some(0);
        let at = Instant::now();
        let payload = |title: &str, positive: Option<bool>| ToastPayload {
            title: title.to_string(),
            positive,
            record: None,
            action: None,
            count: 1,
            window: 0,
        };
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            payload("失败", Some(false)),
            at
        ));
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            payload("提示", None),
            at
        ));
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            payload("成功", Some(true)),
            at
        ));
        manager.advance(at + motion.duration, false);
        let advanced = manager.advance(at + motion.duration + DEFAULT_TIMEOUT, false);
        assert_eq!(advanced.ending, vec![1, 2], "info/success 按 5s 到期");
        manager.advance(
            at + motion.duration + DEFAULT_TIMEOUT + motion.exit_duration,
            false,
        );
        let surviving: Vec<_> = manager
            .iter()
            .map(|(id, value, _)| (*id, value.title.clone()))
            .collect();
        assert_eq!(surviving, vec![(0, "失败".to_string())]);
        let expiry = at + motion.duration + FAILURE_TIMEOUT;
        assert_eq!(manager.advance(expiry, false).ending, vec![0]);
        manager.advance(expiry + motion.exit_duration, false);
        assert!(manager.is_empty());
    }

    #[test]
    fn displaced_toasts_are_accounted_once_across_real_lifecycle() {
        let motion = ToastMotion::sonner();
        let mut manager = ToastManager::new(motion);
        let mut next = Some(0);
        let mut previous = Vec::new();
        let mut accounted = Vec::new();
        let mut titles = Vec::new();
        let start = Instant::now();
        let mut sync = |manager: &ToastManager<u64, ToastPayload>| {
            let current = visible_toasts(manager);
            for title in displaced_toasts(manager, &previous, &current, &mut accounted) {
                remember_missed_toast(&mut titles, &title);
            }
            previous = current;
        };

        for id in 0..4 {
            assert!(enqueue_toast(
                &mut manager,
                &mut next,
                ToastPayload {
                    title: format!("通知 {id}"),
                    positive: None,
                    record: None,
                    action: None,
                    count: 1,
                    window: 0,
                },
                start,
            ));
            sync(&manager);
        }
        manager.advance(start + motion.duration, false);
        sync(&manager);
        assert!(manager.dismiss(&3, start + motion.duration));
        sync(&manager);
        manager.advance(start + motion.duration + motion.exit_duration, false);
        sync(&manager);
        assert!(enqueue_toast(
            &mut manager,
            &mut next,
            ToastPayload {
                title: "通知 4".into(),
                positive: None,
                record: None,
                action: None,
                count: 1,
                window: 0,
            },
            start + motion.duration + motion.exit_duration,
        ));
        sync(&manager);
        manager.advance(start + motion.duration * 2 + motion.exit_duration, false);
        sync(&manager);
        manager.advance(
            start + motion.duration * 2 + motion.exit_duration + DEFAULT_TIMEOUT,
            false,
        );
        sync(&manager);
        manager.advance(
            start + motion.duration * 2 + motion.exit_duration * 2 + DEFAULT_TIMEOUT,
            false,
        );
        sync(&manager);

        assert_eq!(titles, vec!["通知 0"]);
        assert!(manager.is_empty());
        assert!(accounted.is_empty());
    }

    #[test]
    fn ending_toasts_are_not_counted_as_displaced_when_new_toasts_arrive() {
        for timed_out in [false, true] {
            let motion = ToastMotion::sonner();
            let mut manager = ToastManager::new(motion);
            let mut next = Some(0);
            let start = Instant::now();
            for id in 0..3 {
                assert!(enqueue_toast(
                    &mut manager,
                    &mut next,
                    ToastPayload {
                        title: format!("通知 {id}"),
                        positive: None,
                        record: None,
                        action: None,
                        count: 1,
                        window: 0,
                    },
                    start,
                ));
            }
            manager.advance(start + motion.duration, false);
            let mut previous = visible_toasts(&manager);
            let at = if timed_out {
                let at = start + motion.duration + DEFAULT_TIMEOUT;
                assert_eq!(manager.advance(at, false).ending, vec![0, 1, 2]);
                at
            } else {
                let at = start + motion.duration;
                assert!(manager.dismiss(&0, at));
                previous = visible_toasts(&manager);
                at
            };
            let mut accounted = Vec::new();
            for id in 3..=if timed_out { 6 } else { 4 } {
                assert!(enqueue_toast(
                    &mut manager,
                    &mut next,
                    ToastPayload {
                        title: format!("通知 {id}"),
                        positive: None,
                        record: None,
                        action: None,
                        count: 1,
                        window: 0,
                    },
                    at,
                ));
                let current = visible_toasts(&manager);
                let displaced = displaced_toasts(&manager, &previous, &current, &mut accounted);
                if id == 3 {
                    assert!(displaced.is_empty(), "Ending 通知不应计为挤出");
                } else if id == if timed_out { 6 } else { 4 } {
                    assert_eq!(displaced, vec![if timed_out { "通知 3" } else { "通知 1" }]);
                } else {
                    assert!(displaced.is_empty());
                }
                previous = current;
            }
        }
    }

    #[component]
    fn DisplacedToastFixture() -> impl IntoElement {
        let toasts = Toasts::new();
        let burst = toasts.clone();
        view()
            .flex_1()
            .child(action("挤出通知", move || {
                for i in 0..4 {
                    burst.info(format!("通知 {i}"));
                }
            }))
            .child(toasts.record_entry())
            .child(toasts.record_panel())
            .child(toasts.mount())
    }

    #[test]
    fn displaced_title_is_visible_and_clearable() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<DisplacedToastFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("挤出通知", Duration::from_secs(10))?;
        app.press("role:button[挤出通知]")?;
        app.wait_for_within("role:button[错误记录…]", Duration::from_secs(10))?;
        app.press("role:button[错误记录…]")?;
        app.wait_for_within(
            "部分短通知被挤出可见栈，可能未看到；最近的标题：",
            Duration::from_secs(10),
        )?;
        app.wait_for_within("通知 0", Duration::from_secs(10))?;
        app.press("role:button[清除被挤出通知的标题]")?;
        app.wait_for_gone(
            "部分短通知被挤出可见栈，可能未看到；最近的标题：",
            Duration::from_secs(3),
        )?;
        Ok(())
    }

    #[test]
    fn rendered_toasts_include_at_most_three_even_when_ending() {
        let mut manager = ToastManager::new(ToastMotion::sonner());
        let mut next = Some(0);
        let at = Instant::now();
        for id in 0..TOAST_LIMIT {
            assert!(enqueue_toast(
                &mut manager,
                &mut next,
                ToastPayload {
                    title: id.to_string(),
                    positive: None,
                    record: None,
                    action: None,
                    count: 1,
                    window: 0,
                },
                at
            ));
        }
        for id in 0..5 {
            manager.dismiss(&id, at);
        }
        assert!(manager.visible(VISIBLE_LIMIT).count() > VISIBLE_LIMIT);
        let visible = visible_toasts(&manager);
        assert_eq!(visible.len(), VISIBLE_LIMIT);
        assert_eq!(
            visible.iter().map(|entry| entry.0).collect::<Vec<_>>(),
            vec![5, 6, 7]
        );
    }

    #[test]
    fn visible_toasts_keeps_latest_three_per_window_with_total_limit() {
        let mut manager = ToastManager::new(ToastMotion::sonner());
        let mut next = Some(0);
        let at = Instant::now();
        let payload = |window: u64, title: &str| ToastPayload {
            title: title.to_owned(),
            positive: None,
            record: None,
            action: None,
            count: 1,
            window,
        };
        for (window, title) in [
            (0, "主 0"),
            (1, "设 0"),
            (0, "主 1"),
            (1, "设 1"),
            (0, "主 2"),
            (1, "设 2"),
            (0, "主 3"),
            (1, "设 3"),
        ] {
            assert!(enqueue_toast(
                &mut manager,
                &mut next,
                payload(window, title),
                at
            ));
        }
        assert_eq!(manager.len(), TOAST_LIMIT);
        assert!(!enqueue_toast(
            &mut manager,
            &mut next,
            payload(0, "溢出"),
            at
        ));
        let visible = visible_toasts(&manager);
        assert_eq!(
            visible
                .iter()
                .map(|(_, payload, _)| payload.title.as_str())
                .collect::<Vec<_>>(),
            vec!["主 1", "设 1", "主 2", "设 2", "主 3", "设 3"]
        );
        assert_eq!(
            visible
                .iter()
                .map(|(_, payload, _)| payload.window)
                .collect::<Vec<_>>(),
            vec![0, 1, 0, 1, 0, 1]
        );
    }

    #[test]
    fn summaries_are_bounded_and_preserve_unicode_boundaries() {
        let title = "错".repeat(SUMMARY_CHARS + 1);
        assert_eq!(
            short_title(&title),
            format!("{}…", "错".repeat(SUMMARY_CHARS))
        );
        assert_eq!(short_title("短标题"), "短标题");
    }

    #[test]
    fn clipboard_feedback_maps_each_outcome() {
        assert_eq!(
            clipboard_feedback(ClipboardWrite::Written, "已复制分享链接"),
            "已复制分享链接"
        );
        assert_eq!(
            clipboard_feedback(ClipboardWrite::Requested, "已复制分享链接"),
            "已发送复制请求"
        );
        assert_eq!(
            clipboard_feedback(ClipboardWrite::Failed, "已复制分享链接"),
            "复制失败，请重试"
        );
    }

    #[test]
    fn window_toasts_only_include_their_own_window() {
        let payload = |window: u64| ToastPayload {
            title: format!("通知 {window}"),
            positive: None,
            record: None,
            action: None,
            count: 1,
            window,
        };
        let shown = vec![
            (0, payload(0), ToastTransitionStatus::Present),
            (1, payload(7), ToastTransitionStatus::Present),
            (2, payload(0), ToastTransitionStatus::Present),
        ];
        assert_eq!(
            window_toasts(&shown, 0)
                .iter()
                .map(|(id, _, _)| *id)
                .collect::<Vec<_>>(),
            vec![0, 2]
        );
        assert_eq!(
            window_toasts(&shown, 7)
                .iter()
                .map(|(id, _, _)| *id)
                .collect::<Vec<_>>(),
            vec![1]
        );
        assert!(window_toasts(&shown, 99).is_empty());
    }

    #[component]
    fn WindowScopeFixture() -> impl IntoElement {
        let main = Toasts::new();
        let settings = main.for_window();
        let report_main = main.clone();
        let report_settings = settings.clone();
        view()
            .flex_1()
            .child(action("主窗通知", move || report_main.info("主窗消息")))
            .child(action("设置通知", move || {
                report_settings.info("设置消息")
            }))
            .child(
                view()
                    .test_id("main-stack")
                    .relative()
                    .w_full()
                    .h(px(320.0))
                    .child(main.mount()),
            )
            .child(
                view()
                    .test_id("settings-stack")
                    .relative()
                    .w_full()
                    .h(px(320.0))
                    .child(settings.mount()),
            )
    }

    #[test]
    fn shared_toast_is_rendered_only_in_its_own_window() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<WindowScopeFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("主窗通知", Duration::from_secs(5))?;
        let count = |app: &Headless| {
            app.screen()
                .layout_nodes()
                .iter()
                .filter(|n| n.test_id.as_deref() == Some("notification-toast"))
                .count()
        };
        app.press("主窗通知")?;
        app.wait_for_within("id:main-stack >> text:主窗消息", Duration::from_secs(5))?;
        assert_eq!(count(&app), 1);
        assert!(!app.screen().matches("id:settings-stack >> text:主窗消息")?);
        app.press("设置通知")?;
        app.wait_for_within("id:settings-stack >> text:设置消息", Duration::from_secs(5))?;
        assert_eq!(count(&app), 2);
        assert!(app.screen().matches("id:main-stack >> text:主窗消息")?);
        assert!(!app.screen().matches("id:main-stack >> text:设置消息")?);
        assert!(!app.screen().matches("id:settings-stack >> text:主窗消息")?);
        Ok(())
    }

    #[component]
    fn RetryActionFixture() -> impl IntoElement {
        let toasts = Toasts::new();
        let old = toasts.clone();
        let new = toasts.clone();
        let result = signal("未执行");
        let old_result = result;
        let new_result = result;
        view()
            .flex_1()
            .child(action("旧重试", move || {
                old.failure_with_retry("保存失败", "旧详情".into(), move || {
                    old_result.set("旧回调")
                })
            }))
            .child(action("新重试", move || {
                new.failure_with_retry("保存失败", "新详情".into(), move || {
                    new_result.set("新回调")
                })
            }))
            .child(text(move || result.get()))
            .child(toasts.mount())
    }

    #[test]
    fn failure_during_exit_has_only_one_retry_and_uses_the_new_action() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<RetryActionFixture>());
        config.clock = nsh_core::time::Clock::manual(SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.pause_clock()?;
        app.wait_for_within("旧重试", Duration::from_secs(5))?;
        app.press("旧重试")?;
        app.fast_forward(Duration::from_secs(1))?;
        app.press("关闭通知")?;
        app.press("新重试")?;
        assert_eq!(app.screen().count("id:notification-toast")?, 1);
        assert_eq!(app.screen().count("重试保存")?, 1);
        assert_eq!(app.screen().count("×2")?, 0);
        app.fast_forward(Duration::from_secs(1))?;
        app.press("重试保存")?;
        assert!(app.screen().matches("新回调")?);
        assert!(!app.screen().matches("旧回调")?);
        Ok(())
    }

    #[test]
    fn merged_retry_uses_the_latest_action_when_pressed() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<RetryActionFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("旧重试", Duration::from_secs(5))?;
        app.press("旧重试")?;
        app.press("新重试")?;
        app.wait_for_within("×2", Duration::from_secs(5))?;
        app.press("重试保存")?;
        app.wait_for_within("新回调", Duration::from_secs(5))?;
        assert!(!app.screen().matches("旧回调")?);
        Ok(())
    }

    #[test]
    fn unmounted_toasts_wait_for_mount_before_scheduling() {
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let toasts = Toasts::new();
            toasts.info("启动提示");
            assert!(toasts.shown.with(|items| {
                items
                    .iter()
                    .any(|(_, payload, _)| payload.title == "启动提示")
            }));
        });
    }

    #[component]
    fn DeferredStackFixture() -> impl IntoElement {
        let toasts = Toasts::new();
        let notify = toasts.clone();
        let stack = toasts.clone();
        let mounted = signal(false);
        view()
            .flex_1()
            .child(action("先发通知", move || notify.info("启动通知")))
            .child(action("挂载通知", move || mounted.set(true)))
            .child(when(
                move || mounted.get(),
                move || stack.mount().into_element(),
            ))
    }

    #[test]
    fn pre_mount_notifications_keep_timing_after_mount() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<DeferredStackFixture>());
        config.clock = nsh_core::time::Clock::manual(SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.pause_clock()?;
        app.wait_for_within("先发通知", Duration::from_secs(5))?;
        app.press("先发通知")?;
        app.run_for(Duration::from_millis(1200))?;
        app.press("挂载通知")?;
        app.wait_for_within("启动通知", Duration::from_secs(5))?;
        app.run_for(Duration::from_secs(5))?;
        assert!(!app.screen().matches("启动通知")?);
        Ok(())
    }

    fn toast_background(
        os: nsh_core::platform::Os,
        version: (u16, u16),
    ) -> Result<Option<u32>, String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<RecordFixture>());
        config.clock = nsh_core::time::Clock::manual(SystemTime::UNIX_EPOCH);
        config.environment.os = os;
        config.environment.os_version = version;
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[产生提示]", Duration::from_secs(5))?;
        app.pause_clock()?;
        app.press("role:button[产生提示]")?;
        app.wait_for_within("id:notification-toast", Duration::from_secs(5))?;
        Ok(app
            .screen()
            .view_style("id:notification-toast")?
            .and_then(|style| style.background_color))
    }

    #[test]
    fn native_glass_only_translucents_macos_26_toast() -> Result<(), String> {
        let linux = toast_background(nsh_core::platform::Os::Linux, (0, 0))?;
        let macos_old = toast_background(nsh_core::platform::Os::MacOs, (25, 7))?;
        let macos_glass = toast_background(nsh_core::platform::Os::MacOs, (26, 0))?;
        assert!(linux.is_some_and(|color| color & 0xff == 0xff));
        assert!(macos_old.is_some_and(|color| color & 0xff == 0xff));
        let glass = macos_glass.expect("macOS 26 通知应渲染背景");
        let alpha = glass & 0xff;
        assert!(
            (128..255).contains(&alpha),
            "玻璃底应半透明且保持可读：{alpha}"
        );
        Ok(())
    }
}
