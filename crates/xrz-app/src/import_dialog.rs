use nsh_base::theme;
use nsh_core::prelude::*;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::data::DataStore;
use crate::import::capped_input;
use crate::preview::{ImportPreview, analyze_link};
use crate::ui::{
    Toasts, Typography, app_dialog_named, default_button, destructive_color, dialog_card,
    primary_button_dynamic, success_color, text_area, warning_color,
};
use xrz_core::validate::PASS_CONCLUSION;
use xrz_model::Node;
use xrz_model::node::FieldDiff;
mod manual;
pub(crate) mod qr;
mod validation;
use manual::{ManualForm, ManualSnapshot, manual_tab_body};
use validation::Validation;

pub const VALIDATE_PENDING: &str = "校验中…";

pub(crate) const TAB_LINK: &str = "粘贴链接";
pub(crate) const TAB_MANUAL: &str = "手动填写";

#[derive(Debug, Clone, PartialEq)]
struct LinkLine {
    number: usize,
    raw: String,
    outcome: Result<ParsedLink, String>,
}

#[derive(Debug, Clone, PartialEq)]
struct ParsedLink {
    preview: ImportPreview,
    node: Box<Node>,
    duplicate: bool,
    update: Option<Vec<FieldDiff>>,
}

#[derive(Debug, Clone, PartialEq)]
enum LinkState {
    Empty,
    Pending,
    Failed(String),
    Ready(Arc<[LinkLine]>),
}

impl LinkState {
    fn lines(&self) -> &[LinkLine] {
        match self {
            Self::Ready(lines) => lines,
            Self::Empty | Self::Pending | Self::Failed(_) => &[],
        }
    }

    fn importable(&self) -> usize {
        importable_count(self.lines())
    }

    fn has_importable(&self) -> bool {
        self.importable() > 0
    }

    fn single(&self) -> Option<&LinkLine> {
        match self {
            Self::Ready(lines) if lines.len() == 1 => lines.first(),
            _ => None,
        }
    }

    fn plan(&self, existing: &[Node]) -> crate::import::ImportPlan {
        let parsed = self
            .lines()
            .iter()
            .map(|line| match &line.outcome {
                Ok(parsed) if parsed.preview.can_import() => Ok((*parsed.node).clone()),
                Ok(parsed) => Err(parsed.preview.blocking.join("；")),
                Err(reason) => Err(reason.clone()),
            })
            .collect();
        crate::import::plan_parsed(existing, parsed, 0)
    }
}

fn importable_count(lines: &[LinkLine]) -> usize {
    lines
        .iter()
        .filter(|line| {
            line.outcome
                .as_ref()
                .is_ok_and(|parsed| parsed.preview.can_import() && !parsed.duplicate)
        })
        .count()
}

fn truncated_notice(dropped: usize) -> String {
    format!(
        "单批上限 {} 行 / {} MiB · {} 行留在输入框待处理",
        crate::import::MAX_IMPORT_LINES,
        crate::import::MAX_IMPORT_BYTES / (1024 * 1024),
        dropped
    )
}

fn parse_links(paste: &str, existing: &[Node]) -> (LinkState, usize) {
    let (text, dropped) = capped_input(paste);
    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, raw)| !raw.trim().is_empty())
        .map(|(index, raw)| {
            let raw = raw.trim().to_owned();
            let outcome = match analyze_link(&raw) {
                Ok(analyzed) => Ok(ParsedLink {
                    preview: analyzed.preview,
                    node: Box::new(analyzed.node),
                    duplicate: false,
                    update: None,
                }),
                Err(message) => Err(message),
            };
            LinkLine {
                number: index + 1,
                raw,
                outcome,
            }
        })
        .collect::<Vec<_>>();
    let candidates: Vec<Option<&Node>> = lines
        .iter()
        .map(|line| {
            let parsed = line.outcome.as_ref().ok()?;
            parsed.preview.can_import().then_some(parsed.node.as_ref())
        })
        .collect();
    let flags = crate::import::new_target_flags(existing, candidates.iter().copied());
    let targets = crate::import::unique_update_targets(existing, &candidates);
    for ((line, is_new), target) in lines.iter_mut().zip(flags).zip(targets) {
        if let Ok(parsed) = &mut line.outcome {
            parsed.duplicate = parsed.preview.can_import() && !is_new;
            if parsed.preview.can_import()
                && is_new
                && let Some(index) = target
            {
                let changes = existing[index].connection_diff(&parsed.node);
                if !changes.is_empty() {
                    parsed.update = Some(changes);
                }
            }
        }
    }
    let state = if lines.is_empty() {
        LinkState::Empty
    } else {
        LinkState::Ready(lines.into())
    };
    (state, dropped.lines().count())
}

async fn import_work<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        blocking(work)
            .await
            .map_err(|_| "后台任务未完成，请重试".to_owned())
    }
    #[cfg(target_arch = "wasm32")]
    {
        Ok(work())
    }
}

fn paste_parse(
    visible: impl Fn() -> bool + 'static,
    paste: Signal<String>,
) -> Memo<(LinkState, usize)> {
    paste_parse_with(visible, paste, |text, nodes| {
        import_work(move || parse_links(&text, &nodes))
    })
}

fn paste_parse_with<F>(
    visible: impl Fn() -> bool + 'static,
    paste: Signal<String>,
    parse_batch: impl Fn(String, Vec<Node>) -> F + Copy + 'static,
) -> Memo<(LinkState, usize)>
where
    F: Future<Output = Result<(LinkState, usize), String>> + 'static,
{
    let data = use_context::<DataStore>();
    let result = signal((LinkState::Empty, 0));
    effect(move || {
        if !visible() {
            result.set((LinkState::Empty, 0));
            return;
        }
        let existing = data.as_ref().map(|data| data.nodes()).unwrap_or_default();
        let immediate = paste.with(|text| {
            (text.len() <= 8192 && !text.trim().contains('\n'))
                .then(|| parse_links(text, &existing))
        });
        if let Some(parsed) = immediate {
            result.set(parsed);
            return;
        }
        result.set((LinkState::Pending, 0));
        spawn(async move {
            timer(Duration::from_millis(80)).await;
            let text = paste.get_untracked();
            let nodes = (*existing).clone();
            let parsed = parse_batch(text, nodes)
                .await
                .unwrap_or_else(|message| (LinkState::Failed(message), 0));
            result.set(parsed);
        });
    });
    computed(move || result.get())
}

#[derive(PartialEq)]
enum NodeChange {
    Imported {
        added: std::collections::HashSet<String>,
        updated: std::collections::HashSet<String>,
    },
    Edited {
        id: String,
        label: &'static str,
    },
}

