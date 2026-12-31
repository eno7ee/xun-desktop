use std::collections::HashMap;

const GATES: &[(&str, &str, f64)] = &[
    ("foreground", "background", 7.0),
    ("muted-foreground", "background", 4.5),
    ("foreground", "card", 4.5),
    ("foreground", "muted", 4.5),
    ("muted-foreground", "card", 4.5),
    ("muted-foreground", "action-fill", 3.0),
    ("muted-foreground", "action-hover", 3.0),
    ("foreground", "settings-panel", 4.5),
    ("muted-foreground", "settings-panel", 4.5),
    ("foreground", "settings-group", 4.5),
    ("muted-foreground", "settings-group", 4.5),
    ("foreground", "selection-fill", 4.5),
    ("foreground", "selection-hover", 4.5),
    ("foreground", "selection-focus", 4.5),
    ("muted-foreground", "selection-focus", 4.5),
    ("primary", "selection-focus", 3.0),
    ("favorite", "selection-focus", 3.0),
    ("destructive", "selection-focus", 4.5),
    ("foreground", "focus-fill", 4.5),
    ("muted-foreground", "focus-fill", 4.5),
    ("success", "focus-fill", 4.5),
    ("warning", "focus-fill", 4.5),
    ("foreground", "action-fill", 4.5),
    ("foreground", "action-hover", 4.5),
    ("destructive", "action-fill", 4.5),
    ("destructive", "action-hover", 4.5),
    ("destructive", "focus-fill", 4.5),
    ("muted-foreground", "accent", 4.5),
    ("primary", "selection-hover", 3.0),
    ("primary", "action-hover", 3.0),
    ("primary", "focus-fill", 3.0),
    ("card-foreground", "card", 4.5),
    ("popover-foreground", "popover", 4.5),
    ("secondary-foreground", "secondary", 4.5),
    ("accent-foreground", "accent", 4.5),
    ("primary", "secondary", 3.0),
    ("primary-foreground", "primary", 4.5),
    ("primary-foreground", "primary-hover", 4.5),
    ("primary-foreground", "primary-focus", 4.5),
    ("success", "background", 3.0),
    ("warning", "background", 3.0),
    ("favorite", "card", 3.0),
    ("favorite", "selection-fill", 3.0),
    ("favorite", "selection-hover", 3.0),
    ("favorite", "focus-fill", 3.0),
    ("success", "card", 4.5),
    ("warning", "card", 4.5),
    ("destructive", "background", 4.5),
    ("destructive", "card", 4.5),
    ("switch-thumb", "switch-track", 3.0),
    ("switch-thumb", "switch-track-hover", 3.0),
    ("switch-thumb", "switch-track-focus", 3.0),
    ("input", "background", 3.0),
    ("input", "card", 3.0),
];

fn theme_map(mode: &str) -> HashMap<String, String> {
    let json: serde_json::Value =
        serde_json::from_str(include_str!("../../../../theme.json")).expect("theme.json 合法 JSON");
    let vars = json["cssVars"][mode]
        .as_object()
        .unwrap_or_else(|| panic!("theme.json 缺 cssVars.{mode}"));
    vars.iter()
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_str()
                    .unwrap_or_else(|| panic!("cssVars.{mode}.{k} 不是字符串"))
                    .to_owned(),
            )
        })
        .collect()
}

fn accent_theme(accent: super::accent::Accent, mode: &str) -> HashMap<String, String> {
    let mut t = theme_map(mode);
    let overrides: serde_json::Value =
        serde_json::from_str(accent.definition()).expect("内嵌主题色 JSON 合法");
    for name in super::accent::ACCENT_ROLES {
        t.insert(
            name.to_owned(),
            overrides["cssVars"][mode][name]
                .as_str()
                .unwrap_or_else(|| panic!("{accent:?}/{mode} 缺少 {name}"))
                .to_owned(),
        );
    }
    t
}

fn oklch(s: &str) -> [f64; 3] {
    let inner = s
        .strip_prefix("oklch(")
        .and_then(|r| r.strip_suffix(')'))
        .unwrap_or_else(|| panic!("期望 oklch(…) 形式，得到 {s}"));
    let parts: Vec<f64> = inner
        .split_whitespace()
        .map(|p| p.parse().unwrap_or_else(|e| panic!("oklch 数值 {p}: {e}")))
        .collect();
    assert_eq!(parts.len(), 3, "oklch 应为 L C H 三段：{s}");
    [parts[0], parts[1], parts[2]]
}

fn oklch_to_linear([l, c, h]: [f64; 3]) -> [f64; 3] {
    let rad = h.to_radians();
    let (a, b) = (c * rad.cos(), c * rad.sin());
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l_, m_, s_) = (l_.powi(3), m_.powi(3), s_.powi(3));
    [
        (4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_).clamp(0.0, 1.0),
        (-1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_).clamp(0.0, 1.0),
        (-0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701_0 * s_).clamp(0.0, 1.0),
    ]
}

fn luminance(linear: [f64; 3]) -> f64 {
    0.212_6 * linear[0] + 0.715_2 * linear[1] + 0.072_2 * linear[2]
}

fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn contrast_model_matches_neutral_reference_values() {
    let black = oklch_to_linear(oklch("oklch(0 0 0)"));
    let white = oklch_to_linear(oklch("oklch(1 0 0)"));
    let gray = oklch_to_linear(oklch("oklch(0.5 0 0)"));
    assert!((contrast(black, white) - 21.0).abs() < 1e-6);
    assert!((contrast(white, black) - 21.0).abs() < 1e-6);
    assert!((contrast(black, gray) - 3.5).abs() < 1e-6);
    assert!((contrast(gray, gray) - 1.0).abs() < 1e-6);
}

#[test]
fn contrast_model_clips_out_of_gamut_channels() {
    let linear = oklch_to_linear(oklch("oklch(0.7 0.4 40)"));
    assert!(linear.iter().all(|channel| (0.0..=1.0).contains(channel)));
    assert!(linear.contains(&0.0) || linear.contains(&1.0));
}

#[test]
fn selection_stays_distinct_from_hover_in_both_appearances() {
    for (mode, direction) in [("light", -1.0), ("dark", 1.0)] {
        let t = theme_map(mode);
        let lightness = |name: &str| oklch(&t[name])[0];
        for (base, emphasis) in [
            ("card", "action-fill"),
            ("action-fill", "action-hover"),
            ("action-hover", "selection-fill"),
            ("accent", "selection-fill"),
            ("selection-fill", "selection-hover"),
        ] {
            let step = direction * (lightness(emphasis) - lightness(base));
            assert!(
                step >= 0.018,
                "{mode}: {base} → {emphasis} 明度步长 {step:.3}"
            );
        }
    }
}

#[test]
fn contrast_gates_hold_for_both_themes() {
    for accent in super::accent::Accent::ALL {
        for mode in ["light", "dark"] {
            let t = accent_theme(accent, mode);
            assert!(t.contains_key("overlay-scrim"), "{mode} 缺少遮罩色");
            let background = oklch_to_linear(oklch(&t["background"]));
            for &(fg, bg, min) in GATES {
                let fg_lin = oklch_to_linear(oklch(&t[fg]));
                let bg_lin = if bg == "background" {
                    background
                } else {
                    oklch_to_linear(oklch(&t[bg]))
                };
                let ratio = contrast(fg_lin, bg_lin);
                assert!(
                    ratio >= min,
                    "{accent:?}/{mode}: {fg} vs {bg} = {ratio:.2} < {min} ——调 theme.json 取值，或显式重议门禁"
                );
            }
        }
    }
}

#[test]
fn focus_fills_stay_distinct_from_normal_hover_and_selection() {
    for role in ["focus-fill", "selection-focus", "primary-focus"] {
        assert!(
            super::accent::ACCENT_ROLES.contains(&role),
            "ACCENT_ROLES 未包含 {role}"
        );
    }
    let pairs = [
        ("focus-fill", "settings-group"),
        ("focus-fill", "muted"),
        ("focus-fill", "card"),
        ("focus-fill", "background"),
        ("focus-fill", "accent"),
        ("focus-fill", "action-fill"),
        ("focus-fill", "action-hover"),
        ("focus-fill", "selection-fill"),
        ("focus-fill", "selection-hover"),
        ("selection-focus", "selection-fill"),
        ("selection-focus", "selection-hover"),
        ("selection-focus", "focus-fill"),
        ("primary-focus", "primary"),
        ("primary-focus", "primary-hover"),
        ("primary-focus", "selection-fill"),
        ("primary-focus", "selection-hover"),
        ("switch-track-focus", "switch-track"),
        ("switch-track-focus", "switch-track-hover"),
    ];
    for accent in super::accent::Accent::ALL {
        for mode in ["light", "dark"] {
            let t = accent_theme(accent, mode);
            for role in [
                "focus-fill",
                "selection-focus",
                "primary-focus",
                "switch-track-focus",
            ] {
                assert!(t.contains_key(role), "{accent:?}/{mode} 缺少 {role}");
            }
            let lightness = |name: &str| oklch(&t[name])[0];
            for (focus, state) in pairs {
                let gap = (lightness(focus) - lightness(state)).abs();
                assert!(
                    gap >= 0.018,
                    "{accent:?}/{mode}: {focus} vs {state} 明度差 {gap:.3}"
                );
            }
        }
    }
}

#[test]
fn semantic_text_on_chip_fill_meets_body_contrast() {
    for mode in ["light", "dark"] {
        let t = theme_map(mode);
        let background = oklch_to_linear(oklch(&t["background"]));
        for name in ["success", "warning"] {
            let tint = oklch_to_linear(oklch(&t[name]));
            let fill: [f64; 3] = (0..3)
                .map(|i| tint[i] * 0.12 + background[i] * 0.88)
                .collect::<Vec<_>>()
                .try_into()
                .expect("三通道");
            let ratio = contrast(tint, fill);
            assert!(
                ratio >= 4.5,
                "{mode}: {name} 文字对 12% 填充底 = {ratio:.2} < 4.5 ——调 theme.json 取值，或显式重议门禁"
            );
        }
    }
}
