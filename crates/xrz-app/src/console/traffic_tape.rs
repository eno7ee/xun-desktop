use std::time::Duration;

use nsh_base::theme;
use nsh_core::prelude::*;

use super::stage::{format_bytes, format_rate};
use crate::session::{KernelSession, Phase};
use crate::ui::{
    CONTENT_INSET, Typography, accent::accent_primary, info_label, info_row, mono_family, motion,
};

fn traffic_label(incomplete: Memo<bool>) -> impl IntoElement {
    info_label("今日流量").child(when(
        move || incomplete.get(),
        || {
            text("记录不完整")
                .ui_hint()
                .text_color(|| theme().muted_foreground)
        },
    ))
}

pub(super) fn panel() -> impl IntoElement {
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let ledger = session.clone();
    let incomplete = computed(move || ledger.day_incomplete());
    let total_session = session.clone();
    let total = computed(move || {
        format_bytes(
            total_session
                .day_up()
                .saturating_add(total_session.day_down()),
        )
    });
    let breakdown_session = session.clone();
    let show_breakdown = move || {
        breakdown_session.phase() == Phase::Running
            || breakdown_session.day_down() != 0
            || breakdown_session.day_up() != 0
    };
    let show_breakdown = computed(show_breakdown);
    let compact = computed(crate::ui::compact_height);
    dynamic(move || {
        if !show_breakdown.get() {
            return idle_tape(incomplete.get()).into_element();
        }
        if compact.get() {
            return view()
                .test_id("console-traffic-tape")
                .px(px(CONTENT_INSET))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(traffic_label(incomplete))
                .child(
                    text(move || total.get())
                        .test_id("console-usage-day")
                        .ui_section()
                        .font_family(mono_family)
                        .tabular_nums(),
                )
                .child(caption(session.clone(), true))
                .child(print_head(session.clone(), true))
                .child(band(session.clone()))
                .child(print_head(session.clone(), false))
                .child(caption(session.clone(), false))
                .into_element();
        }
        full_panel(session.clone(), total).into_element()
    })
}

fn idle_tape(incomplete: bool) -> impl IntoElement {
    let summary = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            canvas(|| {
                let mut tick = Painter::new()
                    .begin_path()
                    .stroke_color(color(theme().muted_foreground.opacity(0.55)))
                    .line_width(1.0);
                for column in 0..7 {
                    let x = px(column as f32 * 5.0 + 2.0);
                    tick = tick.move_to(x, px(1.0)).line_to(x, px(4.0));
                }
                tick.stroke().finish()
            })
            .w(px(36.0))
            .h(px(5.0)),
        )
        .child(
            text(if incomplete { "记录不完整" } else { "0 B" })
                .test_id("console-usage-day")
                .ui_hint()
                .when(!incomplete, |t| t.font_family(mono_family).tabular_nums())
                .text_color(|| theme().muted_foreground),
        );
    info_row(
        info_label("今日流量").test_id("console-traffic-label"),
        summary,
    )
    .test_id("console-traffic-tape")
    .px(px(CONTENT_INSET))
}

