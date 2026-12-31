use std::rc::Rc;

use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::routing::{RoutingPrefs, RuleImportItem, RuleImportPreview, RuleImportStatus};

use crate::settings_window::shared::{
    DraftPicker, PickRequest, PickResult, close_footer, dialog_footer, form_dialog, inline_error,
};
use crate::ui::{
    Toasts, Typography, compact_button, copy_with_toast, default_button, destructive_color,
    dropdown_menu, menu_text, mono_family, primary_button_dynamic, save_private, success_color,
    warning_color,
};

const MAX_RULE_BYTES: u64 = xrz_model::routing::MAX_RULE_FILE_BYTES as u64;
const PREVIEW_PAGE_SIZE: usize = 50;

#[derive(Clone, Copy)]
pub(super) struct TransferState {
    rules: Signal<RoutingPrefs>,
    import_open: Signal<bool>,
    import_text: Signal<String>,
    import_error: Signal<Option<String>>,
    import_page: Signal<usize>,
    picker: DraftPicker,
    export_open: Signal<bool>,
}

impl TransferState {
    pub(super) fn new(rules: Signal<RoutingPrefs>) -> Self {
        Self {
            rules,
            import_open: signal(false),
            import_text: signal(String::new()),
            import_error: signal(None),
            import_page: signal(0),
            picker: DraftPicker::new(),
            export_open: signal(false),
        }
    }

    pub(super) fn actions(self) -> impl IntoElement {
        let import = menu_text("导入规则…").on_select(move || self.open_import());
        let export = menu_text("导出规则…").on_select(move || self.export_open.set(true));
        dropdown_menu(Align::End, None)
            .trigger(compact_button("更多", || true, || {}))
            .child(import)
            .child(export)
    }

    pub(super) fn watch_import(self, nav: crate::nav::Nav, tab: Signal<super::Tab>) {
        self.picker.watch(nav, move || {
            tab.get();
            self.import_open.get();
            self.rules.with(|_| ());
        });
    }

    pub(super) fn invalidate_import(self) {
        self.picker.invalidate();
    }

    fn open_import(self) {
        self.edit_import(String::new());
        self.import_open.set(true);
    }

    fn edit_import(self, text: String) {
        self.picker.invalidate();
        self.import_text.set(text);
        self.import_error.set(None);
        self.import_page.set(0);
    }

    fn finish_import(self, request: PickRequest, picked: PickResult, toasts: &Toasts) {
        if self.import_open.try_get() != Some(true) {
            return;
        }
        let (title, error) = match request.finish(picked) {
            Ok(Some(path)) => match read_rule_file(&path) {
                Ok(text) => return self.edit_import(text),
                Err(error) => ("读取规则文件失败", error),
            },
            Ok(None) => return,
            Err(error) => ("打开文件对话框失败", error),
        };
        self.import_error.set(Some(error.clone()));
        toasts.failure(title, error);
    }
}