impl NodeChange {
    fn label(&self, target: &str) -> Option<&'static str> {
        match self {
            Self::Imported { added, updated } => {
                if added.contains(target) {
                    Some("新增")
                } else if updated.contains(target) {
                    Some("已更新")
                } else {
                    None
                }
            }
            Self::Edited { id, label } if id == target => Some(label),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct EditSession {
    receipt: crate::ui::motion::Receipt<NodeChange>,
    editing: Signal<Option<String>>,
    open: Signal<bool>,
    paste: Signal<String>,
    active_tab: Signal<&'static str>,
    clipboard_notice: Signal<Option<String>>,
    clipboard_generation: Stored<u64>,
    qr_generation: Stored<u64>,
    save_generation: Stored<u64>,
    save_active: Signal<bool>,
    draft: ManualForm,
    editor: ManualForm,
    blank: Stored<ManualSnapshot>,
    original: Stored<ManualSnapshot>,
}

impl EditSession {
    pub(crate) fn new() -> Self {
        let draft = ManualForm::new();
        Self {
            receipt: crate::ui::motion::Receipt::new(),
            editing: signal(None),
            open: signal(false),
            paste: signal(String::new()),
            active_tab: signal(TAB_LINK),
            clipboard_notice: signal(None),
            clipboard_generation: stored(0_u64),
            qr_generation: stored(0_u64),
            save_generation: stored(0_u64),
            save_active: signal(false),
            draft,
            editor: ManualForm::new(),
            blank: stored(draft.snapshot()),
            original: stored(draft.snapshot()),
        }
    }

    pub(crate) fn unsaved(self) -> Vec<&'static str> {
        let mut scopes = Vec::new();
        if self.paste.with_untracked(|text| !text.trim().is_empty()) {
            scopes.push("未导入链接");
        }
        if self.blank.with(|blank| self.draft.snapshot() != *blank) {
            scopes.push("手动填写的节点");
        }
        if self.active_edit().is_some()
            && self
                .original
                .with(|original| self.editor.snapshot() != *original)
        {
            scopes.push("正在编辑的节点");
        }
        scopes
    }

    fn saving(self) -> bool {
        self.save_active.get()
    }

    fn begin_save(self) -> Option<u64> {
        if self.save_active.get_untracked() {
            return None;
        }
        let token = self.save_generation.with(|generation| {
            *generation = generation.wrapping_add(1);
            *generation
        });
        self.advance_qr();
        self.save_active.set(true);
        Some(token)
    }

    fn invalidate_save(self) {
        self.save_active.set(false);
    }

    fn watch_save_draft(self) {
        effect(move || {
            self.open.get();
            self.editing.with(|_| ());
            self.active_tab.get();
            self.paste.with(|_| ());
            self.advance_qr();
            self.form().track_changes();
            self.invalidate_save();
        });
        cleanup(move || self.invalidate_save());
    }

    fn finish_save(self, token: u64) -> bool {
        if !self.save_is_current(token) {
            return false;
        }
        self.save_active.set(false);
        true
    }

    fn save_is_current(self, token: u64) -> bool {
        self.save_active.get_untracked()
            && self.save_generation.with(|generation| *generation == token)
    }

    fn cancel(self) {
        self.invalidate_save();
        self.open.set(false);
    }

    fn advance_qr(self) -> u64 {
        self.qr_generation.with(|generation| {
            *generation = generation.wrapping_add(1);
            *generation
        })
    }

    fn qr_is_current(self, token: u64) -> bool {
        self.showing_links_untracked()
            && !self.save_active.get_untracked()
            && self.qr_generation.with(|generation| *generation == token)
    }

    pub(crate) fn receipt(self, id: &str) -> Option<&'static str> {
        self.receipt
            .with(|change| change.and_then(|change| change.label(id)))
    }

    fn mark_added(self, data: &DataStore, count: usize) {
        self.mark_import(data, count, &[]);
    }

    fn mark_import(self, data: &DataStore, added_count: usize, updated_ids: &[String]) {
        if added_count == 0 && updated_ids.is_empty() {
            return;
        }
        let added = data
            .nodes()
            .iter()
            .rev()
            .take(added_count)
            .map(|node| node.id.clone())
            .collect();
        let updated = updated_ids.iter().cloned().collect();
        self.receipt.show(NodeChange::Imported { added, updated });
    }

    pub(crate) fn active_edit(self) -> Option<String> {
        self.open.get().then(|| self.editing_id()).flatten()
    }

    pub(crate) fn editing_id(&self) -> Option<String> {
        self.editing.get()
    }

    pub(crate) fn begin(&self, node: &Node) {
        self.invalidate_save();
        self.editing.set(Some(node.id.clone()));
        self.editor.fill(node);
        self.original.replace(self.editor.snapshot());
        self.open.set(true);
    }

    pub(crate) fn begin_import(&self) {
        self.invalidate_save();
        self.editing.set(None);
        self.draft.restart_validation();
        self.open.set(true);
    }

    pub(crate) fn begin_with_links(&self, links: crate::link_hub::PendingLinks, toasts: &Toasts) {
        if self.open.get_untracked() {
            toasts.info("请先完成当前编辑，再重新导入链接");
            return;
        }
        if self
            .paste
            .with(|draft| !draft.trim().is_empty() && draft != &links.text)
        {
            toasts.info("已保留粘贴草稿，请先在「添加节点」中处理草稿，再重新导入");
            return;
        }
        self.paste.set(links.text);
        self.active_tab.set(TAB_LINK);
        self.begin_import();
        if links.skipped_other_links {
            toasts.info("已预填先收到的链接，请重新导入其余链接");
        }
    }

    fn form(&self) -> ManualForm {
        if self.editing.get().is_some() {
            self.editor
        } else {
            self.draft
        }
    }

    fn showing_links(&self) -> bool {
        self.editing.get().is_none() && self.active_tab.get() == TAB_LINK
    }

    fn showing_links_untracked(&self) -> bool {
        self.open.get_untracked()
            && self.editing.get_untracked().is_none()
            && self.active_tab.get_untracked() == TAB_LINK
    }

    pub(crate) fn begin_clipboard_request(&self) -> Option<u64> {
        if !self.showing_links_untracked() {
            return None;
        }
        let token = self.clipboard_generation.with(|generation| {
            *generation = (*generation).wrapping_add(1);
            *generation
        });
        self.clipboard_notice.set(None);
        Some(token)
    }

    pub(crate) fn complete_clipboard_request(
        &self,
        token: u64,
        links: Option<&str>,
        truncated: bool,
    ) -> bool {
        if self
            .clipboard_generation
            .with(|generation| *generation != token)
            || !self.showing_links_untracked()
        {
            return false;
        }
        let draft = self.paste.get_untracked();
        match plan_clipboard(&draft, links) {
            ClipboardPlan::Empty => {
                let notice = if truncated {
                    crate::import::import_limit_hint()
                } else {
                    crate::link_hub::CLIPBOARD_EMPTY_HINT.to_owned()
                };
                self.clipboard_notice.set(Some(notice));
                false
            }
            ClipboardPlan::Replace(text) => {
                self.paste.set(text);
                self.clipboard_notice.set(None);
                true
            }
            ClipboardPlan::Keep => {
                self.clipboard_notice.set(None);
                true
            }
            ClipboardPlan::Preserve => {
                self.clipboard_notice
                    .set(Some(crate::link_hub::PASTE_PRESERVED_HINT.to_owned()));
                true
            }
        }
    }

    pub(crate) fn cancel_clipboard_request(&self) {
        self.clipboard_generation
            .with(|generation| *generation = (*generation).wrapping_add(1));
        self.clipboard_notice.set(None);
    }

