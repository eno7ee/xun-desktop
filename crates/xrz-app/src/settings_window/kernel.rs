use std::path::{Path, PathBuf};

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::geo_manager::GeoRequest;
use crate::session::KernelSession;
use crate::switch::SwitchFlow;
use crate::ui::{
    Toasts, Typography, compact_button, default_button, destructive_color, meta_text, mono_family,
    motion, primary_button, radius_tile, success_color,
};
use xrz_model::geo::{GeoFile, GeoSource};
use xrz_model::{KernelToken, validate_geo_asset_dir};

use super::shared::{
    DraftPicker, PickRequest, PickResult, SaveError, save_bar, setting_group, setting_row,
};

#[cfg(not(target_arch = "wasm32"))]
mod inspection;
#[cfg(not(target_arch = "wasm32"))]
mod maintenance;

#[derive(Clone, Copy)]
pub(super) struct KernelDraft {
    geo_text: Signal<String>,
    geo_error: Signal<Option<String>>,
    geo_picker: DraftPicker,
    conflict: Signal<bool>,
    custom_url: Signal<String>,
    url_error: Signal<Option<String>>,
    custom_selected: Signal<bool>,
}

impl KernelDraft {
    pub(super) fn url_error(&self) -> Option<String> {
        if self.custom_selected.get() {
            self.url_error.get()
        } else {
            None
        }
    }

    pub(super) fn geo_dir_changed(&self, saved: &Option<PathBuf>) -> bool {
        self.geo_text
            .with(|text| geo_dir_draft_changed(text, saved))
    }

    pub(super) fn geo_source_changed(&self, settings: &xrz_model::Settings) -> bool {
        geo_source_draft_changed(
            self.custom_selected.get(),
            &self.custom_url.get(),
            &settings.geo_source,
        )
    }

    pub(super) fn new() -> Self {
        let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
        let saved = untracked(|| data.settings());
        let draft = Self::from_settings(&saved);
        let synced_dir = stored(saved.geo_asset_dir);
        let applying =
            super::shared::config_applying(use_context::<SwitchFlow>().expect("SwitchFlow"));
        effect(move || {
            if applying() {
                return;
            }
            let next = data.geo_asset_dir();
            let previous = synced_dir.get();
            if previous != next {
                draft.sync_geo(&previous, &next);
                synced_dir.replace(next);
            }
        });
        draft
    }

    fn from_settings(saved: &xrz_model::Settings) -> Self {
        let custom_url = match saved.geo_source.clone() {
            GeoSource::Custom { url } => url,
            _ => String::new(),
        };
        let custom_selected = matches!(&saved.geo_source, GeoSource::Custom { .. });
        let initial_url_error = if custom_selected {
            custom_url_status(&saved.geo_source, &custom_url)
        } else {
            None
        };
        let geo_text = signal(
            saved
                .geo_asset_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        );
        Self {
            geo_text,
            conflict: signal(false),
            geo_picker: DraftPicker::new(),
            geo_error: signal(None),
            custom_url: signal(custom_url),
            url_error: signal(initial_url_error),
            custom_selected: signal(custom_selected),
        }
    }

    fn sync_geo(self, previous: &Option<PathBuf>, next: &Option<PathBuf>) {
        self.geo_picker.invalidate();
        let current = self.geo_text.get_untracked();
        if let Some(value) = next_geo_text(&current, previous, next) {
            self.geo_text.set(value);
            self.conflict.set(false);
        } else {
            self.conflict.set(
                next.as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
                    != current.trim(),
            );
        }
    }

    fn edit_geo(self, text: String) {
        self.geo_picker.invalidate();
        self.geo_text.set(text);
        self.geo_error.set(None);
    }

    fn discard_geo(self, saved: Option<PathBuf>) {
        self.edit_geo(saved.map(|p| p.display().to_string()).unwrap_or_default());
        self.conflict.set(false);
    }

    fn finish_geo(self, request: PickRequest, picked: PickResult, toasts: &Toasts) {
        match request.finish(picked) {
            Ok(Some(path)) => self.edit_geo(path.display().to_string()),
            Ok(None) => {}
            Err(error) => toasts.failure("打开目录选择器失败", error),
        }
    }
}

pub fn kernel_section(draft: KernelDraft) -> impl IntoElement {
    super::shared::section_scroll(vec![
        version(None).into_element(),
        #[cfg(not(target_arch = "wasm32"))]
        inspect().into_element(),
        assets(draft).into_element(),
    ])
    .child(geo_save(draft))
}

