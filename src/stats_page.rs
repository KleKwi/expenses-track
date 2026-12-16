use super::*;
use expenses_track::storage::statistics::{Period, Report};
#[derive(Default)]
pub(super) struct Stats {
    pub message: String,
    epoch: u64,
    period: Option<Period>,
    yoy: bool,
    data: Option<Report>,
}
fn change(now: i128, prior: i128) -> String {
    if prior <= 0 {
        return "对比期无正值".into();
    }
    format!("{:+.1}%", (now - prior) as f64 * 100. / prior as f64)
}
impl Desktop {
    pub(super) fn load_stats(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.stats;
        s.epoch += 1;
        let epoch = s.epoch;
        s.data = None;
        s.message = "正在读取统计…".into();
        cx.notify();
        let Some(rx) = self.worker.as_ref().and_then(|w| {
            w.statistics(s.period.clone().unwrap_or(Period::Month), None, s.yoy)
                .ok()
        }) else {
            s.message = "统计暂不可用".into();
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { rx.recv().ok().and_then(Result::ok) });
        cx.spawn(async move |view, cx| {
            let data = task.await;
            let _ = view.update(cx, |this, cx| {
                if this.page != Page::Statistics || this.stats.epoch != epoch {
                    return;
                }
                this.stats.message = if data.is_some() {
                    String::new()
                } else {
                    "统计查询失败，请重新选择周期".into()
                };
                this.stats.data = data;
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn stats_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.stats;
        let mut tabs = div().flex().flex_wrap().gap_2().items_center();
        for (i, (title, p)) in [
            ("本周", Period::Week),
            ("本月", Period::Month),
            ("上月", Period::LastMonth),
            ("本年", Period::Year),
            ("上年", Period::LastYear),
        ]
        .into_iter()
        .enumerate()
        {
            let active = s.period.as_ref().unwrap_or(&Period::Month) == &p;
            tabs = tabs.child(
                div()
                    .id(("period", i))
                    .role(gpui::Role::Button)
                    .aria_label(title)
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .bg(rgb(if active {
                        theme::SELECTED
                    } else {
                        theme::SURFACE
                    }))
                    .cursor_pointer()
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.stats.period = Some(p.clone());
                        this.load_stats(cx)
                    })),
            );
        }
        let mut body = div()
            .id("statistics-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let Some(r) = &s.data else {
            return body.child(tabs);
        };
        let m = &r.totals;
        let b = &r.comparison;
        let days = i128::from(r.current.days);
        let balance = m.income - m.expense;
        tabs = tabs.child(div().text_color(rgb(theme::MUTED)).child(format!(
            "{} — {}  ·  对比 {} — {}",
            r.current.start, r.current.end, r.previous.start, r.previous.end
        )));
        let mut cards = div().mt_3().flex().flex_wrap().gap_3();
        for (title, fen, hint) in [
            ("净支出", m.expense, change(m.expense, b.expense)),
            ("收入", m.income, change(m.income, b.income)),
            (
                "结余",
                balance,
                if m.income > 0 {
                    format!("储蓄率 {:.1}%", 100. * balance as f64 / m.income as f64)
                } else {
                    "储蓄率 —".into()
                },
            ),
            (
                "日均净支出",
                (m.expense + m.expense.signum() * (days / 2)) / days,
                format!("按 {days} 个自然日计算"),
            ),
        ] {
            cards = cards.child(
                div()
                    .flex_1()
                    .min_w(px(202.))
                    .bg(rgb(theme::SURFACE))
                    .rounded_lg()
                    .p_4()
                    .child(title)
                    .child(
                        div()
                            .my_2()
                            .text_size(px(23.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(yuan(fen)),
                    )
                    .child(div().text_color(rgb(theme::MUTED)).child(hint)),
            );
        }
        body = body.child(tabs).child(cards);
        body
    }
}
