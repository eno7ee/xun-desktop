use super::navigator;
use crate::data::DataStore;
use crate::geo_manager::GeoRequest;
use crate::nav::{Nav, SettingsSection};
use crate::ui::{IconName, Toasts, Typography, compact_button, icon, radius_tile, warning_color};
use nsh_base::theme;
use nsh_core::prelude::*;
use std::rc::Rc;
use xrz_model::routing::PresetState;
use xrz_model::{GeoAssets, GeoFile, RULE_PRESETS, RulePreset};

fn domain_only(assets: &GeoAssets) -> bool {
    assets.readable(GeoFile::GeoSite) && !assets.readable(GeoFile::GeoIp)
}

pub(super) fn preset_header(
    open: Signal<bool>,
    assets: Memo<Rc<GeoAssets>>,
    toasts: Toasts,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(
            crate::ui::disclosure_button("从预设添加", open)
                .px_0()
                .min_h(px(crate::ui::COMPACT_CONTROL_HEIGHT)),
        )
        .child(when(
            move || open.get() && domain_only(&assets.get()),
            move || {
                let geo = use_context::<crate::geo_manager::GeoManager>().expect("GeoManager");
                let data = use_context::<DataStore>().expect("DataStore");
                let draft = use_context::<super::super::SettingsDrafts>()
                    .expect("SettingsDrafts")
                    .kernel;
                let download = super::super::shared::request_geo_download(
                    &geo,
                    &data,
                    &toasts,
                    draft,
                    GeoRequest::One(GeoFile::GeoIp),
                );
                let cancel = geo.clone();
                let status = geo.clone();
                let pending = computed(move || status.cancelling());
                let busy = computed(move || geo.downloading());
                let hint = "按国内 IP 直连需要 IP 库";
                view()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(when(
                        move || !assets.get().missing(GeoFile::GeoIp),
                        || text("IP 库读取失败").ui_hint().text_color(warning_color),
                    ))
                    .child(
                        crate::ui::quiet_button(
                            move || {
                                if pending.get() {
                                    "正在取消"
                                } else if busy.get() {
                                    "取消下载"
                                } else {
                                    "下载 IP 库"
                                }
                            },
                            move || {
                                if cancel.downloading() {
                                    cancel.cancel()
                                } else {
                                    download()
                                }
                            },
                        )
                        .disabled(pending)
                        .test_id("preset-ip")
                        .min_h(px(crate::ui::COMPACT_CONTROL_HEIGHT))
                        .flex_row_reverse()
                        .gap_1()
                        .accessibility_description(hint)
                        .tooltip(crate::ui::action_tooltip(hint))
                        .child(when(
                            move || !busy.get(),
                            || {
                                crate::ui::icon_dynamic(IconName::ArrowDown, 14.0, || {
                                    theme().muted_foreground
                                })
                            },
                        )),
                    )
            },
        ))
}

fn preset_width() -> Points {
    px(144.0 * font_scale().max(1.0))
}

fn preset_grid(items: Vec<AnyElement>) -> impl IntoElement {
    let mut items = items.into_iter();
    let pairs = std::iter::from_fn(move || {
        let first = items.next()?;
        Some(
            view()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .flex_grow(1.0)
                .basis(|| px(2.0 * preset_width().0 + 8.0))
                .min_w_0()
                .child(first)
                .children(items.next()),
        )
    });
    view().flex_row().flex_wrap().gap_2().children(pairs)
}