pub(super) fn geo_save(draft: KernelDraft) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let KernelDraft {
        conflict,
        geo_text,
        geo_error,
        ..
    } = draft;
    let label = super::shared::save_label(
        move || parse_geo(&geo_text.get()).is_ok(),
        session.clone(),
        flow.clone(),
    );
    let save = {
        let (data, session, flow, toasts) =
            (data.clone(), session.clone(), flow.clone(), toasts.clone());
        move |receipt| {
            super::shared::save_parsed(
                &data,
                &session,
                &flow,
                &toasts,
                (geo_error, receipt),
                move || parse_geo(&geo_text.get()),
                |values, geo_asset_dir| {
                    values.geo_asset_dir = geo_asset_dir;
                    "资产目录"
                },
            );
        }
    };

    save_bar(
        move || !conflict.get(),
        label,
        save,
        SaveError::AboveActions(geo_error),
        move || draft.geo_dir_changed(&data.geo_asset_dir()),
        ("资产目录", move |data: &DataStore| {
            draft.discard_geo(data.geo_asset_dir());
        }),
    )
}

pub(super) fn version_info() -> AnyElement {
    let session = use_context::<KernelSession>().expect("KernelSession");
    #[cfg(not(target_arch = "wasm32"))]
    {
        maintenance::version_info(&session).into_element()
    }
    #[cfg(target_arch = "wasm32")]
    {
        installed_version_line(session).into_element()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) use maintenance::update_actions;

pub(super) fn version(children: Option<Children>) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let toasts = use_context::<Toasts>().expect("Toasts");
    let token_open = signal(false);
    let credentials = signal(false);
    let token_draft = signal(String::new());
    super::shared::setting_group_with_header(
        "内核版本",
        Some(crate::ui::disclosure_button("内核更新凭据", credentials).into_element()),
        vec![
            children.map(IntoElement::into_element).unwrap_or_else(|| {
                let card = view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .test_id("about-update-card")
                    .child(version_info());
                #[cfg(not(target_arch = "wasm32"))]
                let card = card.child(update_actions());
                card.into_element()
            }),
            when(credentials, {
                let data = data.clone();
                move || {
                    setting_row(
                        "GitHub token",
                        token_entry(data.clone(), token_open, token_draft),
                        "仅保存在本机 · GitHub 限额时使用",
                    )
                }
            })
            .into_element(),
            token_dialog(token_open, token_draft, data.clone(), toasts.clone()).into_element(),
        ],
    )
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn inspect() -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession");
    let data = use_context::<DataStore>().expect("DataStore");
    inspection::section(&session, data).into_element()
}

pub(super) fn assets(draft: KernelDraft) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let toasts = use_context::<Toasts>().expect("Toasts");
    let nav = use_context::<crate::nav::Nav>().expect("Nav");
    draft.geo_picker.watch(nav, || {});
    let conflict = draft.conflict;
    let locations = signal(untracked(|| {
        data.geo_asset_dir().as_ref() != Some(&data.dir().join("geo"))
            || draft.geo_dir_changed(&data.geo_asset_dir())
            || draft.geo_source_changed(&data.settings())
    }));
    let path_toasts = toasts.clone();
    setting_group(
        "规则库",
        "",
        vec![
            geo_update_controls(data.clone(), toasts.clone(), draft, locations).into_element(),
            when(locations, move || {
                setting_row(
                    "资产目录",
                    geo_controls(draft, path_toasts.clone()),
                    "未设置时，首次下载自动配置",
                )
            })
            .into_element(),
            when(
                move || conflict.get(),
                move || {
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            text("目录已在后台更新 · 放弃更改可载入新目录")
                                .ui_hint()
                                .flex_1()
                                .min_w(px(180.0))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(default_button(
                            "使用当前输入",
                            || true,
                            move || {
                                draft.geo_picker.invalidate();
                                conflict.set(false)
                            },
                        ))
                },
            )
            .into_element(),
            when(locations, {
                let data = data.clone();
                let toasts = toasts.clone();
                move || restore_site(data.clone(), toasts.clone(), draft)
            })
            .into_element(),
        ],
    )
}

#[cfg(target_arch = "wasm32")]
fn installed_version_line(_session: KernelSession) -> impl IntoElement {
    text("XUN")
        .test_id("settings-kernel-version")
        .text_sm()
        .font_family(mono_family)
        .text_color(move || theme().muted_foreground)
}

fn geo_controls(draft: KernelDraft, toasts: Toasts) -> impl IntoElement {
    let value = draft.geo_text;
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            crate::ui::tech_input(value, "geo 资产目录", move |text: &str| {
                draft.edit_geo(text.to_owned());
            })
            .test_id("geo-dir")
            .placeholder("未设置（内核默认定位）")
            .flex_1()
            .min_w(px(160.0)),
        )
        .child(default_button(
            "选择…",
            || true,
            pick_geo_dir(draft, toasts),
        ))
        .child(default_button(
            "清除",
            move || !value.get().is_empty(),
            move || draft.edit_geo(String::new()),
        ))
}