pub(super) fn import_dialog(state: TransferState, toasts: Toasts) -> impl IntoElement {
    let TransferState {
        rules,
        import_open,
        import_text,
        import_error,
        import_page,
        ..
    } = state;
    let preview = computed(move || {
        let raw = import_text.get();
        if raw.trim().is_empty() {
            return None;
        }
        Some(rules.with(|prefs| prefs.preview_rule_import(&raw)))
    });
    let pick_file: Rc<dyn Fn()> = Rc::new({
        let toasts = toasts.clone();
        move || {
            let toasts = toasts.clone();
            let request = state.picker.begin();
            spawn(async move {
                let picked = file_dialog()
                    .title("选择分流规则文件")
                    .filter(FileFilter::new("规则 JSON", ["json"]))
                    .button_label("读取")
                    .open_file()
                    .await;
                state.finish_import(request, picked, &toasts);
            });
        }
    });
    let apply: Rc<dyn Fn()> = Rc::new({
        let toasts = toasts.clone();
        move || {
            let raw = import_text.get();
            let mut draft = rules.get();
            match draft.preview_rule_import(&raw) {
                Ok(plan) if plan.can_apply() => {
                    let summary = plan.apply(&mut draft);
                    rules.set(draft);
                    import_open.set(false);
                    import_error.set(None);
                    toasts.info(format!(
                        "已导入规则：新增 {} 条，更新 {} 条，跳过 {} 条",
                        summary.added, summary.updated, summary.skipped
                    ));
                }
                Ok(_) => import_error.set(Some("没有可应用的新增或更新规则".to_owned())),
                Err(reason) => import_error.set(Some(reason)),
            }
        }
    });
    let close = move || import_open.set(false);
    form_dialog(
        import_open,
        || "导入分流规则",
        560.0,
        move || {
            let pick = Rc::clone(&pick_file);
            let apply = Rc::clone(&apply);
            let error_anchor = element_ref();
            effect(move || {
                if import_error.with(Option::is_some) {
                    super::reveal_feedback(error_anchor);
                }
            });
            let body = view()
                .w_full()
                .flex_col()
                .gap_3()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(default_button("选择文件…", || true, move || pick()))
                        .child(crate::ui::meta_text("JSON · 支持规则数组 · ≤ 1 MiB")),
                )
                .child(
                    crate::ui::text_area(
                        import_text,
                        "粘贴规则 JSON",
                        "规则 JSON",
                        move |text| {
                            state.edit_import(text);
                        },
                    )
                    .test_id("rule-import-input")
                    .h(px(140.0)),
                )
                .child(
                    view()
                        .element_ref(&error_anchor)
                        .child(inline_error(import_error)),
                )
                .child(dynamic(move || match preview.get() {
                    None => view()
                        .min_h(|| px(8.0 + 36.0 * font_scale()))
                        .child(
                            text("等待规则 · 仅更新草稿")
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element(),
                    Some(Err(reason)) => {
                        let anchor = element_ref();
                        effect(move || super::reveal_feedback(anchor));
                        view()
                            .element_ref(&anchor)
                            .child(
                                text(format!("规则校验失败：{reason}"))
                                    .text_sm()
                                    .test_id("rule-import-error")
                                    .text_color(destructive_color()),
                            )
                            .into_element()
                    }
                    Some(Ok(plan)) => import_preview_view(plan, import_page).into_element(),
                }));
            let actions = dialog_footer(
                close,
                primary_button_dynamic(
                    || "应用到草稿",
                    move || {
                        preview.with(|result| matches!(result, Some(Ok(plan)) if plan.can_apply()))
                    },
                    move || apply(),
                )
                .into_element(),
            );
            (body.into_element(), actions)
        },
    )
}

fn import_preview_view(plan: RuleImportPreview, page_signal: Signal<usize>) -> impl IntoElement {
    let total = plan.items.len();
    let summary = format!(
        "将新增 {} 条 · 更新 {} 条 · 跳过重复 {} 条 · 无效 {} 条",
        plan.added(),
        plan.updated(),
        plan.duplicates(),
        plan.invalid()
    );
    let page_count = total.div_ceil(PREVIEW_PAGE_SIZE).max(1);
    let page = computed(move || page_signal.get().min(page_count - 1));
    let page_start = computed(move || page.get() * PREVIEW_PAGE_SIZE);
    let page_end = computed(move || (page_start.get() + PREVIEW_PAGE_SIZE).min(total));
    let pager = when(page_count > 1, move || {
        view()
            .test_id("rule-import-pager")
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                compact_button(
                    "上一页",
                    move || page.get() > 0,
                    move || {
                        let current = page.get_untracked();
                        page_signal.set(current.saturating_sub(1));
                    },
                )
                .test_id("rule-import-prev"),
            )
            .child(
                text(move || {
                    format!(
                        "第 {} / {} 页 · 第 {}–{} 项，共 {} 项",
                        page.get() + 1,
                        page_count,
                        page_start.get() + 1,
                        page_end.get(),
                        total
                    )
                })
                .test_id("rule-import-page")
                .text_xs()
                .tabular_nums()
                .text_color(move || theme().muted_foreground),
            )
            .child(
                compact_button(
                    "下一页",
                    move || page.get() + 1 < page_count,
                    move || {
                        let next = (page.get_untracked() + 1).min(page_count - 1);
                        page_signal.set(next);
                    },
                )
                .test_id("rule-import-next"),
            )
    });
    view()
        .test_id("rule-import-preview")
        .flex_col()
        .gap_2()
        .child(
            text(summary)
                .text_sm()
                .test_id("rule-import-summary")
                .text_color(move || theme().foreground),
        )
        .child(pager)
        .child(dynamic(move || {
            let first = element_ref();
            effect(move || super::reveal_feedback(first));
            let rows = plan.items[page_start.get()..page_end.get()]
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    import_item_row(item).when(index == 0, |row| row.element_ref(&first))
                });
            scroll()
                .test_id("rule-import-scroll")
                .max_h(px(200.0))
                .child(view().flex_col().gap_1().children(rows))
        }))
}

