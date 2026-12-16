#![cfg_attr(windows, windows_subsystem = "windows")]

mod assistant;
mod bulk;
mod charts;
mod diagnostics;
mod icons;
mod stats_page;
use icons::{Icon, icon};
mod composer;
mod motion;
mod trash;
trait ApplyMotion: IntoElement + Sized {
    fn apply<T: IntoElement>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl<T: IntoElement> ApplyMotion for T {}

// Windows translates these hit regions into caption messages, including WM_CLOSE.
fn title_bar(maximized: bool) -> impl IntoElement {
    use gpui::WindowControlArea::{Close, Drag, Max, Min};
    let mut bar = div()
        .flex()
        .w_full()
        .flex_shrink_0()
        .h(px(34.))
        .bg(rgb(theme::NAV))
        .text_color(rgb(theme::INK))
        .child(
            div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .px_4()
                .text_xs()
                .debug_selector(|| "win-drag".into())
                .window_control_area(Drag)
                .child("小账本"),
        );
    for (id, label, glyph, area) in [
        ("win-min", "最小化", "─", Min),
        (
            "win-max",
            if maximized { "还原" } else { "最大化" },
            if maximized { "❐" } else { "□" },
            Max,
        ),
        ("win-close", "关闭", "×", Close),
    ] {
        bar = bar.child(
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(label)
                .w(px(46.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .debug_selector(move || id.into())
                .window_control_area(area)
                .child(glyph)
                .apply(|el| {
                    motion::button(
                        "caption",
                        el,
                        theme::NAV,
                        if id == "win-close" {
                            0xc42b36
                        } else {
                            theme::LINE
                        },
                        theme::SELECTED,
                    )
                }),
        );
    }
    bar
}
fn transaction_summary(merchant: Option<&str>, note: &str) -> String {
    match merchant {
        Some(name) if note.is_empty() => name.to_owned(),
        Some(name)
            if note != name
                && !note
                    .strip_prefix(name)
                    .is_some_and(|tail| tail.starts_with(" · ")) =>
        {
            format!("{name} · {note}")
        }
        _ => note.to_owned(),
    }
}
#[cfg(test)]
mod summary_tests {
    use super::transaction_summary;
    #[test]
    fn transaction_summary_preserves_distinct_notes() {
        assert_eq!(transaction_summary(None, "午餐"), "午餐");
        assert_eq!(transaction_summary(Some("店"), ""), "店");
        assert_eq!(transaction_summary(Some("店"), "店 · 茶"), "店 · 茶");
        assert_eq!(transaction_summary(Some("店"), "店外取餐"), "店 · 店外取餐");
    }
}
fn yuan(fen: i128) -> String {
    let n = fen.unsigned_abs();
    let mut whole = (n / 100).to_string();
    for i in (1..whole.len()).rev().skip(2).step_by(3) {
        whole.insert(i, ',');
    }
    format!(
        "{}¥{}.{:02}",
        if fen < 0 { "−" } else { "" },
        whole,
        n % 100
    )
}
#[cfg(test)]
mod currency_tests {
    use super::yuan;
    #[test]
    fn grouped_yuan_preserves_cents() {
        for (fen, expected) in [
            (0, "¥0.00"),
            (99999, "¥999.99"),
            (100000, "¥1,000.00"),
            (-2500002345, "−¥25,000,023.45"),
            (
                i128::MIN,
                "−¥1,701,411,834,604,692,317,316,873,037,158,841,057.28",
            ),
        ] {
            assert_eq!(yuan(fen), expected);
        }
    }
}
mod entry;
mod export_page;
mod import_page;
mod input;
mod input_probe;
mod settings;
mod theme;
use expenses_track::Page;
use gpui::{prelude::*, *};

const SAMPLE_SIZE: usize = 10_000;
fn sample_label(index: usize) -> String {
    format!("模拟交易 {:05}　·　餐饮", index + 1)
}

#[cfg(test)]
mod tests {
    use super::{SAMPLE_SIZE, sample_label};
    #[test]
    fn sample_labels_cover_visible_range() {
        let labels: Vec<_> = (9998..SAMPLE_SIZE).map(sample_label).collect();
        assert_eq!(
            labels,
            ["模拟交易 09999　·　餐饮", "模拟交易 10000　·　餐饮"]
        );
    }
}
use expenses_track::storage::{Catalog, Filter};
use expenses_track::storage::{Change, Failure, Row, Worker};
mod calendar;
use gpui_widgets::{Select, TextInput};
struct Filters {
    keyword: Entity<TextInput>,
    dates: [Option<(i32, u32, u32)>; 2],
    months: [Option<(i32, u32)>; 2],
    menu: Option<usize>,
    category: usize,
    kind: usize,
    source: usize,
}
impl Filters {
    fn new(cx: &mut Context<Desktop>) -> Self {
        Self {
            keyword: cx.new(input::ime_input),
            dates: [None; 2],
            months: [None; 2],
            menu: None,
            category: 0,
            kind: 0,
            source: 0,
        }
    }
}
#[derive(Default)]
struct OverlayMotion {
    assistant: motion::Reveal,
    entry: motion::Reveal,
    outgoing: Option<entry::Draft>,
}
#[derive(Default)]
struct KeyHints {
    assistant_return: Option<FocusHandle>,
    root: Option<FocusHandle>,
    visible: bool,
    timer: Option<Task<()>>,
    activation: Option<Subscription>,
}
impl Desktop {
    fn hints(&self) -> bool {
        self.keys.visible && self.draft.is_none() && !self.busy && !self.preview()
    }
    fn refresh_hints(&mut self, down: bool, cx: &mut Context<Self>) {
        if !down {
            self.hold_ctrl(false, cx);
        } else if !self.keys.visible {
            self.keys.visible = true;
            cx.notify();
        }
    }
    fn hold_ctrl(&mut self, down: bool, cx: &mut Context<Self>) {
        if !down {
            self.keys.timer = None;
            if std::mem::take(&mut self.keys.visible) {
                cx.notify()
            }
            return;
        }
        if self.keys.timer.is_some() || self.keys.visible {
            return;
        }
        let delay = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(350));
        self.keys.timer = Some(cx.spawn(async move |this, cx| {
            delay.await;
            // 页面切换会重建焦点路径，不能依赖原节点一定收到 Ctrl 松开事件。
            #[cfg(all(windows, not(test)))]
            loop {
                #[link(name = "user32")]
                unsafe extern "system" {
                    fn GetKeyState(key: i32) -> i16;
                }
                // SAFETY: VK_CONTROL 是有效虚拟键；在 UI 线程读取本消息队列的状态。
                let down = unsafe { GetKeyState(0x11) } < 0;
                if this.update(cx, |s, cx| s.refresh_hints(down, cx)).is_err() || !down {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(40))
                    .await;
            }
            #[cfg(any(not(windows), test))]
            let _ = this.update(cx, |s, cx| s.refresh_hints(true, cx));
        }));
    }
}
trait KeyTip: ParentElement + Styled + Sized {
    fn tip(self, show: bool, key: &'static str) -> Self {
        if !show || key.is_empty() {
            return self;
        }
        // Preserve absolute anchors such as the floating assistant.
        self.child(
            div()
                .absolute()
                .right(px(0.))
                .top(px(-10.))
                .whitespace_nowrap()
                .rounded_md()
                .px_1()
                .text_size(px(11.))
                .line_height(px(16.))
                .bg(rgb(0xffda85))
                .text_color(rgb(0x191f2b))
                .debug_selector(move || format!("tip-{key}"))
                .child(key),
        )
    }
    fn caption(self, show: bool, text: &'static str) -> Self {
        if let Some((label, key)) = text.rsplit_once(' ')
            && (key.starts_with("Ctrl+")
                || matches!(key, "Esc" | "Enter")
                || key
                    .strip_prefix('F')
                    .is_some_and(|n| n.parse::<u8>().is_ok()))
        {
            self.child(label.trim_end_matches([' ', '·']))
                .tip(show, key)
        } else {
            self.child(text)
        }
    }
}
impl<T: ParentElement + Styled> KeyTip for T {}
struct Desktop {
    stats: stats_page::Stats,
    keys: KeyHints,
    page_motion: motion::PageFade,
    overlays: OverlayMotion,
    catalog: Catalog,
    settings: settings::Settings,
    assistant: assistant::Assistant,
    import_page: import_page::ImportPage,
    month: i32,
    overview: Option<expenses_track::storage::Matches>,
    filters: Filters,
    applied: Filter,
    bulk: bulk::Selection,
    selected_row: Option<usize>,
    ledger_scroll: (Filter, ScrollHandle),
    pages: usize,
    worker: Option<std::sync::Arc<Worker>>,
    ledger_stats: SidebarStats,
    rows: Vec<Row>,
    busy: bool,
    uncertain: bool,
    status: String,
    _entry_navigation: gpui::Subscription,
    draft: Option<entry::Draft>,
    probe: bool,
    input: Option<Entity<input_probe::InputProbe>>,
    page: Page,
}

impl Desktop {
    fn turn_ledger_page(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.busy
            || self.uncertain
            || self.worker.is_none()
            || self.draft.is_some()
            || self.page != Page::Ledger
            || self.preview()
            || self.probe
        {
            return;
        }
        let page = self.applied.page;
        if next && page + 1 < self.pages {
            self.applied.page += 1;
        } else if !next && page > 0 {
            self.applied.page -= 1;
        } else {
            return;
        }
        self.selected_row = None;
        self.filters.menu = None;
        self.request(None, cx);
    }
    fn toggle_assistant(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.uncertain
            || self.draft.is_some()
            || self.preview()
            || self.import_page.closing
        {
            return;
        }
        if let Some(previous) = self.keys.assistant_return.take() {
            self.assistant.cancel();
            w.focus(&previous, cx);
        } else {
            self.keys.assistant_return = w.focused(cx).or_else(|| self.keys.root.clone());
            w.focus(&self.assistant_focus(cx), cx);
        }
        cx.notify();
    }
    fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.busy || self.draft.is_some() {
            return;
        }
        self.switch_page(page);
        if page == Page::Statistics && !self.preview() {
            self.load_stats(cx);
        }
        if !self.preview() && matches!(page, Page::Overview | Page::Ledger) {
            self.request(None, cx);
        }
        cx.notify();
    }
    fn switch_page(&mut self, page: Page) {
        if self.keys.assistant_return.take().is_some() {
            self.assistant.cancel();
        }
        if self.page != page {
            self.assistant.cancel();
            self.settings.reset();
            self.bulk.clear();
            self.page = page;
        }
    }
    fn preview(&self) -> bool {
        self.probe || self.input.is_some()
    }
    fn request(&mut self, write: Option<Change>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }

        self.query_ledger(write, None, cx);
    }
    fn query_ledger(
        &mut self,
        write: Option<Change>,
        details: Option<Filter>,
        cx: &mut Context<Self>,
    ) {
        let saving = write.is_some();
        let restoring = matches!(write, Some(Change::RestoreDeleted { .. }));
        let purging = matches!(write, Some(Change::Purge { .. }));
        let bulk = purging || restoring || matches!(write, Some(Change::Bulk { .. }));
        let deleting = matches!(
            write,
            Some(
                Change::Delete(_)
                    | Change::Bulk {
                        category_id: None,
                        ..
                    }
            )
        );
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        let home = details.is_none() && !saving && self.page == Page::Overview;
        let filter = if let Some(filter) = &details {
            filter.clone()
        } else if home {
            Filter {
                month_offset: Some(self.month),
                ..Default::default()
            }
        } else {
            self.applied.clone()
        };
        if details.is_none() {
            self.overview = None;
        }
        let Ok(reply) = worker.query(write, filter) else {
            diagnostics::event("ERROR ledger queue unavailable");
            self.worker = None;
            self.status = "账本暂不可用，请重新启动".into();
            cx.notify();
            return;
        };
        self.busy = true;
        if details.is_none() {
            self.status = if saving {
                "正在保存…"
            } else {
                "正在查询账本…"
            }
            .into();
        }
        cx.notify();
        let task = cx.background_executor().spawn(async move { reply.recv() });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match &result {
                    Err(_) => diagnostics::event("ERROR ledger response lost"),
                    Ok(Err(Failure::Unavailable(_))) => {
                        diagnostics::event("ERROR ledger unavailable")
                    }
                    Ok(Err(Failure::Write)) => diagnostics::event("ERROR ledger write failed"),
                    Ok(Err(Failure::Refresh)) => diagnostics::event("ERROR ledger refresh failed"),
                    _ => {}
                }
                if let Ok(Ok(m)) = &result {
                    this.catalog = m.catalog.clone();
                }
                if let Some(filter) = details {
                    if this.keys.assistant_return.is_none() {
                        cx.notify();
                        return;
                    }
                    match &result {
                        Ok(Ok(m)) => {
                            if !this.assistant.check_details(m.revision) {
                                cx.notify();
                                return;
                            }
                            this.keys.assistant_return = None;
                            this.apply_answer_filter(filter, cx);
                            this.page = Page::Ledger;
                            this.assistant.message = "明细已核对".into()
                        }
                        _ => {
                            this.assistant.message = "明细读取失败，请重试".into();
                            cx.notify();
                            return;
                        }
                    }
                }
                match result {
                    Ok(Ok(result)) if home => {
                        self::Desktop::show_month(this, result);
                    }
                    Ok(Err(Failure::Refresh)) if home => {
                        this.status = "总览读取失败，请重试".into()
                    }
                    Ok(Ok(mut result)) => {
                        this.uncertain = false;
                        this.pages = result.pages();
                        this.applied.page = result.page;
                        if this.ledger_scroll.0 != this.applied {
                            this.ledger_scroll = (this.applied.clone(), ScrollHandle::new());
                        }
                        this.selected_row = None;
                        this.bulk.refresh(this.applied.clone(), &mut result);
                        this.ledger_stats = SidebarStats::from(&result);
                        this.rows = std::mem::take(&mut result.rows);
                        if saving {
                            this.finish_saved_draft();
                            this.page = Page::Ledger;
                        }
                        let prefix = if purging {
                            "已彻底删除 · "
                        } else if restoring {
                            "已恢复 · "
                        } else if deleting {
                            "已删除 · "
                        } else if saving {
                            "已保存 · "
                        } else {
                            ""
                        };

                        this.status = if result.count == 0 {
                            format!("{prefix}暂无匹配记录，可清空筛选")
                        } else {
                            format!(
                                "{prefix}共 {} 笔　收入 {}　净支出 {}",
                                result.count,
                                yuan(result.income),
                                yuan(result.expense)
                            )
                        };
                    }
                    Ok(Err(Failure::RefundConstraint)) if restoring => {
                        this.status = "未恢复：请一并选择原支出，核对分类及累计退款金额".into();
                    }
                    Ok(Err(Failure::RefundConstraint)) if bulk => {
                        this.status = "未修改任何账单：请一并选择原支出和关联退款".into();
                    }
                    Ok(Err(Failure::Conflict)) if bulk => {
                        this.bulk.clear();
                        this.status = "账单已变化，请刷新后重新选择".into();
                    }
                    Ok(Err(Failure::Conflict)) => {
                        this.uncertain = false;
                        this.status = "保存失败：记录已变更或删除，请保留草稿内容，重启核对".into();
                    }
                    Ok(Err(Failure::RefundConstraint)) if !this.uncertain => {
                        this.status = if deleting {
                            "保存失败：请先处理原单的关联退款"
                        } else {
                            "保存失败：请核对原单和分类，累计退款不能超过原单金额"
                        }
                        .into();
                    }
                    Ok(Err(Failure::Write)) if !this.uncertain => {
                        this.status = "保存失败，请检查日期、分类和磁盘空间后重试".into();
                    }
                    Ok(Err(Failure::Refresh)) if saving => {
                        this.finish_saved_draft();
                        this.uncertain = false;
                        this.rows.clear();
                        this.page = Page::Ledger;
                        this.status = "已保存，但刷新失败，请重启查看".into();
                    }
                    Ok(Err(Failure::Unavailable(msg))) => {
                        this.worker = None;
                        this.status = msg
                    }
                    _ => {
                        this.uncertain = saving;
                        this.status = "未能确认结果，请重试同一笔或重启核对账单".into();
                        if !saving {
                            this.worker = None;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Desktop {
    fn open_metric(&mut self, kind: usize, cx: &mut Context<Self>) {
        if self.busy
            || self.uncertain
            || self.draft.is_some()
            || self.preview()
            || self.page != Page::Overview
        {
            return;
        }
        let Some((a, b)) = self
            .overview
            .as_ref()
            .filter(|m| m.count > 0)
            .and_then(|m| m.range.clone())
        else {
            return;
        };
        let parse = |d: &str| {
            Some((
                d[..4].parse().ok()?,
                d[5..7].parse().ok()?,
                d[8..].parse().ok()?,
            ))
        };
        self.filters = Filters::new(cx);
        self.filters.dates = [parse(&a), parse(&b)];
        self.filters.kind = kind;
        self.applied = Filter {
            start: Some(a.clone()),
            end: Some(b.clone()),
            income: match kind {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            },
            ..Default::default()
        };
        self.page = Page::Ledger;
        self.request(None, cx)
    }
    fn show_month(&mut self, m: expenses_track::storage::Matches) {
        let (start, _) = m.range.as_ref().unwrap();
        self.status = format!("{} 年 {} 月　·　{} 笔", &start[..4], &start[5..7], m.count);
        self.overview = Some(m);
    }
    fn change_month(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.busy
            || self.uncertain
            || self.draft.is_some()
            || self.preview()
            || self.worker.is_none()
        {
            return;
        }
        self.month = match i {
            0 => self.month - 1,
            1 => 0,
            2 => self.month + 1,
            _ => self.month,
        };
        self.request(None, cx)
    }
    fn dashboard(&self, stack: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().id("dashboard").flex_1().min_h_0().overflow_y_scroll();
        let Some(m) = &self.overview else {
            return panel;
        };
        if m.count == 0 {
            return panel.child(div().p_6().child("本月暂无流水，点击「记一笔」开始记录"));
        }

        let balance = m.income - m.expense;
        let rate = if m.income > 0 {
            let rounded = (balance.unsigned_abs() * 1000 + m.income as u128 / 2) / m.income as u128;
            format!(
                "结余率 {}{}.{}%",
                if balance < 0 && rounded > 0 {
                    "−"
                } else {
                    ""
                },
                rounded / 10,
                rounded % 10
            )
        } else {
            "结余率 —".to_string()
        };
        let detail = |s: String| {
            div()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .whitespace_nowrap()
                .child(s)
        };
        let (average, period) = m
            .daily_average()
            .map(|(v, d)| (yuan(v), format!("按 {d} 天计算")))
            .unwrap_or_else(|| ("—".into(), "本月尚未开始".into()));
        panel = panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_4()
                .children(
                    [
                        ("本月结余  F8", m.income - m.expense, 0),
                        ("本月收入  F6", m.income, 2),
                        ("本月净支出  F7", m.expense, 1),
                    ]
                    .into_iter()
                    .map(|(label, v, kind)| {
                        let amount = yuan(v);

                        div()
                            .id(("metric", kind))
                            .debug_selector(move || format!("metric-{kind}"))
                            .flex_1()
                            .h(px(140.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(10.))
                            .border_1()
                            .border_color(rgb(theme::LINE))
                            .min_w(px(48. + 13. * amount.chars().count() as f32))
                            .cursor_pointer()
                            .rounded(px(theme::RADIUS))
                            .px(px(22.))
                            .py(px(10.))
                            .bg(rgb(theme::SURFACE))
                            .text_color(rgb(0xc2cbdb))
                            .caption(self.hints(), label)
                            .child(
                                div()
                                    .debug_selector(move || format!("total-{kind}"))
                                    .text_color(rgb(match kind {
                                        2 => 0x4dd0b8,
                                        1 => 0xffa479,
                                        _ => theme::INK,
                                    }))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(px(if amount.chars().count() <= 10 {
                                        33.
                                    } else {
                                        20.
                                    }))
                                    .whitespace_nowrap()
                                    .child(amount),
                            )
                            .child(detail(match kind {
                                0 => rate.clone(),
                                2 => format!("收入 {} 笔", m.income_count),
                                _ => {
                                    format!("支出 {} 笔 · 退款 {} 笔", m.purchases, m.refund_count)
                                }
                            }))
                            .on_click(cx.listener(move |s, _, _, cx| s.open_metric(kind, cx)))
                            .apply(|el| crate::motion::feedback(el, theme::SURFACE))
                    }),
                )
                .child(
                    div()
                        .debug_selector(|| "metric-3".into())
                        .flex_1()
                        .h(px(140.))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(10.))
                        .border_1()
                        .border_color(rgb(theme::LINE))
                        .min_w(px(202f32.max(48. + 13. * average.chars().count() as f32)))
                        .rounded(px(theme::RADIUS))
                        .px(px(22.))
                        .py(px(10.))
                        .bg(rgb(theme::SURFACE))
                        .text_color(rgb(0xc2cbdb))
                        .child("日均净支出")
                        .child(
                            div()
                                .debug_selector(|| "total-3".into())
                                .text_size(px(if average.chars().count() <= 10 {
                                    33.
                                } else {
                                    20.
                                }))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(rgb(theme::INK))
                                .child(average),
                        )
                        .child(detail(period)),
                ),
        );
        let ranks = expenses_track::question::breakdown(m, None);
        let block = |title: &'static str| {
            div()
                .mt_4()
                .flex_1()
                .min_w_0()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(theme::LINE))
                .rounded(px(theme::RADIUS))
                .p_4()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .mb_3()
                        .child(title),
                )
        };
        let shares = ranks.iter().all(|r| r.tenths.is_some()) && m.expense > 0 && !ranks.is_empty();
        let mut composition = block("支出构成").min_h(px(302.));
        if shares {
            composition = composition
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .relative()
                                .size(px(165.))
                                .flex_none()
                                .child(charts::ring(
                                    ranks.iter().map(|r| r.fen).collect(),
                                    m.expense,
                                ))
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .max_w(px(108.))
                                                .truncate()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .child(yuan(m.expense)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme::MUTED))
                                                .child(format!("{} 个分类", ranks.len())),
                                        ),
                                ),
                        )
                        .child(div().flex_1().min_w(px(196.)).children(
                            ranks.iter().take(6).enumerate().map(|(i, r)| {
                                let v = r.tenths.unwrap_or_default();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .h(px(33.))
                                    .child(
                                        div().size(px(9.)).rounded_full().bg(rgb(charts::color(i))),
                                    )
                                    .child(div().flex_1().truncate().child(r.category.to_owned()))
                                    .child(div().max_w(px(100.)).truncate().child(yuan(r.fen)))
                                    .child(format!("{}.{}%", v / 10, v % 10))
                            }),
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(if ranks.len() > 6 {
                            "仅列前六类，完整金额见排行"
                        } else {
                            "占比四舍五入，合计可能不等于 100%"
                        }),
                );
        } else {
            composition = composition.child(if ranks.is_empty() {
                "暂无支出"
            } else {
                "净支出非正或有分类净额为负，不展示占比"
            });
        }
        let mut daily = block("每日净支出").min_h(px(302.));
        if let Some((start, end)) = &m.range {
            let days = end[8..].parse::<usize>().unwrap_or(0);
            let values: Vec<_> = (1..=days)
                .map(|i| {
                    m.daily
                        .get(&format!("{}{:02}", &start[..8], i))
                        .copied()
                        .unwrap_or(0)
                })
                .collect();
            let peak = values.iter().max().copied().unwrap_or(0);
            daily = daily.child(charts::bars(values)).child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child("1 日")
                    .child(format!("最高 {}", yuan(peak)))
                    .child(format!("{days} 日")),
            );
        }
        let rank =
            block("分类支出排行")
                .min_h(px(278.))
                .children(ranks.into_iter().enumerate().map(|(i, r)| {
                    div()
                        .min_h(px(39.))
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_color(rgb(charts::color(i)))
                                .child(format!("{:02}", r.rank)),
                        )
                        .child(div().flex_1().truncate().child(r.category.to_owned()))
                        .when_some(r.tenths, |row, t| {
                            row.child(
                                div()
                                    .flex_1()
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(rgb(theme::LINE))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(charts::color(i)))
                                            .w(gpui::relative(t as f32 / 1000.)),
                                    ),
                            )
                        })
                        .child(yuan(r.fen))
                }));
        let recent = block("最近流水")
            .min_h(px(278.))
            .children(m.rows.iter().take(5).map(|e| {
                let label = transaction_summary(e.merchant.as_deref(), &e.note);
                div()
                    .min_h(px(39.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_color(rgb(theme::MUTED))
                            .child(e.day[5..].to_owned()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(format!("{}　{}", e.category, label)),
                    )
                    .child(format!(
                        "{} {}",
                        e.special
                            .as_ref()
                            .map_or(if e.income { "+" } else { "−" }, |s| s.label()),
                        yuan(e.fen as i128)
                    ))
            }));
        panel
            .child(
                div()
                    .flex()
                    .when(stack, |row| row.flex_col())
                    .when(!stack, |row| row.gap_4())
                    .child(composition)
                    .child(daily.when(!stack, |card| card.flex_grow(58. / 42.))),
            )
            .child(
                div()
                    .flex()
                    .when(stack, |row| row.flex_col())
                    .when(!stack, |row| row.gap_4())
                    .child(rank)
                    .child(recent.when(!stack, |card| card.flex_grow(58. / 42.))),
            )
            .when(!m.daily.is_empty(), |p| {
                p.child(block("每日明细").child(
                    div().flex().flex_wrap().children(
                        m.daily.iter().map(|(d, v)| {
                            div().p_2().child(format!("{}日  {}", &d[8..], yuan(*v)))
                        }),
                    ),
                ))
            })
    }
    fn category_names(&self) -> Vec<String> {
        let mut cats = Vec::new();
        for c in &self.catalog.items {
            if !cats.contains(&c.name) {
                cats.push(c.name.clone())
            }
        }
        cats
    }
    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        if self.worker.is_none() || self.busy {
            return;
        }
        self.filters = Filters::new(cx);
        self.applied = Filter::default();
        self.request(None, cx)
    }
    fn apply_filters(&mut self, cx: &mut Context<Self>) {
        if self.worker.is_none() || self.busy {
            return;
        }
        let mut cats = self.category_names();
        cats.insert(0, "全部分类".into());
        let f = &self.filters;
        let [start, end] = f
            .dates
            .map(|d| d.map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}")));
        if matches!((&start,&end),(Some(a),Some(b)) if a>b) {
            self.status = "开始日期不能晚于结束日期".into();
            cx.notify();
            return;
        }
        self.applied = Filter {
            month_offset: None,
            start,
            end,
            exact_kind: {
                use expenses_track::storage::ExactKind::*;
                match f.kind {
                    3 => Some(Expense),
                    4 => Some(Refund),
                    5 => Some(Transfer),
                    _ => None,
                }
            },
            income: match f.kind {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            },
            category: (f.category != 0).then(|| cats[f.category].to_owned()),
            merchant: None,
            keyword: f.keyword.read(cx).text().trim().to_owned(),
            statement_format: {
                use expenses_track::import::StatementFormat::*;
                match f.source {
                    3 => Some(Wechat),
                    4 => Some(Alipay),
                    5 => Some(Ledger),
                    6 => Some(ExportV1),
                    7 => Some(ExportV2),
                    _ => None,
                }
            },
            imported: match f.source {
                1 => Some(false),
                2..=7 => Some(true),
                _ => None,
            },
            page: 0,
        };
        self.filters.menu = None;
        self.request(None, cx);
    }
    fn filter_bar(&self, inline_bulk: bool, cx: &mut Context<Self>) -> Div {
        let mut cats = self.category_names();
        cats.insert(0, "全部分类".into());
        let f = &self.filters;
        let mut bar = div().flex().flex_wrap().gap_2().items_center();
        for i in 0..2 {
            let date = crate::calendar::picker(
                if i == 0 { "from" } else { "until" },
                f.dates[i],
                f.months[i],
                f.menu == Some(i),
                true,
                cx.listener(move |s, m: &(i32, u32), _, cx| {
                    s.filters.months[i] = Some(*m);
                    cx.notify()
                }),
                cx.listener(move |s, d: &Option<(i32, u32, u32)>, _, cx| {
                    s.filters.dates[i] = *d;
                    s.filters.menu = None;
                    cx.notify()
                }),
            )
            .on_open_change(cx.listener(move |s, b: &bool, _, cx| {
                if *b {
                    s.filters.menu = Some(i)
                } else if s.filters.menu == Some(i) {
                    s.filters.menu = None
                }
                cx.notify()
            }));
            bar = bar.child(if i == 0 { "从" } else { "至" }).child(
                div()
                    .w(px(158.))
                    .debug_selector(move || format!("date-{i}"))
                    .child(date),
            );
        }
        for (i, labels, index) in [
            (
                2,
                vec![
                    "全部类型".to_owned(),
                    "净支出".into(),
                    "收入".into(),
                    "仅支出".into(),
                    "退款".into(),
                    "内部转账".into(),
                ],
                f.kind,
            ),
            (3, cats.clone(), f.category),
            (
                4,
                vec![
                    "全部来源".into(),
                    "非导入".into(),
                    "文件导入".into(),
                    "微信支付".into(),
                    "支付宝".into(),
                    "账本模板".into(),
                    "回导 V1".into(),
                    "回导 V2".into(),
                ],
                f.source,
            ),
        ] {
            let select = Select::new(
                match i {
                    2 => "kind",
                    3 => "category",
                    _ => "source",
                },
                labels,
                index,
            )
            .open(f.menu == Some(i))
            .on_open_change(cx.listener(move |s, b: &bool, _, cx| {
                if *b {
                    s.filters.menu = Some(i)
                } else if s.filters.menu == Some(i) {
                    s.filters.menu = None
                }
                cx.notify()
            }))
            .on_select(cx.listener(move |s, n: &usize, _, cx| {
                if i == 2 {
                    s.filters.kind = *n
                } else if i == 4 {
                    s.filters.source = *n
                } else {
                    s.filters.category = *n
                }
                s.filters.menu = None;
                cx.notify()
            }));
            bar = bar.child(
                div()
                    .w(px(125.))
                    .debug_selector(move || format!("select-{i}"))
                    .child(select),
            );
        }
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .when_some(self.applied.merchant.as_ref(), |el, m| {
                el.child(
                    div()
                        .max_w(px(240.))
                        .truncate()
                        .text_color(rgb(theme::BRAND))
                        .child(format!(
                            "精确商户：{}（重新查询解除）",
                            if m.is_empty() {
                                "未填写"
                            } else {
                                m.as_str()
                            }
                        )),
                )
            })
            .child("商户/备注")
            .tip(self.hints(), "Ctrl+F")
            .child(
                div()
                    .w(px(200.))
                    .debug_selector(|| "keyword".into())
                    .id("ledger-search")
                    .role(gpui::Role::Group)
                    .aria_label("按商户或备注搜索")
                    .child(f.keyword.clone()),
            );
        for (i, label) in [
            "查询 F3",
            "清空 Ctrl+F3",
            "上一页 Ctrl+PgUp",
            "下一页 Ctrl+PgDn",
        ]
        .into_iter()
        .enumerate()
        {
            let disabled = self.busy
                || self.worker.is_none()
                || i == 2 && self.applied.page == 0
                || i == 3 && self.applied.page + 1 >= self.pages;
            if i == 3 {
                actions = actions.child(format!("{} / {}", self.applied.page + 1, self.pages))
            }
            actions = actions.child(
                div()
                    .id(("filter-action", i))
                    .debug_selector(move || format!("action-{i}"))
                    .p_2()
                    .rounded_md()
                    .bg(rgb(theme::SURFACE))
                    .text_color(rgb(if disabled { theme::MUTED } else { theme::BRAND }))
                    .caption(self.hints() && !disabled, label)
                    .when(!disabled, |b| {
                        b.cursor_pointer().on_click(cx.listener(move |s, _, _, cx| {
                            if s.busy {
                                return;
                            }
                            match i {
                                0 => s.apply_filters(cx),
                                1 => s.clear_filters(cx),
                                _ => s.turn_ledger_page(i == 3, cx),
                            }
                        }))
                    })
                    .apply(|el| {
                        if disabled {
                            el.into_any_element()
                        } else {
                            motion::feedback(el, theme::SURFACE).into_any_element()
                        }
                    }),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(bar)
            .child(actions.when(inline_bulk, |row| {
                row.child(div().flex_1()).child(self.bulk_bar(cx).mb_0())
            }))
    }
}
impl Desktop {
    fn transaction_detail(&self) -> impl IntoElement {
        let index = self.selected_row.unwrap_or(0);
        let row = &self.rows[index];
        let kind = row
            .special
            .as_ref()
            .map_or(if row.income { "收入" } else { "支出" }, |s| s.label());
        let (sign, color) = match kind {
            "收入" | "退款" => ("+", 0x4dd0b8),
            "支出" => ("−", 0xff925c),
            _ => ("", theme::INK),
        };
        let stats = &self.ledger_stats;
        let field = |label: &'static str, value: String| {
            div()
                .mt_3()
                .flex()
                .gap_3()
                .child(div().text_color(rgb(theme::MUTED)).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .child(if value.is_empty() {
                            "—".into()
                        } else {
                            value
                        }),
                )
        };
        let heading = |title: String| {
            div()
                .mt_4()
                .pt_3()
                .border_t_1()
                .border_color(rgb(theme::LINE))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title)
        };
        let amount = format!("{sign}{}", yuan(row.fen as i128));
        div()
            .id(("transaction-detail", index))
            .debug_selector(move || format!("detail-{index}"))
            .w(px(315.))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .rounded(px(theme::RADIUS))
            .bg(rgb(theme::SURFACE))
            .p_5()
            .border_1()
            .border_color(rgb(theme::LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(10.)).rounded_full().bg(rgb(color)))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(if row.category.is_empty() {
                                kind.to_owned()
                            } else {
                                row.category.clone()
                            }),
                    ),
            )
            .child(
                div()
                    .mt_3()
                    .text_size(px(if amount.chars().count() > 12 {
                        20.
                    } else {
                        32.
                    }))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(color))
                    .child(amount),
            )
            .child(
                div().mt_2().font_weight(gpui::FontWeight::MEDIUM).child(
                    row.merchant
                        .clone()
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| "商户未填写".into()),
                ),
            )
            .child(field(
                "交易时间",
                format!(
                    "{} {}",
                    row.day,
                    row.occurred_time.as_deref().unwrap_or_default()
                ),
            ))
            .child(field("来源", row.source_label.into()))
            .child(field("交易类型", kind.to_owned()))
            .child(field("备注", row.note.clone()))
            .when_some(row.category_net, |panel, net| {
                let (count, share) = stats.category_details[&row.category];
                panel
                    .child(heading("筛选内同类净支出".into()))
                    .child(field("支出笔数", format!("{count} 笔")))
                    .child(
                        div()
                            .mt_2()
                            .flex()
                            .justify_between()
                            .child(yuan(net))
                            .when_some(share, |d, v| {
                                d.child(format!("占比 {}.{}%", v / 10, v % 10))
                            }),
                    )
                    .when_some(share, |p, v| {
                        p.child(
                            div()
                                .mt_2()
                                .h(px(6.))
                                .rounded_full()
                                .bg(rgb(theme::LINE))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(gpui::relative(v as f32 / 1000.))
                                        .bg(rgb(theme::BRAND)),
                                ),
                        )
                    })
            })
            .when_some(stats.month_series(&row.day), |p, (first, last, values)| {
                p.child(heading(format!("{} 月 · 筛选内每日净支出", &row.day[5..7])))
                    .child(charts::trend(values))
                    .child(
                        div()
                            .debug_selector(|| "detail-trend".into())
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(format!("{first} 日至 {last} 日 · 含退款")),
                    )
            })
    }
}
#[derive(Default)]
struct SidebarStats {
    net_days: std::collections::BTreeMap<String, i128>,
    category_details: std::collections::BTreeMap<String, (usize, Option<i128>)>,
    days: std::collections::BTreeMap<String, (i128, i128)>,
    income: i128,
    expense: i128,
    count: usize,
    income_count: usize,
    purchases: usize,
    refunds: usize,
    sources: Vec<(String, usize)>,
    categories: Vec<(String, usize)>,
}
impl From<&expenses_track::storage::Matches> for SidebarStats {
    fn from(m: &expenses_track::storage::Matches) -> Self {
        let mut categories: Vec<_> = m
            .category_counts
            .iter()
            .filter(|(_, n)| **n > 0)
            .map(|(name, n)| (name.clone(), *n))
            .collect();
        categories.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        categories.truncate(4);
        Self {
            net_days: m.daily.clone(),
            category_details: expenses_track::question::breakdown(m, None)
                .into_iter()
                .map(|r| (r.category.to_owned(), (r.count, r.tenths)))
                .collect(),
            days: m
                .rows
                .iter()
                .map(|row| {
                    (
                        row.day.clone(),
                        (
                            m.daily_income.get(&row.day).copied().unwrap_or_default(),
                            m.daily.get(&row.day).copied().unwrap_or_default(),
                        ),
                    )
                })
                .collect(),
            income: m.income,
            expense: m.expense,
            count: m.count,
            income_count: m.income_count,
            purchases: m.purchases,
            refunds: m.refund_count,
            sources: m
                .source_counts
                .iter()
                .map(|(name, n)| (name.to_string(), *n))
                .collect(),
            categories,
        }
    }
}
impl SidebarStats {
    fn month_series(&self, day: &str) -> Option<(usize, usize, Vec<i128>)> {
        let prefix = day.get(..8)?;
        let mut days = self
            .net_days
            .range(format!("{prefix}01")..=format!("{prefix}31"));
        let first = days.next()?.0[8..].parse::<usize>().ok()?;
        let last = days
            .next_back()
            .and_then(|(d, _)| d[8..].parse().ok())
            .unwrap_or(first);
        Some((
            first,
            last,
            (first..=last)
                .map(|i| {
                    self.net_days
                        .get(&format!("{prefix}{i:02}"))
                        .copied()
                        .unwrap_or(0)
                })
                .collect(),
        ))
    }
    fn ledger_summary(&self) -> Div {
        let cells = [
            (
                "筛选结余",
                yuan(self.income - self.expense),
                "收入减净支出".to_string(),
                theme::INK,
            ),
            (
                "收入",
                yuan(self.income),
                format!("收入 {} 笔", self.income_count),
                0x4dd0b8,
            ),
            (
                "净支出",
                yuan(self.expense),
                format!("支出 {} 笔 · 退款 {} 笔", self.purchases, self.refunds),
                0xffa479,
            ),
            (
                "账单笔数",
                format!("{} 笔", self.count),
                "全部匹配记录".to_string(),
                theme::INK,
            ),
        ];
        div()
            .debug_selector(|| "ledger-summary".into())
            .flex()
            .items_center()
            .flex_none()
            .h(px(112.))
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::LINE))
            .rounded(px(theme::RADIUS))
            .children(
                cells
                    .into_iter()
                    .enumerate()
                    .map(|(i, (title, amount, note, color))| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_5()
                            .when(i != 0, |cell| {
                                cell.border_l_1().border_color(rgb(theme::LINE))
                            })
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_color(rgb(theme::MUTED))
                            .child(title)
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_color(rgb(color))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(px(if amount.chars().count() > 10 {
                                        18.
                                    } else {
                                        27.
                                    }))
                                    .child(amount),
                            )
                            .child(div().text_xs().child(note))
                    }),
            )
    }
}
impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_import_home(cx);
        let root_focus = self
            .keys
            .root
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if window.focused(cx).is_none() {
            window.focus(&root_focus, cx);
        }
        if self.keys.activation.is_none() {
            self.keys.activation = Some(cx.observe_window_activation(window, |s, w, cx| {
                if !w.is_window_active() {
                    s.hold_ctrl(false, cx)
                }
            }));
        }
        let compact = window.viewport_size().width < px(960.);
        let mut nav = div()
            .flex()
            .flex_col()
            .w(px(if compact { 128. } else { theme::SIDEBAR }))
            .h_full()
            .p_4()
            .gap_2()
            .bg(rgb(theme::NAV))
            .border_r_1()
            .border_color(rgb(theme::LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(52.))
                    .px_2()
                    .text_lg()
                    .when(!compact, |el| {
                        el.child(
                            div()
                                .size(px(30.))
                                .rounded_md()
                                .bg(rgb(theme::PRIMARY))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Wallet, theme::ON_PRIMARY)),
                        )
                    })
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme::INK))
                    .child("小账本"),
            );
        for index in [0, 1, 5, 3, 4] {
            let page = Page::ALL[index];
            if page == Page::Assistant {
                continue;
            }
            let active = page == self.page;
            nav = nav.child(
                div()
                    .id(("nav", index))
                    .when(self.draft.is_none(), |button| {
                        button
                            .role(gpui::Role::Button)
                            .aria_label(if active {
                                format!("{}，当前页", page.title())
                            } else {
                                page.title().to_owned()
                            })
                            .when(!self.preview(), |el| {
                                el.aria_keyshortcuts(format!("Control+{}", index + 1))
                            })
                    })
                    .debug_selector(move || format!("nav-{index}"))
                    .px(px(if compact { 6. } else { 13. }))
                    .h(px(if compact { 50. } else { 41. }))
                    .when(!compact, |e| {
                        e.gap(px(13.)).child(icon(
                            match page {
                                Page::Overview => Icon::Grid,
                                Page::Ledger => Icon::Receipt,
                                Page::Import => Icon::Upload,
                                Page::Statistics => Icon::Chart,
                                _ => Icon::Settings,
                            },
                            if active { theme::BRAND } else { 0xc3cde0 },
                        ))
                    })
                    .flex()
                    .items_center()
                    .when(compact, |el| el.flex_col().justify_center())
                    .rounded(px(theme::RADIUS))
                    .cursor_pointer()
                    .bg(rgb(if active { theme::SELECTED } else { theme::NAV }))
                    .text_color(rgb(if active { theme::BRAND } else { theme::MUTED }))
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)))
                    .child(
                        div()
                            .debug_selector(move || format!("nav-title-{index}"))
                            .when(active, |el| {
                                el.font_weight(gpui::FontWeight::SEMIBOLD).underline()
                            })
                            .whitespace_nowrap()
                            .child(page.title()),
                    )
                    .tip(
                        self.hints(),
                        ["Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4", "Ctrl+5", "Ctrl+6"][index],
                    )
                    .apply(|el| {
                        motion::button(
                            ("nav-motion", index),
                            el,
                            if active { theme::SELECTED } else { theme::NAV },
                            theme::SELECTED,
                            0x324a78,
                        )
                    }),
            );
        }
        if !compact && !self.busy && !self.uncertain && !self.preview() {
            let month;
            let stats = match self.page {
                Page::Overview => {
                    month = self.overview.as_ref().map(SidebarStats::from);
                    month.as_ref()
                }
                Page::Ledger if !self.rows.is_empty() => Some(&self.ledger_stats),
                _ => None,
            };
            if let Some(stats) = stats.filter(|s| !s.sources.is_empty()) {
                let mut section = div()
                    .debug_selector(|| "sidebar-stats".into())
                    .mt_3()
                    .border_t_1()
                    .border_color(rgb(theme::LINE))
                    .pt_3()
                    .px_2();
                let mut remaining = window.viewport_size().height - px(460.);
                for (title, items) in [
                    (
                        if self.page == Page::Overview {
                            "当月来源"
                        } else {
                            "账单来源"
                        },
                        &stats.sources,
                    ),
                    ("常用支出分类", &stats.categories),
                ] {
                    let height = px(32. + 39. * items.len() as f32);
                    if items.is_empty() || height > remaining {
                        break;
                    }
                    remaining -= height;
                    section = section.child(
                        div()
                            .h(px(32.))
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(title),
                    );
                    for (i, (name, count)) in items.iter().enumerate() {
                        section = section.child(
                            div()
                                .h(px(39.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(title.contains("来源"), |e| {
                                    e.child(icon(Icon::Wallet, 0xc3cde0))
                                })
                                .when(!title.contains("来源"), |e| {
                                    e.child(
                                        div().size(px(9.)).rounded_full().bg(rgb(charts::color(i))),
                                    )
                                })
                                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::MUTED))
                                        .child(format!("{count} 笔")),
                                ),
                        );
                    }
                }
                if remaining < window.viewport_size().height - px(460.) {
                    nav = nav.child(section);
                }
            }
        }
        if !compact && window.viewport_size().height >= px(600.) && !self.preview() {
            nav = nav.child(div().flex_1()).child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .h(px(46.))
                    .gap_2()
                    .text_sm()
                    .text_color(rgb(theme::MUTED))
                    .child(div().size(px(9.)).rounded_full().bg(rgb(0x4dd0b8)))
                    .child("本机存储")
                    .child(div().flex_1())
                    .child(icon(Icon::Desktop, theme::MUTED)),
            );
        }
        let now = cx.background_executor().now();
        let assistant_open = self.keys.assistant_return.is_some();
        let (assistant_alpha, assistant_moving) =
            self.overlays.assistant.sample(assistant_open, now);
        let (entry_alpha, entry_moving) = self.overlays.entry.sample(self.draft.is_some(), now);
        if self.draft.is_some() || !entry_moving {
            self.overlays.outgoing = None;
        }
        if assistant_moving || entry_moving {
            window.request_animation_frame();
        }
        let route = match self.page {
            Page::Import => self.import_page.route(),
            Page::Settings => self.settings.route(),
            _ => self.page.title(),
        };
        let (alpha, animating) = self
            .page_motion
            .sample(route, cx.background_executor().now());
        if animating {
            window.request_animation_frame();
        }
        let totals = &self.ledger_stats;
        let inline_bulk = window.viewport_size().width >= px(1280.)
            && !self.preview()
            && !self.probe
            && !self.rows.is_empty()
            && !self.has_bill_selection();
        let show_summary = self.page == Page::Ledger
            && !self.preview()
            && !self.busy
            && !self.uncertain
            && !self.rows.is_empty()
            && window.viewport_size().height >= px(780.)
            && window.viewport_size().width >= px(1180.)
            && [
                totals.income,
                totals.expense,
                totals.income - totals.expense,
            ]
            .iter()
            .all(|v| yuan(*v).chars().count() <= 15);
        let content = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::INK))
            .font_family(theme::FONT)
            .text_sm()
            .child(nav)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(if compact { px(12.) } else { px(28.) })
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .h(px(if compact { 54. } else { 70. }))
                            .bg(rgb(theme::SURFACE))
                            .mx(if compact { px(-12.) } else { px(-28.) })
                            .px(if compact { px(12.) } else { px(28.) })
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(rgb(theme::LINE))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(self.page.title()),
                            )
                            .when(self.page == Page::Overview && !self.preview(), |bar| {
                                bar.child(
                                    div()
                                        .debug_selector(|| "month-bar".into())
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .children(
                                            ["上月", "本月", "下月", "重试"]
                                                .into_iter()
                                                .enumerate()
                                                .filter(|(i, _)| {
                                                    *i != 3
                                                        || self.overview.is_none()
                                                            && !self.busy
                                                            && self.worker.is_some()
                                                })
                                                .map(|(i, label)| {
                                                    div()
                                                        .id(("month", i))
                                                        .debug_selector(move || {
                                                            format!("month-{i}")
                                                        })
                                                        .cursor_pointer()
                                                        .when(self.draft.is_none(), |el| {
                                                            el.role(gpui::Role::Button)
                                                                .aria_label(label)
                                                        })
                                                        .rounded_md()
                                                        .px_2()
                                                        .flex()
                                                        .items_center()
                                                        .h(px(32.))
                                                        .bg(rgb(theme::SURFACE))
                                                        .text_color(rgb(theme::INK))
                                                        .when(i == 0 || i == 2, |e| {
                                                            e.child(icon(
                                                                if i == 0 {
                                                                    Icon::Left
                                                                } else {
                                                                    Icon::Right
                                                                },
                                                                theme::MUTED,
                                                            ))
                                                        })
                                                        .when(i == 1 || i == 3, |e| {
                                                            e.child(if i == 1 {
                                                                self.overview
                                                                    .as_ref()
                                                                    .and_then(|m| m.range.as_ref())
                                                                    .map(|(start, _)| {
                                                                        format!(
                                                                            "{} 年 {} 月",
                                                                            &start[..4],
                                                                            &start[5..7]
                                                                        )
                                                                    })
                                                                    .unwrap_or_else(|| {
                                                                        label.to_owned()
                                                                    })
                                                            } else {
                                                                label.to_owned()
                                                            })
                                                        })
                                                        .tip(
                                                            self.hints(),
                                                            [
                                                                "Ctrl+PgUp",
                                                                "Ctrl+T",
                                                                "Ctrl+PgDn",
                                                                "",
                                                            ][i],
                                                        )
                                                        .on_click(cx.listener(
                                                            move |s, _, _, cx| {
                                                                s.change_month(i, cx)
                                                            },
                                                        ))
                                                        .apply(|el| {
                                                            crate::motion::feedback(
                                                                el,
                                                                theme::SURFACE,
                                                            )
                                                        })
                                                }),
                                        ),
                                )
                            })
                            .child(div().flex_1())
                            .when(!self.preview(), |bar| {
                                bar.child(
                                    div()
                                        .id("toolbar-search")
                                        .debug_selector(|| "toolbar-search".into())
                                        .when(self.draft.is_none(), |el| {
                                            el.role(gpui::Role::Button).aria_label("搜索账单")
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .w(px(if compact { 106. } else { 222. }))
                                        .h(px(36.))
                                        .px_3()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .border_1()
                                        .border_color(rgb(theme::LINE))
                                        .bg(rgb(theme::SURFACE))
                                        .text_color(rgb(theme::MUTED))
                                        .hover(|s| s.border_color(rgb(theme::BRAND)))
                                        .justify_start()
                                        .gap_2()
                                        .when(!compact, |e| {
                                            e.child(icon(Icon::Search, theme::MUTED))
                                        })
                                        .child("搜索账单")
                                        .tip(self.hints() && self.page == Page::Ledger, "Ctrl+F")
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            if this.busy || this.draft.is_some() {
                                                return;
                                            }
                                            if this.page != Page::Ledger {
                                                this.navigate(Page::Ledger, cx);
                                            }
                                            w.focus(&this.filters.keyword.focus_handle(cx), cx);
                                        }))
                                        .apply(|el| {
                                            motion::button(
                                                "search-motion",
                                                el,
                                                theme::BG,
                                                theme::SURFACE,
                                                theme::SELECTED,
                                            )
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .id("new-entry")
                                    .debug_selector(|| "new-entry".into())
                                    .cursor_pointer()
                                    .rounded(px(theme::RADIUS))
                                    .bg(rgb(theme::PRIMARY))
                                    .text_color(rgb(theme::ON_PRIMARY))
                                    .h(px(36.))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .whitespace_nowrap()
                                    .when(self.draft.is_none(), |button| {
                                        button
                                            .role(gpui::Role::Button)
                                            .aria_label("记一笔")
                                            .aria_keyshortcuts("Control+N")
                                    })
                                    .gap_2()
                                    .child(icon(Icon::Plus, theme::ON_PRIMARY))
                                    .child("记一笔")
                                    .tip(self.hints(), "Ctrl+N")
                                    .on_click(cx.listener(|this, _, w, cx| this.open_entry(w, cx)))
                                    .apply(|el| {
                                        motion::button(
                                            "entry-motion",
                                            el,
                                            theme::PRIMARY,
                                            0x426fef,
                                            0x2448b0,
                                        )
                                    }),
                            ),
                    )
                    .when(self.page == Page::Ledger && !self.preview(), |p| {
                        p.when(show_summary, |p| p.child(totals.ledger_summary()))
                            .child(self.filter_bar(inline_bulk, cx))
                    })
                    .child({
                        let message = match self.page {
                            Page::Overview if self.preview() => "验证模式 · 不写入账本",
                            Page::Overview => self.status.as_str(),
                            Page::Statistics => self.stats.message.as_str(),
                            Page::Ledger if self.probe => {
                                "性能验证 · 10,000 笔合成流水，不写入账本"
                            }
                            Page::Ledger => self.status.as_str(),
                            Page::Assistant => self.assistant.message.as_str(),
                            Page::Import if self.import_page.message.is_empty() => {
                                "支付宝 CSV · 微信 XLSX · 账本 CSV / XLSX · 文件仅在本机处理"
                            }
                            Page::Import => self.import_page.message.as_str(),
                            Page::Settings => self.settings.message.as_str(),
                        };
                        let status = div()
                            .id("page-status")
                            .role(gpui::Role::Status)
                            .aria_label(message.to_owned())
                            .a11y_synthetic_children(|tree| {
                                tree.parent_node().set_live(gpui::accesskit::Live::Polite);
                            })
                            .rounded(px(theme::RADIUS))
                            .bg(rgb(theme::SURFACE))
                            .px_4()
                            .py_2()
                            .child(message.to_owned());
                        if (self.page == Page::Statistics && message.is_empty())
                            || (self.page == Page::Import
                                && self.import_page.message.is_empty()
                                && self.import_page.preview.is_none())
                            || (show_summary
                                && message
                                    == format!(
                                        "共 {} 笔　收入 {}　净支出 {}",
                                        totals.count,
                                        yuan(totals.income),
                                        yuan(totals.expense)
                                    ))
                            || self.page == Page::Overview
                                && !self.preview()
                                && self.overview.as_ref().is_some_and(|m| {
                                    m.range.as_ref().is_some_and(|(start, _)| {
                                        message
                                            == format!(
                                                "{} 年 {} 月　·　{} 笔",
                                                &start[..4],
                                                &start[5..7],
                                                m.count
                                            )
                                    })
                                })
                        {
                            status
                                .h_0()
                                .p_0()
                                .absolute()
                                .overflow_hidden()
                                .into_any_element()
                        } else {
                            status.into_any_element()
                        }
                    })
                    .when(self.page == Page::Settings && !self.preview(), |p| {
                        p.child(
                            div()
                                .id("settings-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(self.settings_panel(!compact, cx)),
                        )
                    })
                    .when(self.page == Page::Import && !self.preview(), |p| {
                        p.child(self.import_panel(cx))
                    })
                    .when(self.page == Page::Statistics, |p| {
                        p.child(self.stats_panel(cx))
                    })
                    .when(self.page == Page::Overview, |panel| {
                        panel
                            .children(self.input.clone())
                            .when(!self.preview(), |p| {
                                p.child(
                                    self.dashboard(window.viewport_size().width < px(1280.), cx),
                                )
                            })
                    })
                    .when(
                        !self.probe && self.page == Page::Ledger && !self.rows.is_empty(),
                        |panel| {
                            let wide = window.viewport_size().width >= px(1180.);
                            let list = div()
                                .id(("real-entries", self.applied.page))
                                .bg(rgb(theme::SURFACE))
                                .border_1()
                                .border_color(rgb(theme::LINE))
                                .track_scroll(&self.ledger_scroll.1)
                                .flex_1()
                                .min_h_0()
                                .min_w_0()
                                .h_full()
                                .rounded(px(theme::RADIUS))
                                .overflow_y_scroll()
                                .children(self.rows.iter().enumerate().map(|(index, e)| {
                                    let edit = e.clone();
                                    let delete = e.clone();
                                    let parent = e.clone();
                                    let selected = self.selected_row == Some(index)
                                        || (wide && self.selected_row.is_none() && index == 0);
                                    let row = div()
                                        .id(("ledger-line", index))
                                        .child(self.check_row(index, e, cx))
                                        .debug_selector(move || format!("ledger-line-{index}"))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.busy && this.draft.is_none() {
                                                this.selected_row = Some(index);
                                                cx.notify();
                                            }
                                        }))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .p_3()
                                        .bg(rgb(if selected {
                                            theme::SELECTED
                                        } else {
                                            theme::SURFACE
                                        }))
                                        .border_b_1()
                                        .border_color(rgb(theme::LINE))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .flex_shrink_0()
                                                .text_color(rgb(theme::MUTED))
                                                .text_xs()
                                                .w(px(64.))
                                                .child(
                                                    e.occurred_time
                                                        .clone()
                                                        .unwrap_or_else(|| "—".into()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .max_w(px(88.))
                                                .border_1()
                                                .border_color(rgb(theme::LINE))
                                                .rounded_md()
                                                .px_2()
                                                .py_1()
                                                .text_xs()
                                                .text_color(rgb(theme::BRAND))
                                                .bg(rgb(theme::BG))
                                                .truncate()
                                                .child(e.category.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .child(transaction_summary(
                                                            e.merchant.as_deref(),
                                                            &e.note,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .debug_selector(move || {
                                                            format!("row-source-{index}")
                                                        })
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(rgb(theme::MUTED))
                                                        .child(e.source_label),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .whitespace_nowrap()
                                                .debug_selector(move || {
                                                    format!("row-amount-{index}")
                                                })
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .flex_shrink_0()
                                                .text_color(rgb(if e.special.is_some() {
                                                    theme::BRAND
                                                } else if e.income {
                                                    0x4dd0b8
                                                } else {
                                                    0xffa479
                                                }))
                                                .child(format!(
                                                    "{}{}",
                                                    e.special.as_ref().map_or(
                                                        if e.income { "+" } else { "−" },
                                                        |s| s.label()
                                                    ),
                                                    yuan(e.fen as i128)
                                                )),
                                        )
                                        .when(e.income || e.special.is_some(), |el| {
                                            el.child(div().w(px(48.)).flex_shrink_0())
                                        })
                                        .when(!e.income && e.special.is_none(), |el| {
                                            el.child(
                                                div()
                                                    .id(("refund-row", index))
                                                    .w(px(48.))
                                                    .flex_shrink_0()
                                                    .text_right()
                                                    .cursor_pointer()
                                                    .text_color(rgb(theme::BRAND))
                                                    .child("记退款")
                                                    .tip(
                                                        self.hints()
                                                            && self.selected_row == Some(index),
                                                        "Ctrl+F9",
                                                    )
                                                    .on_click(cx.listener(move |this, _, w, cx| {
                                                        this.open_refund(&parent, w, cx)
                                                    }))
                                                    .apply(motion::quiet),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id(("edit", index))
                                                .w(px(48.))
                                                .flex_shrink_0()
                                                .text_right()
                                                .debug_selector(move || format!("edit-{index}"))
                                                .cursor_pointer()
                                                .text_color(rgb(theme::BRAND))
                                                .child(if selected {
                                                    "▶ 编辑"
                                                } else {
                                                    "编辑"
                                                })
                                                .tip(
                                                    self.hints()
                                                        && self.selected_row == Some(index),
                                                    "F2",
                                                )
                                                .on_click(cx.listener(move |this, _, w, cx| {
                                                    this.open_row(&edit, false, w, cx)
                                                }))
                                                .apply(motion::quiet),
                                        )
                                        .child(
                                            div()
                                                .id(("delete", index))
                                                .debug_selector(move || format!("delete-{index}"))
                                                .cursor_pointer()
                                                .text_color(rgb(theme::MUTED))
                                                .child("删除")
                                                .tip(
                                                    self.hints()
                                                        && self.selected_row == Some(index),
                                                    "Ctrl+D",
                                                )
                                                .on_click(cx.listener(move |this, _, w, cx| {
                                                    this.open_row(&delete, true, w, cx)
                                                }))
                                                .apply(motion::quiet),
                                        )
                                        .apply(|el| {
                                            crate::motion::feedback(
                                                el,
                                                if selected {
                                                    theme::SELECTED
                                                } else {
                                                    theme::SURFACE
                                                },
                                            )
                                        });
                                    // Keep one direct scroll child per transaction for F8/F9 navigation.
                                    div()
                                        .when(
                                            index == 0 || self.rows[index - 1].day != e.day,
                                            |group| {
                                                let (income, net) = self.ledger_stats.days[&e.day];
                                                group.child(
                                                    div()
                                                        .debug_selector(move || {
                                                            format!("ledger-day-{index}")
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .px_4()
                                                        .min_h(px(36.))
                                                        .bg(rgb(theme::BG))
                                                        .text_xs()
                                                        .text_color(rgb(theme::MUTED))
                                                        .child(
                                                            div()
                                                                .font_weight(
                                                                    gpui::FontWeight::SEMIBOLD,
                                                                )
                                                                .text_color(rgb(theme::INK))
                                                                .child(e.day.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_wrap()
                                                                .gap_3()
                                                                .when(income > 0, |d| {
                                                                    d.child(format!(
                                                                        "收入 {}",
                                                                        yuan(income)
                                                                    ))
                                                                })
                                                                .child(format!(
                                                                    "净支出 {}",
                                                                    yuan(net)
                                                                )),
                                                        ),
                                                )
                                            },
                                        )
                                        .child(row)
                                }));
                            panel
                                .when(!inline_bulk, |panel| panel.child(self.bulk_bar(cx)))
                                .tip(self.hints(), "F8 下一笔 · F9 下一笔支出")
                                .child(
                                    div()
                                        .flex()
                                        .gap_4()
                                        .flex_1()
                                        .min_h_0()
                                        .child(list)
                                        .when(wide, |layout| {
                                            layout.child(self.transaction_detail())
                                        }),
                                )
                        },
                    )
                    .when(
                        !self.probe && self.page == Page::Ledger && self.rows.is_empty(),
                        |p| p.child(self.trash_entry(cx)),
                    )
                    .when(self.probe && self.page == Page::Ledger, |panel| {
                        panel.child(
                            uniform_list("sample-list", SAMPLE_SIZE, |range, _, _| {
                                range
                                    .map(|index| {
                                        div()
                                            .h(px(46.))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .px_4()
                                            .bg(rgb(theme::SURFACE))
                                            .border_b_1()
                                            .border_color(rgb(theme::LINE))
                                            .child(sample_label(index))
                                            .child("− ¥35.50")
                                    })
                                    .collect()
                            })
                            .flex_1()
                            .min_h_0(),
                        )
                    })
                    .opacity(alpha),
            )
            .when(
                !self.preview() && self.draft.is_none() && !self.bulk.trash.open,
                |root| {
                    root.child(
                        div()
                            .absolute()
                            .left(px(if compact { 10. } else { 24. }))
                            .bottom(px(if window.viewport_size().height < px(600.) {
                                16.
                            } else {
                                82.
                            }))
                            .w(px(if compact { 108. } else { theme::SIDEBAR - 48. }))
                            .h(px(46.))
                            .id("assistant-launch")
                            .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
                            .debug_selector(|| "nav-2".into())
                            .role(gpui::Role::Button)
                            .aria_label("AI 助手")
                            .aria_keyshortcuts("Control+3")
                            .rounded(px(24.))
                            .bg(rgb(0x304f9b))
                            .border_1()
                            .border_color(rgb(0x557eda))
                            .text_color(rgb(theme::ON_PRIMARY))
                            .shadow_lg()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("✦  AI 助手")
                            .tip(self.hints(), "Ctrl+3")
                            .on_click(cx.listener(|s, _, w, cx| s.toggle_assistant(w, cx)))
                            .apply(|el| {
                                motion::button("launch-motion", el, 0x304f9b, 0x355aab, 0x243665)
                            }),
                    )
                },
            )
            .when(assistant_open || assistant_moving, |root| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .flex()
                        .items_end()
                        .child(
                            div()
                                .id("assistant-backdrop")
                                .absolute()
                                .inset_0()
                                .occlude()
                                .on_click(cx.listener(|s, _, w, cx| {
                                    if s.keys.assistant_return.is_some() && s.draft.is_none() {
                                        s.toggle_assistant(w, cx)
                                    }
                                })),
                        )
                        .pl(px(if compact { 140. } else { 238. }))
                        .pb(px(if window.viewport_size().height < px(700.) {
                            12.
                        } else {
                            82.
                        }))
                        .child(
                            div()
                                .id("assistant-float")
                                .occlude()
                                .debug_selector(move || {
                                    if assistant_open {
                                        "assistant-float"
                                    } else {
                                        "assistant-exit"
                                    }
                                    .into()
                                })
                                .w(px(395.))
                                .h(px(528.).min(window.viewport_size().height - px(65.)))
                                .rounded(px(18.))
                                .bg(rgb(0x171f2e))
                                .border_1()
                                .border_color(rgb(0x435574))
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .h(px(58.))
                                        .flex_shrink_0()
                                        .px(px(17.))
                                        .bg(rgb(0x243961))
                                        .child(
                                            div()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .child("✦  AI 助手"),
                                        )
                                        .child(div().text_xs().text_color(rgb(0xbecfe9)).child(
                                            if self.assistant.active.is_some() {
                                                "已授权"
                                            } else {
                                                "未授权"
                                            },
                                        ))
                                        .child(div().flex_1())
                                        .child(self.assistant_reset(cx))
                                        .child(
                                            div()
                                                .id("assistant-close")
                                                .debug_selector(|| "assistant-close".into())
                                                .role(gpui::Role::Button)
                                                .aria_label("收起助手")
                                                .cursor_pointer()
                                                .p_2()
                                                .rounded_md()
                                                .child("−")
                                                .tip(self.hints(), "Esc")
                                                .on_click(cx.listener(|s, _, w, cx| {
                                                    s.toggle_assistant(w, cx)
                                                }))
                                                .apply(|el| crate::motion::feedback(el, 0x243961)),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_h_0()
                                        .p(px(14.))
                                        .child(self.assistant_panel(cx)),
                                ),
                        )
                        .opacity(assistant_alpha)
                        .when(!assistant_open, |p| {
                            p.child(div().absolute().inset_0().occlude())
                        }),
                )
            })
            .when(self.bulk.trash.open, |root| {
                root.child(self.trash_panel(cx))
            })
            .when_some(
                self.draft.as_ref().or(self.overlays.outgoing.as_ref()),
                |root, draft| {
                    // The widget owns its entrance and focus scope. Fade only this local layer on exit.
                    root.child(
                        div()
                            .absolute()
                            .inset_0()
                            .opacity(if self.draft.is_some() {
                                1.
                            } else {
                                entry_alpha
                            })
                            .child(self.entry_modal(draft, cx))
                            .when(self.draft.is_none(), |p| {
                                p.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .occlude()
                                        .debug_selector(|| "entry-exit".into()),
                                )
                            }),
                    )
                },
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(theme::FONT)
            .track_focus(&root_focus)
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, cx| {
                s.hold_ctrl(e.modifiers.control, cx)
            }))
            .when(!window.is_fullscreen(), |root| {
                root.child(title_bar(window.is_maximized()))
            })
            .child(content)
    }
}

#[cfg(all(test, debug_assertions))]
mod native_ui {
    use super::*;
    use core::prelude::v1::test;
    use expenses_track::storage::Entry;
    use std::sync::Arc;

    fn click(cx: &mut VisualTestContext, id: &'static str) {
        cx.run_until_parked();
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    }

    #[test]
    fn caption_regions_stay_above_overlays() {
        with_window(|_, view, cx| {
            for (width, height) in [(720., 550.), (1024., 600.), (1440., 900.)] {
                cx.simulate_resize(gpui::size(px(width), px(height)));
                cx.run_until_parked();
                for key in ["ctrl-3", "escape", "ctrl-n"] {
                    cx.simulate_keystrokes(key);
                    cx.run_until_parked();
                    let mut left = px(0.);
                    for id in ["win-drag", "win-min", "win-max", "win-close"] {
                        let b = cx.debug_bounds(id).unwrap();
                        assert_eq!(b.left(), left);
                        assert_eq!(b.top(), px(0.));
                        assert_eq!(b.bottom(), px(34.));
                        if id != "win-drag" {
                            assert_eq!(b.size.width, px(46.));
                        }
                        left = b.right();
                    }
                    assert_eq!(left, px(width));
                    if key == "ctrl-3" {
                        let panel = cx.debug_bounds("assistant-float").unwrap();
                        assert!(
                            panel.top() >= px(34.)
                                && panel.right() <= px(width)
                                && panel.bottom() <= px(height),
                            "{panel:?}"
                        );
                    }
                }
                assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx))));
                cx.run_until_parked();
                view.read_with(cx, |s, _| assert!(s.draft.as_ref().unwrap().exit_prompt()));
                click(cx, "discard");
            }
        })
    }
    #[test]
    fn assistant_reset_keeps_manual_handoff() {
        with_window(|_, view, cx| {
            click(cx, "nav-2");
            cx.simulate_input("午餐 32 元");
            click(cx, "assistant-reset");
            view.read_with(cx, |s, _| {
                assert!(s.assistant.message.contains("已清空回复"))
            });
            click(cx, "ai-manual");
            view.read_with(cx, |s, _| assert!(s.draft.is_some()));
        });
    }
    #[test]
    fn assistant_restores_search_input() {
        with_window(|_, view, cx| {
            click(cx, "nav-1");
            cx.simulate_keystrokes("ctrl-f");
            cx.run_until_parked();
            cx.simulate_input("晚");
            for mouse in [false, true] {
                if mouse {
                    click(cx, "nav-2")
                } else {
                    cx.simulate_keystrokes("ctrl-3");
                    cx.run_until_parked();
                }
                cx.simulate_keystrokes("tab shift-tab ctrl-n");
                cx.run_until_parked();
                cx.simulate_input("问");
                view.read_with(cx, |s, _| assert!(s.draft.is_none()));
                if mouse {
                    click(cx, "assistant-close")
                } else {
                    cx.simulate_keystrokes("escape");
                    cx.run_until_parked();
                }
                cx.simulate_input("饭");
                cx.run_until_parked();
                view.read_with(cx, |s, cx| {
                    assert_eq!(
                        s.filters.keyword.read(cx).text(),
                        if mouse { "晚饭饭" } else { "晚饭" }
                    )
                });
            }
            view.read_with(cx, |s, cx| {
                assert_eq!(s.assistant.retained_input(cx), "问问");
                assert_eq!(s.filters.keyword.read(cx).text(), "晚饭饭");
                assert!(s.applied == Filter::default());
            });
        })
    }
    #[test]
    fn assistant_multiline_input() {
        with_window(|_, view, cx| {
            click(cx, "nav-2");
            cx.simulate_input("午餐");
            cx.simulate_keystrokes("shift-enter");
            cx.simulate_input("32 元");
            cx.run_until_parked();
            assert!(cx.debug_bounds("assistant-query").unwrap().size.height >= px(80.));
            view.read_with(cx, |s, cx| {
                assert_eq!(s.assistant.retained_input(cx), "午餐\n32 元")
            });
        });
    }
    #[test]
    fn assistant_wrap_and_double_click() {
        with_window(|_, view, cx| {
            click(cx, "nav-2");
            let text = "午餐32元🍜abc".repeat(36);
            cx.simulate_input(&text);
            cx.run_until_parked();
            view.read_with(cx, |s, cx| {
                assert_eq!(s.assistant.retained_input(cx), text);
                assert!(s.assistant.visual_rows(cx) > 3);
            });
            let position = cx.debug_bounds("assistant-query").unwrap().center();
            cx.simulate_click(position, Default::default());
            cx.simulate_event(gpui::MouseDownEvent {
                position,
                button: gpui::MouseButton::Left,
                click_count: 2,
                ..Default::default()
            });
            cx.simulate_event(gpui::MouseUpEvent {
                position,
                button: gpui::MouseButton::Left,
                click_count: 2,
                ..Default::default()
            });
            cx.run_until_parked();
            cx.simulate_input("替换");
            cx.run_until_parked();
            view.read_with(cx, |s, cx| {
                assert_eq!(s.assistant.retained_input(cx), "替换");
                assert_eq!(s.assistant.visual_rows(cx), 1);
            });
        });
    }
    #[test]
    fn escape_note_only_requires_confirmation() {
        with_window(|worker, view, cx| {
            click(cx, "new-entry");
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
            cx.simulate_input("午饭");
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            // Finish the 160 ms entry transition on the same clock used by Render.
            cx.background_executor
                .advance_clock(std::time::Duration::from_millis(200));
            view.update(cx, |s, cx| {
                assert_eq!(
                    s.overlays
                        .entry
                        .sample(true, cx.background_executor().now()),
                    (1., false)
                );
                cx.notify();
            });
            cx.run_until_parked();
            // Modal separately animates its top margin on the widget's wall clock.
            std::thread::sleep(gpui_widgets::motion::mid_duration());
            cx.update(|w, _| w.refresh());
            cx.run_until_parked();
            let bounds = cx.debug_bounds("confirm-discard").unwrap();
            assert!(cx.debug_bounds("tip-Enter").is_none());
            for ms in [150, 400] {
                cx.simulate_modifiers_change(Modifiers {
                    control: true,
                    ..Default::default()
                });
                cx.run_until_parked();
                cx.background_executor
                    .advance_clock(std::time::Duration::from_millis(ms));
                cx.run_until_parked();
                assert_eq!(cx.debug_bounds("tip-Enter").is_some(), ms == 400);
                assert_eq!(cx.debug_bounds("confirm-discard").unwrap(), bounds);
                cx.simulate_modifiers_change(Default::default());
                cx.run_until_parked();
                view.read_with(cx, |s, _| assert!(!s.keys.visible));
                cx.background_executor
                    .advance_clock(std::time::Duration::from_millis(40));
                cx.update(|w, _| w.refresh());
                cx.run_until_parked();
                assert!(cx.debug_bounds("tip-Enter").is_none());
            }
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
        });
    }
    #[test]
    fn outside_and_discard_share_guard() {
        with_window(|worker, view, cx| {
            click(cx, "new-entry");
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            let outside = |cx: &mut VisualTestContext| {
                cx.simulate_click(gpui::point(px(30.), px(100.)), Default::default());
                cx.run_until_parked();
            };
            click(cx, "new-entry");
            outside(cx);
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            click(cx, "new-entry");
            cx.simulate_input("17");
            outside(cx);
            click(cx, "keep-editing");
            click(cx, "review");
            outside(cx);
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            click(cx, "discard");
            outside(cx);
            click(cx, "confirm-discard");
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
        });
    }
    #[test]
    fn overlay_exit_reverses_and_cannot_save_twice() {
        with_window(|worker, view, cx| {
            let advance = |cx: &mut VisualTestContext, ms| {
                cx.background_executor
                    .advance_clock(std::time::Duration::from_millis(ms));
                cx.update(|w, _| w.refresh());
                cx.run_until_parked();
            };
            click(cx, "nav-2");
            advance(cx, 180);
            click(cx, "assistant-close");
            assert!(cx.debug_bounds("assistant-exit").is_some());
            cx.simulate_keystrokes("ctrl-3");
            cx.run_until_parked();
            advance(cx, 200);
            assert!(cx.debug_bounds("assistant-float").is_some());
            click(cx, "assistant-close");
            advance(cx, 150);
            assert!(cx.debug_bounds("assistant-exit").is_none());
            click(cx, "new-entry");
            cx.simulate_input("15");
            click(cx, "review");
            advance(cx, 200);
            click(cx, "done");
            assert!(cx.debug_bounds("entry-exit").is_some());
            click(cx, "done");
            advance(cx, 160);
            assert!(cx.debug_bounds("entry-exit").is_none());
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                1
            );
        });
    }
    #[test]
    fn assistant_outside_click_only_dismisses() {
        with_window(|_, view, cx| {
            click(cx, "nav-2");
            cx.simulate_input("午餐 32 元");
            cx.run_until_parked();
            let p = cx.debug_bounds("assistant-float").unwrap().origin;
            cx.simulate_click(p + point(px(30.), px(24.)), Modifiers::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("assistant-float").is_some());
            click(cx, "new-entry");
            cx.run_until_parked();
            assert!(cx.debug_bounds("assistant-float").is_none());
            view.read_with(cx, |s, cx| {
                assert!(s.draft.is_none());
                assert_eq!(s.assistant.retained_input(cx), "午餐 32 元");
            });
        });
    }
    #[test]
    fn assistant_overlay_keeps_page() {
        with_window(|_, view, cx| {
            for id in ["nav-0", "nav-1", "nav-3", "nav-4"] {
                click(cx, id);
                let page = view.read_with(cx, |s, _| s.page);
                click(cx, "nav-2");
                assert!(cx.debug_bounds("assistant-float").is_some());
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
                assert!(cx.debug_bounds("assistant-float").is_none());
                view.read_with(cx, |s, _| assert_eq!(s.page, page));
            }
        })
    }
    #[test]
    fn launcher_clears_navigation() {
        with_window(|_, _, cx| {
            for (width, height) in [(720., 550.), (1440., 900.)] {
                cx.simulate_resize(gpui::size(px(width), px(height)));
                for id in ["nav-0", "nav-1", "nav-3", "nav-4"] {
                    click(cx, id);
                    let button = cx.debug_bounds("nav-2").unwrap();
                    let last = cx.debug_bounds("nav-4").unwrap();
                    assert!(
                        button.top() >= last.bottom() && button.bottom() <= px(height),
                        "{button:?} {last:?}"
                    );
                }
            }
        })
    }
    #[test]
    fn ctrl_hold_hints() {
        with_window(|_, view, cx| {
            use std::time::Duration;
            cx.run_until_parked();
            let before = cx.debug_bounds("nav-3").unwrap();
            let stable = |cx: &mut VisualTestContext| {
                ["nav-2", "toolbar-search"].map(|id| cx.debug_bounds(id).unwrap())
            };
            let layout = stable(cx);
            for ms in [150, 400] {
                cx.simulate_modifiers_change(Modifiers {
                    control: true,
                    ..Default::default()
                });
                cx.run_until_parked();
                cx.background_executor
                    .advance_clock(Duration::from_millis(ms));
                cx.run_until_parked();
                view.read_with(cx, |s, _| {
                    assert_eq!(
                        (s.keys.timer.is_some(), s.keys.visible, s.hints()),
                        (true, ms == 400, ms == 400)
                    )
                });
                assert_eq!(cx.debug_bounds("tip-Ctrl+4").is_some(), ms == 400);
                assert_eq!(cx.debug_bounds("nav-3").unwrap(), before);
                assert_eq!(stable(cx), layout);
                cx.simulate_modifiers_change(Default::default());
                cx.background_executor
                    .advance_clock(Duration::from_millis(400));
                cx.run_until_parked();
                assert!(cx.debug_bounds("tip-Ctrl+4").is_none());
            }
        })
    }
    fn with_window(test: impl FnOnce(&Worker, &Entity<Desktop>, &mut VisualTestContext)) {
        with_fixture(|_| {}, test)
    }
    #[test]
    #[ignore = "timing: run without concurrent tests"]
    fn virtual_ui_p95_10k() {
        use std::time::{Duration, Instant};
        with_fixture(
            |path| {
                drop(expenses_track::storage::Ledger::open(path).unwrap());
                let db = rusqlite::Connection::open(path).unwrap();
                assert_eq!(db.execute("WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<10000)
            INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note)
            SELECT printf('sample-%d',n),'expense',100,date('now','localtime','start of month',CASE WHEN n%2=0 THEN '0 months' ELSE '-1 month' END),
            (SELECT id FROM categories WHERE name='餐饮' AND direction='expense'),CASE WHEN n%4<2 THEN '午餐' ELSE '晚餐' END FROM seq",[]).unwrap(),10000);
            },
            |_, view, cx| {
                for filter in [false, true] {
                    if filter {
                        click(cx, "nav-1");
                    }
                    let mut samples = Vec::new();
                    for i in 0..32 {
                        let word = if i % 2 == 0 { "午餐" } else { "晚餐" };
                        if filter {
                            cx.update(|w, cx| {
                                view.update(cx, |s, cx| {
                                    s.filters
                                        .keyword
                                        .update(cx, |t, cx| t.set_text(word.to_owned(), w, cx))
                                })
                            });
                            cx.run_until_parked();
                        }
                        let start = Instant::now();
                        click(
                            cx,
                            if filter {
                                "action-0"
                            } else if i % 2 == 0 {
                                "month-0"
                            } else {
                                "month-1"
                            },
                        );
                        let elapsed = start.elapsed();
                        view.read_with(cx, |s, _| {
                            assert!(!s.busy);
                            if filter {
                                assert_eq!(s.applied.keyword, word);
                                assert_eq!(s.pages, 167);
                                assert_eq!(s.rows.len(), 30);
                                assert!(s.rows.iter().all(|r| r.note == word));
                            } else {
                                assert_eq!(s.month, i % 2 - 1);
                                assert_eq!(s.overview.as_ref().unwrap().count, 5000);
                            }
                        });
                        if i >= 2 {
                            samples.push(elapsed);
                        }
                    }
                    samples.sort();
                    println!("virtual filter={filter} P95 {:?}", samples[28]);
                    assert!(samples[28] <= Duration::from_millis(500));
                }
            },
        );
    }
    fn with_fixture(
        seed: impl FnOnce(&std::path::Path),
        test: impl FnOnce(&Worker, &Entity<Desktop>, &mut VisualTestContext),
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // Parallel tests can observe the same Windows system clock tick.
        static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "expenses-gpui-{}-{}-{}",
            NEXT_DIR.fetch_add(1, Ordering::Relaxed),
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        seed(&dir.join("test.sqlite3"));
        let worker = Arc::new(Worker::start(dir.join("test.sqlite3")).unwrap());
        {
            let mut app = TestAppContext::single();
            app.update(gpui_widgets::text_area::bind_keys);
            let (view, cx) = app.add_window_view(|_, cx| {
                let mut s = Desktop {
                    worker: Some(worker.clone()),
                    month: 0,
                    overview: None,
                    stats: Default::default(),
                    ledger_stats: Default::default(),
                    rows: vec![],
                    filters: Filters::new(cx),
                    applied: Filter::default(),
                    keys: Default::default(),
                    page_motion: Default::default(),
                    overlays: Default::default(),
                    bulk: Default::default(),
                    selected_row: None,
                    ledger_scroll: Default::default(),
                    pages: 1,
                    catalog: Default::default(),
                    busy: false,
                    uncertain: false,
                    status: String::new(),
                    _entry_navigation: Desktop::entry_navigation(cx),
                    draft: None,
                    settings: settings::Settings::new(cx),
                    assistant: assistant::Assistant::new(cx),
                    import_page: Default::default(),
                    input: None,
                    page: Page::Overview,
                    probe: false,
                };
                s.request(None, cx);
                s
            });
            cx.run_until_parked();
            test(&worker, &view, cx);
            app.quit();
        }
        Arc::try_unwrap(worker).ok().unwrap().shutdown().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn settings_responsive_sections() {
        with_window(|_, _, cx| {
            click(cx, "nav-4");
            assert!(cx.debug_bounds("prefs-info").is_some());
            click(cx, "prefs-models");
            for width in [720., 1024., 1440.] {
                cx.simulate_resize(gpui::size(px(width), px(720.)));
                cx.run_until_parked();
                let data = cx.debug_bounds("data-panel").unwrap();
                let model = cx.debug_bounds("config-switch").unwrap();
                assert!(model.right() <= px(width) && data.right() <= px(width));
                let column = cx.debug_bounds("model-column").unwrap();
                let key = cx.debug_bounds("key-guidance").unwrap();
                assert!(key.top() >= column.bottom() && key.right() <= px(width));
                if width >= 960. {
                    assert!(model.right() <= column.left())
                } else {
                    assert!(model.bottom() <= column.top())
                }
                if width < 960. {
                    assert!(data.bottom() <= model.top())
                } else {
                    assert!(data.right() <= model.left())
                }
            }
        })
    }
    #[test]
    fn settings_sections_keep_rail_except_during_edits() {
        with_window(|_, _, cx| {
            click(cx, "nav-4");
            click(cx, "prefs-data");
            assert!(cx.debug_bounds("data-save").is_some());
            click(cx, "categories");
            click(cx, "toggle0");
            assert!(cx.debug_bounds("prefs-home").is_none());
            click(cx, "cat-back");
            click(cx, "prefs-models");
            assert!(cx.debug_bounds("config-switch").is_some());
            click(cx, "prefs-home");
            assert!(cx.debug_bounds("prefs-info").is_some());
        });
    }
    #[test]
    fn settings_category_toggle() {
        with_window(|w, view, cx| {
            click(cx, "nav-4");
            cx.simulate_keystrokes("ctrl-g");
            cx.run_until_parked();
            for _ in 0..2 {
                assert!(cx.debug_bounds("cat-other").is_some());
                assert!(
                    cx.debug_bounds("cat-add").unwrap().bottom()
                        <= cx.debug_bounds("cat-other").unwrap().top()
                );
                cx.simulate_keystrokes("f6");
                cx.run_until_parked();
            }
            click(cx, "toggle0");
            click(cx, "cat-back");
            assert!(w.catalog().unwrap().recv().unwrap().unwrap().items[0].active);
            for key in ["down", "f2", "f4"] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
            }
            assert!(cx.debug_bounds("cat-input").is_some());
            for key in ["escape", "up"] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
            }
            for active in [false, true] {
                for key in ["f4", "ctrl-s"] {
                    cx.simulate_keystrokes(key);
                    cx.run_until_parked();
                }
                view.read_with(cx, |s, _| assert_eq!(s.catalog.items[0].active, active));
                assert_eq!(
                    w.catalog().unwrap().recv().unwrap().unwrap().items[0].active,
                    active
                );
            }
            for key in ["f6", "f9", "f6", "f9", "ctrl-s"] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
            }
            view.read_with(cx, |s, _| assert!(s.settings.message.contains("不能为空")));
            for _ in 0..2 {
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
            }
            assert!(cx.debug_bounds("categories").is_some());
        });
    }
    #[test]
    fn settings_backup_cancel_then_replace() {
        // Capture only this flow's output; parallel tests must not pollute the check.
        const MARKER: &str = "ET-fixture-secret-83c4d599";
        let check = |bytes: &[u8]| {
            for needle in [
                MARKER.as_bytes().to_vec(),
                MARKER.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            ] {
                assert!(
                    !bytes.windows(needle.len()).any(|w| w == needle),
                    "检测到测试凭据泄露"
                );
            }
        };
        if std::env::var_os("ET_BACKUP_CAPTURE_CHILD").is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "native_ui::settings_backup_cancel_then_replace",
                    "--nocapture",
                ])
                .env("ET_BACKUP_CAPTURE_CHILD", "1")
                .output()
                .unwrap();
            check(&out.stdout);
            check(&out.stderr);
            assert!(
                out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"),
                "{} {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
        with_window(|w, view, cx| {
            use expenses_track::{
                ai::Protocol,
                authorization::{Session, Target},
            };
            let t = Target::new(Protocol::Claude, "https://fixture.invalid", "fixture").unwrap();
            let mut session = Session::default();
            session.enable(t.clone(), MARKER.into()).unwrap();
            view.update(cx, |s, _| s.assistant.active = Some((t, Arc::new(session))));
            let dir =
                std::env::temp_dir().join(format!("expenses-restore-ui-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            click(cx, "nav-4");
            click(cx, "data-panel");
            let choose = |path, cx: &mut VisualTestContext| {
                view.update(cx, |s, cx| s.selected_data(path, cx));
                cx.run_until_parked();
            };
            choose(dir.clone(), cx);
            let file = std::fs::read_dir(&dir)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let entry = Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                day: "2026-01-02".into(),
                category: "餐饮".into(),
                fen: 100,
                note: String::new(),
            };
            assert_eq!(
                w.request(Some(Change::Create("ui".into(), entry)))
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap()
                    .count,
                1
            );
            click(cx, "data-recent0");
            cx.run_until_parked();
            assert!(cx.debug_bounds("data-replace").is_some());
            cx.simulate_keystrokes("ctrl-s");
            cx.run_until_parked();
            assert!(cx.debug_bounds("data-cancel").is_some());
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("data-open").is_some());
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("data-panel").is_some());
            cx.simulate_keystrokes("ctrl-b");
            cx.run_until_parked();
            assert!(cx.debug_bounds("data-open").is_some());
            let original = dir.join("original.sqlite3");
            std::fs::rename(&file, &original).unwrap();
            w.snapshot(file.clone()).unwrap().recv().unwrap().unwrap();
            click(cx, "data-recent0");
            cx.run_until_parked();
            assert!(cx.debug_bounds("data-replace").is_none());
            view.read_with(cx, |s, _| {
                assert!(s.settings.message.contains("备份文件已变化"))
            });
            std::fs::remove_file(&file).unwrap();
            std::fs::rename(original, &file).unwrap();
            assert_eq!(w.request(None).unwrap().recv().unwrap().unwrap().count, 1);
            choose(file, cx);
            click(cx, "data-replace");
            view.read_with(cx, |s, _| {
                assert!(
                    s.settings.message.contains("已恢复"),
                    "{}",
                    s.settings.message
                );
                assert!(s.overview.is_none() && s.rows.is_empty() && !s.busy)
            });
            assert_eq!(w.request(None).unwrap().recv().unwrap().unwrap().count, 0);
            let files = std::fs::read_dir(&dir)
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(files.len(), 2);
            for file in files {
                let bytes = std::fs::read(file.path()).unwrap();
                assert!(bytes.starts_with(b"SQLite format 3\0"));
                check(&bytes);
            }
            std::fs::remove_dir_all(dir).unwrap();
        });
    }
    #[test]
    fn escape_invalidates_connection_guard_and_cancels_restore() {
        with_window(|_, view, cx| {
            click(cx, "nav-4");
            click(cx, "prefs-models");
            let guard = view.update(cx, |s, cx| {
                cx.notify();
                s.settings.simulate_testing()
            });
            cx.run_until_parked();
            assert!(guard.upgrade().is_some());
            cx.simulate_keystrokes("escape");
            assert!(guard.upgrade().is_none());
            assert!(cx.debug_bounds("config-review").is_some());
            view.update(cx, |s, cx| {
                assert!(s.settings.message.contains("无法撤回"));
                s.settings.simulate_restore();
                cx.notify();
            });
            cx.run_until_parked();
            assert!(cx.debug_bounds("config-restore").is_some());
            cx.simulate_keystrokes("escape");
            assert!(cx.debug_bounds("config-review").is_some());
            view.read_with(cx, |s, _| {
                assert_eq!(s.settings.message, "配置操作已取消");
                assert!(s.assistant.active.is_none());
            });
        });
    }
    #[test]
    fn settings_require_target_and_delete_confirmation() {
        with_window(|_, view, cx| {
            click(cx, "nav-4");
            cx.simulate_keystrokes("f9");
            view.read_with(cx, |s, _| assert!(s.settings.message.contains("模型")));
            cx.simulate_keystrokes("f6 f7");
            cx.simulate_input("https://example.com");
            cx.simulate_keystrokes("f8");
            cx.simulate_input("qa-model");
            cx.simulate_keystrokes("f9");
            let msg = view.read_with(cx, |s, _| s.settings.message.clone());
            assert!(cx.debug_bounds("config-test").is_some(), "{msg}");
            cx.simulate_keystrokes("f9 ctrl-s escape");
            view.read_with(cx, |s, _| {
                assert!(s.settings.message.contains("未发送测试请求"))
            });
            assert!(cx.debug_bounds("config-review").is_some());
            click(cx, "config-remove");
            assert!(cx.debug_bounds("config-confirm").is_some());
            cx.simulate_keystrokes("escape");
            view.read_with(cx, |s, _| assert_eq!(s.settings.message, "配置操作已取消"));
            assert!(cx.debug_bounds("config-review").is_some());
            assert!(cx.debug_bounds("config-confirm").is_none());
        });
    }
    #[test]
    fn interpretation_requires_click_and_preserves_details() {
        use expenses_track::{
            ai::Protocol,
            authorization::{Session, Target},
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        with_window(|worker, view, cx| {
            click(cx, "nav-2");
            worker
                .request(Some(Change::Create(
                    "private-id".into(),
                    Entry {
                        merchant: None,
                        occurred_time: None,
                        income: false,
                        fen: 1299,
                        category: "餐饮".into(),
                        day: "2026-01-10".into(),
                        note: "private-note".into(),
                    },
                )))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
            view.update(cx, |s, cx| {
                s.assistant.simulate_answer(worker);
                cx.notify()
            });
            cx.run_until_parked();
            assert!(cx.debug_bounds("ai-interpret").is_none());
            view.update(cx, |s, cx| {
                let t = Target::new(Protocol::OpenAi, "https://example.invalid", "test").unwrap();
                let mut session = Session::default();
                session.enable(t.clone(), "test-only".into()).unwrap();
                s.assistant.active = Some((t, Arc::new(session)));
                s.assistant.mock_interpretation = Some(|prompt| {
                    assert!(
                        prompt.contains("12.99")
                            && prompt.contains("餐饮")
                            && !prompt.contains("private-")
                            && !prompt.contains("test-only")
                    );
                    match CALLS.fetch_add(1, Ordering::SeqCst) {
                        0 => Err("offline"),
                        1 => Ok("1 金额999".into()),
                        _ => Ok("1".into()),
                    }
                });
                cx.notify()
            });
            cx.run_until_parked();
            assert_eq!(CALLS.load(Ordering::SeqCst), 0);
            for (i, hint) in ["保留本地", "保留本地", "12.99"].into_iter().enumerate() {
                click(cx, "ai-interpret");
                assert_eq!(CALLS.load(Ordering::SeqCst), i + 1);
                view.read_with(cx, |s, _| {
                    assert!(
                        s.assistant.message.contains(hint) && !s.assistant.message.contains("999")
                    )
                });
            }
            click(cx, "ai-details");
            view.read_with(cx, |s, _| {
                assert_eq!(s.page, Page::Ledger);
                assert_eq!(s.rows.len(), 1);
                assert_eq!(s.rows[0].fen, 1299)
            });
        });
    }
    #[test]
    fn answer_revision_guards_details() {
        with_window(|worker, view, cx| {
            click(cx, "nav-2");
            view.update(cx, |s, cx| {
                s.assistant.simulate_answer(worker);
                cx.notify()
            });
            cx.run_until_parked();
            let entry = Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                fen: 1299,
                category: "餐饮".into(),
                day: "2026-01-10".into(),
                note: String::new(),
            };
            worker
                .request(Some(Change::Create("after".into(), entry)))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
            cx.simulate_keystrokes("f5");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(s.keys.assistant_return.is_some());
                assert!(s.applied == Filter::default());
                assert!(s.assistant.message.contains("过期"))
            });
            cx.simulate_keystrokes("f5");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.assistant.message.contains("已在本地")));
            cx.simulate_keystrokes("f5");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(s.page, Page::Ledger);
                assert_eq!(s.rows.len(), 1);
                assert_eq!(s.rows[0].fen, 1299);
                assert_eq!(s.filters.kind, 1)
            });
        });
    }
    #[test]
    fn assistant_clarifies_and_rejects_late_drafts() {
        with_window(|worker, view, cx| {
            click(cx, "nav-2");
            let deliver = |source: &str, current: &str, reply: &str, cx: &mut VisualTestContext| {
                cx.update(|w, cx| {
                    view.update(cx, |s, cx| {
                        s.assistant
                            .simulate_draft_reply(source, current, reply, w, cx);
                        cx.notify();
                    })
                });
                cx.run_until_parked();
            };
            for (input, intent, hint) in [
                ("买午饭", "amount", "补充金额"),
                ("午饭20晚饭30", "multiple", "逐笔"),
                ("朋友50元", "kind", "收入还是支出"),
                ("那天买菜10元", "day", "明确日期"),
            ] {
                deliver(input, input, &format!(r#"{{"intent":"{intent}"}}"#), cx);
                view.read_with(cx, |s, _| assert!(s.assistant.message.contains(hint)));
                assert!(cx.debug_bounds("ai-suggestions").is_some());
            }
            let reply = r#"{"intent":"draft","amount":"20","kind":"支出","day":"today","category":"餐饮","note":"午饭"}"#;
            deliver("午饭20", "午饭25", reply, cx);
            view.read_with(cx, |s, _| {
                assert!(s.assistant.message.contains("输入已变更"));
                assert!(s.draft.is_none());
            });
            assert!(cx.debug_bounds("ai-suggestions").is_some());
            cx.simulate_keystrokes("f2");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(s.assistant.message.contains("输入已变更"));
                assert!(s.draft.is_none());
            });
            deliver("午饭20", "午饭20", reply, cx);
            cx.simulate_keystrokes("f3");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            assert!(cx.debug_bounds("ai-suggestions").is_none());
            click(cx, "ai-action");
            click(cx, "discard");
            click(cx, "confirm-discard");
            deliver("午饭20", "午饭20", reply, cx);
            cx.simulate_keystrokes("f2");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.draft.is_some()));
            click(cx, "discard");
            click(cx, "confirm-discard");
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
        });
    }
    #[test]
    fn assistant_failure_keeps_input_for_manual_entry() {
        with_window(|worker, view, cx| {
            let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            click(cx, "nav-2");
            for error in ["授权失败", "限流", "损坏响应", "请求超时"] {
                cx.update(|w, cx| {
                    view.update(cx, |s, cx| {
                        s.assistant.simulate_failure(error, w, cx);
                        cx.notify()
                    })
                });
                cx.run_until_parked();
                view.read_with(cx, |s, _| assert_eq!(s.assistant.message, error));
                cx.simulate_keystrokes("f3");
                cx.run_until_parked();
                view.read_with(cx, |s, _| {
                    assert!(s.draft.as_ref().unwrap().assistant_manual)
                });
                click(cx, "discard");
                view.read_with(cx, |s, cx| {
                    assert_eq!(s.assistant.message, error);
                    assert_eq!(s.assistant.retained_input(cx), "午餐12.99")
                });
                assert!(rows().is_empty());
            }
            click(cx, "ai-manual");
            view.update(cx, |s, cx| {
                s.draft.as_mut().unwrap().set_test_date();
                cx.notify()
            });
            cx.run_until_parked();
            cx.simulate_input("12.99");
            click(cx, "review");
            assert!(rows().is_empty());
            click(cx, "done");
            let saved = rows();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].fen, 1299);
            view.read_with(cx, |s, cx| {
                assert_eq!(s.assistant.message, "手动记账已保存，请勿重复记账");
                assert_eq!(s.assistant.retained_input(cx), "午餐12.99");
            });
        });
    }
    #[test]
    #[ignore = "模拟模型挂起时的虚拟窗口取消反馈计时"]
    fn assistant_cancel_latency() {
        with_window(|worker, view, cx| {
            click(cx, "nav-2");
            let mut times = vec![];
            for i in 0..31 {
                let reply = view.update(cx, |s, cx| {
                    cx.notify();
                    s.assistant.pending_reply()
                });
                cx.run_until_parked();
                assert!(cx.debug_bounds("ai-suggestions").is_none());
                let target = cx.debug_bounds("ai-action").unwrap().center();
                let start = std::time::Instant::now();
                cx.simulate_click(target, Modifiers::default());
                cx.run_until_parked();
                assert!(cx.debug_bounds("ai-suggestions").is_some());
                let elapsed = start.elapsed();
                if i > 0 {
                    times.push(elapsed)
                }
                view.update(cx, |s, cx| reply(&mut s.assistant, cx));
            }
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
            times.sort();
            println!("assistant cancel p95={:?} max={:?}", times[28], times[29]);
            assert!(times[29] <= std::time::Duration::from_secs(1));
        });
    }
    #[test]
    fn assistant_requires_authorization() {
        with_window(|worker, view, cx| {
            click(cx, "nav-2");
            cx.simulate_keystrokes("ctrl-f");
            cx.run_until_parked();
            cx.simulate_input("午餐");
            let reply = view.update(cx, |s, cx| {
                assert_eq!(s.assistant.retained_input(cx), "午餐");
                cx.notify();
                s.assistant.pending_reply()
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("f4");
            cx.run_until_parked();
            view.update(cx, |s, cx| {
                reply(&mut s.assistant, cx);
                assert_eq!(s.assistant.retained_input(cx), "午餐");
            });
            click(cx, "ai-action");
            view.update(cx, |s, cx| {
                assert!(s.assistant.message.contains("设置"));
                s.assistant.simulate_cancel(cx);
            });
            cx.simulate_keystrokes("ctrl-f");
            cx.run_until_parked();
            cx.simulate_input("花了多少？");
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(s.assistant.message.contains("设置"));
            });
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
        });
    }
    #[test]
    fn export_visible_then_reimport_skips_existing() {
        with_window(|w, view, cx| {
            let dir = std::env::temp_dir().join(format!("expenses-csv-ui-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            let entry = Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                day: "2026-01-02".into(),
                category: "餐饮".into(),
                fen: 123,
                note: "测试,中文".into(),
            };
            w.request(Some(Change::Create("export-ui".into(), entry)))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
            click(cx, "nav-3");
            click(cx, "export-open");
            view.update(cx, |s, cx| {
                s.write_export(dir.clone(), Default::default(), cx)
            });
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(
                    s.import_page.message.contains("已导出 1 笔"),
                    "{}",
                    s.import_page.message
                )
            });
            let file = std::fs::read_dir(&dir)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let rows = import_page::decode(&file).unwrap();
            let p = w.preview(rows).unwrap().recv().unwrap().unwrap();
            assert_eq!(p.items.len(), 1);
            assert_eq!(p.items[0].status, expenses_track::storage::Status::Existing);
            assert_eq!(p.totals().count, 0);
            std::fs::remove_file(file).unwrap();
            std::fs::remove_dir(dir).unwrap();
        });
    }
    #[test]
    fn export_keyboard_ranges_and_cancel() {
        with_window(|_, _, cx| {
            click(cx, "nav-3");
            for (key, save) in [
                ("ctrl-e", true),
                ("f8", false),
                ("ctrl-s", false),
                ("ctrl-t", true),
                ("f10", true),
                ("ctrl-t", true),
                ("ctrl-up", false),
                ("ctrl-down", true),
                ("ctrl-backspace", true),
                ("f9", true),
                ("ctrl-backspace", false),
                ("f7", true),
                ("f8", false),
                ("f6", true),
            ] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                assert!(cx.debug_bounds("export-back").is_some(), "{key}");
                assert_eq!(cx.debug_bounds("export-save").is_some(), save, "{key}");
            }
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("pick-import").is_some());
        });
    }
    #[test]
    fn export_ranges_and_cancel() {
        with_window(|_, _, cx| {
            click(cx, "nav-3");
            click(cx, "export-open");
            assert!(cx.debug_bounds("export-save").is_some());
            click(cx, "export-dates");
            assert!(cx.debug_bounds("export-save").is_none());
            click(cx, "export-all");
            assert!(cx.debug_bounds("export-save").is_some());
            click(cx, "export-back");
            assert!(cx.debug_bounds("pick-import").is_some());
        });
    }
    #[test]
    #[ignore = "虚拟文件选择等待阶段的取消反馈计时，非万行解析或实机"]
    fn picker_cancel_feedback_latency() {
        with_window(|worker, view, cx| {
            click(cx, "nav-3");
            let mut samples = Vec::new();
            for i in 0..31 {
                click(cx, "pick-import");
                assert!(cx.did_prompt_for_paths());
                let target = cx.debug_bounds("cancel-preview").unwrap().center();
                let start = std::time::Instant::now();
                cx.simulate_click(target, Modifiers::default());
                cx.run_until_parked();
                assert!(cx.debug_bounds("pick-import").is_some());
                assert!(cx.debug_bounds("cancel-preview").is_none());
                let elapsed = start.elapsed();
                view.read_with(cx, |s, _| {
                    assert_eq!(s.import_page.message, "已取消预览，未写入账本。")
                });
                if i > 0 {
                    samples.push(elapsed)
                }
                cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
                cx.run_until_parked();
                view.read_with(cx, |s, _| assert!(s.import_page.preview.is_none()));
            }
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
            samples.sort();
            println!("picker cancel p95={:?} max={:?}", samples[28], samples[29]);
            assert!(samples[29] <= std::time::Duration::from_secs(1));
        });
    }
    #[test]
    #[ignore = "真实万行 CSV 解码并行虚拟窗口交互"]
    fn cancel_during_decode() {
        with_window(|worker, view, cx| {
            let mut csv =
                String::from("账本流水-v1\n账户标识,交易号,日期,收支,金额（元）,分类,备注,状态\n");
            for i in 0..10000 {
                csv.push_str(&format!(
                    "测试账户,{i:08},2026-01-02,支出,12.30,餐饮,早餐,成功\n"
                ));
            }
            click(cx, "nav-3");
            let token = view.update(cx, |s, cx| {
                cx.notify();
                s.import_page.start_test_preview()
            });
            cx.run_until_parked();
            let (tx, rx) = std::sync::mpsc::sync_channel(0);
            let parser = std::thread::spawn(move || {
                tx.send(()).unwrap();
                let (_, rows) = expenses_track::import::decode_statement(csv.as_bytes()).unwrap();
                (rows.len(), token.load(std::sync::atomic::Ordering::Acquire))
            });
            rx.recv().unwrap();
            click(cx, "toolbar-search");
            cx.simulate_input("早餐");
            click(cx, "action-0");
            view.read_with(cx, |s, _| assert_eq!(s.applied.keyword, "早餐"));
            click(cx, "nav-3");
            let target = cx.debug_bounds("cancel-preview").unwrap().center();
            assert!(!parser.is_finished());
            let start = std::time::Instant::now();
            cx.simulate_click(target, Modifiers::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("pick-import").is_some());
            let elapsed = start.elapsed();
            assert_eq!(parser.join().unwrap(), (10000, true));
            println!("decode cancel={elapsed:?}");
            assert!(elapsed <= std::time::Duration::from_secs(1));
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
        });
    }
    #[test]
    fn pending_import_allows_filter_input_and_ignores_late_picker() {
        with_window(|worker, view, cx| {
            click(cx, "nav-3");
            click(cx, "pick-import");
            assert!(cx.did_prompt_for_paths());
            click(cx, "nav-1");
            click(cx, "keyword");
            cx.simulate_input("早餐");
            click(cx, "action-0");
            view.read_with(cx, |s, _| assert_eq!(s.applied.keyword, "早餐"));
            click(cx, "nav-3");
            click(cx, "cancel-preview");
            assert!(cx.debug_bounds("pick-import").is_some());
            cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(s.import_page.preview.is_none());
                assert_eq!(s.import_page.message, "已取消预览，未写入账本。");
            });
            click(cx, "pick-import");
            cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
            cx.run_until_parked();
            assert!(cx.debug_bounds("review-import").is_some());
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
        });
    }
    #[test]
    fn replacement_preserves_choices_until_success() {
        with_window(|worker, view, cx| {
            click(cx, "nav-3");
            cx.simulate_keystrokes("ctrl-o");
            cx.run_until_parked();
            cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
            cx.run_until_parked();
            cx.simulate_keystrokes("f7 f9");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 2)
            });
            cx.simulate_keystrokes("f7 f10");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 1)
            });
            cx.simulate_keystrokes("f9");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 2)
            });
            cx.simulate_keystrokes("f8 f8 f8 f10");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-o");
            cx.run_until_parked();
            assert!(!cx.did_prompt_for_paths());
            cx.simulate_keystrokes("ctrl-o escape");
            cx.run_until_parked();
            assert!(!cx.did_prompt_for_paths());
            view.read_with(cx, |s, _| {
                assert_eq!(
                    s.import_page.preview.as_ref().unwrap().items[1].selected(),
                    Some(false)
                )
            });
            assert!(cx.debug_bounds("keep-1").is_some());
            click(cx, "pick-import");
            click(cx, "replace-preview");
            assert!(cx.did_prompt_for_paths());
            assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx))));
            cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
            cx.run_until_parked();
            assert!(cx.debug_bounds("resume-preview").is_some());
            click(cx, "resume-preview");
            for path in [None, Some("missing-replacement.csv"), Some("ledger-v1.csv")] {
                view.read_with(cx, |s, _| {
                    assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 1)
                });
                click(cx, "pick-import");
                assert!(!cx.did_prompt_for_paths());
                click(cx, "replace-preview");
                assert!(cx.did_prompt_for_paths());
                cx.simulate_path_prompt_response(|_| path.map(|p| vec![p.into()]));
                cx.run_until_parked();
                if path == Some("missing-replacement.csv") {
                    view.read_with(cx, |s, _| {
                        assert!(s.import_page.message.contains("仍显示原文件"))
                    });
                }
                assert_eq!(
                    worker.request(None).unwrap().recv().unwrap().unwrap().count,
                    0
                );
            }
            view.read_with(cx, |s, _| {
                assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 2)
            });
        });
    }
    #[test]
    fn import_selection_cancel_and_commit() {
        with_window(|worker, view, cx| {
            click(cx, "nav-3");
            assert!(cx.debug_bounds("pick-import").is_some());
            use expenses_track::storage::FilePreview;
            let preview = || {
                let (rows, format, digest) =
                    import_page::read_statement(std::path::Path::new("ledger-v1.csv")).unwrap();
                worker
                    .preview_file(rows, format, digest)
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap()
            };
            let FilePreview::New(p) = preview() else {
                panic!()
            };
            view.update(cx, |s, cx| {
                s.import_page.preview = Some(p);
                cx.notify()
            });
            for (width, height) in [(720., 720.), (1024., 550.), (1440., 900.)] {
                cx.simulate_resize(gpui::size(px(width), px(height)));
                cx.run_until_parked();
                let last = cx.debug_bounds("import-stat-3").unwrap();
                let action = cx.debug_bounds("skip-0").unwrap();
                let first = cx.debug_bounds("review-row-0").unwrap();
                let next = cx.debug_bounds("review-row-1").unwrap();
                assert_eq!(first.right(), next.right());
                let footer = cx.debug_bounds("review-footer").unwrap();
                assert!(
                    footer.bottom() <= px(height)
                        && footer.top() >= first.bottom()
                        && footer.right() <= px(width),
                    "{width} {footer:?} {first:?}"
                );
                assert!(
                    (first.right() - last.right()).abs() <= px(1.),
                    "{width} {first:?} {last:?}"
                );
                assert!(
                    last.right() <= px(width)
                        && last.bottom() <= action.top()
                        && action.bottom() <= px(height),
                    "{width} {last:?} {action:?}"
                );
            }
            click(cx, "request-discard-preview");
            click(cx, "resume-preview");
            assert!(cx.debug_bounds("review-footer").is_some());
            let (index, target) = view.read_with(cx, |s, _| {
                let current = s.import_page.preview.as_ref().unwrap().items[0]
                    .editable_category()
                    .unwrap();
                s.catalog
                    .items
                    .iter()
                    .filter(|c| c.active && !c.income)
                    .enumerate()
                    .find(|(_, c)| c.name != current)
                    .map(|(i, c)| (i, c.name.clone()))
                    .unwrap()
            });
            click(cx, "review-category-0");
            popup_click(cx, "review-category-0", 40., 23. + 32. * index as f32);
            view.read_with(cx, |s, _| {
                let p = s.import_page.preview.as_ref().unwrap();
                assert_eq!(p.items[0].editable_category(), Some(target.as_str()));
                assert_eq!(
                    p.batch().unwrap().rows[0].action.as_ref().unwrap().category,
                    target
                );
                assert_eq!(p.totals().count, 2);
            });
            click(cx, "skip-0");
            click(cx, "skip-1");
            assert!(cx.debug_bounds("review-import").is_none());
            cx.simulate_keystrokes("ctrl-r ctrl-s");
            cx.run_until_parked();
            assert!(cx.debug_bounds("commit-import").is_none());
            click(cx, "keep-0");
            let close = |cx: &mut gpui::VisualTestContext| {
                cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx)))
            };
            click(cx, "nav-4");
            click(cx, "data-panel");
            assert!(cx.debug_bounds("data-open").is_some());
            assert!(!close(cx));
            cx.run_until_parked();
            click(cx, "resume-preview");
            view.read_with(cx, |s, _| {
                assert_eq!(s.settings.message, "个人账本 · 人民币（CNY）")
            });
            view.read_with(cx, |s, _| {
                assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 1)
            });
            assert!(!close(cx));
            cx.run_until_parked();
            click(cx, "discard-preview");
            assert!(close(cx));
            let FilePreview::New(p) = preview() else {
                panic!()
            };
            view.update(cx, |s, cx| {
                s.import_page.preview = Some(p);
                cx.notify()
            });
            cx.run_until_parked();
            click(cx, "skip-1");
            cx.simulate_keystrokes("ctrl-s ctrl-r ctrl-r");
            cx.run_until_parked();
            for (width, height) in [(720., 720.), (1024., 550.), (1440., 900.)] {
                cx.simulate_resize(gpui::size(px(width), px(height)));
                cx.run_until_parked();
                let card = cx.debug_bounds("confirm-card").unwrap();
                let button = cx.debug_bounds("commit-import").unwrap();
                assert!(
                    card.top() >= px(0.)
                        && card.bottom() <= px(height)
                        && button.right() <= card.right()
                        && button.bottom() <= card.bottom(),
                    "{width} {card:?} {button:?}"
                );
                assert!(cx.debug_bounds("review-footer").is_none());
            }
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("review-import").is_some());
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
            click(cx, "review-import");
            cx.simulate_keystrokes("ctrl-s ctrl-s");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(s.import_page.message.contains("已入账 1 笔"))
            });
            click(cx, "nav-1");
            for (source, count) in [(1, 0), (2, 1), (3, 0), (4, 0), (5, 1), (6, 0), (7, 0)] {
                view.update(cx, |s, cx| {
                    s.filters.source = source;
                    cx.notify()
                });
                click(cx, "action-0");
                view.read_with(cx, |s, _| {
                    assert_eq!(s.applied.imported, Some(source >= 2));
                    assert_eq!(s.rows.len(), count)
                });
            }
            click(cx, "action-1");
            view.read_with(cx, |s, _| assert_eq!(s.applied.imported, None));
            click(cx, "nav-3");
            let FilePreview::Previous {
                id,
                details,
                history,
            } = preview()
            else {
                panic!()
            };
            assert_eq!(history.len(), 1);
            assert_eq!(history[0].id, id);
            assert_eq!(details.len(), 3);
            assert_eq!(details.iter().filter(|p| p.action.is_ok()).count(), 1);
            cx.simulate_keystrokes("ctrl-h");
            cx.run_until_parked();
            cx.simulate_keystrokes("f2");
            cx.run_until_parked();
            assert!(cx.debug_bounds("batch-0").is_some());
            cx.simulate_keystrokes("f8 f2");
            cx.run_until_parked();
            assert!(cx.debug_bounds("history-back").is_some());
            for (width, height) in [(720., 720.), (1024., 550.), (1440., 900.)] {
                cx.simulate_resize(gpui::size(px(width), px(height)));
                cx.run_until_parked();
                let summary = cx.debug_bounds("batch-summary").unwrap();
                let link = cx.debug_bounds("batch-ledger").unwrap();
                assert!(
                    link.bottom() <= summary.top()
                        && summary.right() <= px(width)
                        && summary.bottom() < px(height)
                );
            }
            for (key, index) in [
                ("ctrl-pagedown", 2),
                ("f8", 0),
                ("f7", 2),
                ("ctrl-pageup", 0),
            ] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                assert!(
                    cx.debug_bounds(if index == 0 {
                        "detail-0-true"
                    } else {
                        "detail-2-true"
                    })
                    .is_some()
                );
            }
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("batch-0").is_some());
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.import_page.message.is_empty()));
            assert!(cx.debug_bounds("pick-import").is_some());
            click(cx, "nav-1");
            view.read_with(cx, |s, _| {
                assert_eq!(s.rows.len(), 1);
                assert_eq!(s.rows[0].fen, 1230);
            });
        });
    }
    #[test]
    fn month_navigation_and_ledger_drilldown() {
        with_window(|worker, view, cx| {
            let (start, end) = worker
                .query(
                    None,
                    Filter {
                        month_offset: Some(0),
                        ..Default::default()
                    },
                )
                .unwrap()
                .recv()
                .unwrap()
                .unwrap()
                .range
                .unwrap();
            for (id, income, fen, category) in
                [("out", false, 1299, "餐饮"), ("in", true, 800, "工资")]
            {
                let entry = Entry {
                    merchant: None,
                    occurred_time: None,
                    income,
                    fen,
                    category: category.into(),
                    day: start.clone(),
                    note: "测试".into(),
                };
                worker
                    .request(Some(Change::Create(id.into(), entry)))
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap();
            }
            view.update(cx, |s, cx| s.request(None, cx));
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                let m = s.overview.as_ref().unwrap();
                assert_eq!((m.count, m.income, m.expense), (2, 800, 1299));
            });
            view.update(cx, |s, cx| {
                let m = s.overview.as_mut().unwrap();
                m.income = 2_500_002_345;
                m.expense = 99_999_999_999_999_999;
                cx.notify();
            });
            for width in [1024., 720., 772., 960., 1440.] {
                let height = if width == 1024. { 550. } else { 900. };
                cx.simulate_resize(gpui::size(px(width), px(height)));
                cx.run_until_parked();
                if width >= 960. {
                    let bounds = cx.debug_bounds("sidebar-stats").unwrap();
                    assert!(bounds.bottom() <= px(height) && bounds.right() <= px(theme::SIDEBAR));
                } else {
                    assert!(cx.debug_bounds("sidebar-stats").is_none());
                }
                let bar = cx.debug_bounds("month-bar").unwrap();
                for key in ["month-0", "month-1", "month-2"] {
                    let button = cx.debug_bounds(key).unwrap();
                    assert!(
                        button.right() <= bar.right()
                            && button.bottom() <= bar.bottom()
                            && bar.bottom() <= cx.debug_bounds("metric-0").unwrap().top()
                    );
                }
                for (metric, label) in [
                    ("metric-0", "total-0"),
                    ("metric-1", "total-1"),
                    ("metric-2", "total-2"),
                    ("metric-3", "total-3"),
                ] {
                    let card = cx.debug_bounds(metric).unwrap();
                    assert_eq!(card.size.height, px(140.));
                    let total = cx.debug_bounds(label).unwrap();
                    assert!(
                        card.bottom() <= px(height)
                            && card.right() <= px(width)
                            && total.right() <= card.right()
                            && total.bottom() <= card.bottom(),
                        "{width} {card:?} {total:?}"
                    );
                }
            }
            for (key, offset, count) in [
                ("ctrl-pageup", -1, 0),
                ("ctrl-pagedown", 0, 2),
                ("ctrl-pagedown", 1, 0),
                ("ctrl-t", 0, 2),
            ] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                view.read_with(cx, |s, _| {
                    assert_eq!(
                        (s.month, s.overview.as_ref().unwrap().count),
                        (offset, count)
                    )
                });
            }
            click(cx, "month-0");
            view.read_with(cx, |s, _| {
                assert_eq!(s.month, -1);
                assert_eq!(s.overview.as_ref().unwrap().count, 0);
            });
            assert!(cx.debug_bounds("metric-1").is_none());
            cx.simulate_keystrokes("f7");
            view.read_with(cx, |s, _| assert_eq!(s.page, Page::Overview));
            click(cx, "month-1");
            for (key, kind, n) in [("f6", 2, 1), ("f7", 1, 1), ("f8", 0, 2)] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                view.read_with(cx, |s, _| {
                    assert_eq!(s.page, Page::Ledger);
                    assert_eq!((s.filters.kind, s.rows.len()), (kind, n));
                    assert_eq!(s.applied.start.as_ref(), Some(&start));
                    assert_eq!(s.applied.end.as_ref(), Some(&end));
                });
                cx.simulate_keystrokes("ctrl-1");
                cx.run_until_parked();
            }
            for (card, kind, income) in [("metric-2", 2, Some(true)), ("metric-0", 0, None)] {
                click(cx, card);
                view.read_with(cx, |s, _| {
                    assert_eq!(s.page, Page::Ledger);
                    assert_eq!(s.filters.kind, kind);
                    assert_eq!(s.applied.income, income);
                    assert_eq!(s.applied.start.as_ref(), Some(&start));
                    assert_eq!(s.applied.end.as_ref(), Some(&end));
                    assert!(s.rows.iter().any(|row| row.id == "in"));
                    assert_eq!(s.rows.len(), if kind == 2 { 1 } else { 2 });
                });
                click(cx, "nav-0");
            }
            click(cx, "metric-1");
            view.read_with(cx, |s, _| {
                assert_eq!(s.page, Page::Ledger);
                assert_eq!(s.applied.start.as_ref(), Some(&start));
                assert_eq!(s.applied.end.as_ref(), Some(&end));
                assert_eq!(s.applied.income, Some(false));
                assert_eq!(s.rows.len(), 1);
                assert_eq!(s.rows[0].id, "out");
                assert!(!s.busy);
            });
        });
    }
    #[test]
    fn calendar_range_and_empty_filters() {
        with_window(|worker, view, cx| {
            for (id, day, income) in [
                ("early", "2025-12-31", true),
                ("match", "2026-01-01", true),
                ("late", "2026-01-02", true),
                ("expense", "2026-01-01", false),
            ] {
                worker
                    .request(Some(Change::Create(
                        id.into(),
                        Entry {
                            merchant: None,
                            occurred_time: None,
                            day: day.into(),
                            income,
                            fen: 100,
                            category: "其他".into(),
                            note: String::new(),
                        },
                    )))
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap();
            }
            click(cx, "nav-1");
            view.update(cx, |s, cx| {
                s.filters.months = [Some((2026, 1)), Some((2026, 1))];
                cx.notify()
            });
            cx.run_until_parked();
            click(cx, "date-0");
            click(cx, "from-day-51");
            view.read_with(cx, |s, _| assert_eq!(s.filters.months[0], Some((2025, 12))));
            click(cx, "from-day-52");
            view.read_with(cx, |s, _| assert_eq!(s.filters.months[0], Some((2026, 1))));
            for (id, day) in [("date-0", "from-day-2"), ("date-1", "until-day-1")] {
                if id == "date-1" {
                    click(cx, id);
                }
                click(cx, day);
            }
            view.read_with(cx, |s, _| {
                assert_eq!(s.filters.dates, [Some((2026, 1, 2)), Some((2026, 1, 1))])
            });
            click(cx, "action-0");
            view.read_with(cx, |s, _| {
                assert_eq!(s.status, "开始日期不能晚于结束日期");
                assert_eq!(s.rows.len(), 4);
                assert!(s.applied.start.is_none());
            });
            click(cx, "date-0");
            click(cx, "from-day-1");
            click(cx, "select-2");
            popup_click(cx, "select-2", 50., 87.);
            click(cx, "action-0");
            view.read_with(cx, |s, _| {
                assert_eq!(s.applied.income, Some(true));
                assert_eq!(s.rows.len(), 1);
                assert_eq!(s.rows[0].id, "match");
            });
            click(cx, "select-3");
            popup_click(cx, "select-3", 50., 55.);
            click(cx, "action-0");
            for id in ["action-2", "action-3"] {
                click(cx, id);
                view.read_with(cx, |s, _| {
                    assert_eq!(s.applied.category.as_deref(), Some("餐饮"));
                    assert!(s.rows.is_empty());
                    assert_eq!((s.applied.page, s.pages), (0, 1));
                });
            }
        });
    }
    // Widget popups have no debug selectors. Offsets are logical pixels from the trigger's bottom left.
    fn popup_click(cx: &mut VisualTestContext, id: &'static str, x: f32, y: f32) {
        let b = cx.debug_bounds(id).unwrap();
        cx.simulate_click(
            point(b.left() + px(x), b.bottom() + px(y)),
            Modifiers::default(),
        );
        cx.run_until_parked();
    }
    #[test]
    fn ledger_exact_kind_popup_and_reset() {
        use expenses_track::storage::{Entry, Special};
        with_window(|worker, view, cx| {
            for (id, event) in [
                ("purchase", None),
                ("refund", Some(Special::Refund(Some("purchase".into())))),
                ("transfer", Some(Special::Transfer)),
                ("salary", None),
            ] {
                let income = id == "salary";
                let e = Entry {
                    day: "2026-01-02".into(),
                    merchant: None,
                    occurred_time: None,
                    note: String::new(),
                    income,
                    category: if income { "工资" } else { "餐饮" }.into(),
                    fen: if id == "purchase" { 100 } else { 30 },
                };
                let change = match event {
                    Some(kind) => Change::CreateSpecial(id.into(), e, kind),
                    None => Change::Create(id.into(), e),
                };
                worker
                    .request(Some(change))
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap();
            }
            click(cx, "nav-1");
            for (index, expected) in [
                (3, vec!["purchase"]),
                (4, vec!["refund"]),
                (5, vec!["transfer"]),
                (1, vec!["purchase", "refund"]),
                (2, vec!["salary"]),
            ] {
                click(cx, "select-2");
                popup_click(cx, "select-2", 50., 23. + 32. * index as f32);
                click(cx, "action-0");
                view.read_with(cx, |s, _| {
                    assert_eq!(s.filters.kind, index);
                    let mut ids: Vec<_> = s.rows.iter().map(|r| r.id.as_str()).collect();
                    ids.sort();
                    assert_eq!(ids, expected);
                });
            }
            click(cx, "action-1");
            view.read_with(cx, |s, _| {
                assert_eq!(s.rows.len(), 4);
                assert_eq!(s.filters.kind, 0);
                assert!(s.applied.exact_kind.is_none());
            });
        });
    }
    #[test]
    fn bulk_cross_page() {
        with_window(|worker, view, cx| {
            for i in 0..31 {
                let e = Entry {
                    merchant: None,
                    occurred_time: None,
                    income: false,
                    fen: 100,
                    day: "2026-01-02".into(),
                    category: "餐饮".into(),
                    note: String::new(),
                };
                worker
                    .request(Some(Change::Create(format!("b{i}"), e)))
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap();
            }
            click(cx, "nav-1");
            click(cx, "pick-0");
            cx.simulate_keystrokes("ctrl-pagedown");
            cx.run_until_parked();
            click(cx, "pick-0");
            click(cx, "bulk-category");
            click(cx, "bulk-cat-交通");
            let read = || worker.request(None).unwrap().recv().unwrap().unwrap();
            assert_eq!(read().category_counts["交通"], 2);
            cx.simulate_keystrokes("ctrl-a");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(s.bulk.summary().contains("31 笔 · 金额合计 ¥31.00"))
            });
            click(cx, "bulk-delete");
            assert_eq!(read().count, 31);
            click(cx, "bulk-cancel");
            assert_eq!(read().count, 31);
            click(cx, "bulk-delete");
            click(cx, "bulk-confirm");
            assert_eq!(read().count, 0);
            view.read_with(cx, |s, _| assert!(s.rows.is_empty()));
            click(cx, "trash-open");
            click(cx, "trash-row-0");
            click(cx, "trash-next");
            click(cx, "trash-row-0");
            click(cx, "trash-restore");
            assert_eq!(read().count, 2);
            click(cx, "trash-all");
            click(cx, "trash-restore");
            assert_eq!(read().count, 31);
            click(cx, "trash-close");
            click(cx, "bulk-all");
            click(cx, "bulk-delete");
            click(cx, "bulk-confirm");
            click(cx, "trash-open");
            click(cx, "trash-row-0");
            click(cx, "trash-purge");
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert_eq!(read().deleted.len(), 31);
            click(cx, "trash-purge");
            click(cx, "trash-confirm");
            assert_eq!(read().deleted.len(), 30);
            click(cx, "trash-empty");
            click(cx, "trash-cancel");
            assert_eq!(read().deleted.len(), 30);
            click(cx, "trash-empty");
            click(cx, "trash-confirm");
            assert!(read().deleted.is_empty());
        });
    }
    #[test]
    fn detail_series_keeps_refunds_and_calendar_gaps() {
        let mut stats = SidebarStats::default();
        for (day, amount) in [
            ("2026-01-31", 300),
            ("2026-02-02", 400),
            ("2026-02-04", -100),
        ] {
            stats.net_days.insert(day.to_owned(), amount);
        }
        assert_eq!(
            stats.month_series("2026-02-04"),
            Some((2, 4, vec![400, 0, -100]))
        );
        assert_eq!(stats.month_series("2026-01-31"), Some((31, 31, vec![300])));
        assert_eq!(stats.month_series("2026-03-01"), None);
    }
    #[test]
    fn ledger_filters_and_last_page_delete() {
        with_window(|worker, view, cx| {
            for i in 0..31 {
                let e = Entry {
                    merchant: None,
                    occurred_time: None,
                    income: false,
                    fen: 100 + i,
                    day: if i == 0 { "2026-01-01" } else { "2026-01-02" }.into(),
                    category: if i == 1 { "交通" } else { "餐饮" }.into(),
                    note: if i < 3 { "早餐" } else { "晚饭" }.into(),
                };
                worker
                    .request(Some(Change::Create(format!("row-{i:02}"), e)))
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap();
            }
            click(cx, "nav-1");
            view.read_with(cx, |s, _| assert_eq!((s.pages, s.rows.len()), (2, 30)));
            assert!(cx.debug_bounds("ledger-day-0").is_some());
            assert!(cx.debug_bounds("ledger-day-1").is_none());
            view.read_with(cx, |s, _| {
                assert_eq!(s.ledger_stats.days["2026-01-02"], (0, 3465))
            });
            for (keys, page, count) in [
                ("ctrl-pageup f8 ctrl-pagedown", 1, 1),
                ("ctrl-pagedown", 1, 1),
                ("ctrl-pageup", 0, 30),
            ] {
                cx.simulate_keystrokes(keys);
                cx.run_until_parked();
                view.read_with(cx, |s, _| {
                    assert_eq!(
                        (s.applied.page, s.rows.len(), s.selected_row),
                        (page, count, None)
                    )
                });
            }
            for width in [1440., 1180., 1024., 772., 720., 1100.] {
                let height = if width == 1024. { 550. } else { 900. };
                cx.simulate_resize(gpui::size(px(width), px(height)));
                cx.run_until_parked();
                let nav = cx.debug_bounds("nav-3").unwrap();
                assert_eq!(cx.debug_bounds("ledger-summary").is_some(), width >= 1180.);
                view.read_with(cx, |s, _| assert_eq!(s.ledger_stats.count, 31));
                let title = cx.debug_bounds("nav-title-3").unwrap();
                assert!(title.left() >= nav.left() && title.right() <= nav.right());
                assert!(cx.debug_bounds("tip-Ctrl+4").is_none());
                let source = cx.debug_bounds("row-source-0").unwrap();
                let amount = cx.debug_bounds("row-amount-0").unwrap();
                assert!(
                    source.size.width > px(0.)
                        && source.right() <= amount.left()
                        && amount.right() <= cx.debug_bounds("edit-0").unwrap().left(),
                    "{width} {source:?} {amount:?}"
                );
                for id in ["action-3", "delete-0"] {
                    let b = cx.debug_bounds(id).unwrap();
                    assert!(
                        b.right() <= px(width) && b.bottom() <= px(height),
                        "{id} at {width}: {b:?}"
                    );
                }
            }
            click(cx, "ledger-line-1");
            view.read_with(cx, |s, _| assert_eq!(s.selected_row, Some(1)));
            let first = cx.debug_bounds("edit-0").unwrap();
            let toolbar = cx.debug_bounds("action-0").unwrap();
            for dy in [-2400., 2400.] {
                cx.simulate_event(gpui::ScrollEvent {
                    position: first.center(),
                    delta: gpui::ScrollDelta::Pixels(point(px(0.), px(dy))),
                    ..Default::default()
                });
                cx.run_until_parked();
                assert_eq!(cx.debug_bounds("action-0").unwrap(), toolbar);
                if dy < 0. {
                    let last = cx.debug_bounds("edit-29").unwrap();
                    click(cx, "nav-0");
                    click(cx, "nav-1");
                    assert_eq!(cx.debug_bounds("edit-29"), Some(last));
                    click(cx, "action-0");
                    assert_eq!(cx.debug_bounds("edit-29"), Some(last));
                    cx.simulate_keystrokes("ctrl-f");
                    cx.run_until_parked();
                    cx.simulate_input("晚饭");
                    cx.simulate_keystrokes("f3");
                    cx.run_until_parked();
                    view.read_with(cx, |s, _| {
                        assert_eq!((s.rows.len(), s.applied.page), (28, 0))
                    });
                    assert_eq!(cx.debug_bounds("edit-0").unwrap().top(), first.top());
                    cx.simulate_keystrokes("ctrl-f3");
                    cx.run_until_parked();
                    view.read_with(cx, |s, _| {
                        assert!(s.applied == Filter::default());
                        assert_eq!((s.rows.len(), s.pages), (30, 2));
                    });
                    assert!(
                        last.bottom() <= px(900.) && last.center().y > first.center().y,
                        "{last:?}"
                    );
                } else {
                    assert_eq!(cx.debug_bounds("edit-0").unwrap(), first);
                }
            }
            click(cx, "date-0");
            view.read_with(cx, |s, _| assert_eq!(s.filters.menu, Some(0)));
            click(cx, "date-0");
            click(cx, "select-3");
            view.read_with(cx, |s, _| assert_eq!(s.filters.menu, Some(3)));
            let bounds = cx.debug_bounds("select-3").unwrap();
            cx.simulate_click(
                point(bounds.center().x, bounds.bottom() + px(55.)),
                Modifiers::default(),
            );
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert_eq!(s.filters.category, 1));
            click(cx, "keyword");
            cx.simulate_input("早餐");
            click(cx, "action-0");
            view.read_with(cx, |s, _| {
                assert_eq!(s.applied.keyword, "早餐");
                assert_eq!(s.rows.len(), 2);
            });
            click(cx, "action-1");
            click(cx, "action-3");
            view.read_with(cx, |s, _| {
                assert_eq!(s.applied.page, 1);
                assert_eq!(s.rows.len(), 1);
                assert_eq!(s.rows[0].id, "row-00");
            });
            click(cx, "nav-3");
            click(cx, "pick-import");
            cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
            cx.run_until_parked();
            click(cx, "skip-1");
            click(cx, "nav-1");
            click(cx, "delete-0");
            assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx))));
            cx.run_until_parked();
            click(cx, "resume-preview");
            view.read_with(cx, |s, _| {
                assert!(s.draft.is_none());
                assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 1)
            });
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                31
            );
            click(cx, "nav-1");
            click(cx, "delete-0");
            click(cx, "done");
            view.read_with(cx, |s, _| {
                assert_eq!((s.applied.page, s.pages, s.rows.len()), (0, 1, 30))
            });
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                30
            );
        });
    }
    #[test]
    fn ai_wrong_amount_edit_and_double_confirmation() {
        with_window(|worker, view, cx| {
            let wrong=expenses_track::draft::parse(r#"{"intent":"draft","amount":"355.00","kind":"支出","day":"2026-12-12","category":"餐饮","note":"午餐"}"#,"2026-12-13").unwrap();
            assert!(cx.update(|w, cx| view.update(cx, |s, cx| s.open_ai_draft(&wrong, w, cx))));
            cx.run_until_parked();
            cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
            cx.simulate_keystrokes("ctrl-a");
            cx.simulate_input("35.50");
            assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.open_ai_draft(&wrong, w, cx))));
            click(cx, "review");
            let point = cx.debug_bounds("done").unwrap().center();
            let read = || worker.request(None).unwrap().recv().unwrap().unwrap();
            assert_eq!(read().count, 0);
            cx.simulate_click(point, Modifiers::default());
            cx.simulate_click(point, Modifiers::default());
            cx.run_until_parked();
            let saved = read();
            assert_eq!(saved.count, 1);
            assert_eq!(saved.rows[0].fen, 3550);
            assert_eq!(saved.rows[0].note, "午餐");
            view.read_with(cx, |s, _| {
                assert_eq!(s.assistant.message, "AI 草稿已保存，请勿重复记账")
            });
        });
    }
    #[test]
    fn ai_prefill_requires_confirmation() {
        with_window(|worker, view, cx| {
            let mut e=expenses_track::draft::parse(r#"{"intent":"draft","amount":"35.50","kind":"支出","day":"2026-12-12","category":"餐饮","note":"麦当劳"}"#,"2026-12-13").unwrap();
            let open = |cx: &mut VisualTestContext| {
                cx.update(|w, cx| view.update(cx, |s, cx| s.open_ai_draft(&e, w, cx)))
            };
            assert!(open(cx));
            cx.run_until_parked();
            click(cx, "discard");
            click(cx, "confirm-discard");
            view.read_with(cx, |s, _| {
                assert_eq!(s.assistant.message, "已放弃 AI 草稿，未入账")
            });
            assert!(open(cx));
            cx.run_until_parked();
            e.fen = 999;
            assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.open_ai_draft(&e, w, cx))));
            click(cx, "review");
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
            click(cx, "done");
            click(cx, "nav-1");
            view.read_with(cx, |s, _| {
                assert_eq!(s.rows.len(), 1);
                let r = &s.rows[0];
                assert_eq!(r.fen, 3550);
                assert_eq!(r.note, "麦当劳");
                assert_eq!(r.category, "餐饮");
                assert_eq!(r.day, "2026-12-12");
            });
        });
    }
    #[test]
    fn keyboard_pages_respect_open_draft() {
        with_window(|_, view, cx| {
            for i in [1, 2, 3, 4, 5, 0] {
                cx.simulate_keystrokes(&format!("ctrl-{}", i + 1));
                cx.run_until_parked();
                view.read_with(cx, |s, _| {
                    assert_eq!(s.keys.assistant_return.is_some(), i == 2);
                    assert_eq!(s.page, if i == 2 { Page::Ledger } else { Page::ALL[i] })
                });
            }
            cx.simulate_keystrokes("ctrl-n");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-2");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(s.page == Page::Overview && s.draft.is_some())
            });
        });
    }
    #[test]
    fn keyboard_delete_requires_distinct_confirmation() {
        with_window(|worker, view, cx| {
            cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
            cx.simulate_keystrokes("ctrl-n");
            cx.run_until_parked();
            cx.simulate_input("12");
            cx.simulate_keystrokes("ctrl-t ctrl-r");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-s");
            cx.run_until_parked();
            let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            cx.simulate_keystrokes("ctrl-d f8 ctrl-shift-d");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            cx.simulate_keystrokes("ctrl-d");
            cx.run_until_parked();
            assert!(cx.debug_bounds("done").is_some());
            cx.simulate_keystrokes("ctrl-d ctrl-s enter escape");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            assert_eq!(rows().len(), 1);
            cx.simulate_keystrokes("ctrl-d");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-shift-d");
            cx.run_until_parked();
            assert!(rows().is_empty());
        });
    }
    #[test]
    fn keyboard_edit_income() {
        with_window(|worker, view, cx| {
            cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
            cx.simulate_keystrokes("ctrl-n");
            cx.run_until_parked();
            cx.simulate_input("15");
            cx.simulate_keystrokes("f6 ctrl-t ctrl-r");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-s");
            cx.run_until_parked();
            let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            let before = rows();
            cx.simulate_keystrokes("f2");
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            cx.simulate_keystrokes("f8 f2");
            cx.run_until_parked();
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
            cx.simulate_input("工资补记");
            cx.simulate_keystrokes("ctrl-r");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-s");
            cx.run_until_parked();
            let after = rows();
            assert_eq!(after.len(), 1);
            assert_eq!(after[0].id, before[0].id);
            assert!(after[0].income);
            assert_eq!(after[0].note, "工资补记");
        });
    }
    #[test]
    fn keyboard_linked_refund() {
        with_window(|worker, view, cx| {
            cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
            click(cx, "nav-1");
            let before = crate::calendar::local_day().unwrap();
            for amount in ["10", "20"] {
                cx.simulate_keystrokes("ctrl-n");
                cx.run_until_parked();
                cx.simulate_input(amount);
                cx.simulate_keystrokes("ctrl-r");
                cx.run_until_parked();
                cx.simulate_keystrokes("ctrl-s");
                cx.run_until_parked();
            }
            let parent = view.read_with(cx, |s, _| s.rows[1].clone());
            cx.simulate_keystrokes("f9 f9 ctrl-f9");
            cx.run_until_parked();
            cx.simulate_input("3");
            cx.simulate_keystrokes("f6 f8 ctrl-r");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-s");
            cx.run_until_parked();
            let rows = worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            assert_eq!(rows.len(), 3);
            let refund = rows.iter().find(|r| r.special.is_some()).unwrap();
            let after = crate::calendar::local_day().unwrap();
            let days = [before, after].map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"));
            assert!(rows.iter().all(|r| days.contains(&r.day)));
            assert_eq!(refund.category, parent.category);
            assert_eq!(
                refund.special,
                Some(expenses_track::storage::Special::Refund(Some(parent.id)))
            );
        });
    }
    #[test]
    fn keyboard_direction_saves_selected_type() {
        use expenses_track::storage::Special;
        for (keys, income, special) in [
            ("f6", true, None),
            ("f6 f6", false, Some(Special::Refund(None))),
            ("f6 f6 f6", false, Some(Special::Transfer)),
            ("f6 f6 f6 f6", false, None),
        ] {
            with_window(|worker, _, cx| {
                cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
                cx.simulate_keystrokes("ctrl-n");
                cx.run_until_parked();
                cx.simulate_input("27");
                cx.simulate_keystrokes("ctrl-t");
                cx.simulate_keystrokes(keys);
                cx.simulate_keystrokes("ctrl-r");
                cx.run_until_parked();
                cx.simulate_keystrokes("ctrl-s");
                cx.run_until_parked();
                let rows = worker.request(None).unwrap().recv().unwrap().unwrap().rows;
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].special, special);
                assert_eq!(rows[0].income, income);
            });
        }
    }
    #[test]
    fn entry_tab_and_shift_tab_preserve_both_inputs() {
        with_window(|worker, view, cx| {
            cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
            cx.simulate_keystrokes("ctrl-n");
            cx.run_until_parked();
            let expected =
                cx.update(|_, cx| view.read(cx).draft.as_ref().unwrap().test_category(1));
            cx.simulate_keystrokes("ctrl-t ctrl-up ctrl-down f7 f8 f8");
            cx.run_until_parked();
            cx.simulate_input("12");
            cx.simulate_keystrokes("ctrl-n");
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
            cx.update(|w, cx| {
                assert!(
                    view.read(cx)
                        .draft
                        .as_ref()
                        .unwrap()
                        .field_focused(w, cx, true)
                )
            });
            cx.simulate_input("早餐");
            cx.simulate_keystrokes("shift-tab");
            cx.run_until_parked();
            cx.update(|w, cx| {
                assert!(
                    view.read(cx)
                        .draft
                        .as_ref()
                        .unwrap()
                        .field_focused(w, cx, false)
                )
            });
            cx.simulate_input(".99");
            for value in ["", "面馆", "09:05:01"] {
                cx.simulate_keystrokes("tab");
                cx.run_until_parked();
                if !value.is_empty() {
                    cx.simulate_input(value);
                }
            }
            cx.simulate_keystrokes("ctrl-s ctrl-r");
            cx.run_until_parked();
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("confirm-discard").is_some());
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            cx.update(|w, cx| {
                assert!(
                    view.read(cx)
                        .draft
                        .as_ref()
                        .unwrap()
                        .field_focused(w, cx, false)
                )
            });
            cx.simulate_keystrokes("ctrl-s ctrl-r");
            cx.run_until_parked();
            let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            assert!(rows().is_empty());
            cx.simulate_keystrokes("ctrl-s ctrl-s");
            cx.run_until_parked();
            let saved = rows();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].fen, 1299);
            assert_eq!(saved[0].note, "早餐");
            assert_eq!(saved[0].merchant.as_deref(), Some("面馆"));
            assert_eq!(saved[0].occurred_time.as_deref(), Some("09:05:01"));
            assert_eq!(saved[0].category, expected);
            click(cx, "new-entry");
            for (key, note) in [("tab", true), ("shift-tab", false)] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                cx.update(|w, cx| {
                    assert!(
                        view.read(cx)
                            .draft
                            .as_ref()
                            .unwrap()
                            .field_focused(w, cx, note)
                    )
                });
            }
            click(cx, "discard");
            assert_eq!(rows().len(), 1);
        });
    }
    #[test]
    fn escape_keeps_unsaved_entry_editable() {
        with_window(|worker, view, cx| {
            cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
            click(cx, "new-entry");
            view.update(cx, |s, cx| {
                s.draft.as_mut().unwrap().set_test_date();
                cx.notify()
            });
            cx.run_until_parked();
            cx.simulate_input("12");
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("confirm-discard").is_some());
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(
                worker
                    .request(None)
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap()
                    .rows
                    .is_empty()
            );
            cx.simulate_input(".99");
            click(cx, "review");
            click(cx, "done");
            let rows = worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].fen, 1299);
        });
    }
    #[test]
    fn edit_and_clear_transaction_details() {
        with_window(|worker, view, cx| {
            cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
            cx.simulate_resize(gpui::size(px(720.), px(720.)));
            cx.run_until_parked();
            let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            click(cx, "new-entry");
            for (width, height) in [(1024., 550.), (720., 720.)] {
                cx.simulate_resize(gpui::size(px(width), px(height)));
                cx.run_until_parked();
                for id in ["review", "discard"] {
                    let b = cx.debug_bounds(id).unwrap();
                    assert!(
                        b.right() <= px(width) && b.bottom() <= px(height),
                        "{id}: {b:?}"
                    );
                }
            }
            view.update(cx, |s, cx| {
                s.draft.as_mut().unwrap().set_test_date();
                cx.notify()
            });
            cx.run_until_parked();
            cx.simulate_input("16");
            for (merchant, time) in [("面馆", "12:00:00"), ("茶馆", "09:01:02"), ("", "")] {
                let previous = rows();
                if !previous.is_empty() {
                    click(cx, "edit-0");
                }
                for value in [None, Some(merchant), Some(time)] {
                    cx.simulate_keystrokes("tab");
                    cx.run_until_parked();
                    if let Some(v) = value {
                        cx.simulate_keystrokes("ctrl-a backspace");
                        cx.run_until_parked();
                        if !v.is_empty() {
                            cx.simulate_input(v);
                        }
                    }
                }
                click(cx, "review");
                assert_eq!(rows(), previous);
                click(cx, "done");
                let saved = rows();
                assert_eq!(saved.len(), 1);
                assert_eq!(
                    saved[0].merchant.as_deref(),
                    (!merchant.is_empty()).then_some(merchant)
                );
                assert_eq!(
                    saved[0].occurred_time.as_deref(),
                    (!time.is_empty()).then_some(time)
                );
                if let Some(before) = previous.first() {
                    assert_eq!(saved[0].id, before.id);
                    assert_eq!(saved[0].version, before.version + 1);
                }
            }
        });
    }
    #[test]
    fn close_request_preserves_editable_entry() {
        with_window(|_, view, cx| {
            let close = |cx: &mut gpui::VisualTestContext| {
                cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx)))
            };
            click(cx, "new-entry");
            view.update(cx, |s, cx| {
                s.draft.as_mut().unwrap().set_test_date();
                cx.notify()
            });
            cx.run_until_parked();
            cx.simulate_input("12");
            assert!(!close(cx));
            cx.run_until_parked();
            click(cx, "review");
            assert!(cx.debug_bounds("done").is_some());
            assert!(!close(cx));
            cx.run_until_parked();
            click(cx, "discard");
            click(cx, "confirm-discard");
            assert!(close(cx));
        });
    }
    #[test]
    fn entry_validation_create_edit_and_delete() {
        with_window(|worker, view, cx| {
            let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            click(cx, "new-entry");
            view.update(cx, |s, cx| {
                s.draft.as_mut().unwrap().set_test_date();
                cx.notify()
            });
            cx.run_until_parked();
            cx.simulate_input("0");
            click(cx, "review");
            assert!(cx.debug_bounds("done").is_none());
            assert!(rows().is_empty());
            click(cx, "discard");
            click(cx, "confirm-discard");
            click(cx, "new-entry");
            view.update(cx, |s, cx| {
                s.draft.as_mut().unwrap().set_test_date();
                cx.notify()
            });
            cx.run_until_parked();
            cx.simulate_input("12.99");
            click(cx, "review");
            assert!(rows().is_empty());
            click(cx, "done");
            let saved = rows();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].fen, 1299);
            assert_eq!(saved[0].day, "2026-01-02");
            click(cx, "edit-0");
            click(cx, "in");
            click(cx, "review");
            click(cx, "done");
            let edited = rows();
            assert_eq!(edited.len(), 1);
            assert_eq!(edited[0].id, saved[0].id);
            assert!(edited[0].income);
            assert_eq!(edited[0].fen, 1299);
            click(cx, "delete-0");
            for (busy, uncertain) in [(true, false), (false, true), (false, false)] {
                view.update(cx, |s, cx| {
                    s.busy = busy;
                    s.uncertain = uncertain;
                    cx.notify()
                });
                cx.run_until_parked();
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
                view.read_with(cx, |s, _| assert_eq!(s.draft.is_some(), busy || uncertain));
                let unchanged = rows();
                assert_eq!(unchanged.len(), 1);
                assert_eq!(unchanged[0].id, edited[0].id);
                assert_eq!(unchanged[0].version, edited[0].version);
            }
            click(cx, "delete-0");
            click(cx, "back");
            assert_eq!(rows().len(), 1);
            click(cx, "delete-0");
            click(cx, "done");
            assert!(rows().is_empty());
            view.read_with(cx, |s, _| assert!(s.rows.is_empty() && s.draft.is_none()));
        });
    }
}
fn main() {
    let probe = std::env::args_os().any(|a| a == "--probe-list" || a == "--probe-input");
    if !probe {
        diagnostics::init();
    }
    let owner = if probe {
        None
    } else {
        // Never silently switch ledgers when a configured directory is inaccessible.
        std::env::var_os("EXPENSES_DATA_DIR")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA").map(|p| {
                    std::path::PathBuf::from(p)
                        .join("ExpensesTrack")
                        .join("data")
                })
            })
            .filter(|p| p.is_absolute())
            .and_then(|p| Worker::start(p.join("ledger.sqlite3")).ok())
            .map(std::sync::Arc::new)
    };
    if !probe && owner.is_none() {
        diagnostics::event("ERROR ledger worker initialization failed");
    }
    let worker = owner.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_widgets::text_input::bind_keys(cx);
 gpui_widgets::text_area::bind_keys(cx);
        gpui_widgets::theme::set_theme(theme::widgets());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    appears_transparent: true,
                    title: Some("Expenses Track".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx: &mut Context<Desktop>| {
                    let view=cx.weak_entity();
                    window.on_window_should_close(cx,move |w,cx|view.update(cx,|s,cx|s.allow_close(w,cx)).unwrap_or(true));
                    let mut ui = Desktop {
                        stats:Default::default(),
                        worker,
keys:Default::default(),page_motion:Default::default(),overlays:Default::default(),                        month:0,overview:None,ledger_stats:Default::default(),rows: vec![],filters:Filters::new(cx),applied:Filter::default(),bulk:Default::default(),selected_row:None,ledger_scroll:Default::default(),pages:1,catalog:Default::default(),
                        busy: false,
                        uncertain: false,
                        status: if probe {
                            "验证模式 · 不写入账本"
                        } else {
                            "账本不可用，请检查 EXPENSES_DATA_DIR 或 LOCALAPPDATA 是否为有效绝对路径"
                        }
                        .into(),
                        _entry_navigation: Desktop::entry_navigation(cx),
                    draft: None,
                        settings:settings::Settings::new(cx),assistant:assistant::Assistant::new(cx),import_page:Default::default(),
                        input: std::env::args_os()
                            .any(|a| a == "--probe-input")
                            .then(|| cx.new(input_probe::InputProbe::new)),
                        page: Page::default(),
                        probe: std::env::args_os().any(|a| a == "--probe-list"),
                    };
                    ui.request(None, cx);
                    ui
                })
            },
        );
        cx.spawn(async move |cx| match opening.await {
            Ok(_) => {diagnostics::event("INFO window opened");cx.update(|cx| cx.activate(true))},
            Err(error) => {
                diagnostics::event("ERROR window creation failed");
                    eprintln!("无法创建记账窗口: {error}");
                cx.update(|cx| cx.quit())
            }
        })
        .detach();
    });
    if let Some(worker) = owner.and_then(std::sync::Arc::into_inner) {
        if worker.shutdown().is_err() {
            diagnostics::event("ERROR ledger worker shutdown failed");
        }
    }
    diagnostics::event("INFO application exit");
}
