use crate::data::DataStore;
use nsh_core::prelude::*;
use xrz_model::settings::{FontMode, FontPrefs};

const EMBEDDED: &[(&str, &[u8])] = &[
    ("Geist", include_bytes!("../../assets/fonts/Geist.ttf")),
    (
        "Geist Mono",
        include_bytes!("../../assets/fonts/GeistMono.ttf"),
    ),
    #[cfg(embedded_misans)]
    ("MiSans VF", include_bytes!(env!("XRZ_MISANS_PATH"))),
];

const SYSTEM: &str =
    "system-ui, PingFang SC, Microsoft YaHei UI, Noto Sans CJK SC, Noto Sans SC, sans-serif";
const SYSTEM_MONO: &str = "Cascadia Mono, Consolas, ui-monospace, monospace";
const CHINESE: &str = "MiSans VF, MiSans";

#[derive(Clone, PartialEq)]
pub(crate) struct FontStack {
    pub interface: SharedString,
    pub mono: SharedString,
}

impl Default for FontStack {
    fn default() -> Self {
        Self {
            interface: SYSTEM.into(),
            mono: SYSTEM_MONO.into(),
        }
    }
}

fn family(name: &str, fallback: &str) -> String {
    let name = name.trim();
    if name.is_empty() || !valid_family(name) {
        return fallback.to_owned();
    }
    format!("'{name}', {fallback}")
}

pub(crate) fn valid_family(name: &str) -> bool {
    name.chars().count() <= 80
        && !name.contains([',', '\'', '"', '\\', ';'])
        && !name.chars().any(char::is_control)
}

impl FontStack {
    pub(crate) fn resolve(prefs: &FontPrefs) -> Self {
        if prefs.mode == FontMode::System {
            return Self::default();
        }
        let choice = |name: &str, fallback: &str| {
            if prefs.mode == FontMode::Custom {
                family(name, fallback)
            } else {
                fallback.to_owned()
            }
        };
        let chinese = choice(&prefs.chinese, CHINESE);
        let latin = choice(&prefs.latin, "Geist");
        let mono = choice(&prefs.mono, "Geist Mono");
        Self {
            interface: format!("{latin}, {chinese}, {SYSTEM}").into(),
            mono: format!("{mono}, {chinese}, {SYSTEM_MONO}").into(),
        }
    }
}

pub(crate) fn mount_fonts(data: DataStore) {
    let fonts = nsh_core::element::global::<FontStack>();
    let prefs = computed(move || data.display_preferences().fonts);
    fonts.set(FontStack::resolve(&prefs.get()));
    effect(move || fonts.set(FontStack::resolve(&prefs.get())));
    spawn(async {
        for &(family, file) in EMBEDDED {
            if let Err(reason) = register_font(file).await {
                eprintln!("{family} 注册失败，使用后备字体：{reason}");
            }
        }
    });
}

pub(crate) fn interface_family() -> SharedString {
    nsh_core::element::global::<FontStack>().with(|fonts| fonts.interface.clone())
}

pub fn mono_family() -> SharedString {
    nsh_core::element::global::<FontStack>().with(|fonts| fonts.mono.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_families_match_the_native_text_engine() {
        for &(family, file) in EMBEDDED {
            assert_eq!(nsh_core::font_family(file).as_deref(), Ok(family));
        }
    }

    #[test]
    fn mixed_text_uses_latin_or_mono_before_chinese_and_rejects_extra_families() {
        let mut prefs = FontPrefs {
            mode: FontMode::Custom,
            latin: "Inter".into(),
            chinese: "思源黑体".into(),
            mono: "Fira Code".into(),
        };
        let fonts = FontStack::resolve(&prefs);
        assert!(fonts.interface.starts_with("'Inter', Geist, '思源黑体',"));
        assert!(
            fonts
                .mono
                .starts_with("'Fira Code', Geist Mono, '思源黑体',")
        );
        prefs.latin = "Bad, Extra".into();
        assert!(FontStack::resolve(&prefs).interface.starts_with("Geist,"));
        prefs.mode = FontMode::System;
        assert_eq!(FontStack::resolve(&prefs).mono.as_str(), SYSTEM_MONO);
    }
}
