use std::path::PathBuf;

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::geo_manager::GeoManager;
use crate::session::KernelSession;
use crate::switch::{self, ConfigSave, SwitchFlow};
use crate::ui::{Toasts, Typography, default_button, meta_text, primary_button_dynamic};
use xrz_model::KernelConfigValues;

pub(super) const CHOICE_WIDTH: f32 = 332.0;

pub(super) fn fact_line(
    glyph: crate::ui::IconName,
    label: &'static str,
    value: impl IntoReactive<SharedString>,
) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(crate::ui::icon_dynamic(glyph, 16.0, || {
            theme().muted_foreground
        }))
        .child(text(label).ui_label().text_color(|| theme().foreground))
        .child(
            text(value)
                .ui_hint()
                .flex_1()
                .min_w_0()
                .text_color(|| theme().muted_foreground),
        )
}

#[derive(Clone, Copy)]
pub(super) struct DraftPicker {
    generation: Stored<u64>,
}

pub(super) struct PickRequest {
    picker: DraftPicker,
    id: u64,
}

pub(super) type PickResult = Result<Option<PathBuf>, String>;

impl DraftPicker {
    pub(super) fn new() -> Self {
        Self {
            generation: stored(0),
        }
    }

    pub(super) fn watch(self, nav: crate::nav::Nav, track: impl Fn() + 'static) {
        effect(move || {
            nav.settings_open().get();
            nav.last_settings_section();
            track();
            cleanup(move || self.invalidate());
        });
    }

    pub(super) fn invalidate(self) {
        self.generation.try_with(|id| *id = id.wrapping_add(1));
    }

    pub(super) fn begin(self) -> PickRequest {
        self.invalidate();
        PickRequest {
            picker: self,
            id: self.generation.get(),
        }
    }
}

impl PickRequest {
    pub(super) fn finish(self, result: PickResult) -> PickResult {
        if self.picker.generation.try_with(|id| *id) != Some(self.id) {
            return Ok(None);
        }
        result
    }
}

pub(super) fn choice_cell(control: impl IntoElement) -> View {
    view().flex_1().min_w(px(76.0)).child(control)
}

pub(super) fn choice_group<T: Copy + PartialEq + 'static, const N: usize>(
    label: &'static str,
    options: [(T, &'static str); N],
    value: impl Fn() -> T + 'static,
    select: impl Fn(T) + 'static,
) -> impl IntoElement {
    let current = computed(value);
    crate::ui::radio_group(
        label,
        options.map(|(value, _)| value),
        current,
        || true,
        select,
    )
    .flex_wrap()
    .w(px(CHOICE_WIDTH))
    .max_w(relative(1.0))
    .justify_between()
    .children(
        options
            .into_iter()
            .enumerate()
            .map(move |(index, (item, name))| {
                choice_cell(crate::ui::radio_chip(label, index, name, move || {
                    current.get() == item
                }))
            }),
    )
}

pub(super) fn group_surface() -> View {
    view()
        .flex_col()
        .rounded(|| px(crate::ui::radius_card()))
        .bg(|| theme().color("settings-group").unwrap_or(theme().card))
}

pub(super) fn setting_group(
    title: &'static str,
    note: &'static str,
    rows: Vec<AnyElement>,
) -> View {
    setting_group_with_header(
        title,
        (!note.is_empty()).then(|| meta_text(note).into_element()),
        rows,
    )
}

pub(super) fn setting_group_with_header(
    title: impl Into<SharedString>,
    accessory: Option<AnyElement>,
    rows: Vec<AnyElement>,
) -> View {
    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(title.into())
                        .ui_heading()
                        .text_color(|| theme().foreground),
                )
                .children(accessory),
        )
        .child(
            group_surface()
                .p(px(crate::ui::CONTENT_INSET))
                .gap_3()
                .children(rows),
        )
}

pub(crate) fn setting_card(rows: Vec<AnyElement>) -> impl IntoElement {
    view().flex_col().gap_4().children(rows)
}