fn import_item_row(item: &RuleImportItem) -> View {
    let badge = item.status.label();
    let color = match item.status {
        RuleImportStatus::Add => success_color(),
        RuleImportStatus::Update => warning_color(),
        RuleImportStatus::Duplicate => theme().muted_foreground,
        RuleImportStatus::Invalid(_) => destructive_color(),
    };
    let kind = item.kind.map(|kind| kind.label()).unwrap_or("未知");
    let action = item.action.map(|action| action.label()).unwrap_or("未知");
    let detail = match &item.status {
        RuleImportStatus::Invalid(reason) => reason.clone(),
        _ if item.enabled => item.detail.clone(),
        _ => format!("{} · 导入后停用", item.detail),
    };
    let conditions = (!item.conditions.is_empty())
        .then(|| super::advanced::conditions_summary(&item.conditions));
    view()
        .test_id("rule-import-row")
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(
            text(format!("#{}", item.position))
                .text_xs()
                .font_family(mono_family)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(format!("{kind} {}", item.pattern))
                .text_xs()
                .font_family(mono_family)
                .text_color(move || theme().foreground),
        )
        .child(
            text(format!("→ {action}"))
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(when(conditions.is_some(), move || {
            text(conditions.clone().unwrap_or_default())
                .text_xs()
                .text_color(move || theme().muted_foreground)
        }))
        .child(text(badge).text_xs().text_color(color))
        .child(
            text(detail)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

pub(super) fn export_dialog(state: TransferState, toasts: Toasts) -> impl IntoElement {
    let close = move || state.export_open.set(false);
    form_dialog(
        state.export_open,
        || "导出分流规则",
        560.0,
        move || {
            let json = match state.rules.get_untracked().export_rules_json() {
                Ok(json) => stored(json),
                Err(reason) => {
                    return (
                        text(reason)
                            .test_id("rule-export-error")
                            .text_sm()
                            .text_color(destructive_color())
                            .into_element(),
                        close_footer(close),
                    );
                }
            };
            let copy_toasts = toasts.clone();
            let copy = move || copy_with_toast(&copy_toasts, json.get(), "已复制规则 JSON");
            let save_toasts = toasts.clone();
            let save = move || {
                let toasts = save_toasts.clone();
                let bytes = json.get().into_bytes();
                spawn(async move {
                    save_private(
                        &toasts,
                        file_dialog()
                            .title("导出分流规则")
                            .file_name("xun-routing-rules.json")
                            .filter(FileFilter::new("规则 JSON", ["json"]))
                            .button_label("导出"),
                        bytes,
                        "导出失败",
                        |path| format!("已导出到 {}", path.display()),
                    )
                    .await;
                });
            };
            let body = view()
                .w_full()
                .flex_col()
                .gap_3()
                .child(
                    text("导出当前草稿的全部规则（含停用规则），不含节点、凭据或运行中内核配置。含固定出口的规则需先解除绑定才能导出。")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    scroll().max_h(px(240.0)).child(
                        text(json.get())
                            .ui_data()
                            .select_text()
                            .test_id("rule-export-json"),
                    ),
                );
            let actions = crate::ui::dialog_actions()
                .child(default_button("取消", || true, close))
                .child(default_button("复制 JSON", || true, copy))
                .child(default_button("保存到文件…", || true, save));
            (body.into_element(), actions)
        },
    )
}

fn read_rule_file(path: &std::path::Path) -> Result<String, String> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("无法读取文件信息：{}", crate::io_copy::reason(&error)))?;
    if metadata.len() > MAX_RULE_BYTES {
        return Err(format!("规则文件超过 {} KiB 上限", MAX_RULE_BYTES / 1024));
    }
    let bytes = std::fs::read(path)
        .map_err(|error| format!("无法读取文件：{}", crate::io_copy::reason(&error)))?;
    String::from_utf8(bytes).map_err(|_| "规则文件不是有效的 UTF-8 文本".to_owned())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::{RoutingPrefs, Toasts, TransferState, read_rule_file, signal};
    use crate::nav::Nav;
    use crate::settings_window::routing::Tab;
    use nsh_core::element::{create_root, reactive::Runtime};

    #[test]
    fn rule_picker_only_previews_latest_file_and_cancel_keeps_input() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let state = TransferState::new(signal(RoutingPrefs::default()));
        let toasts = Toasts::new();
        let nav = Nav::new();
        nav.open_settings();
        let (section, ()) = create_root(|| state.watch_import(nav, signal(Tab::Rules)));
        state.open_import();
        let path = std::env::temp_dir().join(format!("xrz-import-{}.json", std::process::id()));
        let raw = r#"[{"kind":"domain","pattern":"example.com","action":"proxy"}]"#;
        std::fs::File::create_new(&path)
            .unwrap()
            .write_all(raw.as_bytes())
            .unwrap();
        let first = state.picker.begin();
        let latest = state.picker.begin();
        state.finish_import(latest, Ok(Some(path.clone())), &toasts);
        state.finish_import(first, Err("过期错误".into()), &toasts);
        assert_eq!(state.import_text.get(), raw);
        assert!(state.import_open.get());
        assert!(
            state
                .rules
                .get()
                .preview_rule_import(raw)
                .unwrap()
                .can_apply()
        );
        assert_eq!(state.rules.get(), RoutingPrefs::default());
        state.import_page.set(2);
        state.edit_import("粘贴内容".into());
        assert_eq!(state.import_page.get(), 0);
        let first = state.picker.begin();
        let cancelled = state.picker.begin();
        state.finish_import(cancelled, Ok(None), &toasts);
        state.finish_import(first, Ok(Some(path.clone())), &toasts);
        std::fs::remove_file(path).unwrap();
        assert_eq!(state.import_text.get(), "粘贴内容");
        assert_eq!(state.import_error.get(), None);
        assert!(!toasts.has_records());
        section.dispose();
    }

    #[test]
    fn rule_picker_expires_on_edit_reopen_tab_change_and_unmount() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let state = TransferState::new(signal(RoutingPrefs::default()));
        let toasts = Toasts::new();
        let nav = Nav::new();
        nav.open_settings();
        let tab = signal(Tab::Rules);
        let (section, ()) = create_root(|| state.watch_import(nav, tab));
        state.open_import();
        let edited = state.picker.begin();
        state.edit_import("手动输入".into());
        state.edit_import(String::new());
        state.finish_import(edited, Err("已编辑".into()), &toasts);
        let reopened = state.picker.begin();
        state.import_open.set(false);
        state.open_import();
        state.finish_import(reopened, Err("上一轮".into()), &toasts);
        let switched = state.picker.begin();
        tab.set(Tab::Dns);
        tab.set(Tab::Rules);
        state.finish_import(switched, Err("已切换".into()), &toasts);
        let replaced = state.picker.begin();
        state.rules.update(|prefs| prefs.rules.clear());
        state.finish_import(replaced, Err("已回填".into()), &toasts);
        let detached = state.picker.begin();
        section.dispose();
        state.finish_import(detached, Err("已卸载".into()), &toasts);
        assert_eq!(state.import_error.get(), None);
        assert!(!toasts.has_records());
        assert!(state.import_text.get().is_empty());
    }

    #[test]
    fn rule_file_limit_and_encoding_are_checked() {
        let dir = std::env::temp_dir().join(format!("xrz-rule-io-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let good = dir.join("rules.json");
        std::fs::write(&good, "{\"rules\":[]}").expect("write");
        assert!(read_rule_file(&good).is_ok());
        let bad = dir.join("bad.json");
        std::fs::write(&bad, [0xff, 0xfe]).expect("write");
        assert!(read_rule_file(&bad).is_err());
        let big = dir.join("big.json");
        let bytes = vec![b' '; (super::MAX_RULE_BYTES + 1) as usize];
        std::fs::write(&big, bytes).expect("write");
        assert!(read_rule_file(&big).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
