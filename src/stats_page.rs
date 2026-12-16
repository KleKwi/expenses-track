use super::*;
use expenses_track::storage::statistics::{Period, Report};
#[derive(Default)]
pub(super) struct Stats {
    pub message: String,
    epoch: u64,
    selection: Option<(Filter, i128)>,
    editing: bool,
    dates: [Option<(i32, u32, u32)>; 2],
    months: [Option<(i32, u32)>; 2],
    menu: Option<usize>,
    period: Option<Period>,
    yoy: bool,
    data: Option<Report>,
}
impl Stats {
    fn begin_dates(&mut self) {
        let parse = |s: &str| {
            Some((
                s[..4].parse().ok()?,
                s[5..7].parse().ok()?,
                s[8..].parse().ok()?,
            ))
        };
        self.dates = match (&self.period, &self.data) {
            (Some(Period::Custom(a, b)), _) => [parse(a), parse(b)],
            (_, Some(r)) => [parse(&r.current.start), parse(&r.current.end)],
            _ => [calendar::local_day(); 2],
        };
        self.editing = true;
        self.months = [None; 2];
        self.menu = None;
    }
    fn chosen(&self) -> Option<Period> {
        let [Some(a), Some(b)] = self.dates else {
            return None;
        };
        let date = |(y, m, d)| format!("{y:04}-{m:02}-{d:02}");
        (a <= b).then(|| Period::Custom(date(a), date(b)))
    }
}
#[core::prelude::v1::test]
fn date_edits_are_staged() {
    let mut s = Stats {
        period: Some(Period::Custom("2024-02-29".into(), "2024-02-29".into())),
        ..Default::default()
    };
    s.begin_dates();
    assert_eq!(s.chosen(), s.period);
    s.dates[0] = Some((2024, 3, 1));
    assert_eq!(s.chosen(), None);
    s.begin_dates();
    assert_eq!(s.chosen(), s.period);
}
fn ranked<K>(map: &std::collections::BTreeMap<K, i128>) -> Vec<(&K, i128)> {
    let mut rows: Vec<_> = map.iter().map(|(k, v)| (k, *v)).collect();
    rows.sort_by_key(|(_, v)| std::cmp::Reverse(*v));
    rows
}
fn share(value: i128, total: i128) -> String {
    if value <= 0 || total == 0 {
        return "—".into();
    }
    let tenths = (value * 1000 + total / 2) / total;
    format!("{}.{:01}%", tenths / 10, tenths % 10)
}
#[core::prelude::v1::test]
fn refund_categories_remain_visible_without_negative_arcs() {
    let map = std::collections::BTreeMap::from([("a", -50), ("b", 100), ("c", 200)]);
    let rows = ranked(&map);
    assert_eq!(rows[2].1, -50);
    assert_eq!(share(rows[0].1, 300), "66.7%");
    assert_eq!(share(-50, 300), "—");
    assert_eq!(share(0, 0), "—");
}
fn series(
    span: &expenses_track::storage::statistics::Span,
    daily: &std::collections::BTreeMap<String, i128>,
    monthly: bool,
) -> (Vec<String>, Vec<i128>) {
    let mut labels = vec![];
    let mut values = vec![];
    let mut y = span.start[..4].parse::<i32>().unwrap();
    let mut m = span.start[5..7].parse::<u32>().unwrap();
    let mut d = span.start[8..].parse::<u32>().unwrap();
    loop {
        let key = format!("{y:04}-{m:02}-{d:02}");
        if key > span.end {
            break;
        }
        if monthly {
            let end = format!("{y:04}-{m:02}-31").min(span.end.clone());
            labels.push(format!("{m}月"));
            values.push(daily.range(key..=end).map(|(_, v)| *v).sum());
            if m == 12 {
                y += 1;
                m = 1
            } else {
                m += 1
            }
            d = 1;
            if y > 9999 {
                break;
            }
        } else {
            labels.push(format!("{m}/{d}"));
            values.push(*daily.get(&key).unwrap_or(&0));
            if key == span.end {
                break;
            }
            (y, m, d) = calendar::adjacent((y, m, d), true);
        }
    }
    (labels, values)
}
#[core::prelude::v1::test]
fn signed_leap_series() {
    let span = expenses_track::storage::statistics::Span {
        start: "2024-02-28".into(),
        end: "2024-03-01".into(),
        days: 3,
    };
    let daily =
        std::collections::BTreeMap::from([("2024-02-29".into(), -5), ("2024-03-01".into(), 3)]);
    assert_eq!(series(&span, &daily, false).1, [0, -5, 3]);
    assert_eq!(series(&span, &daily, true).1, [-5, 3]);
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
        s.selection = None;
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
                        this.stats.editing = false;
                        this.stats.menu = None;
                        this.stats.period = Some(p.clone());
                        this.load_stats(cx)
                    })),
            );
        }
        tabs = tabs.child(
            div()
                .id("stats-custom")
                .role(gpui::Role::Button)
                .aria_label("自定义日期")
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .bg(rgb(
                    if s.editing || matches!(s.period, Some(Period::Custom(..))) {
                        theme::SELECTED
                    } else {
                        theme::SURFACE
                    },
                ))
                .child("自定义")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stats.begin_dates();
                    cx.notify()
                })),
        );
        if s.editing {
            let mut controls = div().w_full().flex().flex_wrap().gap_2().items_center();
            for i in 0..2 {
                let picker = calendar::picker(
                    if i == 0 { "stats-from" } else { "stats-to" },
                    s.dates[i],
                    s.months[i],
                    s.menu == Some(i),
                    false,
                    cx.listener(move |this, m: &(i32, u32), _, cx| {
                        this.stats.months[i] = Some(*m);
                        cx.notify()
                    }),
                    cx.listener(move |this, d: &Option<(i32, u32, u32)>, _, cx| {
                        this.stats.dates[i] = *d;
                        this.stats.months[i] = None;
                        this.stats.menu = None;
                        cx.notify()
                    }),
                )
                .on_open_change(cx.listener(move |this, b: &bool, _, cx| {
                    if *b {
                        this.stats.menu = Some(i)
                    } else if this.stats.menu == Some(i) {
                        this.stats.menu = None
                    }
                    cx.notify()
                }));
                controls = controls
                    .child(if i == 0 { "从" } else { "至" })
                    .child(div().w(px(170.)).child(picker));
            }
            controls = controls.child(
                div()
                    .id("stats-cancel")
                    .role(gpui::Role::Button)
                    .aria_label("取消日期修改")
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .child("取消")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stats.editing = false;
                        this.stats.menu = None;
                        cx.notify()
                    })),
            );
            if s.chosen().is_some() {
                controls = controls.child(
                    div()
                        .id("stats-apply")
                        .role(gpui::Role::Button)
                        .aria_label("应用日期")
                        .bg(rgb(theme::PRIMARY))
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .cursor_pointer()
                        .child("应用")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(p) = this.stats.chosen() {
                                this.stats.period = Some(p);
                                this.stats.editing = false;
                                this.stats.menu = None;
                                this.load_stats(cx)
                            }
                        })),
                )
            } else {
                controls = controls.child(
                    div()
                        .text_color(rgb(theme::ERROR))
                        .child("请选择有效区间，开始日期不能晚于结束日期"),
                )
            }
            tabs = tabs.child(controls);
        }
        let mut body = div()
            .id("statistics-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let Some(r) = &s.data else {
            return body.child(tabs).into_any_element();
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
        let yearly = matches!(s.period, Some(Period::Year | Period::LastYear));
        let monthly = yearly || r.current.days > 62;
        let (labels, now) = series(&r.current, &m.daily, monthly);
        let (_, mut prior) = series(&r.previous, &b.daily, monthly);
        let trimmed = prior.len() > now.len();
        prior.truncate(now.len());
        let low = now.iter().chain(&prior).copied().min().unwrap_or(0).min(0);
        let high = now.iter().chain(&prior).copied().max().unwrap_or(0).max(1);
        let mut header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(if monthly {
                "每月净支出"
            } else {
                "每日净支出"
            })
            .child(div().text_color(rgb(theme::BRAND)).child("━━ 本期"))
            .child(div().text_color(rgb(theme::MUTED)).child(if trimmed {
                format!("┄ 对比期（仅绘前 {} 个点）", now.len())
            } else {
                "┄ 对比期".into()
            }))
            .child(div().flex_1());
        if !yearly {
            for (i, title) in ["环比", "同比"].into_iter().enumerate() {
                header = header.child(
                    div()
                        .id(("compare", i))
                        .role(gpui::Role::Button)
                        .aria_label(title)
                        .cursor_pointer()
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(if s.yoy == (i == 1) {
                            theme::SELECTED
                        } else {
                            theme::NAV
                        }))
                        .child(title)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.stats.yoy = i == 1;
                            this.load_stats(cx)
                        })),
                );
            }
        }
        let mut axis = div()
            .flex()
            .justify_between()
            .text_xs()
            .text_color(rgb(theme::MUTED));
        let n = labels.len().min(6);
        for i in 0..n {
            axis = axis.child(labels[i * (labels.len() - 1) / (n - 1).max(1)].clone());
        }
        let scale = div()
            .flex()
            .flex_col()
            .h(px(146.))
            .justify_between()
            .text_xs()
            .text_color(rgb(theme::MUTED))
            .child(yuan(high))
            .child(yuan((high + low) / 2))
            .child(yuan(low));
        let chart = div()
            .mt_3()
            .p_4()
            .rounded_lg()
            .bg(rgb(theme::SURFACE))
            .child(header)
            .child(
                div().mt_3().flex().gap_3().child(scale).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(charts::comparison(now, prior, low, high))
                        .child(axis),
                ),
            )
            .child(div().mt_3().text_color(rgb(theme::MUTED)).child(format!(
                "单笔最高 {}　　退款 {}　　收支及退款 {} 笔　　净支出已扣退款，不含内部转账",
                yuan(r.highest.into()),
                yuan(m.refunds),
                m.count
            )));
        let cats = ranked(&m.categories);
        let values: Vec<_> = cats.iter().map(|(_, v)| (*v).max(0)).collect();
        let total = values.iter().sum::<i128>();
        let panel = |title: &'static str, hint: &'static str| {
            div()
                .min_w(px(340.))
                .flex_1()
                .p_4()
                .rounded_lg()
                .bg(rgb(theme::SURFACE))
                .child(
                    div()
                        .mb_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(title)
                        .child(div().text_xs().text_color(rgb(theme::MUTED)).child(hint)),
                )
        };
        let list = |id: &'static str| {
            div()
                .id(id)
                .flex_1()
                .min_w(px(258.))
                .h(px(204.))
                .overflow_y_scroll()
        };
        let row = || div().flex().items_center().gap_2().h(px(34.)).text_sm();
        let name = |text: String| div().flex_1().min_w_0().truncate().child(text);
        let empty = || {
            div()
                .py_4()
                .text_color(rgb(theme::MUTED))
                .child("本期暂无支出或退款")
        };
        let selectable =
            |i: usize, category: Option<String>, merchant: Option<String>, amount: i128| {
                let label = category
                    .clone()
                    .or_else(|| merchant.clone())
                    .unwrap_or_else(|| "未填写商户".into());
                let filter = Filter {
                    start: Some(r.current.start.clone()),
                    end: Some(r.current.end.clone()),
                    income: Some(false),
                    merchant: if category.is_none() {
                        Some(merchant.unwrap_or_default())
                    } else {
                        None
                    },
                    category,
                    ..Default::default()
                };
                let id = if filter.category.is_some() {
                    "stats-cat"
                } else {
                    "stats-shop"
                };
                let epoch = s.epoch;
                row()
                    .id((id, i))
                    .role(gpui::Role::Button)
                    .aria_label(format!("查看{}净支出{}", label, yuan(amount)))
                    .cursor_pointer()
                    .hover(|el| el.bg(rgb(theme::SELECTED)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.stats.epoch == epoch {
                            this.stats.selection = Some((filter.clone(), amount));
                            cx.notify()
                        }
                    }))
            };
        let mut legend = list("stats-categories");
        for (i, (cat, v)) in cats.iter().enumerate() {
            legend = legend.child(
                selectable(i, Some((*cat).clone()), None, *v)
                    .child(div().size(px(9.)).rounded_full().bg(rgb(charts::color(i))))
                    .child(name((*cat).clone()))
                    .child(yuan(*v))
                    .child(
                        div()
                            .w(px(58.))
                            .text_right()
                            .text_color(rgb(theme::MUTED))
                            .child(share(*v, total)),
                    )
                    .child("›"),
            );
        }
        let mut category = panel(
            "支出分类",
            if total == m.expense {
                "净额 / 占比"
            } else {
                "占比按正净额合计计算"
            },
        );
        if cats.is_empty() {
            category = category.child(empty())
        } else {
            let center = div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child("净支出"),
                )
                .child(div().text_sm().child(yuan(m.expense)));
            let ring = div()
                .relative()
                .size(px(165.))
                .when(total > 0, |el| el.child(charts::ring(values, total)))
                .child(center);
            category = category.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(ring)
                    .child(legend),
            );
        }
        let mut merchant = panel("商户排行", "按净支出排序");
        let mut merchants = list("stats-merchants");
        for (i, (key, v)) in ranked(&r.merchants).into_iter().enumerate().take(6) {
            merchants = merchants.child(
                selectable(i, None, key.clone(), v)
                    .child(
                        div()
                            .text_color(rgb(theme::BRAND))
                            .child(format!("{:02}", i + 1)),
                    )
                    .child(name(key.clone().unwrap_or_else(|| "未填写商户".into())))
                    .child(yuan(v))
                    .child("›"),
            );
        }
        if r.merchants.is_empty() {
            merchant = merchant.child(empty())
        } else {
            merchant = merchant.child(merchants)
        }
        body = body.child(tabs).child(cards).child(chart).child(
            div()
                .mt_3()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(category)
                .child(merchant),
        );
        let mut panel = div().flex().flex_col().flex_1().min_h_0().child(body);
        if let Some((filter, amount)) = &s.selection {
            let label = filter
                .category
                .as_ref()
                .or(filter.merchant.as_ref())
                .filter(|v| !v.is_empty())
                .map(String::as_str)
                .unwrap_or("未填写商户");
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .bg(rgb(theme::SELECTED))
                    .child(div().flex_1().min_w_0().truncate().child(format!(
                        "{} · {} — {}",
                        label, r.current.start, r.current.end
                    )))
                    .child(format!("净支出 {}", yuan(*amount)))
                    .child(
                        div()
                            .id("stats-close")
                            .role(gpui::Role::Button)
                            .aria_label("关闭")
                            .cursor_pointer()
                            .child("关闭")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stats.selection = None;
                                cx.notify()
                            })),
                    )
                    .child(
                        div()
                            .id("stats-open")
                            .role(gpui::Role::Button)
                            .aria_label("查看账单")
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(theme::PRIMARY))
                            .child("查看账单 →")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.busy
                                    || this.draft.is_some()
                                    || this.worker.is_none()
                                    || this.page != Page::Statistics
                                {
                                    return;
                                }
                                if let Some((filter, _)) = this.stats.selection.take() {
                                    this.apply_answer_filter(filter, cx);
                                    this.navigate(Page::Ledger, cx)
                                }
                            })),
                    ),
            );
        }
        panel.into_any_element()
    }
}