pub(crate) fn setting_row(
    label: &'static str,
    control: impl IntoElement,
    hint: &'static str,
) -> impl IntoElement {
    setting_row_base(
        label,
        control,
        (!hint.is_empty()).then(|| meta_text(hint).into_element()),
    )
}

pub(crate) fn setting_row_dynamic_hint(
    label: &'static str,
    control: impl IntoElement,
    hint: AnyElement,
) -> View {
    setting_row_base(label, control, Some(hint))
}

pub(super) fn target_row(
    label: &'static str,
    input: nsh_ui::InputElement,
    error: impl Fn() -> Option<&'static str> + Copy + 'static,
) -> impl IntoElement {
    let row = element_ref();
    effect(move || {
        if error().is_some() {
            row.reveal(
                nsh_core::RevealOptions::default()
                    .vertical(nsh_core::ScrollAlignment::Nearest)
                    .animated(false),
            );
        }
    });
    view().element_ref(&row).child(
        nsh_ui::field()
            .invalid(move || error().is_some())
            .child(setting_row(label, input, ""))
            .child(
                nsh_ui::field_error()
                    .errors(move || error().into_iter().collect::<nsh_ui::FieldErrors>()),
            ),
    )
}

fn setting_row_base(
    label: &'static str,
    control: impl IntoElement,
    hint: Option<AnyElement>,
) -> View {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w(px(144.0))
                .flex_col()
                .gap_1()
                .child(
                    text(label)
                        .ui_label()
                        .text_color(move || theme().foreground),
                )
                .children(hint),
        )
        .child(view().max_w(relative(1.0)).child(control))
}

pub(crate) fn inline_error(error: Signal<Option<String>>) -> impl IntoElement {
    when(
        move || error.get().is_some(),
        move || {
            text(move || error.get().unwrap_or_default())
                .text_xs()
                .text_color(crate::ui::destructive_color())
        },
    )
}

pub(crate) fn save_label(
    valid: impl Fn() -> bool + 'static,
    session: KernelSession,
    flow: SwitchFlow,
) -> impl Fn() -> &'static str + 'static {
    move || {
        if !valid() {
            return "保存";
        }
        match switch::plan_config_apply(&session.phase(), flow.pending().is_some()) {
            switch::ConfigApply::SaveAndRestart => "保存并重启内核",
            switch::ConfigApply::SaveOnly => "保存",
        }
    }
}

pub(crate) fn config_applying(flow: SwitchFlow) -> impl Fn() -> bool + 'static {
    move || flow.pending_config().is_some()
}

pub(super) fn save_parsed<T>(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    toasts: &Toasts,
    (error, receipt): (Signal<Option<String>>, SaveReceipt),
    parse: impl FnOnce() -> Result<T, String>,
    edit: impl FnOnce(&mut KernelConfigValues, T) -> &'static str,
) {
    match parse() {
        Ok(parsed) => {
            error.set(None);
            let mut values = data.kernel_config();
            let label = edit(&mut values, parsed);
            match switch::apply_kernel_config(data, session, flow, values) {
                Ok(result) => receipt.complete(label, result),
                Err(message) => toasts.failure("设置保存失败", message),
            }
        }
        Err(message) => error.set(Some(message)),
    }
}

pub(super) fn geo_batch_button(
    geo: &GeoManager,
    download: impl Fn() + 'static,
) -> nsh_ui::ButtonElement {
    let cancel = geo.clone();
    let status = geo.clone();
    let pending = computed(move || status.cancelling());
    let busy = geo.clone();
    crate::ui::compact_button(
        move || {
            if pending.get() {
                "正在取消"
            } else if busy.downloading() {
                "取消下载"
            } else {
                "全部更新"
            }
        },
        move || !pending.get(),
        move || {
            if cancel.downloading() {
                cancel.cancel()
            } else {
                download()
            }
        },
    )
}