pub(super) fn preset_block(
    browser: navigator::Browser,
    geo: Memo<Rc<GeoAssets>>,
    toasts: Toasts,
    nav: Nav,
) -> impl IntoElement {
    let geo_manager =
        use_context::<crate::geo_manager::GeoManager>().expect("GeoManager context 由 App 提供");
    let data_for_geo = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let kernel_draft = use_context::<super::super::SettingsDrafts>()
        .expect("SettingsDrafts")
        .kernel;
    let expanded = signal(false);
    let specialized = signal(false);
    let states = computed(move || browser.rules.with(xrz_model::RoutingPrefs::preset_states));
    dynamic(move || {
        let assets = geo.get();
        let mut missing: Vec<(String, Vec<String>)> = Vec::new();
        let mut buttons = Vec::new();
        let mut proxy = Vec::new();
        for preset in RULE_PRESETS {
            let preset = if domain_only(&assets) && preset.id == "cn-direct" {
                &xrz_model::routing::CN_DOMAINS
            } else {
                preset
            };
            let gaps = preset_missing(preset, &assets);
            let blocked = !gaps.is_empty();
            if blocked {
                missing.push((preset.name.to_owned(), gaps));
            }
            if preset
                .rules
                .iter()
                .all(|item| item.action == xrz_model::RuleAction::Proxy)
            {
                proxy.push((preset, blocked));
            } else {
                buttons.push(
                    preset_button(preset, blocked, states, browser, toasts.clone()).into_element(),
                );
            }
        }

        let proxy_toasts = toasts.clone();
        buttons.push(
            compact_button(
                "专项代理",
                || true,
                move || specialized.update(|open| *open = !*open),
            )
            .test_id("preset-specialized")
            .flex_grow(1.0)
            .basis(preset_width)
            .h(auto())
            .min_h(px(crate::ui::COMPACT_CONTROL_HEIGHT))
            .expandable(true)
            .expanded(move || specialized.get())
            .child(dynamic(move || {
                icon(
                    if specialized.get() {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    },
                    14.0,
                    theme().muted_foreground,
                )
            }))
            .into_element(),
        );
        let block =
            view()
                .gap_2()
                .child(preset_grid(buttons))
                .child(when(specialized, move || {
                    preset_grid(
                        proxy
                            .iter()
                            .map(|&(preset, blocked)| {
                                preset_button(
                                    preset,
                                    blocked,
                                    states,
                                    browser,
                                    proxy_toasts.clone(),
                                )
                                .into_element()
                            })
                            .collect(),
                    )
                }));
        if missing.is_empty() {
            return block.into_element();
        }
        let status = if !assets.readable(GeoFile::GeoSite) {
            missing.clear();
            if assets.missing(GeoFile::GeoSite) {
                "未安装域名库".to_owned()
            } else {
                "域名库读取失败，请检查目录或重新下载".to_owned()
            }
        } else {
            format!("缺少分类 · {} 个预设不可用", missing.len())
        };
        let blocked = !assets.missing(GeoFile::GeoSite);
        let header_has_cancel = domain_only(&assets);
        let when_geo_manager = geo_manager.clone();
        let when_data = data_for_geo.clone();
        let when_toasts = toasts.clone();
        block
            .child(
                view()
                    .gap_2()
                    .p_3()
                    .rounded(|| px(radius_tile()))
                    .bg(|| theme().muted)
                    .child(
                        crate::ui::section_button(|| 2.0)
                            .mx_0()
                            .px_0()
                            .test_id("routing-geo-toggle")
                            .expandable(true)
                            .expanded(move || expanded.get())
                            .on_press(move |_: &nsh_ui::PressEvent| {
                                expanded.set(!expanded.get_untracked())
                            })
                            .child(text(status).text_sm().flex_1().min_w_0().text_color(
                                move || {
                                    if blocked {
                                        warning_color()
                                    } else {
                                        theme().muted_foreground
                                    }
                                },
                            ))
                            .child(
                                text(move || {
                                    if expanded.get() {
                                        "收起"
                                    } else {
                                        "管理规则库"
                                    }
                                })
                                .ui_label()
                                .text_color(|| theme().foreground),
                            )
                            .child(dynamic(move || {
                                icon(
                                    if expanded.get() {
                                        IconName::ChevronUp
                                    } else {
                                        IconName::ChevronDown
                                    },
                                    14.0,
                                    theme().muted_foreground,
                                )
                            })),
                    )
                    .child(when(expanded, move || {
                        let geo = when_geo_manager.clone();
                        let download = super::super::shared::request_geo_download(
                            &when_geo_manager,
                            &when_data,
                            &when_toasts,
                            kernel_draft,
                            GeoRequest::Both,
                        );
                        view()
                            .gap_2()
                            .children(
                                missing
                                    .iter()
                                    .map(|(name, gaps)| {
                                        text(format!("{name}：缺少 {}", gaps.join("、")))
                                            .text_xs()
                                            .text_color(warning_color)
                                    })
                                    .collect::<Vec<_>>(),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(compact_button(
                                        "设置 geo 目录",
                                        || true,
                                        move || nav.open_settings_at(SettingsSection::Kernel),
                                    ))
                                    .child(when(
                                        {
                                            let data = when_data.clone();
                                            move || {
                                                let dir = data.dir().join("geo");
                                                data.geo_asset_dir()
                                                    .is_none_or(|current| current == dir)
                                                    && dir
                                                        .join("geosite.dat")
                                                        .symlink_metadata()
                                                        .is_err_and(|e| {
                                                            e.kind() == std::io::ErrorKind::NotFound
                                                        })
                                            }
                                        },
                                        {
                                            let data = when_data.clone();
                                            let manager = when_geo_manager.clone();
                                            let toasts = when_toasts.clone();
                                            move || {
                                                let idle = manager.clone();
                                                compact_button(
                                                    "使用内置域名库",
                                                    move || !idle.downloading(),
                                                    super::super::shared::request_geo_download(
                                                        &manager,
                                                        &data,
                                                        &toasts,
                                                        kernel_draft,
                                                        GeoRequest::Bundled,
                                                    ),
                                                )
                                            }
                                        },
                                    ))
                                    .child(if header_has_cancel {
                                        compact_button(
                                            "全部更新",
                                            move || !geo.downloading(),
                                            download,
                                        )
                                    } else {
                                        super::super::shared::geo_batch_button(&geo, download)
                                    }),
                            )
                    })),
            )
            .into_element()
    })
}

