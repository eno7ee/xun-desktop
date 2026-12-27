use std::f32::consts::TAU;

use nsh_base::theme;
use nsh_core::prelude::*;

const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

pub(crate) fn number(value: Memo<String>) -> impl IntoElement {
    const PITCH: f32 = 4.0;
    dynamic(move || {
        let value = value.get();
        if value.is_empty()
            || value.len() > 7
            || !value.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            return text(value)
                .font_family(super::mono_family)
                .tabular_nums()
                .text_lg()
                .into_element();
        }
        let columns = value
            .bytes()
            .map(|b| if b == b'.' { 2 } else { 4 })
            .sum::<u32>()
            - 1;
        view()
            .accessible(true)
            .role(AccessibilityRole::Image)
            .label(value.clone())
            .w(px(columns as f32 * PITCH))
            .h(px(5.0 * PITCH))
            .child(
                canvas(move || {
                    let mut draw = Painter::new();
                    let tint = theme().foreground;
                    let mut x = PITCH / 2.0;
                    for byte in value.bytes() {
                        if byte == b'.' {
                            draw = dot(draw, x, 4.5 * PITCH, 1.45, tint);
                            x += 2.0 * PITCH;
                            continue;
                        }
                        for (y, row) in DIGITS[(byte - b'0') as usize].into_iter().enumerate() {
                            for column in 0..3 {
                                if row & (4 >> column) != 0 {
                                    draw = dot(
                                        draw,
                                        x + column as f32 * PITCH,
                                        (y as f32 + 0.5) * PITCH,
                                        1.45,
                                        tint,
                                    );
                                }
                            }
                        }
                        x += 4.0 * PITCH;
                    }
                    draw.finish()
                })
                .size_full(),
            )
            .into_element()
    })
}

pub(super) fn ruler(
    count: u32,
    pitch: f32,
    fraction: impl Fn() -> f32 + 'static,
    tint: impl Fn() -> AdaptiveColor + 'static,
) -> impl IntoElement {
    canvas(move || {
        let ratio = fraction().clamp(0.0, 1.0);
        let filled = if ratio == 1.0 {
            count
        } else {
            ((ratio * count as f32).ceil() as u32).min(count - 1)
        };
        let active = tint();
        let idle = theme().muted_foreground.opacity(0.27);
        (0..count)
            .fold(Painter::new(), |paint, i| {
                let shade = if i < filled { active } else { idle };
                dot(paint, (i as f32 + 0.5) * pitch, 3.0, 1.5, shade)
            })
            .finish()
    })
    .w(px(count as f32 * pitch))
    .h(px(6.0))
    .pointer_events(PointerEvents::None)
}

fn dot(paint: Painter, x: f32, y: f32, radius: f32, tint: AdaptiveColor) -> Painter {
    paint
        .begin_path()
        .arc(x, y, radius, 0.0, TAU)
        .fill_color(color(tint))
        .fill()
}