pub(crate) fn request_geo_download(
    geo: &GeoManager,
    data: &DataStore,
    toasts: &Toasts,
    draft: super::kernel::KernelDraft,
    request: crate::geo_manager::GeoRequest,
) -> impl Fn() + 'static {
    let geo = geo.clone();
    let data = data.clone();
    let toasts = toasts.clone();
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow");
    move || {
        if flow.changing_geo_dir() {
            toasts.info("正在应用 geo 资产目录，请等内核重启完成后再下载");
            return;
        }
        if draft.geo_dir_changed(&data.geo_asset_dir()) {
            toasts.info("先保存 geo 资产目录，再下载；否则文件会落到旧目录");
            return;
        }
        if request != crate::geo_manager::GeoRequest::Bundled
            && let Some(error) = draft.url_error()
        {
            toasts.info(format!("先补全并保存自定义 geo 链接，再下载：{error}"));
            return;
        }
        geo.request_assets(&data, &toasts, request);
    }
}

pub(crate) fn form_dialog(
    open: Signal<bool>,
    title: impl Fn() -> &'static str + Copy + 'static,
    width: f32,
    content: impl Fn() -> (AnyElement, View) + 'static,
) -> impl IntoElement {
    crate::ui::app_dialog_named(
        open,
        move || title().to_owned(),
        move || {
            let (body, actions) = content();
            let fixed_body_height = signal(0.0f32);
            view()
                .size_full()
                .items_center()
                .justify_center()
                .p_4()
                .child(
                    crate::ui::dialog_card()
                        .test_id("settings-form-card")
                        .w_full()
                        .max_w(px(width))
                        .child(dialog_title(title))
                        .child(
                            scroll()
                                .test_id("settings-form-scroll")
                                .min_h_0()
                                .flex_shrink(1.0)
                                .style_with(move |style| {
                                    let height = fixed_body_height.get();
                                    if height > 0.0 {
                                        style.h(px(height))
                                    } else {
                                        style
                                    }
                                })
                                .child(
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .on_layout(move |frame: &Bounds<Points>| {
                                            let height = frame.size.height.0;
                                            if fixed_body_height.get_untracked() <= 0.0
                                                && height > 0.0
                                            {
                                                fixed_body_height.set(height);
                                            }
                                        })
                                        .child(body),
                                ),
                        )
                        .child(actions.test_id("settings-form-actions")),
                )
                .into_element()
        },
    )
}

pub(crate) fn dialog_title(label: impl Fn() -> &'static str + 'static) -> impl IntoElement {
    text(label)
        .ui_title()
        .text_color(move || theme().foreground)
}

pub(crate) fn dialog_footer(on_cancel: impl Fn() + 'static, confirm: AnyElement) -> View {
    crate::ui::dialog_actions()
        .child(default_button("取消", || true, on_cancel))
        .child(confirm)
}

pub(super) fn close_footer(on_close: impl Fn() + 'static) -> View {
    crate::ui::dialog_actions().child(default_button("关闭", || true, on_close))
}

pub(crate) fn section_scroll(cards: Vec<AnyElement>) -> View {
    view()
        .flex_1()
        .min_h_0()
        .w_full()
        .max_w(px(760.0))
        .flex_col()
        .gap_4()
        .child(
            scroll()
                .flex_1()
                .min_h_0()
                .child(view().w_full().flex_col().gap_5().children(cards)),
        )
}

#[derive(Clone, Copy)]
pub(crate) enum SaveError {
    AboveActions(Signal<Option<String>>),
    BelowActions(Signal<Option<String>>),
}