fn preset_button(
    preset: &'static RulePreset,
    blocked: bool,
    states: Memo<std::collections::HashMap<&'static str, PresetState>>,
    browser: navigator::Browser,
    toasts: Toasts,
) -> impl IntoElement {
    let state = move || states.with(|map| map[preset.id]);
    let status = move || match state() {
        PresetState::Absent => "",
        PresetState::Complete => "已添加",
        PresetState::Partial => "部分添加",
        PresetState::Conflict => "冲突",
    };
    view()
        .test_id(&format!("preset-{}", preset.id))
        .flex_grow(1.0)
        .basis(preset_width)
        .min_w_0()
        .tooltip(crate::ui::action_tooltip(preset.summary))
        .child(
            compact_button(
                preset.name,
                move || !blocked,
                move || browser.preview(preset, &toasts),
            )
            .flex_grow(1.0)
            .flex_wrap()
            .px_2()
            .py_1()
            .h(auto())
            .min_h(px(crate::ui::COMPACT_CONTROL_HEIGHT))
            .accessibility_label(preset.name)
            .accessibility_description(move || format!("{} {}", status(), preset.summary))
            .child(when(
                move || state() == PresetState::Complete,
                || crate::ui::icon_dynamic(IconName::Check, 14.0, crate::ui::success_color),
            ))
            .child(when(
                move || matches!(state(), PresetState::Conflict | PresetState::Partial),
                move || {
                    text(status).text_xs().text_color(move || {
                        if state() == PresetState::Conflict {
                            warning_color()
                        } else {
                            theme().muted_foreground
                        }
                    })
                },
            )),
        )
}

pub(super) fn preset_missing(preset: &RulePreset, geo: &GeoAssets) -> Vec<String> {
    preset
        .rules
        .iter()
        .filter_map(|rule| geo_tag(rule.pattern))
        .filter(|(file, tag)| geo.contains(*file, tag) != Some(true))
        .map(|(file, tag)| format!("{}:{tag}", file_prefix(file)))
        .collect()
}

pub(super) fn preset_evidence(preset: &RulePreset, geo: &GeoAssets) -> String {
    let needs = preset
        .rules
        .iter()
        .filter_map(|r| geo_tag(r.pattern))
        .map(|(file, tag)| {
            let state = match geo.contains(file, tag) {
                Some(true) => "可用",
                Some(false) => "缺少分类",
                None => geo.status(file),
            };
            format!("{}:{tag} {state}", file_prefix(file))
        })
        .collect::<Vec<_>>();
    if needs.is_empty() {
        "无需 Geo 资源".to_owned()
    } else {
        needs.join(" · ")
    }
}

pub(super) fn geo_tag(pattern: &str) -> Option<(GeoFile, &str)> {
    if let Some(tag) = pattern.strip_prefix("geosite:") {
        return Some((GeoFile::GeoSite, tag));
    }
    if let Some(tag) = pattern.strip_prefix("geoip:") {
        return (tag != "private").then_some((GeoFile::GeoIp, tag));
    }
    None
}

fn file_prefix(file: GeoFile) -> &'static str {
    match file {
        GeoFile::GeoSite => "geosite",
        GeoFile::GeoIp => "geoip",
    }
}
