use crate::{ApplyMotion as _, motion, theme};
use gpui::{prelude::*, *};
use gpui_widgets::Popover;
use std::rc::Rc;
type Date = (i32, u32, u32);
type Month = (i32, u32);
fn grid((y, m): Month) -> (u32, u32) {
    let leap = y % 400 == 0 || (y % 4 == 0 && y % 100 != 0);
    let lengths = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let prev = (y - 1) as u32;
    let start = 365 * prev + prev / 4 - prev / 100
        + prev / 400
        + lengths[..m as usize - 1].iter().sum::<u32>();
    (start % 7, lengths[m as usize - 1])
}
pub(super) fn adjacent((y, m, d): Date, next: bool) -> Date {
    let last = grid((y, m)).1;
    match (next, m, d) {
        (true, _, _) if d < last => (y, m, d + 1),
        (true, 12, _) if y == 9999 => (y, m, d),
        (true, 12, _) => (y + 1, 1, 1),
        (true, _, _) => (y, m + 1, 1),
        (false, _, _) if d > 1 => (y, m, d - 1),
        (false, 1, _) if y == 1 => (y, m, d),
        (false, 1, _) => (y - 1, 12, 31),
        (false, _, _) => (y, m - 1, grid((y, m - 1)).1),
    }
}
#[core::prelude::v1::test]
fn adjacent_days_respect_calendar_limits() {
    for (a, b) in [
        ((2024, 2, 29), (2024, 3, 1)),
        ((1900, 2, 28), (1900, 3, 1)),
        ((2025, 12, 31), (2026, 1, 1)),
        ((2024, 2, 28), (2024, 2, 29)),
    ] {
        assert_eq!(adjacent(a, true), b);
        assert_eq!(adjacent(b, false), a);
    }
    assert_eq!(adjacent((1, 1, 1), false), (1, 1, 1));
    assert_eq!(adjacent((9999, 12, 31), true), (9999, 12, 31));
}
pub(super) fn local_day() -> Option<Date> {
    rusqlite::Connection::open_in_memory().ok()?.query_row("SELECT strftime('%Y','now','localtime')+0,strftime('%m','now','localtime')+0,strftime('%d','now','localtime')+0",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).ok()
}
pub fn picker(
    id: &'static str,
    value: Option<Date>,
    month: Option<Month>,
    open: bool,
    clear: bool,
    navigate: impl Fn(&Month, &mut Window, &mut App) + 'static,
    select: impl Fn(&Option<Date>, &mut Window, &mut App) + 'static,
) -> Popover {
    let trigger = div()
        .w_full()
        .h(px(32.))
        .px_2()
        .flex()
        .items_center()
        .justify_between()
        .child(
            value
                .map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"))
                .unwrap_or_else(|| "选择日期".into()),
        )
        .child("▾");
    let mut panel = div()
        .flex()
        .flex_col()
        .gap_1()
        .bg(rgb(crate::theme::SURFACE))
        .text_color(rgb(crate::theme::INK));
    if open {
        let today = local_day();
        let (y, m) = month
            .or_else(|| value.or(today).map(|(y, m, _)| (y, m)))
            .unwrap_or((1970, 1));
        let navigate = Rc::new(navigate);
        let select = Rc::new(select);
        let action = |key: usize, label: String| {
            div()
                .id((id, key))
                .debug_selector(move || format!("{id}-day-{key}"))
                .cursor_pointer()
                .rounded_md()
                .flex()
                .items_center()
                .justify_center()
                .h(px(30.))
                .px_1()
                .child(label)
        };
        let mut header = div().flex().items_center().justify_between();
        for (key, delta, label) in [
            (50, -12, "上年"),
            (51, -1, "上月"),
            (52, 1, "下月"),
            (53, 12, "下年"),
        ] {
            if delta == 1 {
                header = header.child(format!("{y}年{m}月"));
            }
            let n = y * 12 + m as i32 - 1 + delta;
            let go = navigate.clone();
            let btn = action(key, label.into());
            header = header.child(if (12..120000).contains(&n) {
                btn.on_click(move |_, w, cx| go(&(n / 12, (n % 12 + 1) as u32), w, cx))
                    .apply(motion::quiet)
                    .into_any_element()
            } else {
                btn.opacity(0.4).into_any_element()
            });
        }
        panel = panel.child(header).child(
            div().flex().children(
                ["一", "二", "三", "四", "五", "六", "日"]
                    .map(|s| div().w(px(40.)).text_center().child(s)),
            ),
        );
        let (offset, count) = grid((y, m));
        for week in 0..(offset + count).div_ceil(7) {
            let mut row = div().flex();
            for col in 0..7 {
                let index = week * 7 + col;
                if index < offset || index >= offset + count {
                    row = row.child(div().w(px(40.)));
                    continue;
                }
                let d = index - offset + 1;
                let date = Some((y, m, d));
                let change = select.clone();
                row = row.child(
                    action(d as usize, d.to_string())
                        .w(px(40.))
                        .when(value == date, |s| s.bg(rgb(crate::theme::SELECTED)))
                        .when(today == date, |s| {
                            s.border_1().border_color(rgb(crate::theme::BRAND))
                        })
                        .on_click(move |_, w, cx| change(&date, w, cx))
                        .apply(|el| {
                            motion::feedback(
                                el,
                                if value == date {
                                    theme::SELECTED
                                } else {
                                    theme::SURFACE
                                },
                            )
                        }),
                );
            }
            panel = panel.child(row);
        }
        let mut footer = div().flex().justify_between();
        if today.is_some() {
            let change = select.clone();
            footer = footer.child(
                action(60, "今天".into())
                    .on_click(move |_, w, cx| change(&today, w, cx))
                    .apply(motion::quiet),
            );
        }
        if clear {
            footer = footer.child(
                action(61, "清空".into())
                    .on_click(move |_, w, cx| select(&None, w, cx))
                    .apply(motion::quiet),
            );
        }
        panel = panel.child(footer);
    }
    Popover::new(id, trigger, panel).width(px(320.)).open(open)
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn month_start_is_monday_based() {
    assert_eq!(grid((2026, 12)), (1, 31));
    assert_eq!(grid((2000, 2)), (1, 29));
    assert_eq!(grid((1900, 2)), (3, 28));
    assert_eq!(grid((2024, 9)), (6, 30));
}
