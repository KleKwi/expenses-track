use gpui::{prelude::*, *};
const COLORS: [u32; 6] = [0xff925c, 0xefb64e, 0x4dd0b8, 0xad92ff, 0x608cff, 0x8797b1];
pub fn color(i: usize) -> u32 {
    COLORS[i % COLORS.len()]
}

// Only convert to floating point for pixel positions, never for ledger totals.
pub fn ring(values: Vec<i128>, total: i128) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = bounds.size.width.min(bounds.size.height) * 0.39;
            let mut sum = 0;
            for (i, v) in values.into_iter().enumerate() {
                let mut arc = PathBuilder::stroke(px(16.));
                let steps = ((v as f64 / total as f64) * 240.).ceil() as usize;
                for j in 0..=steps.max(1) {
                    let fraction =
                        (sum as f64 + v as f64 * j as f64 / steps.max(1) as f64) / total as f64;
                    let angle = (fraction as f32 - 0.25) * std::f32::consts::TAU;
                    let pt = point(
                        center.x + radius * angle.cos(),
                        center.y + radius * angle.sin(),
                    );
                    if j == 0 {
                        arc.move_to(pt)
                    } else {
                        arc.line_to(pt)
                    }
                }
                if let Ok(path) = arc.build() {
                    window.paint_path(path, rgb(color(i)));
                }
                sum += v;
            }
        },
    )
    .size(px(154.))
}

pub fn trend(values: Vec<i128>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let low = values.iter().copied().min().unwrap_or(0).min(0);
            let high = values.iter().copied().max().unwrap_or(0).max(0);
            let y = |v: i128| {
                b.origin.y
                    + px(4.)
                    + (b.size.height - px(8.)) * ((high - v) as f32 / (high - low).max(1) as f32)
            };
            let mut grid = PathBuilder::stroke(px(1.));
            for value in [low, 0, high / 2, high] {
                grid.move_to(point(b.origin.x, y(value)));
                grid.line_to(point(b.right(), y(value)));
            }
            if let Ok(p) = grid.build() {
                w.paint_path(p, rgb(crate::theme::LINE));
            }
            let mut line = PathBuilder::stroke(px(2.5));
            for (i, v) in values.iter().enumerate() {
                let p = point(
                    b.origin.x + b.size.width * (i as f32 / (values.len() - 1).max(1) as f32),
                    y(*v),
                );
                if i == 0 {
                    line.move_to(p)
                } else {
                    line.line_to(p)
                }
            }
            if let Ok(p) = line.build() {
                w.paint_path(p, rgb(0x608cff));
            }
        },
    )
    .w_full()
    .h(px(154.))
}