    pub(crate) fn clear_clipboard_notice(&self) {
        self.clipboard_notice.set(None);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClipboardPlan {
    Empty,
    Replace(String),
    Keep,
    Preserve,
}

fn plan_clipboard(draft: &str, links: Option<&str>) -> ClipboardPlan {
    let Some(text) = links.filter(|text| !text.is_empty()) else {
        return ClipboardPlan::Empty;
    };
    if draft.trim().is_empty() {
        return ClipboardPlan::Replace(text.to_owned());
    }
    if draft == text {
        ClipboardPlan::Keep
    } else {
        ClipboardPlan::Preserve
    }
}

fn dialog_title(editing: bool) -> &'static str {
    if editing {
        "编辑节点"
    } else {
        "导入节点"
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry
        .register::<ImportHeader>()
        .register::<ImportSources>()
        .register::<LinkInput>()
        .register::<LinkPreview>()
        .register::<ValidationNote>()
        .register::<ManualEditor>()
        .register::<manual::ManualRow>()
        .register::<ImportFooter>();
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct ImportSlots {
    pub header: Prop<Option<Slot>>,
    pub render_body: Prop<Option<Renderer<bool>>>,
    pub footer: Prop<Option<Slot>>,
}

#[derive(Clone, Copy)]
struct EditorView {
    session: EditSession,
    edit_hint: Memo<Option<String>>,
    validation: Validation,
    links: Memo<LinkState>,
    dropped: Memo<usize>,
}

fn editor_view() -> EditorView {
    use_context().expect("EditorView")
}

#[component]
pub fn ImportHeader() -> impl IntoElement {
    let session = editor_view().session;
    dialog_header(session.active_tab, session.editing)
}

#[component]
pub fn ImportSources() -> impl IntoElement {
    link_sources(editor_view().session, use_context().expect("Toasts"))
}

#[component]
pub fn LinkInput() -> impl IntoElement {
    let state = editor_view();
    paste_area(state.session, state.links, state.dropped)
}

#[component]
pub fn LinkPreview() -> impl IntoElement {
    let state = editor_view();
    preview(state.links, state.dropped)
}

#[component]
pub fn ValidationNote() -> impl IntoElement {
    validation_feedback(editor_view().validation)
}

#[component]
pub fn ManualEditor(props: manual::FormProps) -> impl IntoElement {
    let state = editor_view();
    let form = state.session.form();
    provide_context(form);
    manual::form_scroll(form, state.edit_hint, move |fields| {
        fields.child(props.children)
    })
}

#[component]
pub fn ImportFooter() -> impl IntoElement {
    let state = editor_view();
    dialog_footer(state.session, state.links, state.validation)
}

pub(crate) fn import_dialog(
    session: EditSession,
    edit_hint: Memo<Option<String>>,
) -> impl IntoElement {
    let EditSession {
        open,
        paste,
        active_tab,
        editing,
        ..
    } = session;
    let validation = Validation::new();
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let clipboard_toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let config = computed(move || {
        let settings = data.settings();
        (
            xrz_model::KernelConfigValues::from_settings(&settings),
            settings.api_port,
        )
    });
    effect(move || {
        open.get();
        editing.with(|_| ());
        active_tab.get();
        paste.with(|_| ());
        config.with(|_| ());
        validation.invalidate();
        session.clear_clipboard_notice();
    });
    session.watch_save_draft();
    cancel_clipboard_on_navigation(session);
    let parsed = paste_parse(move || open.get() && session.showing_links(), paste);
    let link_state = computed(move || parsed.get().0);
    let dropped = computed(move || parsed.get().1);
    let slots = use_context::<ImportSlots>();
    if slots.is_some() {
        provide_context(EditorView {
            session,
            edit_hint,
            validation,
            links: link_state,
            dropped,
        });
    }
    app_dialog_named(
        open,
        move || dialog_title(editing.get().is_some()).to_owned(),
        move || {
            let clipboard_toasts = clipboard_toasts.clone();
            let header = slots.as_ref().and_then(|p| p.header.get());
            let body = slots.as_ref().and_then(|p| p.render_body.get());
            let footer = slots.as_ref().and_then(|p| p.footer.get());
            view()
                .flex_1()
                .min_h_0()
                .flex_row()
                .justify_center()
                .items_center()
                .child(
                    dialog_card()
                        .test_id("node-import-card")
                        .w_full()
                        .style_with(move |style| {
                            if !session.showing_links() {
                                style
                                    .max_w(px((window().width.0 - 32.0).clamp(0.0, 720.0)))
                                    .max_h(px((window().height.0 - 32.0).max(0.0)))
                            } else {
                                style
                                    .max_w(px((window().width.0 - 32.0).clamp(0.0, 560.0)))
                                    .h(px(crate::ui::dialog_max_height()))
                            }
                        })
                        .min_w_0()
                        .child(match header {
                            Some(slot) => slot.element().w_full().flex_shrink_0().into_element(),
                            None => dialog_header(active_tab, editing).into_element(),
                        })
                        .child(dynamic(move || {
                            let links = session.showing_links();
                            if let Some(render) = &body {
                                render
                                    .render("body", links)
                                    .w_full()
                                    .min_h_0()
                                    .flex_shrink(1.0)
                                    .flex_grow(if links { 1.0 } else { 0.0 })
                                    .into_element()
                            } else if links {
                                link_tab_body(
                                    validation,
                                    link_state,
                                    dropped,
                                    session,
                                    clipboard_toasts.clone(),
                                )
                                .into_element()
                            } else {
                                manual_tab_body(session.form(), edit_hint).into_element()
                            }
                        }))
                        .child(match footer {
                            Some(slot) => slot.element().w_full().flex_shrink_0().into_element(),
                            None => dialog_footer(session, link_state, validation).into_element(),
                        }),
                )
                .into_element()
        },
    )
}

fn cancel_clipboard_on_navigation(session: EditSession) {
    effect(move || {
        session.open.get();
        session.active_tab.get();
        session.editing.get();
        session.cancel_clipboard_request();
    });
}

fn dialog_header(
    active_tab: Signal<&'static str>,
    editing: Signal<Option<String>>,
) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            text(move || dialog_title(editing.get().is_some()))
                .ui_title()
                .text_color(move || theme().foreground),
        )
        .child(when(
            move || editing.get().is_none(),
            move || {
                crate::ui::section_tabs(
                    "导入方式",
                    active_tab,
                    [(TAB_LINK, TAB_LINK), (TAB_MANUAL, TAB_MANUAL)],
                    12.0,
                )
            },
        ))
}

fn link_tab_body(
    validation: Validation,
    link_state: Memo<LinkState>,
    dropped: Memo<usize>,
    session: EditSession,
    clipboard_toasts: Toasts,
) -> impl IntoElement {
    view()
        .flex_shrink(1.0)
        .flex_grow(1.0)
        .min_h_0()
        .flex_col()
        .gap_2()
        .child(link_sources(session, clipboard_toasts))
        .child(paste_area(session, link_state, dropped))
        .child(preview(link_state, dropped))
        .child(validation_feedback(validation))
}

fn link_sources(session: EditSession, clipboard_toasts: Toasts) -> impl IntoElement {
    let qr_toasts = clipboard_toasts.clone();
    view()
        .flex_row()
        .flex_wrap()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .child(
            crate::ui::compact_button(
                move || "从剪贴板粘贴".to_owned(),
                || true,
                move || {
                    crate::link_hub::paste_from_clipboard(session, clipboard_toasts.clone());
                },
            )
            .accessibility_label("从剪贴板粘贴")
            .test_id("import-clipboard"),
        )
        .child(
            crate::ui::compact_button(
                "从二维码导入…",
                move || !session.saving(),
                move || import_from_qr_file(session, qr_toasts.clone()),
            )
            .test_id("import-qr"),
        )
        .child(when(
            move || session.clipboard_notice.get().is_some(),
            move || {
                text(move || session.clipboard_notice.get().unwrap_or_default())
                    .ui_hint()
                    .text_color(move || theme().muted_foreground)
                    .flex_1()
                    .min_w_0()
            },
        ))
}

fn paste_area(
    session: EditSession,
    link_state: Memo<LinkState>,
    dropped: Memo<usize>,
) -> impl IntoElement {
    let empty =
        move || link_state.with(|state| matches!(state, LinkState::Empty)) && dropped.get() == 0;
    view()
        .style_when(empty, |s| s.flex_1())
        .child(
            text_area(
                session.paste,
                "vless://…（每行一条）",
                "节点链接（每行一条）",
                move |text| session.paste.set(text),
            )
            .test_id("paste-input")
            .h(px(88.0))
            .style_when(empty, |s| s.flex_1()),
        )
        .child(when(
            move || dropped.get() > 0,
            move || {
                text(move || truncated_notice(dropped.get()))
                    .text_xs()
                    .text_color(warning_color())
            },
        ))
}

fn preview(link_state: Memo<LinkState>, dropped: Memo<usize>) -> impl IntoElement {
    dynamic(move || match link_state.get() {
        LinkState::Pending => text("正在解析链接…")
            .ui_hint()
            .text_color(move || theme().muted_foreground)
            .into_element(),
        LinkState::Failed(message) => text(message)
            .ui_hint()
            .text_color(destructive_color())
            .into_element(),
        LinkState::Empty if dropped.get() > 0 => view()
            .p_4()
            .items_center()
            .child(
                text("请缩短输入或分批粘贴完整链接")
                    .text_sm()
                    .text_color(move || theme().muted_foreground),
            )
            .into_element(),
        LinkState::Empty => view().hidden().into_element(),
        LinkState::Ready(lines) if lines.len() == 1 => match &lines[0].outcome {
            Ok(parsed) => {
                let mut block = view().flex_col().gap_1();
                if parsed.duplicate {
                    block = block.child(
                        text(crate::import::DUPLICATE_LINE)
                            .test_id("paste-duplicate")
                            .text_xs()
                            .text_color(warning_color()),
                    );
                }
                if let Some(changes) = &parsed.update {
                    block = block.child(update_notice(changes).test_id("paste-update"));
                }
                scroll()
                    .flex_1()
                    .min_h_0()
                    .child(block.child(preview_list(&parsed.preview)))
                    .into_element()
            }
            Err(message) => view()
                .p_4()
                .child(
                    text(message.clone())
                        .text_sm()
                        .text_color(destructive_color()),
                )
                .into_element(),
        },
        LinkState::Ready(lines) => batch_preview(lines).into_element(),
    })
}

fn validation_feedback(validation: Validation) -> impl IntoElement {
    when(
        move || validation.note().is_some(),
        move || {
            text(move || validation.note().unwrap_or_default())
                .text_xs()
                .text_color(move || match validation.note().as_deref() {
                    Some(PASS_CONCLUSION) => success_color(),
                    Some(VALIDATE_PENDING) => theme().muted_foreground,
                    _ => destructive_color(),
                })
        },
    )
}

fn update_notice(changes: &[FieldDiff]) -> View {
    let mut block = view().flex_col().gap_1().child(
        text(crate::import::UPDATE_PRESERVES_LOCAL)
            .text_xs()
            .text_color(warning_color()),
    );
    for change in changes {
        block = block.child(
            text(format!(
                "{}：{} → {}",
                change.label, change.before, change.after
            ))
            .text_xs()
            .text_color(move || theme().foreground),
        );
    }
    block
}

fn preview_list(preview: &ImportPreview) -> impl IntoElement {
    let rows_preview = preview.clone();
    let conclusions = preview.clone();
    let conclusions_cond = preview.clone();
    view()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded(move || theme().radius)
        .border(crate::ui::stroke_width)
        .border_color(move || theme().border)
        .child(each(
            move || rows_preview.rows.clone(),
            |row| format!("{}:{}", row.label, row.value),
            |row: ReadSignal<crate::preview::PreviewRow>, _| {
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        text(move || row.get().label)
                            .text_xs()
                            .w(px(72.0))
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        text(move || {
                            let value = row.get().value;
                            if row.get().unsupported {
                                format!("{value}（暂不支持）")
                            } else {
                                value
                            }
                        })
                        .text_xs()
                        .text_color(move || {
                            if row.get().unsupported {
                                warning_color()
                            } else {
                                theme().foreground
                            }
                        }),
                    )
            },
        ))
        .child(when(
            move || !conclusions_cond.blocking.is_empty() || !conclusions_cond.warnings.is_empty(),
            move || conclusions_lines(conclusions.clone()),
        ))
}

