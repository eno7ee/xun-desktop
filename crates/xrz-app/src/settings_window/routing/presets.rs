use super::navigator;
use crate::data::DataStore;
use crate::nav::{Nav, SettingsSection};
use crate::ui::{
    IconName, Toasts, Typography, compact_button, icon, micro_label_zh, radius_tile, warning_color,
};
use nsh_base::{theme, tooltip};
use nsh_core::prelude::*;
use std::rc::Rc;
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
    dynamic(move || {
        let assets = geo.get();
        let mut missing: Vec<(String, Vec<String>)> = Vec::new();
        let mut unknown = false;
        let mut buttons: Vec<AnyElement> = Vec::new();
        for preset in RULE_PRESETS {
            let gaps = preset_missing(preset, &assets);
            unknown |= preset_unknown(preset, &assets);
            let blocked = !gaps.is_empty();
            if blocked {
                missing.push((preset.name.to_owned(), gaps));
            }
            let toasts = toasts.clone();
            buttons.push(
                view()
                    .accessibility_description(preset.summary)
                    .tooltip(tooltip().child(text(preset.summary).text_xs()))
                    .child(compact_button(
                        preset.name,
                        move || !blocked,
                        move || {
                            browser.preview(preset, &toasts);
                        },
                    ))
                    .into_element(),
            );
        }

        let block = view()
            .test_id("routing-presets")
            .gap_3()
            .pt_3()
            .pb_4()
            .child(crate::ui::hairline())
            .child(
                view()
                    .gap_1()
                    .child(
                        text("快速添加预设")
                            .ui_section()
                            .text_color(|| theme().foreground),
                    )
                    .child(crate::ui::meta_text("先预览位置与冲突 · 自动跳过重复项")),
            )
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .justify_between()
                    .children(buttons),
            )
            .child(micro_label_zh(
                "屏蔽广告会拒绝匹配的连接，可能影响部分应用。",
            ));
        if missing.is_empty() && !unknown {
            return block.into_element();
        }
        let status = if unknown && !missing.is_empty() {
            format!("{} 个预设缺少分类，其他分类尚未全部核验。", missing.len())
        } else if missing.is_empty() {
            "无法读取 geo 分类，保存时将由内核校验。".to_owned()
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
                            .when(unknown && blocked, |v| {
                                v.child(crate::ui::meta_text(
                                    "无法读取的分类将在保存时由内核校验。",
                                ))
                            })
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

pub(super) fn preset_missing(preset: &RulePreset, geo: &GeoAssets) -> Vec<String> {
    preset
        .rules
        .iter()
        .filter_map(|rule| geo_tag(rule.pattern))
        .filter(|(file, tag)| geo.contains(*file, tag) == Some(false))
        .map(|(file, tag)| format!("{}:{tag}", file_prefix(file)))
        .collect()
}

fn preset_unknown(preset: &RulePreset, geo: &GeoAssets) -> bool {
    preset
        .rules
        .iter()
        .filter_map(|rule| geo_tag(rule.pattern))
        .any(|(file, tag)| geo.contains(file, tag).is_none())
}

fn geo_tag(pattern: &str) -> Option<(GeoFile, &str)> {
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