fn geo_update_controls(
    data: DataStore,
    toasts: Toasts,
    download_draft: KernelDraft,
    locations: Signal<bool>,
) -> impl IntoElement {
    let KernelDraft {
        custom_url: custom_draft,
        url_error,
        custom_selected,
        ..
    } = download_draft;
    let geo =
        use_context::<crate::geo_manager::GeoManager>().expect("GeoManager context 由 App 提供");
    let revision = geo.revision();
    let files = crate::geo_manager::GeoManager::index(data.clone(), revision);
    let details = {
        let data = data.clone();
        let dir = computed(move || data.geo_asset_dir());
        computed(move || {
            revision.get();
            geo_details(dir.get().as_deref())
        })
    };
    let update =
        super::shared::request_geo_download(&geo, &data, &toasts, download_draft, GeoRequest::Both);
    let busy = {
        let geo = geo.clone();
        computed(move || geo.downloading())
    };
    let rows = GEO_FILES.map(|file| {
        let request = super::shared::request_geo_download(
            &geo,
            &data,
            &toasts,
            download_draft,
            GeoRequest::One(file),
        );
        geo_file_row(file, files, details, busy, request)
    });
    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(geo_name("更新来源"))
                .child(view().max_w(relative(1.0)).child(source_choices(
                    data.clone(),
                    custom_draft,
                    url_error,
                    custom_selected,
                    toasts.clone(),
                )))
                .child(
                    super::shared::geo_batch_button(&geo, update)
                        .test_id("geo-all")
                        .ml(auto())
                        .w(geo_action_width)
                        .h(auto())
                        .min_h(px(36.0)),
                ),
        )
        .child(when(move || custom_selected.get(), {
            let data = data.clone();
            let toasts = toasts.clone();
            move || {
                let input_data = data.clone();
                let save_data = data.clone();
                let save_toasts = toasts.clone();
                let save_enabled_data = data.clone();
                let save = move || {
                    let draft = custom_draft.get();
                    if custom_url_error(&draft).is_some()
                        || !custom_draft_changed(&save_data.settings().geo_source, &draft)
                    {
                        return;
                    }
                    match save_data.set_geo_source(GeoSource::Custom {
                        url: draft.trim().to_owned(),
                    }) {
                        Ok(()) => url_error.set(None),
                        Err(error) => {
                            url_error.set(Some("链接保存失败，未保存".to_owned()));
                            save_toasts.failure("保存 geo 来源失败", error);
                        }
                    }
                };
                let save_enabled = move || {
                    let draft = custom_draft.get();
                    custom_url_error(&draft).is_none()
                        && custom_draft_changed(&save_enabled_data.settings().geo_source, &draft)
                };
                view()
                    .flex_col()
                    .gap_1()
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                crate::ui::tech_input(custom_draft, "geo 下载源 URL", {
                                    move |text: &str| {
                                        custom_selected.set(true);
                                        custom_draft.set(text.to_owned());
                                        url_error.set(custom_url_status(
                                            &input_data.settings().geo_source,
                                            text,
                                        ));
                                    }
                                })
                                .test_id("geo-source-url")
                                .placeholder("https://…/geo/（目录式前缀）")
                                .flex_1()
                                .min_w(px(160.0)),
                            )
                            .child(
                                compact_button("保存来源", save_enabled, save)
                                    .w(geo_action_width)
                                    .h(auto())
                                    .min_h(px(36.0)),
                            ),
                    )
                    .child(
                        view()
                            .min_h(|| px((16.0 * font_scale()).max(18.0)))
                            .child(when(
                                move || url_error.get().is_some(),
                                move || {
                                    text(move || url_error.get().unwrap_or_default())
                                        .text_xs()
                                        .text_color(destructive_color())
                                        .test_id("geo-source-url-error")
                                },
                            )),
                    )
                    .into_element()
            }
        }))
        .child(crate::ui::hairline())
        .child(view().test_id("geo-files").gap_2().children(rows))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(crate::ui::disclosure_button("存储位置与恢复", locations))
                .child(geo_status(data, download_draft)),
        )
}

const GEO_FILES: [GeoFile; 2] = [GeoFile::GeoSite, GeoFile::GeoIp];

fn geo_action_width() -> Points {
    px(24.0 + 56.0 * font_scale().max(1.0))
}

