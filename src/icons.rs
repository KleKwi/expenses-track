use gpui::{prelude::*, *};
#[derive(Clone, Copy)]
pub enum Icon {
    Wallet,
    Grid,
    Receipt,
    Upload,
    Settings,
    Desktop,
}
pub fn icon(kind: Icon, ink: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let lines: &[&[(i8, i8)]] = match kind {
                Icon::Wallet => &[
                    &[
                        (15, 6),
                        (15, 3),
                        (3, 3),
                        (2, 4),
                        (2, 14),
                        (3, 15),
                        (16, 15),
                        (16, 6),
                        (2, 6),
                    ],
                    &[(16, 9), (12, 9), (11, 10), (11, 11), (12, 12), (16, 12)],
                ],
                Icon::Grid => &[
                    &[(3, 3), (7, 3), (7, 7), (3, 7), (3, 3)],
                    &[(11, 3), (15, 3), (15, 7), (11, 7), (11, 3)],
                    &[(3, 11), (7, 11), (7, 15), (3, 15), (3, 11)],
                    &[(11, 11), (15, 11), (15, 15), (11, 15), (11, 11)],
                ],
                Icon::Receipt => &[
                    &[
                        (4, 16),
                        (4, 2),
                        (14, 2),
                        (14, 16),
                        (11, 14),
                        (9, 16),
                        (7, 14),
                        (4, 16),
                    ],
                    &[(6, 6), (12, 6)],
                    &[(6, 9), (12, 9)],
                ],
                Icon::Upload => &[
                    &[(2, 11), (2, 15), (16, 15), (16, 11)],
                    &[(9, 12), (9, 2)],
                    &[(4, 7), (9, 2), (14, 7)],
                ],
                Icon::Settings => &[
                    &[
                        (7, 2),
                        (11, 2),
                        (12, 4),
                        (15, 5),
                        (16, 8),
                        (14, 10),
                        (15, 13),
                        (12, 15),
                        (10, 14),
                        (8, 16),
                        (5, 15),
                        (5, 13),
                        (2, 11),
                        (2, 7),
                        (5, 6),
                        (5, 4),
                        (7, 2),
                    ],
                    &[(7, 8), (9, 7), (11, 8), (11, 10), (9, 11), (7, 10), (7, 8)],
                ],
                Icon::Desktop => &[
                    &[(2, 3), (16, 3), (16, 13), (2, 13), (2, 3)],
                    &[(9, 13), (9, 16)],
                    &[(5, 16), (13, 16)],
                ],
            };
            for line in lines {
                let mut path = PathBuilder::stroke(px(1.45));
                for (i, &(x, y)) in line.iter().enumerate() {
                    let p = b.origin + point(px(x as f32), px(y as f32));
                    if i == 0 {
                        path.move_to(p)
                    } else {
                        path.line_to(p)
                    }
                }
                if let Ok(p) = path.build() {
                    w.paint_path(p, rgb(ink))
                }
            }
        },
    )
    .size(px(18.))
    .flex_none()
}
