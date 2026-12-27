use nsh_core::prelude::*;

use crate::import::{Links, import_limit_hint};
use crate::import_dialog::EditSession;
use crate::ui::Toasts;

pub(crate) const CLIPBOARD_EMPTY_HINT: &str = "剪贴板里没有 vless:// 链接";

pub(crate) const PASTE_PRESERVED_HINT: &str = "已保留粘贴草稿，未覆盖当前输入";

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PendingLinks {
    pub text: String,
    pub skipped_other_links: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct ImportRequest(Signal<Option<PendingLinks>>);

impl ImportRequest {
    pub(crate) fn new() -> Self {
        Self(signal(None))
    }

    fn request(&self, text: String) {
        #[cfg(not(target_arch = "wasm32"))]
        crate::focus_main_window();
        self.0.update(|pending| match pending {
            Some(first) => first.skipped_other_links |= first.text != text,
            None => {
                *pending = Some(PendingLinks {
                    text,
                    skipped_other_links: false,
                })
            }
        });
    }

    pub(crate) fn take(&self) -> Option<PendingLinks> {
        let pending = self.0.get()?;
        self.0.set(None);
        Some(pending)
    }
}

pub(crate) fn paste_from_clipboard(edit: EditSession, toasts: Toasts) {
    let Some(token) = edit.begin_clipboard_request() else {
        return;
    };
    spawn(async move {
        let mut links = Links::default();
        links.extract(&clipboard_text().await);
        let truncated = links.truncated;
        let text = if links.text.is_empty() {
            None
        } else {
            Some(links.text)
        };
        if edit.complete_clipboard_request(token, text.as_deref(), truncated) && truncated {
            toasts.info(import_limit_hint());
        }
    });
}

pub(crate) fn observe_deep_links(request: ImportRequest, toasts: &Toasts) {
    let deep_toasts = toasts.clone();
    spawn(async move {
        loop {
            let url = next_url_scheme_open().await;
            let mut links = Links::default();
            links.deep_link(&url);
            if let Some(text) = links.finish(&deep_toasts, Some("深链里没有 vless:// 链接"))
            {
                request.request(text);
            }
        }
    });
    let launch_toasts = toasts.clone();
    spawn(async move {
        loop {
            let launch = next_second_instance().await;
            if let Some(text) = Links::arguments(&launch.args).finish(&launch_toasts, None) {
                request.request(text);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{MAX_IMPORT_BYTES, MAX_IMPORT_LINES};

    const LINK: &str = "vless://b831381d-6324-4d53-ad4f-8cda48b30811@10.0.0.1:443\
                        ?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
                        &sid=6ba85179&sni=www.microsoft.com&fp=chrome#香港";

    #[test]
    fn identical_pending_links_are_consumed_once_without_a_conflict() {
        let runtime = nsh_core::element::reactive::Runtime::default();
        let _entered = runtime.enter();
        let request = ImportRequest::new();
        request.request(LINK.into());
        request.request(LINK.into());
        let links = request.take().unwrap();
        assert_eq!(links.text, LINK);
        assert!(!links.skipped_other_links);
        assert!(request.take().is_none());
    }

    #[test]
    fn deep_links_accept_raw_and_encoded_forms() {
        for url in [
            format!("xun-desktop://{LINK}"),
            format!(
                "XUN-DESKTOP://x={}",
                LINK.replace("vless://", "vless%3A%2F%2F")
            ),
            format!("xun-desktop://导入?url={LINK}"),
        ] {
            let mut links = Links::default();
            links.deep_link(&url);
            assert_eq!(links.text, LINK);
        }
    }

    #[test]
    fn deep_links_without_a_share_link_yield_nothing() {
        for url in [
            "xun-desktop://",
            "xun-desktop://settings",
            "https://example.com/?x=vless://u@h:443",
        ] {
            let mut links = Links::default();
            links.deep_link(url);
            assert!(links.text.is_empty());
        }
    }

    #[test]
    fn clipboard_and_launch_arguments_drop_noise_and_preserve_order() {
        let second = "vless://u@example.com:443";
        let mut links = Links::default();
        links.extract(&format!("香港\n{LINK}\n\n前缀 {second} 后缀\n"));
        assert_eq!(links.text, format!("{LINK}\n{second}"));
        let args = [
            "--flag".to_owned(),
            format!("other://{second}"),
            LINK.to_owned(),
            format!("xun-desktop://{second}"),
        ];
        assert_eq!(Links::arguments(&args).text, links.text);
    }

    #[test]
    fn second_instance_arguments_only_accept_share_links() {
        assert!(Links::arguments(&[]).text.is_empty());
        assert!(
            Links::arguments(&["--flag".to_owned(), "not-a-link".to_owned()])
                .text
                .is_empty()
        );
        assert!(
            Links::arguments(&["xun-desktop://settings".to_owned()])
                .text
                .is_empty()
        );
        assert_eq!(
            Links::arguments(&[LINK.to_owned(), "--flag".to_owned()]).text,
            LINK
        );
    }

    #[test]
    fn launch_line_budget_is_shared_by_all_arguments() {
        let args = vec![LINK.to_owned(); MAX_IMPORT_LINES + 5];
        let links = Links::arguments(&args);
        assert_eq!(links.text.lines().count(), MAX_IMPORT_LINES);
        assert!(links.truncated);
    }

    #[test]
    fn byte_budget_counts_separators_without_cutting_a_link() {
        let mut first = format!(
            "{LINK}{}",
            "x".repeat(MAX_IMPORT_BYTES - 2 * LINK.len() - 1)
        );
        let mut batch = Links::default();
        batch.extract(&format!("{first}\n{LINK}"));
        assert_eq!(batch.text.len(), MAX_IMPORT_BYTES);
        assert!(!batch.truncated);
        first.push('节');
        let mut batch = Links::default();
        batch.extract(&format!("{first}\n{LINK}"));
        assert_eq!(batch.text, first);
        assert!(batch.truncated);
        let mut oversized = Links::default();
        oversized.extract(&format!("{first}{LINK}"));
        assert!(oversized.text.is_empty() && oversized.truncated);
    }
}