fn conclusions_block(blocking: Vec<String>, warnings: Vec<String>) -> impl IntoElement {
    let mut lines = view().flex_col().gap_1();
    for message in &blocking {
        lines = lines.child(
            text(format!("无法导入：{message}"))
                .text_xs()
                .text_color(destructive_color()),
        );
    }
    for message in &warnings {
        lines = lines.child(text(message.clone()).text_xs().text_color(warning_color()));
    }
    lines
}

fn conclusions_lines(preview: ImportPreview) -> impl IntoElement {
    conclusions_block(preview.blocking, preview.warnings)
}

const PAGE_SIZE: usize = 50;

fn batch_preview(lines: Arc<[LinkLine]>) -> impl IntoElement {
    let importable = importable_count(&lines);
    let needs_fix = |line: &LinkLine| !line.outcome.as_ref().is_ok_and(|p| p.preview.can_import());
    let issues = lines.iter().filter(|line| needs_fix(line)).count();
    let only_issues = signal(false);
    let page = signal(0_usize);
    let total = lines.len();
    let pages =
        computed(move || (if only_issues.get() { issues } else { total }).div_ceil(PAGE_SIZE));
    let column = view()
        .flex_1()
        .min_h_0()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(move || theme().radius)
        .border(crate::ui::stroke_width)
        .border_color(move || theme().border);
    let column = column.child(
        text(format!("共 {} 行 · 可导入 {importable} 行", lines.len()))
            .text_xs()
            .text_color(move || theme().muted_foreground),
    );
    let column = if issues > 0 && issues < lines.len() {
        column.child(crate::ui::compact_button(
            move || {
                if only_issues.get() {
                    "显示全部".to_owned()
                } else {
                    format!("只看待修正 · {issues}")
                }
            },
            || true,
            move || {
                page.set(0);
                only_issues.update(|on| *on = !*on);
            },
        ))
    } else {
        column
    };
    column
        .child(when(
            move || pages.get() > 1,
            move || {
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        crate::ui::pagination::compact_pager(
                            "节点导入预览分页",
                            page,
                            move || pages.get(),
                        )
                        .w(auto())
                        .child(
                            text(move || format!("第 {} / {} 页", page.get() + 1, pages.get()))
                                .ui_hint()
                                .text_color(move || theme().muted_foreground),
                        ),
                    )
                    .child(crate::ui::compact_button(
                        "末页",
                        move || page.get() + 1 < pages.get(),
                        move || page.set(pages.get().saturating_sub(1)),
                    ))
            },
        ))
        .child(dynamic(move || {
            let filter = only_issues.get();
            let offset = page.get().min(pages.get().saturating_sub(1)) * PAGE_SIZE;
            scroll()
                .flex_1()
                .min_h_0()
                .child(
                    view().flex_col().gap_2().children(
                        lines
                            .iter()
                            .filter(|line| !filter || needs_fix(line))
                            .skip(offset)
                            .take(PAGE_SIZE)
                            .map(batch_line),
                    ),
                )
                .into_element()
        }))
}

fn batch_line(line: &LinkLine) -> impl IntoElement {
    let number = text(format!("#{}", line.number))
        .text_xs()
        .font_family(crate::ui::mono_family)
        .flex_shrink_0()
        .text_color(move || theme().muted_foreground);
    match &line.outcome {
        Ok(parsed) => {
            let value = |label: &str| {
                parsed
                    .preview
                    .rows
                    .iter()
                    .find(|row| row.label == label)
                    .map(|row| row.value.clone())
                    .unwrap_or_default()
            };
            let mut block = view().flex_col().gap_1().child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(number)
                    .child(
                        text(value("名称"))
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text(value("地址"))
                            .text_xs()
                            .font_family(crate::ui::mono_family)
                            .text_color(move || theme().muted_foreground),
                    ),
            );
            if !parsed.preview.blocking.is_empty() || !parsed.preview.warnings.is_empty() {
                block = block.child(conclusions_block(
                    parsed.preview.blocking.clone(),
                    parsed.preview.warnings.clone(),
                ));
            }
            if parsed.duplicate {
                block = block.child(
                    text(crate::import::DUPLICATE_LINE)
                        .text_xs()
                        .text_color(warning_color()),
                );
            }
            if let Some(changes) = &parsed.update {
                block = block.child(
                    text(crate::import::UPDATE_PRESERVES_LOCAL)
                        .text_xs()
                        .text_color(warning_color()),
                );
                for change in changes {
                    block = block.child(
                        text(format!(
                            "{}：{} → {}",
                            change.label, change.before, change.after
                        ))
                        .text_xs()
                        .text_color(move || theme().foreground),
                    );
                }
            }
            for row in parsed.preview.rows.iter().filter(|row| row.unsupported) {
                block = block.child(
                    text(format!("暂不支持：{} = {}", row.label, row.value))
                        .text_xs()
                        .text_color(warning_color()),
                );
            }
            block
        }
        Err(message) => view()
            .flex_row()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(number)
            .child(
                text(message.clone())
                    .text_xs()
                    .text_color(destructive_color()),
            ),
    }
}

