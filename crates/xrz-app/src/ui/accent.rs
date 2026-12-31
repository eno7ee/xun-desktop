use nsh_base::{theme, tokens_of};
use nsh_core::prelude::*;
use xrz_model::settings::AppearanceMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Sage,
    Honey,
    Graphite,
}

impl Accent {
    pub const ALL: [Self; 3] = [Self::Sage, Self::Honey, Self::Graphite];

    pub fn id(self) -> &'static str {
        match self {
            Self::Sage => "sage",
            Self::Honey => "honey",
            Self::Graphite => "graphite",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sage => "鼠尾草",
            Self::Honey => "蜂蜜金",
            Self::Graphite => "石墨",
        }
    }

    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|accent| accent.id() == id)
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct AccentPalette {
    tokens: nsh_core::element::Tokens,
}

impl AccentPalette {
    fn parse(json: &str) -> Self {
        Self {
            tokens: tokens_of(Some(json))
                .expect("内嵌主题色 JSON 与 theme.json 同构，解析不会失败"),
        }
    }

    pub(super) fn color(&self, name: &str) -> AdaptiveColor {
        self.tokens
            .color(name)
            .unwrap_or(AdaptiveColor::TRANSPARENT)
    }
}

pub(super) const ACCENT_ROLES: [&str; 8] = [
    "primary",
    "primary-hover",
    "primary-focus",
    "primary-foreground",
    "focus-fill",
    "selection-focus",
    "selection-fill",
    "selection-hover",
];

pub(crate) fn mount_theme(data: crate::data::DataStore) {
    use nsh_core::platform::Appearance;
    let mode_data = data.clone();
    let mode = computed(move || mode_data.display_preferences().appearance);
    let accent = computed(move || Accent::from_id(&data.display_preferences().accent));
    effect(move || {
        nsh_core::element::set_color_scheme(match mode.get() {
            AppearanceMode::System => Appearance::System,
            AppearanceMode::Light => Appearance::Light,
            AppearanceMode::Dark => Appearance::Dark,
        });
    });
    effect(move || {
        let accent = accent.get();
        nsh_core::element::global::<Accent>().set(accent);
        let mut tokens = Accent::Sage.palette().tokens;
        if accent != Accent::Sage {
            let overrides = accent.palette();
            for role in ACCENT_ROLES {
                tokens.set_color(role, overrides.color(role));
            }
        }
        nsh_core::element::set_tokens(tokens);
    });
}

pub fn current_accent() -> Accent {
    nsh_core::element::global::<Accent>().get()
}

impl Accent {
    pub fn palette(self) -> AccentPalette {
        AccentPalette::parse(self.definition())
    }

    pub(super) fn definition(self) -> &'static str {
        match self {
            Self::Sage => SAGE_JSON,
            Self::Honey => HONEY_JSON,
            Self::Graphite => GRAPHITE_JSON,
        }
    }
}

pub fn accent_primary() -> AdaptiveColor {
    theme().primary
}

pub fn accent_primary_hover() -> AdaptiveColor {
    theme().color("primary-hover").unwrap_or(theme().primary)
}

pub fn accent_primary_foreground() -> AdaptiveColor {
    theme().primary_foreground
}

const SAGE_JSON: &str = include_str!("../../../../theme.json");

const HONEY_JSON: &str = r#"{
  "cssVars": {
    "light": {
      "primary": "oklch(0.55 0.09 52)",
      "primary-hover": "oklch(0.52 0.09 52)",
      "primary-focus": "oklch(0.50 0.095 52)",
      "primary-foreground": "oklch(0.99 0.005 90)",
      "focus-fill": "oklch(0.86 0.06 52)",
      "selection-focus": "oklch(0.84 0.05 52)",
      "selection-fill": "oklch(0.90 0.028 65)",
      "selection-hover": "oklch(0.88 0.034 65)"
    },
    "dark": {
      "primary": "oklch(0.82 0.09 52)",
      "primary-hover": "oklch(0.79 0.09 52)",
      "primary-focus": "oklch(0.86 0.095 52)",
      "primary-foreground": "oklch(0.16 0.03 52)",
      "focus-fill": "oklch(0.38 0.04 52)",
      "selection-focus": "oklch(0.40 0.04 52)",
      "selection-fill": "oklch(0.341 0.028 65)",
      "selection-hover": "oklch(0.36 0.034 65)"
    }
  }
}"#;

const GRAPHITE_JSON: &str = r#"{
  "cssVars": {
    "light": {
      "primary": "oklch(0.30 0 0)",
      "primary-hover": "oklch(0.26 0 0)",
      "primary-focus": "oklch(0.24 0 0)",
      "primary-foreground": "oklch(0.985 0 0)",
      "focus-fill": "oklch(0.86 0 0)",
      "selection-focus": "oklch(0.84 0 0)",
      "selection-fill": "oklch(0.90 0 0)",
      "selection-hover": "oklch(0.88 0 0)"
    },
    "dark": {
      "primary": "oklch(0.88 0 0)",
      "primary-hover": "oklch(0.85 0 0)",
      "primary-focus": "oklch(0.92 0 0)",
      "primary-foreground": "oklch(0.16 0 0)",
      "focus-fill": "oklch(0.38 0 0)",
      "selection-focus": "oklch(0.40 0 0)",
      "selection-fill": "oklch(0.341 0 0)",
      "selection-hover": "oklch(0.36 0 0)"
    }
  }
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_palettes_expose_every_token() {
        for accent in Accent::ALL {
            let palette = accent.palette();
            for name in ACCENT_ROLES {
                let color = palette.color(name);
                assert!(
                    color != AdaptiveColor::TRANSPARENT,
                    "{:?} 缺 token {name}",
                    accent
                );
            }
        }
    }

    #[test]
    fn surface_roles_are_readable_by_the_native_token_parser() {
        let palette = Accent::Sage.palette();
        for name in [
            "overlay-scrim",
            "selection-fill",
            "selection-hover",
            "action-fill",
            "action-hover",
        ] {
            assert_ne!(palette.color(name), AdaptiveColor::TRANSPARENT, "{name}");
        }
        assert_ne!(
            palette.color("selection-fill"),
            palette.color("selection-hover")
        );
    }

    #[test]
    fn ids_round_trip_and_unknown_falls_back() {
        for accent in Accent::ALL {
            assert_eq!(Accent::from_id(accent.id()), accent);
        }
        assert_eq!(Accent::from_id("cerulean"), Accent::Sage);
        assert_eq!(Accent::from_id(""), Accent::Sage);
    }
}