fn geo_name(label: &'static str) -> impl IntoElement {
    text(label)
        .ui_label()
        .w(|| px(72.0 * font_scale().max(1.0)))
        .text_color(|| theme().foreground)
}

fn geo_progress(label: &str, received: u64, total: Option<u64>) -> String {
    let amount = crate::ui::download_bytes(received);
    match total.filter(|size| *size > 0) {
        Some(size) => format!(
            "下载中 · {label} · {amount} / {}",
            crate::ui::download_bytes(size)
        ),
        None => format!("下载中 · {label} · {amount}"),
    }
}

fn geo_status(data: DataStore, draft: KernelDraft) -> impl IntoElement {
    let geo =
        use_context::<crate::geo_manager::GeoManager>().expect("GeoManager context 由 App 提供");
    dynamic(move || {
        let col = view().max_w(relative(1.0)).min_w_0();
        match geo.phase() {
            _ if draft.geo_dir_changed(&data.geo_asset_dir()) => {
                col.child(meta_text("请先保存目录"))
            }
            _ if draft.url_error().is_some() && !geo.downloading() => col.hidden(),
            crate::geo_manager::GeoPhase::Idle => col.hidden(),
            crate::geo_manager::GeoPhase::Current(message) => col.child(meta_text(message)),
            crate::geo_manager::GeoPhase::Downloading {
                label,
                received,
                total,
            } => col.child(
                text(if received == 0 && total.is_none() {
                    format!("正在核对 · {label}")
                } else {
                    geo_progress(label, received, total)
                })
                .text_xs()
                .font_family(mono_family)
                .test_id("geo-progress")
                .text_color(move || theme().muted_foreground),
            ),
            crate::geo_manager::GeoPhase::Done { saved_at: Some(_) } => col.child(
                text("已更新 · 下次连接生效")
                    .text_xs()
                    .text_color(success_color()),
            ),
            crate::geo_manager::GeoPhase::Done { saved_at: None } => col.child(
                text("已更新 · 下次连接生效，来源和时间未保存")
                    .text_xs()
                    .test_id("geo-meta-warning")
                    .text_color(crate::ui::warning_color),
            ),
            crate::geo_manager::GeoPhase::Partial {
                promoted,
                label,
                message,
            } => col.child(
                text(format!("{promoted} 已更新，{label} 未换（{message}）"))
                    .text_xs()
                    .test_id("geo-error")
                    .text_color(destructive_color()),
            ),
            crate::geo_manager::GeoPhase::Failed { label, message } => col.child(
                text(format!("{label} 下载失败：{message}"))
                    .text_xs()
                    .test_id("geo-error")
                    .text_color(destructive_color()),
            ),
        }
    })
}

fn source_choices(
    data: DataStore,
    custom_draft: Signal<String>,
    url_error: Signal<Option<String>>,
    custom_selected: Signal<bool>,
    toasts: Toasts,
) -> impl IntoElement {
    static CHOICES: [GeoSource; 3] = [
        GeoSource::Loyalsoldier,
        GeoSource::MetaCubeX,
        GeoSource::Custom { url: String::new() },
    ];
    let saved = data.clone();
    crate::ui::segmented_choice(
        "geo 来源",
        CHOICES
            .each_ref()
            .map(|choice| (choice, choice.label(), choice.label())),
        move || {
            if custom_selected.get() {
                &CHOICES[2]
            } else {
                match saved.settings().geo_source {
                    GeoSource::Loyalsoldier => &CHOICES[0],
                    GeoSource::MetaCubeX => &CHOICES[1],
                    GeoSource::Custom { .. } => &CHOICES[2],
                }
            }
        },
        || true,
        move |choice| {
            if matches!(choice, GeoSource::Custom { .. }) {
                custom_selected.set(true);
                let draft = custom_draft.get();
                if custom_url_error(&draft).is_some() {
                    toasts.info("先填写完整的自定义 geo 链接，再保存");
                }
                url_error.set(custom_url_status(&data.settings().geo_source, &draft));
                return;
            }
            if let Err(error) = data.set_geo_source(choice.clone()) {
                toasts.failure("保存 geo 来源失败", error);
                return;
            }
            custom_selected.set(false);
            url_error.set(None);
        },
    )
}

#[derive(Default, Clone, PartialEq)]
struct GeoDetails {
    starter: bool,
    #[cfg(not(target_arch = "wasm32"))]
    history: std::collections::BTreeMap<String, crate::geo_manager::GeoMeta>,
}

fn geo_details(dir: Option<&Path>) -> GeoDetails {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(dir) = dir.filter(|dir| !dir.as_os_str().is_empty()) {
        return GeoDetails {
            starter: crate::data::is_starter(&dir.join(GeoFile::GeoSite.file_name())),
            history: crate::geo_manager::read_history(dir),
        };
    }
    #[cfg(target_arch = "wasm32")]
    let _ = dir;
    GeoDetails::default()
}