fn dialog_footer(
    session: EditSession,
    link_state: Memo<LinkState>,
    validation: Validation,
) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let probes = use_context::<crate::probes::ProbeService>().expect("ProbeService");
    let data_for_validate = data.clone();
    let validatable = computed(move || {
        link_state
            .get()
            .single()
            .is_some_and(|line| line.outcome.is_ok())
    });
    let unavailable_reason = computed(move || {
        if session.showing_links() && !validatable.get() {
            validate_unavailable_reason(&link_state.get())
        } else {
            None
        }
    });

    crate::ui::dialog_actions()
        .test_id("node-import-footer")
        .child(when(
            move || unavailable_reason.get().is_some(),
            move || {
                text(move || unavailable_reason.get().unwrap_or(""))
                    .basis(px(144.0))
                    .flex_grow(1.0)
                    .ui_hint()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(default_button("取消", || true, move || session.cancel()))
        .child(when(
            move || session.showing_links(),
            move || {
                let data = data_for_validate.clone();
                default_button(
                    "校验配置",
                    move || validatable.get() && !validation.pending(),
                    move || validation.run(&data, link_state),
                )
            },
        ))
        .child(primary_button_dynamic(
            move || {
                if session.saving() {
                    return "保存中…".to_owned();
                }
                if session.editing.get().is_some() {
                    return "保存".to_owned();
                }
                if session.showing_links() {
                    let state = link_state.get();
                    if state.lines().len() > 1 {
                        return format!("导入 {} 个节点", state.importable());
                    }
                }
                "导入".to_owned()
            },
            move || {
                !session.saving() && (!session.showing_links() || link_state.get().has_importable())
            },
            move || {
                if session.saving() {
                    return;
                }
                if session.showing_links() {
                    submit_links(&data, &toasts, session, link_state.get(), probes);
                } else {
                    submit_manual(&data, &toasts, session, probes);
                }
            },
        ))
}

fn import_from_qr_file(session: EditSession, toasts: Toasts) {
    let token = session.advance_qr();
    spawn(async move {
        let picked = file_dialog()
            .filter(FileFilter::new("二维码图片", ["png", "jpg", "jpeg"]))
            .title("选择二维码图片")
            .button_label("导入")
            .open_file()
            .await;
        if !session.qr_is_current(token) {
            return;
        }
        let path = match picked {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                toasts.failure("二维码导入失败", error);
                return;
            }
        };
        let decoded =
            import_work(move || qr::decode_qr_file(&path).map(|text| qr::extract_links(&text)))
                .await;
        if !session.qr_is_current(token) {
            return;
        }
        let links = match decoded.flatten() {
            Ok(links) => links,
            Err(reason) => {
                toasts.failure("二维码导入失败", reason);
                return;
            }
        };
        let Some(links) = links.finish(&toasts, Some("二维码里没有 vless:// 链接")) else {
            return;
        };
        let count = links.lines().count();
        session.paste.update(|draft| {
            if !draft.trim().is_empty() {
                if !draft.ends_with('\n') {
                    draft.push('\n');
                }
                draft.push_str(&links);
            } else {
                *draft = links;
            }
        });
        toasts.info(format!("已从二维码填入 {count} 条链接"));
    });
}

fn report_suffix(report: &crate::import::ImportReport) -> String {
    if report.dropped > 0 {
        format!("，另有 {} 行超上限未导入", report.dropped)
    } else {
        String::new()
    }
}

fn validate_unavailable_reason(state: &LinkState) -> Option<&'static str> {
    if state.lines().is_empty() {
        return None;
    }
    if state.single().is_none() {
        return Some("配置校验仅支持单条");
    }
    Some("链接解析失败 · 修正后可校验")
}

