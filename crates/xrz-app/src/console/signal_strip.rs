use std::f32::consts::TAU;
use std::time::Duration;

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::session::{KernelSession, Phase};
use crate::ui::{accent::accent_primary, sparkline::RateSample};

const PITCH: f32 = 5.0;
const ROWS_PER_SIDE: i32 = 4;
const HEIGHT: f32 = 50.0;

pub(super) fn strip(session: KernelSession, with_actions: Memo<bool>) -> impl IntoElement {
    let width = signal(0.0);
    let traffic = session.clone();
    let band = view()
        .test_id("console-signal-strip")
        .w_full()
        .h(px(HEIGHT))
        .flex_shrink_0()
        .relative()
        .overflow_hidden()
        .pointer_events(PointerEvents::None)
        .on_layout(move |frame: &Bounds<Points>| width.set(frame.size.width.0))
        .child(
            canvas(move || {
                let columns = (width.get() / PITCH) as usize;
                let mut grid = Painter::new();
                for col in 0..columns {
                    let fade = ((col + 1) as f32 / 12.0).min(1.0);
                    grid = grid
                        .begin_path()
                        .fill_color(color(accent_primary().opacity(0.18 * fade)));
                    for row in -ROWS_PER_SIDE..=ROWS_PER_SIDE {
                        grid = dot(grid, col, row, 1.1);
                    }
                    grid = grid.fill();
                }
                grid.finish()
            })
            .size_full(),
        )
        .child(
            canvas(move || {
                let mut paint = Painter::new();
                if traffic.phase() == Phase::Running {
                    let samples = traffic.rate_slots();
                    let columns = (width.get() / PITCH) as usize;
                    let count = if reduce_motion() {
                        columns.min(1)
                    } else {
                        columns
                    };
                    let visible = &samples[samples.len().saturating_sub(count)..];
                    paint = paint.begin_path().fill_color(color(accent_primary()));
                    for (offset, sample) in visible.iter().enumerate() {
                        let Some(sample) = sample else { continue };
                        let col = columns - visible.len() + offset;
                        let (down, up) = levels(sample);
                        for row in -down..=up {
                            paint = dot(paint, col, row, 1.85);
                        }
                    }
                    paint = paint.fill();
                }
                paint.finish()
            })
            .absolute()
            .left_0()
            .top_0()
            .size_full(),
        )
        .child(when(
            move || session.phase() == Phase::Starting && !reduce_motion(),
            move || {
                let started = signal(false);
                set_timeout(Duration::from_millis(16), move || started.set(true));
                view()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(px(PITCH))
                    .translate_x(move || {
                        DefiniteLength::from(px(if started.get() { width.get() } else { -PITCH }))
                    })
                    .transition_transform()
                    .duration(crate::ui::motion::startup_sweep)
                    .child(
                        canvas(|| {
                            let mut paint = Painter::new()
                                .begin_path()
                                .fill_color(color(theme().foreground.opacity(0.55)));
                            for row in -2..=2 {
                                paint = dot(paint, 0, row, 1.65);
                            }
                            paint.fill().finish()
                        })
                        .size_full(),
                    )
            },
        ));
    view()
        .flex_1()
        .min_w_0()
        .h(move || {
            px(if with_actions.get() {
                super::stage::FEEDBACK_HEIGHT - crate::ui::COMPACT_CONTROL_HEIGHT - 4.0
            } else {
                HEIGHT
            })
        })
        .justify_center()
        .overflow_hidden()
        .child(band)
}

fn dot(paint: Painter, column: usize, row: i32, radius: f32) -> Painter {
    let x = (column as f32 + 0.5) * PITCH;
    let y = HEIGHT / 2.0 + row as f32 * PITCH;
    paint
        .move_to(px(x + radius), px(y))
        .arc(x, y, radius, 0.0, TAU)
}

fn levels(sample: &RateSample) -> (i32, i32) {
    let rows = |rate: f64| {
        if rate <= 0.0 {
            0
        } else {
            (1.0 + (rate / 1024.0).log10().floor()).clamp(1.0, f64::from(ROWS_PER_SIDE)) as i32
        }
    };
    (rows(sample.down), rows(sample.up))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_nonzero_directions_light_and_extremes_fit() {
        assert_eq!(levels(&RateSample { down: 0.0, up: 0.0 }), (0, 0));
        assert_eq!(levels(&RateSample { down: 1.0, up: 0.0 }), (1, 0));
        assert_eq!(
            levels(&RateSample {
                down: 0.0,
                up: 1e12
            }),
            (0, ROWS_PER_SIDE)
        );
    }
}
