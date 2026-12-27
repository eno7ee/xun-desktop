use nsh_core::LineHeight;
use nsh_core::prelude::*;

use super::fonts::{interface_family, mono_family};
pub const TYPE_MICRO: f32 = 12.0;

pub(crate) trait Typography: Styled {
    fn ui_font(self) -> Self {
        self.font_family(interface_family)
    }

    fn ui_status(self) -> Self {
        self.text_2xl().font_weight(FontWeight(600))
    }

    fn ui_title(self) -> Self {
        self.text_lg().font_weight(FontWeight(600))
    }

    fn ui_heading(self) -> Self {
        self.text_base().font_weight(FontWeight(600))
    }

    fn ui_section(self) -> Self {
        self.text_sm().font_weight(FontWeight(600))
    }

    fn ui_label(self) -> Self {
        self.text_sm().font_weight(FontWeight(500))
    }

    fn ui_hint(self) -> Self {
        self.text_size(px(13.0))
            .line_height(LineHeight::Multiple(18.0 / 13.0))
    }

    fn ui_data(self) -> Self {
        self.ui_hint().font_family(mono_family).tabular_nums()
    }
}

impl<T: Styled> Typography for T {}

pub(crate) fn download_bytes(value: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let value = value as f64;
    if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.0} KB", value / KB)
    } else {
        format!("{value:.0} B")
    }
}
