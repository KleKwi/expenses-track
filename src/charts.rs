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
            let radius = bounds.size.width.min(bounds.size.height) * 0.435;
            let mut sum = 0;
            for (i, v) in values.into_iter().enumerate() {
                let mut arc = PathBuilder::stroke(px(19.));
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
    .size(px(165.))
}

pub fn comparison(now: Vec<i128>, prior: Vec<i128>, low: i128, high: i128) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let y = |v: i128| {
                b.top()
                    + px(5.)
                    + (b.size.height - px(10.)) * ((high - v) as f32 / (high - low).max(1) as f32)
            };
            for v in [high, (high + low) / 2, low, 0] {
                w.paint_quad(fill(
                    Bounds::new(point(b.left(), y(v)), size(b.size.width, px(1.))),
                    rgb(if v == 0 {
                        crate::theme::MUTED
                    } else {
                        crate::theme::LINE
                    }),
                ));
            }
            let step = b.size.width / now.len().saturating_sub(1).max(1) as f32;
            for (values, dashed, color) in [(&prior, true, 0xabb7ce), (&now, false, 0x608cff)] {
                let mut line = PathBuilder::stroke(px(if dashed { 1.5 } else { 2.5 }));
                for (i, &v) in values.iter().enumerate() {
                    let p = point(
                        if now.len() == 1 {
                            b.center().x
                        } else {
                            b.left() + step * i as f32
                        },
                        y(v),
                    );
                    if i == 0 {
                        line.move_to(p)
                    } else if dashed {
                        let height = y(values[i - 1]);
                        let n = (f32::from(step).hypot(f32::from(p.y - height)) / 9.)
                            .ceil()
                            .max(1.) as usize;
                        let at = |k: f32| point(p.x - step + step * k, height + (p.y - height) * k);
                        for j in 0..n {
                            line.move_to(at(j as f32 / n as f32));
                            line.line_to(at((j as f32 + 0.55) / n as f32));
                        }
                    } else {
                        line.line_to(p)
                    }
                    if values.len() == 1 || (!dashed && now.len() <= 31) {
                        w.paint_quad(
                            fill(
                                Bounds::new(
                                    point(p.x - px(3.), p.y - px(3.)),
                                    size(px(6.), px(6.)),
                                ),
                                rgb(color),
                            )
                            .corner_radii(px(3.)),
                        );
                    }
                }
                if values.len() > 1
                    && let Ok(path) = line.build()
                {
                    w.paint_path(path, rgb(color));
                }
            }
        },
    )
    .w_full()
    .h(px(146.))
}
pub fn trend(values: Vec<i128>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let low = values.iter().copied().min().unwrap_or(0).min(0);
            let high = values.iter().copied().max().unwrap_or(0).max(0);
            let y = |v: i128| {
                b.top()
                    + px(5.)
                    + (b.size.height - px(10.)) * ((high - v) as f32 / (high - low).max(1) as f32)
            };
            let zero = y(0);
            w.paint_quad(fill(
                Bounds::new(point(b.left(), zero), size(b.size.width, px(1.))),
                rgb(crate::theme::MUTED),
            ));
            let mut line = PathBuilder::stroke(px(2.));
            let step = b.size.width / (values.len().saturating_sub(1).max(1) as f32);
            for (i, &v) in values.iter().enumerate() {
                let p = point(b.left() + step * i as f32, y(v));
                if i == 0 {
                    line.move_to(p)
                } else {
                    line.line_to(p)
                }
                if values.len() == 1 {
                    w.paint_quad(
                        fill(
                            Bounds::new(
                                point(b.center().x - px(3.), p.y - px(3.)),
                                size(px(6.), px(6.)),
                            ),
                            rgb(0x608cff),
                        )
                        .corner_radii(px(3.)),
                    );
                }
            }
            if values.len() > 1
                && let Ok(path) = line.build()
            {
                w.paint_path(path, rgb(0x608cff));
            }
        },
    )
    .w_full()
    .h(px(120.))
}
pub fn bars(values: Vec<i128>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let low = values.iter().copied().min().unwrap_or(0).min(0);
            let high = values.iter().copied().max().unwrap_or(0).max(0);
            let span = (high - low).max(1) as f32;
            let y = |fraction: f32| b.origin.y + px(6.) + (b.size.height - px(12.)) * fraction;
            let zero = y(high as f32 / span);
            let mut grid = PathBuilder::stroke(px(1.));
            for n in 0..=4 {
                let h = y(n as f32 / 4.);
                grid.move_to(point(b.left(), h));
                grid.line_to(point(b.right(), h));
            }
            if let Ok(p) = grid.build() {
                w.paint_path(p, rgb(crate::theme::LINE));
            }
            w.paint_quad(fill(
                Bounds::new(point(b.left(), zero), size(b.size.width, px(1.))),
                rgb(crate::theme::MUTED),
            ));
            let slot = b.size.width / values.len().max(1) as f32;
            for (i, v) in values.into_iter().enumerate() {
                if v == 0 {
                    continue;
                }
                let top = y((high - v) as f32 / span);
                let (origin, height, color) = if v < 0 {
                    (zero, top - zero, 0x4dd0b8)
                } else {
                    (top, zero - top, 0x608cff)
                };
                let rect = Bounds::new(
                    point(b.left() + slot * (i as f32 + 0.18), origin),
                    size(slot * 0.64, height.max(px(1.))),
                );
                w.paint_quad(fill(rect, rgb(color)).corner_radii(px(2.)));
            }
        },
    )
    .w_full()
    .h(px(205.))
}
