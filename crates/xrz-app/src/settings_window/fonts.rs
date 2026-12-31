use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::settings::{FontMode, FontPrefs};

use super::shared::{close_footer, dialog_footer, dialog_title, inline_error};
use crate::data::DataStore;
use crate::ui::{
    self, Toasts, Typography,
    fonts::{FontStack, valid_family},
};

pub(super) fn choices(data: DataStore, toasts: Toasts) -> impl IntoElement {
    let open = signal(false);
    let source = data.clone();
    let saved = computed(move || source.display_preferences().fonts);
    let mut modes = super::shared::choice_group();
    for (mode, label) in [
        (FontMode::System, "跟随系统"),
        (FontMode::Modern, "现代精致"),
        (FontMode::Custom, "自定义"),
    ] {
        let data = data.clone();
        let toasts = toasts.clone();
        modes = modes.child(super::shared::choice_cell(ui::radio_chip(
            label,
            "字体方案",
            || true,
            move || saved.with(|fonts| fonts.mode == mode),
            move || {
                if mode == FontMode::Custom {
                    open.set(true);
                    return;
                }
                data.request_preference(
                    crate::data::Preference::Fonts(FontPrefs {
                        mode,
                        ..saved.get()
                    }),
                    &toasts,
                );
            },
        )));
    }
    let hint = dynamic(move || saved.with(font_labels));
    view()
        .gap_3()
        .child(super::shared::setting_row_dynamic_hint(
            "字体方案",
            modes,
            hint.into_element(),
        ))
        .child(
            sample(computed(move || FontStack::resolve(&saved.get()))).child(when(
                move || saved.get().mode == FontMode::Custom,
                move || ui::compact_button("编辑字体…", || true, move || open.set(true)),
            )),
        )
        .child(ui::app_dialog_named(
            open,
            || "自定义字体".to_owned(),
            move || {
                editor(open, data.clone(), saved.get_untracked(), toasts.clone()).into_element()
            },
        ))
}

fn font_labels(prefs: &FontPrefs) -> AnyElement {
    let mut row = view().flex_row().flex_wrap().gap_1();
    if prefs.mode == FontMode::System {
        return row
            .child(ui::metadata_chip("界面", "系统默认"))
            .child(ui::metadata_chip("等宽", "系统默认"))
            .into_element();
    }
    for (role, custom, default) in [
        ("中文", prefs.chinese.trim(), "MiSans"),
        ("英文", prefs.latin.trim(), "Geist"),
        ("等宽", prefs.mono.trim(), "Geist Mono"),
    ] {
        let name = if prefs.mode == FontMode::Custom && !custom.is_empty() && valid_family(custom) {
            custom
        } else {
            default
        };
        row = row.child(ui::metadata_chip(role, name));
    }
    row.into_element()
}

fn sample(fonts: Memo<FontStack>) -> View {
    view()
        .flex_row()
        .flex_wrap()
        .justify_between()
        .items_center()
        .min_h(px(44.0))
        .px_3()
        .py(px(6.0))
        .rounded(|| px(ui::radius_control()))
        .bg(|| theme().muted)
        .gap_1()
        .child(
            text("香港 01 · Hong Kong")
                .ui_section()
                .font_family(move || fonts.get().interface),
        )
        .child(
            text("127.0.0.1:10808   35 ms   0O 1Il")
                .ui_hint()
                .tabular_nums()
                .font_family(move || fonts.get().mono)
                .text_color(|| theme().muted_foreground),
        )
}

fn field(
    label: &'static str,
    id: &'static str,
    value: Signal<String>,
    placeholder: &'static str,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(text(label).ui_label())
        .child(
            ui::text_field(value, placeholder, label)
                .test_id(id)
                .min_w_0(),
        )
}

fn editor(
    open: Signal<bool>,
    data: DataStore,
    saved: FontPrefs,
    toasts: Toasts,
) -> impl IntoElement {
    let chinese = signal(saved.chinese);
    let latin = signal(saved.latin);
    let mono = signal(saved.mono);
    let draft = computed(move || FontPrefs {
        mode: FontMode::Custom,
        chinese: chinese.get().trim().to_owned(),
        latin: latin.get().trim().to_owned(),
        mono: mono.get().trim().to_owned(),
    });
    let error = signal(None);
    let valid = computed(move || {
        draft.with(|f| {
            [&f.chinese, &f.latin, &f.mono]
                .into_iter()
                .all(|s| valid_family(s))
        })
    });
    let submitting = signal(None::<FontPrefs>);
    let check = data.clone();
    effect(move || {
        let Some(submitted) = submitting.get() else {
            return;
        };
        if check.preference_save_pending() {
            return;
        }
        submitting.set(None);
        if check.settings().fonts != submitted {
            error.set(Some("字体方案未保存，请重试".to_owned()));
        } else if draft.get() == submitted {
            open.set(false);
        }
    });
    let save = move || {
        if !valid.get() || submitting.with(Option::is_some) {
            return;
        }
        error.set(None);
        let fonts = draft.get();
        data.request_preference(crate::data::Preference::Fonts(fonts.clone()), &toasts);
        submitting.set(Some(fonts));
    };
    let close = move || open.set(false);
    view()
        .size_full()
        .items_center()
        .justify_center()
        .p_4()
        .child(
            ui::dialog_card()
                .w_full()
                .max_w(px(460.0))
                .h(px(420.0))
                .child(dialog_title(|| "自定义字体"))
                .child(
                    scroll().flex_1().min_h_0().child(
                        view()
                            .w_full()
                            .gap_3()
                            .child(ui::meta_text("本机字体 · 缺失时使用「现代精致」"))
                            .child(field("中文", "font-chinese", chinese, "MiSans"))
                            .child(field("英文", "font-latin", latin, "Geist"))
                            .child(field("等宽", "font-mono", mono, "Geist Mono"))
                            .child(sample(computed(move || FontStack::resolve(&draft.get()))))
                            .child(when(
                                move || !valid.get(),
                                || {
                                    ui::meta_text(
                                        "字体名限 80 字符，不含引号、逗号、分号或反斜线。",
                                    )
                                },
                            ))
                            .child(inline_error(error)),
                    ),
                )
                .child(dialog_footer(
                    close,
                    ui::primary_button(
                        "应用字体",
                        move || valid.get() && submitting.with(Option::is_none),
                        save,
                    )
                    .into_element(),
                )),
        )
}

pub(super) fn attribution() -> impl IntoElement {
    let open = signal(false);
    view()
        .child(super::shared::setting_row(
            "字体与许可",
            ui::compact_button("查看字体许可…", || true, move || open.set(true)),
            "MiSans · Geist · Geist Mono",
        ))
        .child(ui::app_dialog_named(
            open,
            || "字体许可".to_owned(),
            move || {
                view()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(
                        ui::dialog_card()
                            .w_full()
                            .max_w(px(520.0))
                            .h(px(460.0))
                            .child(dialog_title(|| "字体许可"))
                            .child(scroll().flex_1().min_h_0().child(
                                text(include_str!("../../assets/fonts/Geist-OFL.txt")).ui_hint(),
                            ))
                            .child(close_footer(move || open.set(false))),
                    )
                    .into_element()
            },
        ))
}
