mod catalog;
mod interaction;

pub use catalog::IconName;
use catalog::Paint;
pub(crate) use interaction::{
    ICON_GROUP, add_icon, copy_indicator, favorite_star, navigation_icon, search_indicator,
};
use nsh_core::{
    canvas::{FillRule, LineCap, LineJoin},
    prelude::*,
};

const GRID: f32 = 24.0;

fn stroke_width(size: f32) -> f32 {
    (2.0 * size / GRID).max(1.25)
}

pub fn icon(name: IconName, size: f32, tint: AdaptiveColor) -> impl IntoElement {
    icon_dynamic(name, size, move || tint)
}

pub fn icon_dynamic(name: IconName, size: f32, tint: impl Fn() -> AdaptiveColor + 'static) -> View {
    let (paint, path) = name.geometry();
    let scale = size / GRID;
    view()
        .size(px(size))
        .pointer_events(PointerEvents::None)
        .child(
            canvas(move || {
                let painter = Painter::new().scale(scale, scale);
                let ink = color(tint());
                match paint {
                    Paint::Stroke => painter
                        .stroke_color(ink)
                        .line_width(stroke_width(size) / scale)
                        .line_cap(LineCap::Round)
                        .line_join(LineJoin::Round)
                        .stroke_path(path),
                    Paint::Fill => painter.fill_color(ink).fill_path(path, FillRule::NonZero),
                }
                .finish()
            })
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::canvas::{Num, PathOp, parse_svg_path};

    #[test]
    fn every_glyph_parses_to_the_end_and_stays_inside_the_smallest_frame() {
        let inset = stroke_width(12.0) / 2.0 * GRID / 12.0;
        for &(name, data) in IconName::CATALOG {
            let (paint, path) = name.geometry();
            let probe = parse_svg_path(&format!("{data} M99 99"));
            assert_eq!(
                probe.last(),
                Some(&PathOp::MoveTo(Num::Const(99.0), Num::Const(99.0))),
                "{name:?}"
            );
            assert!(path.len() > 1, "{name:?}");
            let margin = if matches!(paint, Paint::Stroke) {
                inset
            } else {
                0.0
            };
            for op in path.iter() {
                let check = |v: &Num| {
                    let value = v.get(|_| unreachable!());
                    assert!(
                        (margin..=GRID - margin).contains(&value),
                        "{name:?}: {value}"
                    );
                };
                match op {
                    PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => {
                        check(x);
                        check(y);
                    }
                    PathOp::QuadTo(points) => points.iter().for_each(check),
                    PathOp::CubicTo(points) => points.iter().for_each(check),
                    PathOp::Close => (),
                    _ => panic!("{name:?}: {op:?}"),
                }
            }
        }
    }
}