fn geo_file_row(
    file: GeoFile,
    files: Memo<std::rc::Rc<xrz_model::GeoAssets>>,
    details: Memo<GeoDetails>,
    busy: Memo<bool>,
    request: impl Fn() + 'static,
) -> impl IntoElement {
    let (id, name, target) = match file {
        GeoFile::GeoSite => ("geosite", "域名库", "域名库"),
        GeoFile::GeoIp => ("geoip", "IP 库", " IP 库"),
    };
    let action = move || {
        if files.with(|assets| assets.missing(file)) {
            "下载"
        } else {
            "更新"
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    let tick = use_context::<crate::probes::RelativeTimeTick>().expect("RelativeTimeTick");
    view()
        .test_id(&format!("geo-row-{id}"))
        .flex_row()
        .items_center()
        .gap_2()
        .child(geo_name(name))
        .child(
            view()
                .test_id(&format!("geo-state-{id}"))
                .flex_1()
                .min_w_0()
                .child(dynamic(move || {
                    let assets = files.get();
                    let details = details.get();
                    let starter = file == GeoFile::GeoSite && details.starter;
                    let (status, color) = if assets.readable(file) {
                        if starter {
                            ("内置基础库 · 16 类，覆盖有限", theme().muted_foreground)
                        } else {
                            ("已就绪", success_color())
                        }
                    } else if !assets.missing(file) {
                        (assets.status(file), crate::ui::warning_color())
                    } else if file == GeoFile::GeoIp {
                        ("未安装 · 可选", theme().muted_foreground)
                    } else {
                        ("缺失", crate::ui::warning_color())
                    };
                    let state = view()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(text(status).ui_hint().text_color(color));
                    #[cfg(not(target_arch = "wasm32"))]
                    if assets.readable(file)
                        && !starter
                        && let Some(meta) = details.history.get(file.file_name())
                    {
                        let _beat = tick.nonce();
                        let updated = match meta.updated_at.elapsed() {
                            Ok(age) => format!("{}更新", crate::clock::relative_time(age)),
                            Err(_) => "更新时间未知".to_owned(),
                        };
                        return state.child(meta_text(format!("{updated} · {}", meta.source)));
                    }
                    state
                })),
        )
        .child(
            compact_button(action, move || !busy.get(), request)
                .accessibility_label(move || {
                    Some(SharedString::from(format!("{}{target}", action())))
                })
                .test_id(&format!("geo-action-{id}"))
                .w(geo_action_width)
                .h(auto())
                .min_h(px(36.0)),
        )
}

fn restore_site(data: DataStore, toasts: Toasts, draft: KernelDraft) -> impl IntoElement {
    let geo = use_context::<crate::geo_manager::GeoManager>().expect("GeoManager");
    let request =
        super::shared::request_geo_download(&geo, &data, &toasts, draft, GeoRequest::Bundled);
    let confirm = signal(false);
    let default_dir = data.dir().join("geo");
    let existing = default_dir.join("geosite.dat");
    let managed = move || data.geo_asset_dir().is_none_or(|dir| dir == default_dir);
    let idle = geo.clone();
    let show = managed.clone();
    view()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(default_button(
            "使用内置域名库",
            move || show() && !idle.downloading() && !confirm.get(),
            move || confirm.set(true),
        ))
        .child(when(
            {
                let managed = managed.clone();
                move || !managed()
            },
            || crate::ui::meta_text("清除自定义目录并保存后可使用内置库"),
        ))
        .child(when(confirm, {
            let request = std::rc::Rc::new(request);
            move || {
                let request = request.clone();
                let managed = managed.clone();
                let idle = geo.clone();
                view()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(crate::ui::meta_text(if existing.exists() {
                        "将替换当前域名库，保留 IP 库"
                    } else {
                        "离线安装基础域名库"
                    }))
                    .child(default_button("取消", || true, move || confirm.set(false)))
                    .child(default_button(
                        "确认使用",
                        move || managed() && !idle.downloading(),
                        move || {
                            confirm.set(false);
                            request();
                        },
                    ))
            }
        }))
}

fn pick_geo_dir(draft: KernelDraft, toasts: Toasts) -> impl Fn() + 'static {
    move || {
        let toasts = toasts.clone();
        let request = draft.geo_picker.begin();
        spawn(async move {
            let picked = file_dialog()
                .title("选择 geo 资产目录")
                .button_label("选择")
                .open_folder()
                .await;
            draft.finish_geo(request, picked, &toasts);
        });
    }
}

fn next_geo_text(
    current: &str,
    previous: &Option<PathBuf>,
    saved: &Option<PathBuf>,
) -> Option<String> {
    let expected = previous
        .as_ref()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    (current == expected).then(|| {
        saved
            .as_ref()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default()
    })
}

fn parse_geo(text: &str) -> Result<Option<PathBuf>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(text);
    validate_geo_asset_dir(&path)?;
    Ok(Some(path))
}