fn apply_link_report(
    data: &DataStore,
    toasts: &Toasts,
    session: EditSession,
    probes: crate::probes::ProbeService,
    lines: &[LinkLine],
    report: crate::import::ImportReport,
) {
    let EditSession { open, paste, .. } = session;
    if let Some(error) = &report.select_error {
        toasts.failure("节点已导入，但设为当前失败", error);
    }
    let mut remaining = lines
        .iter()
        .zip(report.lines.iter())
        .filter(|(_, result)| matches!(result, crate::import::LineResult::Rejected { .. }))
        .map(|(line, _)| line.raw.clone())
        .collect::<Vec<_>>();
    let overflow = paste.with(|input| capped_input(input).1.to_owned());
    let pending_count = remaining.len() + overflow.lines().count();
    if !overflow.is_empty() {
        remaining.push(overflow);
    }
    let applied = report.added + report.updated;
    if applied == 0 {
        if report.skipped > 0 {
            toasts.info(crate::import::DUPLICATE_LINE);
            paste.set(remaining.join("\n"));
            if remaining.is_empty() {
                open.set(false);
            }
        }
        return;
    }
    for id in &report.updated_ids {
        probes.forget_target(id);
    }
    session.mark_import(data, report.added, &report.updated_ids);
    let first_name = report
        .lines
        .iter()
        .find_map(|result| match result {
            crate::import::LineResult::Imported { name }
            | crate::import::LineResult::Updated { name, .. } => Some(name.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let skipped = if report.skipped > 0 {
        format!("，{} 行重复已跳过", report.skipped)
    } else {
        String::new()
    };
    let updated = if report.updated > 0 {
        format!("，更新 {} 个节点", report.updated)
    } else {
        String::new()
    };
    let single = applied == 1 && lines.len() == 1;
    if remaining.is_empty() {
        if single {
            let verb = if report.added == 1 {
                "已导入"
            } else {
                "已更新"
            };
            let preserve = if report.updated > 0 {
                "，保留本地名称和备注"
            } else {
                ""
            };
            toasts.success(format!(
                "{verb} {first_name}{preserve}{skipped}{}",
                report_suffix(&report)
            ));
        } else if report.added == 0 {
            toasts.success(format!(
                "更新 {} 个节点{skipped}{}",
                report.updated,
                report_suffix(&report)
            ));
        } else {
            toasts.success(format!(
                "已导入 {} 个节点{updated}{skipped}{}",
                report.added,
                report_suffix(&report)
            ));
        }
        paste.set(String::new());
        open.set(false);
    } else {
        let summary = if report.added > 0 {
            format!("已导入 {} 个节点{updated}", report.added)
        } else {
            format!("更新 {} 个节点", report.updated)
        };
        toasts.success(format!(
            "{summary}{skipped}{}，{} 行待处理",
            report_suffix(&report),
            pending_count
        ));
        paste.set(remaining.join("\n"));
    }
}

fn submit_links(
    data: &DataStore,
    toasts: &Toasts,
    session: EditSession,
    state: LinkState,
    probes: crate::probes::ProbeService,
) {
    if !state.has_importable() {
        return;
    }
    let Some(token) = session.begin_save() else {
        return;
    };
    let data = data.clone();
    let toasts = toasts.clone();
    let existing = data.nodes();
    spawn(async move {
        if !session.save_is_current(token) {
            return;
        }
        let snapshot = (*existing).clone();
        let preview = state.clone();
        let plan = import_work(move || preview.plan(&snapshot)).await;
        if !session.save_is_current(token) {
            return;
        }
        let result = match plan {
            Err(message) => Err(message),
            Ok(_) if !Rc::ptr_eq(&data.nodes(), &existing) => {
                Err("节点库已变化，请重试保存".to_owned())
            }
            Ok(plan) => {
                plan.save(&data, move || session.save_is_current(token))
                    .await
            }
        };
        if !session.finish_save(token) {
            return;
        }
        match result {
            Ok(report) => apply_link_report(&data, &toasts, session, probes, state.lines(), report),
            Err(message) => toasts.failure("导入失败", message),
        }
    });
}

fn submit_manual(
    data: &DataStore,
    toasts: &Toasts,
    session: EditSession,
    probes: crate::probes::ProbeService,
) {
    let editing = session.editing.get();
    let nodes = data.nodes();
    let previous = editing
        .as_ref()
        .and_then(|id| nodes.iter().find(|node| &node.id == id));
    if editing.is_some() && previous.is_none() {
        toasts.failure("保存节点失败", "节点已被删除，保存未生效");
        return;
    }
    let form = session.form();
    let Ok(node) = form.submit(previous) else {
        return;
    };
    if editing.is_none()
        && let Some(existing) = nodes.iter().find(|n| n.same_target(&node))
    {
        toasts.info(format!("已存在相同连接：{}，请编辑已有节点", existing.name));
        return;
    }
    let name = node.name.clone();
    let target_changed = previous.is_some_and(|old| !old.same_target(&node));
    let change = editing.as_ref().and_then(|id| {
        previous.filter(|old| **old != node).map(|old| {
            let label = match (
                old.name != node.name,
                old.address != node.address || old.port != node.port,
            ) {
                (true, false) => "已改名",
                (false, true) => "地址已改",
                _ => "已更新",
            };
            NodeChange::Edited {
                id: id.clone(),
                label,
            }
        })
    });
    let Some(token) = session.begin_save() else {
        return;
    };
    let data = data.clone();
    let toasts = toasts.clone();
    spawn(async move {
        if !session.save_is_current(token) {
            return;
        }
        let result = if !Rc::ptr_eq(&data.nodes(), &nodes) {
            Err("节点库已变化，请重试保存".to_owned())
        } else {
            let (added, updated) = if editing.is_some() {
                (Vec::new(), vec![node])
            } else {
                (vec![node], Vec::new())
            };
            data.save_node_changes(added, updated, move || session.save_is_current(token))
                .await
        };
        if !session.finish_save(token) {
            return;
        }
        match result {
            Ok(select_error) => {
                if let Some(id) = editing {
                    if target_changed {
                        probes.forget_target(&id);
                    }
                    if let Some(change) = change {
                        session.receipt.show(change);
                    }
                    toasts.success(format!("已保存 {name}"));
                } else {
                    session.mark_added(&data, 1);
                    if let Some(error) = select_error {
                        toasts.failure("节点已导入，但设为当前失败", error);
                    }
                    toasts.success(format!("已导入 {name}"));
                }
                session.open.set(false);
                form.reset();
            }
            Err(message) => toasts.failure("保存节点失败", message),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::manual::{NETWORKS, field_row};
    use super::*;
    use crate::ui::settings_select;
    use nsh_core::{Checked, element::reactive::Runtime, platform::Os};
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[test]
    fn truncated_notice_carries_the_counts() {
        let note = truncated_notice(37);
        assert!(note.contains("37"), "{note}");
        assert!(note.contains("2000"), "文案应包含行数上限：{note}");
    }

    #[test]
    fn clipboard_plan_never_overwrites_a_different_draft() {
        assert_eq!(plan_clipboard("", None), ClipboardPlan::Empty);
        assert_eq!(plan_clipboard("草稿", Some("")), ClipboardPlan::Empty);
        assert_eq!(
            plan_clipboard("  ", Some("vless://a")),
            ClipboardPlan::Replace("vless://a".to_owned())
        );
        assert_eq!(
            plan_clipboard("vless://a", Some("vless://a")),
            ClipboardPlan::Keep
        );
        assert_eq!(
            plan_clipboard("vless://a", Some("vless://b")),
            ClipboardPlan::Preserve
        );
    }

    const TOKYO: &str = "vless://b831381d-6324-4d53-ad4f-8cda48b30811@tokyo.example.com:443\
             ?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
             &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision#Tokyo%2001";

    #[test]
    fn preview_plan_matches_raw_validation_and_rechecks_latest_library() {
        let changed = TOKYO.replace("&sid=6ba85179", "&sid=ffffffff");
        let blocked = TOKYO.replace("type=tcp", "type=ws");
        let paste = format!("{changed}\n{changed}\ninvalid\n{blocked}");
        let (state, dropped) = parse_links(&paste, &[]);
        assert_eq!(dropped, 0);
        assert_eq!(state.importable(), 1);
        let raw = paste.lines().map(str::to_owned).collect::<Vec<_>>();
        let existing = [crate::preview::validate_link(TOKYO).unwrap()];
        let expected = crate::import::plan_import(&existing, &raw);
        let plan = state.plan(&existing);
        assert_eq!(plan.report(), expected.report());
        assert_eq!(plan.report().updated, 1);
        assert_eq!(plan.report().skipped, 1);
        assert_eq!(plan.report().added, 0);
        assert_eq!(plan.report().lines.len(), 4);
    }

    #[test]
    fn ambiguous_identity_preview_has_no_update_notice() {
        let stored = Node::from(xrz_share::parse(TOKYO).expect("parse"));
        let other = Node::from(
            xrz_share::parse(&TOKYO.replace("&sid=6ba85179", "&sid=ffffffff")).expect("parse"),
        );
        let sid_changed = TOKYO.replace("&sid=6ba85179", "&sid=ffffffff");
        let changed = TOKYO.replace("&flow=xtls-rprx-vision", "");
        let paste = format!("{changed}\n{sid_changed}");
        let (state, _) = parse_links(&paste, std::slice::from_ref(&stored));
        let lines = state.lines();
        assert_eq!(lines.len(), 2);
        for line in lines {
            let parsed = line.outcome.as_ref().expect("parsed");
            assert!(!parsed.duplicate, "歧义批次的候选应作为新节点：{parsed:?}");
            assert!(
                parsed.update.is_none(),
                "歧义批次不得预览为更新：{parsed:?}"
            );
        }
        let local_ambiguous = vec![stored, other];
        let (single, _) = parse_links(&changed, &local_ambiguous);
        let parsed = single.lines()[0].outcome.as_ref().expect("parsed");
        assert!(!parsed.duplicate);
        assert!(parsed.update.is_none());
        let (duplicate, _) = parse_links(TOKYO, &local_ambiguous);
        let parsed = duplicate.lines()[0].outcome.as_ref().expect("parsed");
        assert!(parsed.duplicate, "完整相同目标仍应判重");
        assert!(parsed.update.is_none());
    }

    #[test]
    fn capped_input_is_a_passthrough_under_the_limits() {
        let paste = "vless://x\n\nvless://y\n";
        let (text, dropped) = capped_input(paste);
        assert!(
            text.as_ptr() == paste.as_ptr() && text == paste,
            "未触及上限不应复制原文"
        );
        assert!(dropped.is_empty());
    }

    #[test]
    fn capped_input_drops_lines_past_the_limit() {
        let paste = "not-a-link\n".repeat(crate::import::MAX_IMPORT_LINES + 5);
        let (text, dropped) = capped_input(&paste);
        assert_eq!(dropped.lines().count(), 5);
        assert_eq!(
            text.lines().count(),
            crate::import::MAX_IMPORT_LINES,
            "保留的行数应恰为上限"
        );
    }

    #[test]
    fn capped_input_cuts_bytes_on_a_char_boundary() {
        let paste = "v=".to_owned() + &"节".repeat(1_200_000);
        let (text, dropped) = capped_input(&paste);
        assert!(text.len() <= crate::import::MAX_IMPORT_BYTES);
        assert!(text.is_char_boundary(text.len()), "不得切出半个字符");
        assert!(text.is_empty());
        assert_eq!(dropped, paste);
    }

    #[test]
    fn oversized_paste_shows_truncation_notice_and_keeps_preview_working() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<OversizedPasteFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("text:/行留在输入框待处理/", Duration::from_secs(10))?;
        app.wait_for_within("text:/共 2000 行 · 可导入 0 行/", Duration::from_secs(10))?;
        assert_eq!(app.screen().count("text:/^#[0-9]+$/")?, PAGE_SIZE);
        assert_eq!(app.screen().count("text:#1")?, 1);
        assert_eq!(app.screen().count("text:#2000")?, 0);
        app.press("末页")?;
        app.wait_for_within("text:#2000", Duration::from_secs(10))?;
        assert_eq!(app.screen().count("text:/^#[0-9]+$/")?, PAGE_SIZE);
        assert_eq!(
            app.screen().count("text:/#2000/")?,
            1,
            "最后保留的行应在预览里"
        );
        assert_eq!(
            app.screen().count("text:/#2001/")?,
            0,
            "被丢弃的第一行不得出现在预览里"
        );
        Ok(())
    }

    #[component]
    fn DelayedBatchFixture() -> impl IntoElement {
        let paste = signal("bad-link\n".repeat(crate::import::MAX_IMPORT_LINES + 1));
        let stage = signal("等待解析");
        let parsed = paste_parse_with(
            || true,
            paste,
            move |text, nodes| async move {
                let batch = parse_links(&text, &nodes);
                stage.set("等待批量结果");
                timer(Duration::from_millis(100)).await;
                stage.set("旧任务已返回");
                Ok(batch)
            },
        );
        view()
            .child(text(move || stage.get()))
            .child(text(move || {
                let (state, dropped) = parsed.get();
                format!("可导入 {} · 超限 {dropped}", state.importable())
            }))
            .child(default_button(
                "替换为单条",
                || true,
                move || paste.set(TOKYO.to_owned()),
            ))
    }

    #[test]
    fn replacing_a_started_batch_disposes_its_effect_task() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<DelayedBatchFixture>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.pause_clock()?;
        app.wait_for("等待解析")?;
        app.run_for(Duration::from_millis(90))?;
        assert_eq!(app.screen().count("等待批量结果")?, 1);
        app.press("替换为单条")?;
        assert_eq!(app.screen().count("可导入 1 · 超限 0")?, 1);
        app.run_for(Duration::from_millis(200))?;
        assert_eq!(app.screen().count("旧任务已返回")?, 0);
        assert_eq!(app.screen().count("可导入 1 · 超限 0")?, 1);
        Ok(())
    }

    #[test]
    fn filtering_to_one_issue_page_resets_position_without_changing_totals() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ImportChoiceFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for("id:paste-input")?;
        let batch = format!("bad-link\n{}", format!("{TOKYO}\n").repeat(PAGE_SIZE));
        app.paste("id:paste-input", &nsh_core::PasteEvent::new(batch))?;
        app.wait_for("共 51 行 · 可导入 1 行")?;
        app.press("role:button[下一页]")?;
        app.wait_for("text:#51")?;
        app.press("只看待修正 · 1")?;
        app.wait_for("text:#1")?;
        assert_eq!(app.screen().count("text:/^#[0-9]+$/")?, 1);
        assert_eq!(app.screen().count("role:button[下一页]")?, 0);
        assert_eq!(app.screen().count("共 51 行 · 可导入 1 行")?, 1);
        app.press("显示全部")?;
        app.wait_for("第 1 / 2 页")?;
        assert_eq!(app.screen().count("text:/^#[0-9]+$/")?, PAGE_SIZE);
        Ok(())
    }

    #[component]
    fn ManualFormFixture() -> impl IntoElement {
        manual_tab_body(ManualForm::new(), computed(|| None::<String>))
    }

    #[component]
    fn FieldErrorFixture() -> impl IntoElement {
        let value = signal(String::new());
        let error = signal(None::<String>);
        view()
            .flex_col()
            .child(field_row(
                "地址",
                value,
                "address",
                "example.com",
                computed(move || error.get()),
            ))
            .child(
                nsh_base::button()
                    .on_press(move || error.set(Some("地址不能为空".into())))
                    .child(text("设置错误")),
            )
            .child(
                nsh_base::button()
                    .on_press(move || error.set(None))
                    .child(text("清除错误")),
            )
    }

    #[test]
    fn field_error_description_tracks_validation_state() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<FieldErrorFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("id:address", Duration::from_secs(10))?;
        assert_eq!(app.screen().accessibility_description("id:address")?, None);
        assert!(!app.screen().accessibility_state("id:address")?.invalid);
        app.press("设置错误")?;
        assert_eq!(
            app.screen().accessibility_description("id:address")?,
            Some("地址不能为空".to_owned())
        );
        assert!(app.screen().accessibility_state("id:address")?.invalid);
        app.press("清除错误")?;
        assert_eq!(app.screen().accessibility_description("id:address")?, None);
        assert!(!app.screen().accessibility_state("id:address")?.invalid);
        Ok(())
    }

    #[component]
    fn TransportChoiceFixture() -> impl IntoElement {
        let content = || {
            settings_select(
                "传输",
                "m-network",
                NETWORKS,
                signal("TCP"),
                computed(|| None),
            )
        };
        nsh_core::element::desktop::window()
            .id("probe")
            .content(content)
    }

    #[component]
    fn ImportChoiceFixture() -> impl IntoElement {
        let content = move || {
            let session = EditSession::new();
            let active_tab = session.active_tab;
            let paste = session.paste;
            let note = Validation::new();
            let clipboard_toasts = Toasts::new();
            let parsed = paste_parse(move || active_tab.get() == TAB_LINK, paste);
            let link_state = computed(move || parsed.get().0);
            let dropped = computed(move || parsed.get().1);
            view()
                .flex_1()
                .child(dialog_header(active_tab, signal(None::<String>)))
                .child(dynamic(move || {
                    if active_tab.get() == TAB_LINK {
                        link_tab_body(note, link_state, dropped, session, clipboard_toasts.clone())
                            .into_element()
                    } else {
                        manual_tab_body(session.form(), computed(|| None::<String>)).into_element()
                    }
                }))
        };
        nsh_core::element::desktop::window()
            .id("probe")
            .content(content)
    }

    #[component]
    fn OversizedPasteFixture() -> impl IntoElement {
        let session = EditSession::new();
        let paste = session.paste;
        paste.set("not-a-link\n".repeat(crate::import::MAX_IMPORT_LINES + 200));
        let note = Validation::new();
        let clipboard_toasts = Toasts::new();
        let parsed = paste_parse(|| true, paste);
        let link_state = computed(move || parsed.get().0);
        let dropped = computed(move || parsed.get().1);
        link_tab_body(note, link_state, dropped, session, clipboard_toasts)
    }

    fn open_edit_session() -> EditSession {
        Owner::detached().run(|| {
            let session = EditSession::new();
            session.open.set(true);
            session.watch_save_draft();
            cancel_clipboard_on_navigation(session);
            session
        })
    }

    #[test]
    fn qr_results_belong_to_the_current_draft_and_request() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let session = open_edit_session();
        let first = session.advance_qr();
        let latest = session.advance_qr();
        assert!(!session.qr_is_current(first));
        assert!(session.qr_is_current(latest));
        session.paste.set("新草稿".to_owned());
        assert!(!session.qr_is_current(latest));
        let changed_tab = session.advance_qr();
        session.active_tab.set(TAB_MANUAL);
        session.active_tab.set(TAB_LINK);
        assert!(!session.qr_is_current(changed_tab));
        let reopened = session.advance_qr();
        session.cancel();
        session.begin_import();
        assert!(!session.qr_is_current(reopened));
        let saved = session.advance_qr();
        let token = session.begin_save().unwrap();
        assert!(session.finish_save(token));
        assert!(!session.qr_is_current(saved));
        assert_eq!(session.paste.get(), "新草稿");
    }

    #[test]
    fn save_generation_rejects_duplicate_and_stale_results() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let session = open_edit_session();
        let first = session.begin_save().unwrap();
        assert!(session.begin_save().is_none());
        session.paste.set("新草稿".to_owned());
        let second = session.begin_save().unwrap();
        assert!(!session.finish_save(first));
        assert!(session.saving());
        session.active_tab.set(TAB_MANUAL);
        assert!(!session.finish_save(second));
        let third = session.begin_save().unwrap();
        session.open.set(false);
        session.open.set(true);
        assert!(!session.finish_save(third));
        let current = session.begin_save().unwrap();
        assert!(session.finish_save(current));
        assert!(!session.saving());
    }

    #[test]
    fn clipboard_receipts_are_independent_and_out_of_order() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        for old_first in [false, true] {
            let session = open_edit_session();
            let old = session.begin_clipboard_request().expect("token");
            let new = session.begin_clipboard_request().expect("token");
            let stale = || session.complete_clipboard_request(old, Some("vless://a"), false);
            if old_first {
                assert!(!stale());
                assert!(session.paste.get().is_empty());
                assert_eq!(session.clipboard_notice.get(), None);
            }
            assert!(session.complete_clipboard_request(new, Some("vless://b"), false));
            if !old_first {
                assert!(!stale());
            }
            assert_eq!(session.paste.get().as_str(), "vless://b");
            assert_eq!(session.clipboard_notice.get(), None);
        }
    }

    #[test]
    fn stale_clipboard_result_is_ignored_after_navigation() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let transitions: [fn(EditSession); 2] = [
            |session| {
                session.open.set(false);
                session.open.set(true);
            },
            |session| {
                session.active_tab.set(TAB_MANUAL);
                session.active_tab.set(TAB_LINK);
            },
        ];
        for transition in transitions {
            for draft in ["", "vless://b"] {
                let session = open_edit_session();
                session.paste.set(draft.to_owned());
                let token = session.begin_clipboard_request().expect("token");
                transition(session);
                assert!(!session.complete_clipboard_request(token, Some("vless://a"), false));
                assert_eq!(session.paste.get().as_str(), draft);
                assert_eq!(session.clipboard_notice.get(), None);
            }
        }
    }

    fn assert_choice(
        app: &Headless,
        group: &str,
        options: &[&str],
        selected: &str,
    ) -> Result<(), String> {
        for option in options {
            let selector = format!("role:radio[{group}：{option}]");
            let expected = if *option == selected {
                Checked::True
            } else {
                Checked::False
            };
            assert_eq!(
                app.screen().accessibility_state(&selector)?.checked,
                Some(expected)
            );
        }
        Ok(())
    }

    #[test]
    fn import_choice_switches_panels_and_preserves_drafts() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ImportChoiceFixture>()))
            .map_err(|error| error.to_string())?;
        let options = [TAB_LINK, TAB_MANUAL];
        app.wait_for_within("role:radio[导入方式：粘贴链接]", Duration::from_secs(10))?;
        assert_eq!(app.screen().count("role:radiogroup")?, 1);
        assert_eq!(app.screen().count("role:radio")?, 2);
        assert_choice(&app, "导入方式", &options, TAB_LINK)?;
        app.type_text("id:paste-input", "invalid-link")?;
        app.wait_for_within("text:/链接解析失败/", Duration::from_secs(10))?;

        app.press("role:radio[导入方式：手动填写]")?;
        app.wait_for_within("id:m-address", Duration::from_secs(10))?;
        assert_choice(&app, "导入方式", &options, TAB_MANUAL)?;
        assert_eq!(app.screen().count("id:paste-input")?, 0);
        app.type_text("id:m-address", "example.com")?;

        app.press("role:radio[导入方式：粘贴链接]")?;
        app.wait_for_within("id:paste-input", Duration::from_secs(10))?;
        assert_choice(&app, "导入方式", &options, TAB_LINK)?;
        assert_eq!(
            app.screen().input_text("id:paste-input")?,
            Some("invalid-link")
        );
        assert_eq!(app.screen().count("id:m-address")?, 0);
        app.press("role:radio[导入方式：手动填写]")?;
        app.wait_for_within("id:m-address", Duration::from_secs(10))?;
        assert_eq!(
            app.screen().input_text("id:m-address")?,
            Some("example.com")
        );
        Ok(())
    }

    #[test]
    fn import_choice_supports_roving_keyboard_selection() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<ImportChoiceFixture>());
        config.environment.os = Os::MacOs;
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for_within("role:radio[导入方式：粘贴链接]", Duration::from_secs(10))?;
        app.press_key("tab")?;
        app.press_key("right")?;
        app.wait_for_within("id:m-address", Duration::from_secs(10))?;
        assert_choice(&app, "导入方式", &[TAB_LINK, TAB_MANUAL], TAB_MANUAL)?;
        app.press_key("left")?;
        app.wait_for_within("id:paste-input", Duration::from_secs(10))?;
        assert_choice(&app, "导入方式", &[TAB_LINK, TAB_MANUAL], TAB_LINK)?;
        Ok(())
    }

    #[test]
    fn manual_choices_keep_independent_values_and_conditional_fields() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ManualFormFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:combobox[传输]", Duration::from_secs(10))?;
        assert_eq!(app.screen().count("role:combobox")?, 3);
        assert_eq!(app.screen().count("role:option")?, 0);
        assert_eq!(app.screen().count("id:m-path")?, 0);
        assert_eq!(app.screen().count("id:m-pbk")?, 0);
        let choose = |app: &mut Headless, selector: &str, value: &str| {
            app.press(selector)?;
            app.press(&format!("role:option[{value}]"))
        };

        choose(&mut app, "id:m-network", "WS")?;
        app.wait_for_within("id:m-path", Duration::from_secs(10))?;
        app.type_text("id:m-path", "/test")?;
        choose(&mut app, "id:m-flow", "Vision")?;
        choose(&mut app, "id:m-security", "REALITY")?;
        app.wait_for_within("id:m-pbk", Duration::from_secs(10))?;
        app.wait_for_within("text:Vision", Duration::from_secs(2))?;
        app.wait_for_within("text:REALITY", Duration::from_secs(2))?;

        choose(&mut app, "id:m-network", "TCP")?;
        app.wait_for_gone("id:m-path", Duration::from_secs(10))?;
        choose(&mut app, "id:m-security", "无加密")?;
        app.wait_for_gone("id:m-pbk", Duration::from_secs(10))?;
        choose(&mut app, "id:m-network", "WS")?;
        app.wait_for_within("id:m-path", Duration::from_secs(10))?;
        assert_eq!(app.screen().input_text("id:m-path")?, Some("/test"));
        app.wait_for_within("text:Vision", Duration::from_secs(2))?;
        app.wait_for_within("text:无加密", Duration::from_secs(2))?;
        Ok(())
    }

    #[test]
    fn transport_choice_supports_keyboard_selection() -> Result<(), String> {
        use nsh_core::platform::ColorScheme;
        for os in [Os::MacOs, Os::Windows, Os::Linux] {
            for scheme in [ColorScheme::Light, ColorScheme::Dark] {
                check_transport_choice(os, scheme)?;
            }
        }
        Ok(())
    }

    fn check_transport_choice(
        os: Os,
        scheme: nsh_core::platform::ColorScheme,
    ) -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<TransportChoiceFixture>());
        config.environment.os = os;
        config.environment.color_scheme = scheme;
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for_within("role:combobox[传输]", Duration::from_secs(10))?;
        let trigger = app.screen().layout("id:m-network")?.unwrap().bounds;
        assert_eq!(trigger.size.height.0, 32., "{os:?} {scheme:?}");
        assert!(trigger.size.width.0 > 0.);
        app.press_key("tab")?;
        app.press_key("down")?;
        app.wait_for_within("role:option[WS]", Duration::from_secs(10))?;
        let list = app.screen().layout("role:listbox")?.unwrap().bounds;
        assert!(list.size.height.0 > 0. && list.size.width.0 > 0.);
        assert!(
            list.top() >= trigger.bottom() || list.bottom() <= trigger.top(),
            "{os:?} {scheme:?}: {list:?} / {trigger:?}"
        );
        app.press_key("down")?;
        app.press_key("escape")?;
        app.wait_for_gone("role:option[WS]", Duration::from_secs(2))?;
        app.wait_for_within("text:TCP", Duration::from_secs(2))?;
        app.press_key("down")?;
        app.wait_for_within("role:option[WS]", Duration::from_secs(2))?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for_gone("role:option[WS]", Duration::from_secs(10))?;
        app.wait_for_within("text:WS", Duration::from_secs(2))?;
        Ok(())
    }
}
