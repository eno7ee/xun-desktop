use nsh_base::theme;
use nsh_core::prelude::*;

#[cfg(not(target_arch = "wasm32"))]
mod client_update;

use super::shared::{group_surface, setting_group, setting_row};
#[cfg(not(target_arch = "wasm32"))]
use crate::session::KernelSession;
use crate::ui::{Toasts, Typography, meta_text, micro_label_zh, mono_family};

const PROJECT_URL: &str = "https://github.com/eno7ee/xun-desktop";
const ISSUES_URL: &str = "https://github.com/eno7ee/xun-desktop/issues";

pub fn about_section() -> impl IntoElement {
    super::shared::section_scroll(vec![
        identity().into_element(),
        #[cfg(not(target_arch = "wasm32"))]
        updates().into_element(),
        project().into_element(),
        licenses().into_element(),
    ])
}

pub(super) fn identity() -> impl IntoElement {
    group_surface()
        .p(px(crate::ui::CONTENT_INSET))
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_4()
        .child(brand_face())
        .child(app_version())
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn updates() -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession");
    client_update::section(&session).into_element()
}

pub(super) fn project() -> impl IntoElement {
    setting_group(
        "项目与反馈",
        "",
        vec![setting_row("GitHub", links_row(), "").into_element()],
    )
}

pub(super) fn licenses() -> impl IntoElement {
    let details = signal(false);
    view()
        .items_start()
        .gap_2()
        .child(crate::ui::disclosure_button("软件信息与字体许可", details))
        .child(when(details, || {
            group_surface()
                .w_full()
                .p(px(crate::ui::CONTENT_INSET))
                .gap_3()
                .child(software_facts())
                .child(crate::ui::hairline())
                .child(super::fonts::attribution())
        }))
}

fn brand_face() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(crate::ui::brand_mark(36.0))
        .child(
            view()
                .flex_col()
                .gap_0()
                .child(
                    text("XUN Desktop")
                        .ui_title()
                        .text_color(move || theme().foreground),
                )
                .child(meta_text("XUN 内核 · REALITY 代理客户端")),
        )
}

pub(super) fn version_label() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    let version = client_update::current_version().to_string();
    #[cfg(target_arch = "wasm32")]
    let version = env!("CARGO_PKG_VERSION").to_owned();
    version
}

fn app_version() -> View {
    let version = format!("v{}", version_label());
    let toasts = use_context::<Toasts>().expect("Toasts");
    let info = format!(
        "XUN Desktop {version} · {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    view()
        .gap_1()
        .child(micro_label_zh("应用版本"))
        .child(
            text(version)
                .text_sm()
                .font_family(mono_family)
                .test_id("about-app-version")
                .text_color(|| theme().foreground),
        )
        .child(crate::ui::quiet_button("复制版本信息", move || {
            crate::ui::copy_with_toast(&toasts, info.clone(), "已复制版本信息")
        }))
}

fn links_row() -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .justify_end()
        .items_center()
        .gap_2()
        .child(link_chip(
            "项目主页",
            PROJECT_URL,
            crate::ui::IconName::Brand,
        ))
        .child(link_chip(
            "问题反馈",
            ISSUES_URL,
            crate::ui::IconName::Feedback,
        ))
}

fn link_chip(
    label: &'static str,
    url: &'static str,
    icon: crate::ui::IconName,
) -> impl IntoElement {
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    crate::ui::small_link(move || {
        let toasts = toasts.clone();
        spawn(async move {
            if !open_url(url).await {
                toasts.failure("打开链接失败", "无法打开浏览器，请稍后重试");
            }
        });
    })
    .accessibility_label(label)
    .min_h(px(crate::ui::COMPACT_CONTROL_HEIGHT))
    .items_center()
    .justify_center()
    .child(
        view()
            .flex_row()
            .items_center()
            .gap_1()
            .child(crate::ui::icon(icon, 12.0, theme().muted_foreground))
            .child(text(label).ui_hint().text_color(move || theme().foreground)),
    )
}

fn software_facts() -> impl IntoElement {
    view().gap_3().child(
        view()
            .flex_row()
            .flex_wrap()
            .gap_4()
            .child(fact("在线安装校验", "SHA-256"))
            .child(fact("活跃连接统计", "内核不支持").min_w(px(super::shared::CHOICE_WIDTH))),
    )
}

fn fact(label: &'static str, description: &'static str) -> View {
    view()
        .flex_1()
        .min_w(px(220.0))
        .gap_1()
        .child(text(label).ui_label().text_color(|| theme().foreground))
        .child(meta_text(description))
}