fn custom_url_error(url: &str) -> Option<String> {
    GeoSource::validate_custom_url(url)
        .err()
        .map(|message| format!("{message}，未保存"))
}

fn custom_draft_changed(saved: &GeoSource, draft: &str) -> bool {
    match saved {
        GeoSource::Custom { url } => url.trim() != draft.trim(),
        _ => true,
    }
}

fn geo_dir_draft_changed(text: &str, saved: &Option<PathBuf>) -> bool {
    let trimmed = text.trim();
    match saved {
        Some(saved) => trimmed.is_empty() || Path::new(trimmed) != saved.as_path(),
        None => !trimmed.is_empty(),
    }
}

fn geo_source_draft_changed(selected: bool, url: &str, saved: &GeoSource) -> bool {
    if selected {
        custom_draft_changed(saved, url)
    } else {
        matches!(saved, GeoSource::Custom { .. })
    }
}

fn custom_url_status(saved: &GeoSource, draft: &str) -> Option<String> {
    custom_url_error(draft)
        .or_else(|| custom_draft_changed(saved, draft).then(|| "链接已修改，未保存".to_owned()))
}

fn token_entry(data: DataStore, open: Signal<bool>, draft: Signal<String>) -> impl IntoElement {
    crate::ui::button_shell()
        .accessibility_label("GitHub token")
        .on_press(move |_: &nsh_ui::PressEvent| {
            draft.set(String::new());
            open.set(true);
        })
        .px_2()
        .min_h(px(crate::ui::COMPACT_CONTROL_HEIGHT))
        .items_center()
        .justify_center()
        .rounded(move || px(radius_tile()))
        .hover(|s| s.bg(move || theme().accent))
        .transition_colors()
        .duration(motion::feedback)
        .child(dynamic(move || {
            let saved = data.settings().kernel_token;
            let label = match &saved {
                Some(_) => "修改 token…".to_owned(),
                None => "设置 token…".to_owned(),
            };
            text(label)
                .text_sm()
                .text_color(move || theme().muted_foreground)
                .into_element()
        }))
}

fn token_dialog(
    open: Signal<bool>,
    draft: Signal<String>,
    data: DataStore,
    toasts: Toasts,
) -> impl IntoElement {
    super::shared::form_dialog(
        open,
        || "GitHub 只读 token",
        500.0,
        move || token_dialog_body(open, draft, data.clone(), toasts.clone()),
    )
}

fn token_dialog_body(
    open: Signal<bool>,
    draft: Signal<String>,
    data: DataStore,
    toasts: Toasts,
) -> (AnyElement, View) {
    let saved = data.settings().kernel_token;
    let hint = saved
        .as_ref()
        .map(|token| format!("已保存（…{}）", tail4(token.as_str())));
    let has_saved = saved.is_some();
    let save: std::rc::Rc<dyn Fn()> = std::rc::Rc::new({
        let (data, toasts) = (data.clone(), toasts.clone());
        let owner = nsh_core::element::reactive::Owner::current();
        move || {
            if !owner.is_live() {
                return;
            }
            let token = KernelToken::new(draft.get().trim());
            if token.is_empty() {
                return;
            }
            match data.set_kernel_token(Some(token)) {
                Ok(()) => {
                    toasts.success("token 已保存");
                    if !owner.is_live() {
                        return;
                    }
                    draft.set(String::new());
                    open.set(false);
                }
                Err(message) => toasts.failure("token 保存失败", message),
            }
        }
    });
    let clear: std::rc::Rc<dyn Fn()> = std::rc::Rc::new({
        let (data, toasts) = (data.clone(), toasts.clone());
        let owner = nsh_core::element::reactive::Owner::current();
        move || {
            if !owner.is_live() {
                return;
            }
            match data.set_kernel_token(None) {
                Ok(()) => {
                    toasts.success("token 已清除");
                    if !owner.is_live() {
                        return;
                    }
                    open.set(false);
                }
                Err(message) => toasts.failure("token 清除失败", message),
            }
        }
    });
    let submit = save.clone();
    let description = "可选 · 仅用于 GitHub 内核更新，保存在本机，不写入日志。";
    let body = view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(description)
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            crate::ui::tech_input(draft, "GitHub token", move |text: &str| {
                draft.set(text.to_owned())
            })
            .test_id("kernel-token")
            .on_submit(move |_: &String| submit())
            .placeholder("ghp_…")
            .w_full(),
        );
    let body = match hint {
        Some(hint) => body.child(meta_text(hint)),
        None => body,
    };
    let actions = crate::ui::dialog_actions()
        .child(
            view()
                .mr(auto())
                .child(default_button("清除 token", move || has_saved, {
                    let clear = clear.clone();
                    move || clear()
                })),
        )
        .child(default_button("取消", || true, move || open.set(false)))
        .child(primary_button(
            "保存 token",
            move || !draft.get().trim().is_empty(),
            move || save(),
        ));
    (body.into_element(), actions)
}

