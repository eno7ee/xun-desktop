use nsh_base::theme;
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use xrz_model::Node;

use crate::ui::{
    Toasts, Typography, app_dialog_named, compact_button, copy_with_toast, destructive_color,
    dialog_card, save_private, warning_color,
};

#[derive(Clone, Copy)]
pub(crate) struct QrShare {
    open: Signal<bool>,
    node: Signal<Option<Node>>,
    reveal: Signal<bool>,
}

impl QrShare {
    pub(crate) fn new() -> Self {
        Self {
            open: signal(false),
            node: signal(None),
            reveal: signal(false),
        }
    }

    pub(crate) fn open(&self, node: Node) {
        self.node.set(Some(node));
        self.reveal.set(false);
        self.open.set(true);
    }

    fn close(&self) {
        self.open.set(false);
        self.reveal.set(false);
    }
}

pub(crate) fn share_qr_dialog(state: QrShare) -> impl IntoElement {
    let QrShare { open, node, reveal } = state;
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    app_dialog_named(
        open,
        || "分享二维码".to_owned(),
        move || {
            let name = node.get().map(|n| n.name).unwrap_or_default();
            let endpoint = node.get().map(|n| n.endpoint()).unwrap_or_default();
            let copy_btn_toasts = toasts.clone();
            let save_btn_toasts = toasts.clone();
            let body = view()
                .flex_col()
                .gap_3()
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .child(
                            text(name)
                                .ui_label()
                                .truncate()
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(endpoint)
                                .ui_data()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    text("二维码包含完整分享链接和连接凭据，仅用于本机离线分享；请勿上传或发送给不受信任的人。")
                        .test_id("qr-warning")
                        .text_xs()
                        .text_color(warning_color()),
                )
                .child(dynamic(move || {
                    if reveal.get() {
                        let svg_markup = node
                            .get()
                            .and_then(|n| crate::import_dialog::qr::svg_for_link(&n.share_link()).ok());
                        match svg_markup {
                            Some(markup) => view()
                                .test_id("qr-image")
                                .self_center()
                                .p_2()
                                .rounded(move || px(crate::ui::radius_tile()))
                                .border(crate::ui::stroke_width)
                                .border_color(move || theme().border)
                                .bg(Hsla::white)
                                .child(
                                    svg(ImageSrc::svg_markup(&markup))
                                        .w(px(240.0))
                                        .h(px(240.0)),
                                )
                                .into_element(),
                            None => view()
                                .self_center()
                                .child(
                                    text("无法生成二维码")
                                        .text_sm()
                                        .text_color(destructive_color()),
                                )
                                .into_element(),
                        }
                    } else {
                        view()
                            .test_id("qr-hidden")
                            .self_center()
                            .items_center()
                            .justify_center()
                            .flex_col()
                            .gap_2()
                            .w(px(256.0))
                            .h(px(256.0))
                            .rounded(move || px(crate::ui::radius_tile()))
                            .bg(move || theme().muted)
                            .child(
                                text("二维码已隐藏")
                                    .text_sm()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                compact_button(
                                    move || "显示二维码".to_owned(),
                                    || true,
                                    move || reveal.set(true),
                                )
                                .test_id("qr-reveal"),
                            )
                            .into_element()
                    }
                }));
            let card = dialog_card()
                .test_id("qr-share-card")
                .w(|| px((window().width.0 - 32.0).clamp(0.0, 420.0)))
                .child(
                    text("分享二维码")
                        .ui_title()
                        .text_color(move || theme().foreground),
                )
                .child(
                    scroll()
                        .test_id("qr-body")
                        .flex_shrink(1.0)
                        .min_h_0()
                        .child(body),
                )
                .child(
                    crate::ui::dialog_actions()
                        .child(when(
                            move || reveal.get(),
                            move || {
                                let copy_toasts = copy_btn_toasts.clone();
                                compact_button(
                                    move || "复制分享链接".to_owned(),
                                    || true,
                                    move || {
                                        if let Some(n) = node.get() {
                                            copy_with_toast(
                                                &copy_toasts,
                                                n.share_link(),
                                                "已复制分享链接",
                                            );
                                        }
                                    },
                                )
                                .test_id("qr-copy")
                            },
                        ))
                        .child(when(
                            move || reveal.get(),
                            move || {
                                let save_toasts = save_btn_toasts.clone();
                                compact_button(
                                    move || "保存二维码…".to_owned(),
                                    || true,
                                    move || {
                                        if let Some(n) = node.get() {
                                            save_qr(&save_toasts, &n);
                                        }
                                    },
                                )
                                .test_id("qr-save")
                            },
                        ))
                        .child(
                            compact_button(
                                move || "关闭".to_owned(),
                                || true,
                                move || state.close(),
                            )
                            .test_id("qr-close"),
                        ),
                );
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .child(card)
                .into_element()
        },
    )
}

fn save_qr(toasts: &Toasts, node: &Node) {
    let bytes = match crate::import_dialog::qr::png_bytes_for_link(&node.share_link()) {
        Ok(bytes) => bytes,
        Err(error) => {
            toasts.failure("保存二维码失败", error);
            return;
        }
    };
    let file_name = suggested_qr_name(&node.name);
    let toasts = toasts.clone();
    spawn(async move {
        save_private(
            &toasts,
            file_dialog()
                .title("保存二维码 PNG（包含完整连接凭据）")
                .file_name(file_name)
                .filter(FileFilter::new("PNG 图片", ["png"]))
                .button_label("保存"),
            bytes,
            "保存二维码失败",
            |_| "已保存二维码".to_owned(),
        )
        .await;
    });
}

fn suggested_qr_name(name: &str) -> String {
    let base = super::suggested_export_name(name);
    let stem = base.strip_suffix(".txt").unwrap_or(&base);
    format!("{stem}-qr.png")
}