fn full_panel(session: KernelSession, total: Memo<String>) -> impl IntoElement {
    let ledger = session.clone();
    let incomplete = computed(move || ledger.day_incomplete());
    let digits = computed(move || {
        total
            .get()
            .split_whitespace()
            .next()
            .unwrap_or("0")
            .to_owned()
    });
    view()
        .test_id("console-traffic-tape")
        .px(px(CONTENT_INSET))
        .pt_2()
        .pb_1()
        .flex_row()
        .items_start()
        .gap_4()
        .child(
            view()
                .flex_col()
                .flex_shrink_0()
                .min_w(px(108.0))
                .gap(px(6.0))
                .child(traffic_label(incomplete))
                .child(
                    view()
                        .flex_row()
                        .test_id("console-usage-day")
                        .items_baseline()
                        .gap(px(6.0))
                        .child(crate::ui::dot_matrix::number(digits))
                        .child(
                            text(move || {
                                total
                                    .get()
                                    .split_whitespace()
                                    .last()
                                    .unwrap_or("B")
                                    .to_owned()
                            })
                            .text_xs()
                            .font_family(mono_family)
                            .text_color(|| theme().muted_foreground),
                        ),
                ),
        )
        .child(
            view()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap(px(6.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(print_head(session.clone(), true))
                        .child(band(session.clone()))
                        .child(print_head(session.clone(), false)),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .flex_wrap()
                        .gap_2()
                        .child(caption(session.clone(), true))
                        .child(caption(session, false)),
                ),
        )
}

fn caption(session: KernelSession, receiving: bool) -> impl IntoElement {
    let name = if receiving { "接收" } else { "发送" };
    let totals = session.clone();
    view()
        .flex_col()
        .flex_shrink_0()
        .gap(move || {
            px(if crate::ui::compact_height() {
                0.0
            } else {
                2.0
            })
        })
        .when(!receiving, |v| v.items_end())
        .child(
            view()
                .flex_row()
                .items_baseline()
                .gap(px(6.0))
                .child(text(name).text_xs().text_color(|| theme().muted_foreground))
                .child(
                    text(move || {
                        let bytes = if receiving {
                            totals.day_down()
                        } else {
                            totals.day_up()
                        };
                        format_bytes(bytes)
                    })
                    .text_xs()
                    .font_family(mono_family)
                    .tabular_nums()
                    .text_color(|| theme().foreground),
                ),
        )
        .child(
            text(move || {
                if !session.rate_available() {
                    return "—".to_owned();
                }
                format_rate(if receiving {
                    session.rate_down()
                } else {
                    session.rate_up()
                })
            })
            .text_xs()
            .tabular_nums()
            .font_family(mono_family)
            .text_color(|| theme().muted_foreground),
        )
}

fn band(session: KernelSession) -> impl IntoElement {
    let width = signal(0.0);
    view()
        .flex_1()
        .min_w_0()
        .h(px(16.0))
        .on_layout(move |frame: &Bounds<Points>| width.set(frame.size.width.0))
        .child(
            canvas(move || {
                let width = width.get();
                let down = session.day_down() as f64;
                let up = session.day_up() as f64;
                let paint = Painter::new();
                if down + up == 0.0 {
                    let mut ticks = paint
                        .begin_path()
                        .stroke_color(color(theme().muted_foreground.opacity(0.4)))
                        .line_width(1.0);
                    for col in 0..(width / 6.0) as usize {
                        let x = col as f32 * 6.0 + 0.5;
                        ticks = ticks.move_to(px(x), px(7.0)).line_to(px(x), px(9.0));
                    }
                    return ticks.stroke().finish();
                }
                let split = width * (down / (down + up)) as f32;
                let paint = hatch(paint, 0.0, split, true);
                hatch(paint, split, width, false).finish()
            })
            .size_full(),
        )
}

fn hatch(paint: Painter, left: f32, right: f32, receiving: bool) -> Painter {
    let mut lines = paint
        .begin_path()
        .stroke_color(color(accent_primary().opacity(if receiving {
            0.95
        } else {
            0.55
        })))
        .line_width(if receiving { 2.6 } else { 1.4 });
    let mut x = left - 8.0;
    while x < right {
        let start = x.max(left);
        let end = (x + 8.0).min(right);
        if start < end {
            let y = |position| {
                if receiving {
                    15.0 - (position - x) * 1.75
                } else {
                    1.0 + (position - x) * 1.75
                }
            };
            lines = lines
                .move_to(px(start), px(y(start)))
                .line_to(px(end), px(y(end)));
        }
        x += 4.0;
    }
    lines.stroke()
}

fn print_head(session: KernelSession, receiving: bool) -> impl IntoElement {
    let strike = signal(false);
    effect(move || {
        let samples = session.rate_slots();
        let active = session.rate_available()
            && !reduce_motion()
            && samples
                .last()
                .and_then(Option::as_ref)
                .is_some_and(|s| if receiving { s.down > 0.0 } else { s.up > 0.0 });
        strike.set(active);
        if active {
            set_timeout(Duration::from_millis(160), move || strike.set(false));
        }
    });
    view()
        .w(px(13.0))
        .h(px(16.0))
        .flex_shrink_0()
        .translate_x(move || DefiniteLength::from(px(if strike.get() { 3.0 } else { 0.0 })))
        .transition_transform()
        .duration(motion::feedback)
        .child(
            canvas(move || {
                let mut lines = Painter::new()
                    .begin_path()
                    .stroke_color(color(theme().muted_foreground))
                    .line_width(1.5);
                for i in 0..3 {
                    let x = (2 + i * 4) as f32;
                    let inset = if receiving { i } else { 2 - i } as f32 * 2.0;
                    lines = lines
                        .move_to(px(x), px(2.0 + inset))
                        .line_to(px(x), px(14.0 - inset));
                }
                lines.stroke().finish()
            })
            .size_full(),
        )
}