fn tail4(token: &str) -> &str {
    token.get(token.len().saturating_sub(4)..).unwrap_or("")
}

#[cfg(test)]
mod geo_url_tests {

    use super::custom_url_error;
    use super::geo_dir_draft_changed;
    use super::geo_source_draft_changed;
    use super::next_geo_text;
    use super::{KernelDraft, PickResult, Toasts};
    use crate::nav::{Nav, SettingsSection};
    use nsh_core::element::{create_root, reactive::Runtime};
    use xrz_model::geo::GeoSource;

    fn picked(path: &str) -> PickResult {
        Ok(Some(path.into()))
    }

    #[test]
    fn geo_picker_updates_only_latest_input_and_respects_clear_and_cancel() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let saved = xrz_model::Settings::default();
        let draft = KernelDraft::from_settings(&saved);
        let toasts = Toasts::new();
        draft.geo_error.set(Some("原错误".into()));
        let first = draft.geo_picker.begin();
        let latest = draft.geo_picker.begin();
        draft.finish_geo(first, Err("旧错误".into()), &toasts);
        draft.finish_geo(latest, picked("selected"), &toasts);
        assert_eq!(draft.geo_text.get(), "selected");
        assert_eq!(draft.geo_error.get(), None);
        assert!(draft.geo_dir_changed(&saved.geo_asset_dir));
        let previous = draft.geo_picker.begin();
        let cancelled = draft.geo_picker.begin();
        draft.finish_geo(cancelled, Ok(None), &toasts);
        draft.finish_geo(previous, picked("old"), &toasts);
        assert_eq!(draft.geo_text.get(), "selected");
        let edited = draft.geo_picker.begin();
        draft.edit_geo(String::new());
        draft.edit_geo("selected".into());
        draft.finish_geo(edited, picked("old"), &toasts);
        assert_eq!(draft.geo_text.get(), "selected");
        assert!(!toasts.has_records());
    }

    #[test]
    fn geo_picker_expires_on_backfill_conflict_and_discard() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let draft = KernelDraft::from_settings(&xrz_model::Settings::default());
        let toasts = Toasts::new();
        let backfill = Some("backfill".into());
        let next = Some("new".into());
        let pending = draft.geo_picker.begin();
        draft.sync_geo(&None, &backfill);
        draft.finish_geo(pending, picked("old"), &toasts);
        assert_eq!(draft.geo_text.get(), "backfill");
        assert!(!draft.conflict.get());
        draft.edit_geo("manual".into());
        let pending = draft.geo_picker.begin();
        draft.sync_geo(&backfill, &next);
        draft.finish_geo(pending, picked("old"), &toasts);
        assert_eq!(draft.geo_text.get(), "manual");
        assert!(draft.conflict.get());
        let pending = draft.geo_picker.begin();
        draft.discard_geo(next);
        draft.finish_geo(pending, picked("old"), &toasts);
        assert_eq!(draft.geo_text.get(), "new");
        assert!(!draft.conflict.get());
    }

    #[test]
    fn geo_picker_expires_across_window_and_section_lifetimes() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let draft = KernelDraft::from_settings(&xrz_model::Settings::default());
        let toasts = Toasts::new();
        let nav = Nav::new();
        nav.open_settings();
        nav.visit_settings_section(SettingsSection::Kernel);
        let (section, ()) = create_root(|| draft.geo_picker.watch(nav, || {}));
        draft.edit_geo("manual".into());
        let pending = draft.geo_picker.begin();
        nav.close_settings();
        nav.open_settings();
        draft.finish_geo(pending, picked("old"), &toasts);
        let pending = draft.geo_picker.begin();
        nav.visit_settings_section(SettingsSection::General);
        nav.visit_settings_section(SettingsSection::Kernel);
        draft.finish_geo(pending, Err("已切换".into()), &toasts);
        let pending = draft.geo_picker.begin();
        section.dispose();
        draft.finish_geo(pending, Err("已卸载".into()), &toasts);
        assert_eq!(draft.geo_text.get(), "manual");
        assert!(!toasts.has_records());
    }

    #[test]
    fn progress_preserves_small_downloads_and_omits_unknown_totals() {
        assert_eq!(
            super::geo_progress("geoip.dat", 256 * 1024, Some(800 * 1024)),
            "下载中 · geoip.dat · 256 KB / 800 KB"
        );
        for total in [None, Some(0)] {
            assert_eq!(
                super::geo_progress("geoip.dat", 12, total),
                "下载中 · geoip.dat · 12 B"
            );
        }
    }
    use std::path::PathBuf;

    #[test]
    fn backfilled_dir_replaces_only_an_untouched_draft() {
        let backfilled = Some(PathBuf::from("/data/geo"));
        assert_eq!(
            next_geo_text("", &None, &backfilled),
            Some("/data/geo".to_owned()),
            "下载回填目录后，未编辑过的空草案应跟随"
        );
        assert_eq!(
            next_geo_text("/custom", &None, &backfilled),
            None,
            "用户已编辑的草案不能被回填覆盖"
        );
        assert_eq!(
            next_geo_text(
                "/old",
                &Some(PathBuf::from("/old")),
                &Some(PathBuf::from("/new"))
            ),
            Some("/new".to_owned())
        );
    }

    #[test]
    fn geo_dir_draft_detects_edits_clears_and_invalid_input() {
        let saved = Some(PathBuf::from("/data/geo"));
        assert!(!geo_dir_draft_changed("/data/geo", &saved));
        assert!(!geo_dir_draft_changed(" /data/geo ", &saved));
        assert!(!geo_dir_draft_changed("", &None));
        assert!(geo_dir_draft_changed("", &saved));
        assert!(geo_dir_draft_changed("/data/other", &saved));
        assert!(geo_dir_draft_changed("/missing/geo", &None));
        let deleted = Some(PathBuf::from("/definitely/not/mounted/geo"));
        assert!(
            !geo_dir_draft_changed("/definitely/not/mounted/geo", &deleted),
            "已保存路径暂时不存在且未编辑时不得标记为未保存"
        );
        assert!(
            !geo_dir_draft_changed(" /definitely/not/mounted/geo ", &deleted),
            "仅去除首尾空白后比较，不触发文件系统校验"
        );
        assert!(geo_dir_draft_changed(
            "/definitely/not/mounted/other",
            &deleted
        ));
    }

    #[test]
    fn geo_source_draft_tracks_custom_selection_and_trimmed_url_only() {
        let custom = GeoSource::Custom {
            url: "https://example.com/geo/".to_owned(),
        };
        let builtin = GeoSource::Loyalsoldier;
        assert!(!geo_source_draft_changed(
            true,
            " https://example.com/geo/ ",
            &custom
        ));
        assert!(geo_source_draft_changed(
            true,
            "https://other.example.com/geo/",
            &custom
        ));
        assert!(geo_source_draft_changed(true, "", &builtin));
        assert!(!geo_source_draft_changed(false, "", &builtin));
        assert!(geo_source_draft_changed(false, "", &custom));
    }

    #[test]
    fn accepts_https_prefix_with_non_empty_rest() {
        for url in [
            "https://example.com/geo/",
            "https://example.com",
            "HTTPS://Example.com/geo/",
            "  https://example.com/geo/  ",
            "https://127.0.0.1:9000/geo/",
            "https://[::1]:8080/geo/",
        ] {
            assert_eq!(custom_url_error(url), None, "{url}");
        }
    }

    #[test]
    fn rejects_http_missing_prefix_or_invalid_rest_with_inline_reason() {
        for url in [
            "",
            "   ",
            "example.com/geo/",
            "ftp://example.com",
            "https://",
            "https:///geo/",
            "https://:8080",
            "https://example.com /geo/",
        ] {
            assert!(
                custom_url_error(url).is_some_and(|error| error.ends_with("，未保存")),
                "{url}"
            );
        }
        assert_eq!(
            custom_url_error(""),
            Some("链接尚不完整，未保存".to_owned())
        );
        for url in ["http://example.com/geo/", "HTTP://127.0.0.1:9000/geo/"] {
            let error = custom_url_error(url).expect("HTTP 需被拒绝");
            assert!(error.contains("HTTPS"), "{error}");
            assert!(error.ends_with("，未保存"), "{error}");
        }
    }

    #[test]
    fn multibyte_after_partial_prefix_does_not_panic() {
        assert!(custom_url_error("https:/香").is_some());
        assert!(custom_url_error("ht 香").is_some());
    }
}
