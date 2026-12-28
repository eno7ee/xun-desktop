use super::navigator;
use crate::data::DataStore;
use crate::nav::{Nav, SettingsSection};
use crate::ui::{IconName, Toasts, Typography, compact_button, icon, radius_tile, warning_color};
use nsh_base::{theme, tooltip};
use nsh_core::prelude::*;
use std::rc::Rc;
use xrz_model::routing::PresetState;
use xrz_model::{GeoAssets, GeoFile, RULE_PRESETS, RulePreset};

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
        let mut unknown = false;
        let mut buttons = Vec::new();
        let mut proxy = Vec::new();
        for preset in RULE_PRESETS {
            let gaps = preset_missing(preset, &assets);
            unknown |= preset_unknown(preset, &assets);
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
                buttons.push(preset_button(
                    preset,
                    blocked,
                    states,
                    browser,
                    toasts.clone(),
                ));
            }
        }

        let proxy_toasts = toasts.clone();
        let block = view()
            .test_id("routing-presets")
            .gap_3()
            .pt_3()
            .pb_4()
            .child(crate::ui::hairline())
            .child(
                text("快速添加预设")
                    .ui_section()
                    .text_color(|| theme().foreground),
            )
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .children(buttons)
                    .child(
                        compact_button(
                            "专项代理",
                            || true,
                            move || specialized.update(|open| *open = !*open),
                        )
                        .expanded(move || Some(specialized.get()))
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
                        })),
                    ),
            )
            .child(when(specialized, move || {
                view()
                    .flex_row()
                    .gap_2()
                    .flex_wrap()
                    .children(proxy.iter().map(|&(preset, blocked)| {
                        preset_button(preset, blocked, states, browser, proxy_toasts.clone())
                    }))
            }));
        if missing.is_empty() && !unknown {
            return block.into_element();
        }
        let status = if unknown && !missing.is_empty() {
            format!("{} 个预设缺少分类，其他分类尚未全部核验。", missing.len())
        } else if missing.is_empty() {
            format!(
                "域名库：{} · IP 库：{}",
                assets.status(GeoFile::GeoSite),
                assets.status(GeoFile::GeoIp)
            )
        } else {
            format!("缺少 geo 分类，{} 个预设暂不可用。", missing.len())
        };
        let blocked = !missing.is_empty();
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
                            .expanded(move || Some(expanded.get()))
                            .on_press(move || expanded.set(!expanded.get_untracked()))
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
                                        "管理 geo 资产"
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
                        );
                        view()
                            .gap_2()
                            .children(
                                missing
                                    .iter()
                                    .map(|(name, gaps)| {
                                        text(format!(
                                            "{name}：当前 geo 资产缺少 {}",
                                            gaps.join("、")
                                        ))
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
                                    .child(compact_button(
                                        "下载 geo 资产",
                                        move || !geo.downloading(),
                                        download,
                                    )),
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
        .tooltip(tooltip().child(text(preset.summary).text_xs()))
        .child(
            compact_button(
                preset.name,
                move || !blocked,
                move || browser.preview(preset, &toasts),
            )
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
        .filter(|(file, tag)| geo.contains(*file, tag) == Some(false))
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

fn preset_unknown(preset: &RulePreset, geo: &GeoAssets) -> bool {
    preset
        .rules
        .iter()
        .filter_map(|rule| geo_tag(rule.pattern))
        .any(|(file, tag)| geo.contains(file, tag).is_none())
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