#[derive(Clone, Copy)]
pub(super) struct SaveReceipt(Signal<Option<(&'static str, ConfigSave)>>);

impl SaveReceipt {
    pub(super) fn complete(self, label: &'static str, result: ConfigSave) {
        self.0.try_set(Some((label, result)));
    }
}

pub(super) fn save_bar(
    enabled: impl Fn() -> bool + 'static,
    label: impl Fn() -> &'static str + 'static,
    save: impl Fn(SaveReceipt) + 'static,
    error: SaveError,
    dirty: impl Fn() -> bool + 'static,
    scope: (&'static str, impl Fn(&DataStore) + Clone + 'static),
) -> View {
    save_bar_with_summary(enabled, label, save, error, dirty, scope, || {
        "退出应用后不保留".into()
    })
}

pub(super) fn save_bar_with_summary(
    enabled: impl Fn() -> bool + 'static,
    label: impl Fn() -> &'static str + 'static,
    save: impl Fn(SaveReceipt) + 'static,
    error: SaveError,
    dirty: impl Fn() -> bool + 'static,
    (scope, reset): (&'static str, impl Fn(&DataStore) + Clone + 'static),
    summary: impl Fn() -> String + Clone + 'static,
) -> View {
    let (error_signal, error_above_actions) = match error {
        SaveError::AboveActions(signal) => (signal, true),
        SaveError::BelowActions(signal) => (signal, false),
    };
    let dirty = computed(dirty);
    let reset_data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow");
    let applying = computed(config_applying(flow.clone()));
    let busy = move || flow.configuration_busy(&session);
    let check_busy = busy.clone();
    let saved = crate::ui::motion::Receipt::new();
    let receipt = SaveReceipt(signal(None));
    effect(move || {
        let completion = receipt.0.get();
        if dirty.get() || error_signal.get().is_some() {
            saved.clear();
        } else if let Some((label, result)) = completion {
            match result {
                ConfigSave::Saved => saved.show((label, false)),
                ConfigSave::NextStart => saved.show((label, true)),
                ConfigSave::Restarting(_) if applying.get() => return,
                ConfigSave::Restarting(tx) if tx.committed() => saved.show((label, false)),
                ConfigSave::Restarting(_) => {}
            }
        }
        receipt.0.set(None);
    });
    let save = move || {
        if !check_busy() {
            save(receipt);
        }
    };
    let status = computed(move || {
        if applying.get() {
            Some(("内核重启中…".to_owned(), false))
        } else if dirty.get() {
            Some((format!("{scope}未保存"), false))
        } else {
            saved.with(|value| value.map(|(label, _)| (format!("{label}已保存"), true)))
        }
    });
    let error_block = when(
        move || error_signal.get().is_some(),
        move || {
            view()
                .w_full()
                .flex_col()
                .items_start()
                .child(inline_error(error_signal))
        },
    )
    .into_element();
    let action_row = view()
        .flex_row()
        .items_center()
        .justify_end()
        .gap_3()
        .child(when(
            move || status.get().is_some(),
            move || {
                view().flex_1().min_w_0().flex_col().items_end().child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            text(move || status.get().map(|(label, _)| label).unwrap_or_default())
                                .text_xs()
                                .text_color(move || {
                                    if matches!(status.get(), Some((_, true))) {
                                        crate::ui::success_color()
                                    } else {
                                        theme().muted_foreground
                                    }
                                })
                                .transition_colors()
                                .duration(crate::ui::motion::feedback),
                        )
                        .child(when(move || dirty.get(), {
                            let summary = summary.clone();
                            move || {
                                text(summary.clone())
                                    .test_id("settings-change-summary")
                                    .text_xs()
                                    .text_color(|| theme().muted_foreground)
                            }
                        }))
                        .child(when(
                            move || saved.with(|value| matches!(value, Some((_, true)))),
                            || meta_text("下次连接生效"),
                        )),
                )
            },
        ))
        .child(when(
            move || dirty.get() && !applying.get(),
            move || {
                let data = reset_data.clone();
                let reset = reset.clone();
                view()
                    .test_id("settings-save-reset")
                    .flex_shrink_0()
                    .child(default_button(
                        "放弃更改",
                        || true,
                        move || {
                            reset(&data);
                            error_signal.set(None);
                            saved.clear();
                        },
                    ))
            },
        ))
        .child(
            view()
                .test_id("settings-save-confirm")
                .flex_shrink_0()
                .child(primary_button_dynamic(
                    label,
                    move || enabled() && dirty.get() && !applying.get() && !busy(),
                    save,
                )),
        )
        .into_element();
    let column = view()
        .test_id("settings-save")
        .w_full()
        .flex_shrink_0()
        .flex_col()
        .gap_1();
    if error_above_actions {
        column.child(error_block).child(action_row)
    } else {
        column.child(action_row).child(error_block)
    }
}
