use nsh_core::GlassEffect;
use nsh_core::platform::Os;
use nsh_core::prelude::*;

use crate::TITLE_BAR_HEIGHT;
use crate::ui::Typography;

const MACOS_GLASS_MAJOR: u16 = 26;
const GLASS_BLUR_RADIUS: f32 = 24.0;
const GLASS_TINT_OPACITY: f32 = 0.25;
const GLASS_SURFACE_OPACITY: f32 = 0.55;

pub(crate) fn macos_glass_supported(os: Os, version: (u16, u16)) -> bool {
    os == Os::MacOs && version.0 >= MACOS_GLASS_MAJOR
}

fn native_glass_active() -> bool {
    try_os().is_some_and(|os| macos_glass_supported(os, os_version()))
}

pub(crate) fn overlay_glass<T: Styled>(surface: T) -> T {
    if !native_glass_active() {
        return surface;
    }
    surface
        .glass_effect(GlassEffect::Regular)
        .glass_tint_color(move || Some(nsh_base::theme().card.opacity(GLASS_TINT_OPACITY)))
        .backdrop_blur(px(GLASS_BLUR_RADIUS))
        .bg(move || nsh_base::theme().card.opacity(GLASS_SURFACE_OPACITY))
}

pub(crate) fn title_bar(label: &'static str, test_id: &'static str) -> impl IntoElement {
    nsh_base::title_bar()
        .test_id(test_id)
        .w_full()
        .flex_shrink_0()
        .bg(|| nsh_base::theme().muted)
        .child(
            view()
                .min_h(px(TITLE_BAR_HEIGHT))
                .flex_row()
                .items_center()
                .gap_2()
                .px(px(crate::ui::CONTENT_INSET))
                .child(crate::ui::brand_mark(16.0))
                .child(
                    text(label)
                        .ui_hint()
                        .font_weight(FontWeight(500))
                        .text_color(|| nsh_base::theme().foreground),
                ),
        )
}

pub(crate) fn title_bar_options() -> nsh_core::desktop::TitleBarOptions {
    let mut bar = nsh_core::desktop::TitleBarOptions::default();
    bar.style = nsh_core::desktop::TitleBarStyle::Hidden;
    bar.height = Some(px(TITLE_BAR_HEIGHT));
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_glass_is_limited_to_macos_26_and_later() {
        assert!(macos_glass_supported(Os::MacOs, (26, 0)));
        assert!(macos_glass_supported(Os::MacOs, (26, 4)));
        assert!(macos_glass_supported(Os::MacOs, (27, 0)));
        assert!(!macos_glass_supported(Os::MacOs, (25, 7)));
        assert!(!macos_glass_supported(Os::MacOs, (15, 0)));
        for os in [Os::Windows, Os::Linux, Os::Ios, Os::Android, Os::Web] {
            assert!(!macos_glass_supported(os, (26, 0)));
        }
    }

    #[test]
    fn native_glass_is_inactive_without_an_engine() {
        assert!(!native_glass_active());
    }
}
