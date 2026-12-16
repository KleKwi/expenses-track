use crate::ApplyMotion as _;
use crate::{Desktop, input::ime_input, theme};
use expenses_track::money::Money;
use gpui::{prelude::*, *};
use gpui_widgets::{Modal, Select, TextInput};

use expenses_track::storage::{Catalog, Change, Entry, Row, Special};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Date,
    Category,
}
#[derive(Default)]
struct Fields {
    special: Option<Special>,
    choices: [Vec<String>; 2],
    income: bool,
    category: usize,
    date: Option<(i32, u32, u32)>,
    month: Option<(i32, u32)>,
    menu: Option<Menu>,
}
impl Fields {
    fn select_date(&mut self, date: (i32, u32, u32)) {
        self.date = Some(date);
        self.month = Some((date.0, date.1));
        self.menu = None;
    }

    fn from_catalog(catalog: &Catalog, original: Option<&Row>) -> Self {
        let mut f = Self::default();
        for c in &catalog.items {
            if c.active || original.is_some_and(|r| r.income == c.income && r.category == c.name) {
                f.choices[c.income as usize].push(c.name.clone());
            }
        }
        f
    }
    fn categories(&self) -> &[String] {
        &self.choices[self.income as usize]
    }
    fn cycle_category(&mut self, next: bool) {
        let n = self.categories().len();
        if n == 0 || !matches!(self.special, None | Some(Special::Refund(None))) {
            return;
        }
        self.category = if next {
            (self.category + 1) % n
        } else {
            (self.category + n - 1) % n
        };
    }
    fn category_name(&self) -> Result<&str, &'static str> {
        if self.special == Some(Special::Transfer) {
            return Ok("");
        }
        self.categories()
            .get(self.category)
            .map(String::as_str)
            .ok_or("请选择分类")
    }
    fn switch(&mut self, income: bool) {
        self.special = None;
        if self.income != income {
            self.income = income;
            self.category = 0;
        }
        self.menu = None;
    }
    fn summary(&self, amount: &str) -> Result<String, &'static str> {
        let fen = Money::parse_yuan(amount)?.fen();
        let (y, m, d) = self.date.ok_or("请选择交易日期")?;
        let kind = self
            .special
            .as_ref()
            .map_or(if self.income { "收入" } else { "支出" }, Special::label);
        let category = match &self.special {
            Some(Special::Transfer) => "不计入收支".to_owned(),
            Some(Special::Refund(None)) => format!("{}（未关联原单）", self.category_name()?),
            Some(Special::Refund(Some(id))) => format!("{}（原单 {}）", self.category_name()?, id),
            None => self.category_name()?.to_owned(),
        };
        Ok(format!(
            "{y:04}-{m:02}-{d:02} · {kind} · {category} · ¥{}.{:02}",
            fen / 100,
            fen % 100
        ))
    }
}
fn details(merchant: &str, clock: &str) -> Result<(Option<String>, Option<String>), &'static str> {
    if merchant.chars().count() > 200
        || merchant.chars().any(char::is_control)
        || (!merchant.is_empty() && merchant.trim().is_empty())
    {
        return Err("商户请填写 1–200 个有效字符，或留空");
    }
    if !clock.is_empty() {
        let mut parts = clock.split(':');
        if ![24, 60, 60].into_iter().all(|end| {
            parts.next().is_some_and(|p| {
                p.len() == 2
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && p.parse::<u8>().is_ok_and(|v| v < end)
            })
        }) || parts.next().is_some()
        {
            return Err("时间请按 24 小时制填写，如 09:30:00，或留空");
        }
    }
    Ok((
        (!merchant.is_empty()).then(|| merchant.to_owned()),
        (!clock.is_empty()).then(|| clock.to_owned()),
    ))
}
pub(super) struct Draft {
    amount: Entity<TextInput>,
    note: Entity<TextInput>,
    merchant: Entity<TextInput>,
    clock: Entity<TextInput>,
    fields: Fields,
    review_focus: FocusHandle,
    restore: Option<FocusHandle>,
    error: Option<&'static str>,
    review: Option<String>,
    operation: String,
    ai: bool,
    pub(super) assistant_manual: bool,
    original: Option<Row>,
    deleting: bool,
    discarding: bool,
    initial_date: Option<(i32, u32, u32)>,
}
impl Draft {
    fn directions(&self) -> Vec<(bool, &'static str, &'static str, Option<Special>)> {
        if self
            .fields
            .special
            .as_ref()
            .is_some_and(|s| self.original.is_some() || matches!(s, Special::Refund(Some(_))))
        {
            return vec![];
        }
        let mut options = vec![(false, "out", "支出", None), (true, "in", "收入", None)];
        if self.original.is_none() && !self.ai {
            options.extend([
                (false, "refund", "退款", Some(Special::Refund(None))),
                (false, "transfer", "内部转账", Some(Special::Transfer)),
            ]);
        }
        options
    }
    fn cycle_direction(&mut self) {
        let options = self.directions();
        let f = &mut self.fields;
        if let Some(i) = options
            .iter()
            .position(|(income, _, _, event)| *income == f.income && *event == f.special)
        {
            let (income, _, _, event) = &options[(i + 1) % options.len()];
            f.switch(*income);
            f.special = event.clone();
        }
    }
}
#[cfg(all(test, debug_assertions))]
impl Draft {
    pub(super) fn field_focused(&self, w: &Window, cx: &App, note: bool) -> bool {
        (
            self.amount.focus_handle(cx).is_focused(w),
            self.note.focus_handle(cx).is_focused(w),
        ) == (!note, note)
    }
    pub(super) fn exit_prompt(&self) -> bool {
        self.error.is_some_and(|s| s.contains("放弃草稿"))
    }
    pub(super) fn test_category(&self, index: usize) -> String {
        self.fields.categories()[index].clone()
    }
    pub(super) fn set_test_date(&mut self) {
        self.fields.date = Some((2026, 1, 2));
    }
}
impl Desktop {
    // Register before the first modal installs its persistent Tab interceptor.
    pub(super) fn entry_navigation(cx: &mut Context<Self>) -> Subscription {
        let owner = cx.weak_entity();
        cx.intercept_keystrokes(move |event, w, cx| {
            let mods = &event.keystroke.modifiers;
            let key = event.keystroke.key.as_str();
            if let Some(o) = owner.upgrade() {
                let s = o.read(cx);
                if s.draft.as_ref().is_some_and(|d| d.discarding) {
                    // Let the window receive standalone modifier changes for shortcut hints.
                    if matches!(key, "control" | "ctrl") {
                        return;
                    }
                    if key == "escape" {
                        o.update(cx, |s, cx| s.leave_review(w, cx));
                    } else if key == "enter" && !s.busy && !s.uncertain {
                        o.update(cx, |s, cx| s.close_entry(w, cx));
                    }
                    cx.stop_propagation();
                    return;
                }
                if key == "escape" && s.draft.is_some() {
                    o.update(cx, |s, cx| {
                        if s.draft.as_ref().unwrap().deleting {
                            s.leave_review(w, cx);
                        } else if s.draft.as_mut().unwrap().fields.menu.take().is_some() {
                            cx.notify()
                        } else {
                            s.request_discard(w, cx)
                        }
                    });
                    cx.stop_propagation();
                    return;
                }
                if s.bulk.trash.open {
                    if key == "escape" && !s.busy {
                        o.update(cx, |s, cx| {
                            s.bulk.trash.close();
                            cx.notify()
                        });
                    }
                    cx.stop_propagation();
                    return;
                }
                if s.overlays.outgoing.is_some() && s.draft.is_none() {
                    cx.stop_propagation();
                    return;
                }
                if key == "a"
                    && mods.control
                    && !mods.shift
                    && !mods.alt
                    && !mods.platform
                    && !mods.function
                    && s.page == super::Page::Ledger
                    && s.draft.is_none()
                    && s.keys.assistant_return.is_none()
                    && !s.filters.keyword.focus_handle(cx).is_focused(w)
                {
                    o.update(cx, |s, cx| s.select_all_bills(cx));
                    cx.stop_propagation();
                    return;
                }
                if s.draft.is_none() && s.keys.assistant_return.is_some() {
                    if !mods.shift
                        && !mods.alt
                        && !mods.platform
                        && !mods.function
                        && ((!mods.control && key == "escape") || (mods.control && key == "3"))
                    {
                        o.update(cx, |s, cx| s.toggle_assistant(w, cx));
                        cx.stop_propagation();
                        return;
                    }
                    if key == "tab" && !mods.control && !mods.alt && !mods.platform {
                        w.focus(&s.assistant_focus(cx), cx);
                        cx.stop_propagation();
                        return;
                    }
                    if !((mods.control && matches!(key, "f" | "1" | "2" | "4" | "5"))
                        || (!mods.control && matches!(key, "f2" | "f3" | "f4" | "f5")))
                    {
                        return;
                    }
                }
            }
            if !mods.control
                && !mods.alt
                && !mods.platform
                && !mods.shift
                && !mods.function
                && matches!(key, "f6" | "f7" | "f8")
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.page == crate::Page::Overview && s.draft.is_none() {
                    let kind = match key {
                        "f6" => 2,
                        "f7" => 1,
                        _ => 0,
                    };
                    owner.update(cx, |s, cx| s.open_metric(kind, cx));
                    cx.stop_propagation();
                    return;
                }
            }
            if mods.control
                && !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
                && matches!(key, "pageup" | "pagedown" | "t")
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.page == crate::Page::Overview && s.draft.is_none() {
                    let i = match key {
                        "pageup" => 0,
                        "t" => 1,
                        _ => 2,
                    };
                    owner.update(cx, |s, cx| s.change_month(i, cx));
                    cx.stop_propagation();
                    return;
                }
            }
            if mods.control
                && !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
                && matches!(key, "1" | "2" | "3" | "4" | "5" | "6")
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.preview() || s.uncertain || s.busy || s.draft.is_some() {
                    return;
                }
                let page = crate::Page::ALL[(key.as_bytes()[0] - b'1') as usize];
                owner.update(cx, |s, cx| {
                    if page == crate::Page::Assistant {
                        s.toggle_assistant(w, cx)
                    } else {
                        s.navigate(page, cx)
                    }
                });
                cx.stop_propagation();
                return;
            }
            if !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
                && ((mods.control && matches!(key, "b" | "s" | "o" | "g"))
                    || (!mods.control
                        && matches!(
                            key,
                            "escape" | "f6" | "f7" | "f8" | "f9" | "up" | "down" | "f2" | "f4"
                        )))
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.keys.assistant_return.is_none()
                    && s.page == crate::Page::Settings
                    && s.draft.is_none()
                    && !s.probe
                    && !s.preview()
                    && !s.uncertain
                    && !s.import_page.closing
                    && owner.update(cx, |s, cx| {
                        s.category_key(key, w, cx) || s.settings_key(key, w, cx)
                    })
                {
                    cx.stop_propagation();
                    return;
                }
            }
            if !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
                && ((mods.control && key == "f")
                    || (!mods.control && matches!(key, "f2" | "f3" | "f4" | "f5")))
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.keys.assistant_return.is_some()
                    && s.draft.is_none()
                    && !s.preview()
                    && !s.uncertain
                {
                    if key == "f" {
                        w.focus(&s.assistant_focus(cx), cx);
                    } else if key == "f5" {
                        owner.update(cx, |s, cx| s.assistant_details(cx));
                    } else if key == "f3" {
                        owner.update(cx, |s, cx| s.manual_from_assistant(w, cx));
                    } else if key == "f2" {
                        owner.update(cx, |s, cx| s.review_assistant_draft(w, cx));
                    } else {
                        owner.update(cx, |s, cx| s.cancel_assistant_wait(cx));
                    }
                    cx.stop_propagation();
                    return;
                }
            }
            if !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
                && ((mods.control && matches!(key, "e" | "s" | "t" | "up" | "down" | "backspace"))
                    || (!mods.control
                        && matches!(key, "escape" | "f6" | "f7" | "f8" | "f9" | "f10")))
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.page == crate::Page::Import
                    && !s.probe
                    && !s.preview()
                    && s.draft.is_none()
                    && (key == "e" || s.import_page.export.is_some())
                {
                    owner.update(cx, |s, cx| {
                        if key == "e" {
                            s.open_export(cx)
                        } else {
                            s.export_key(key, cx)
                        }
                    });
                    cx.stop_propagation();
                    return;
                }
            }
            if !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
                && ((mods.control && matches!(key, "o" | "h"))
                    || (!mods.control && key == "escape"))
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.page == crate::Page::Import
                    && !s.probe
                    && s.draft.is_none()
                    && (key != "escape" || s.replacing_statement() || s.in_history())
                {
                    owner.update(cx, |s, cx| match key {
                        "h" => s.open_history(cx),
                        "o" => s.pick_statement(cx),
                        _ if s.in_history() => s.back_history(cx),
                        _ => s.keep_statement(cx),
                    });
                    cx.stop_propagation();
                    return;
                }
            }
            if !mods.shift
                && !mods.alt
                && !mods.platform
                && ((mods.control && matches!(key, "r" | "s"))
                    || (!mods.control && matches!(key, "f7" | "f8" | "f9" | "f10" | "escape")))
                && !mods.function
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.page == crate::Page::Import
                    && !s.probe
                    && s.draft.is_none()
                    && !s.preview()
                    && !s.in_history()
                    && s.import_page.preview.is_some()
                {
                    owner.update(cx, |s, cx| s.review_key(key, cx));
                    cx.stop_propagation();
                    return;
                }
            }
            if !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
                && ((mods.control && matches!(key, "pageup" | "pagedown"))
                    || (!mods.control && matches!(key, "f2" | "f7" | "f8")))
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.page == crate::Page::Import
                    && !s.preview()
                    && s.draft.is_none()
                    && s.in_history()
                {
                    owner.update(cx, |s, cx| s.history_key(key, cx));
                    cx.stop_propagation();
                    return;
                }
            }
            let delete_key = mods.control && key == "d";
            if delete_key && mods.shift && !mods.alt && !mods.platform && !mods.function {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if !s.busy
                    && !s.uncertain
                    && !s.preview()
                    && s.draft.as_ref().is_some_and(|d| {
                        d.deleting && d.review.is_some() && d.review_focus.is_focused(w)
                    })
                {
                    owner.update(cx, |s, cx| s.finish_entry(w, cx));
                    cx.stop_propagation();
                }
                return;
            }
            let row_key = !mods.control
                && matches!(key, "f8" | "f2")
                && owner.upgrade().is_some_and(|o| o.read(cx).draft.is_none());
            let paging = mods.control && matches!(key, "pageup" | "pagedown");
            let search = mods.control && key == "f";
            let query = key == "f3";
            if (query || search || paging || row_key || delete_key || key == "f9")
                && !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                if s.page != crate::Page::Ledger
                    || s.probe
                    || s.busy
                    || s.uncertain
                    || s.draft.is_some()
                    || s.preview()
                {
                    return;
                }
                if query {
                    owner.update(cx, |s, cx| {
                        if mods.control {
                            s.clear_filters(cx)
                        } else {
                            s.apply_filters(cx)
                        }
                    });
                    cx.stop_propagation();
                    return;
                }
                if search {
                    w.focus(&s.filters.keyword.focus_handle(cx), cx);
                    cx.stop_propagation();
                    return;
                }
                owner.update(cx, |s, cx| {
                    if paging {
                        s.turn_ledger_page(key == "pagedown", cx);
                    } else if mods.control || key == "f2" {
                        if let Some(row) = s.selected_row.and_then(|i| s.rows.get(i)).cloned() {
                            if key == "f2" || delete_key {
                                s.open_row(&row, delete_key, w, cx);
                            } else {
                                s.open_refund(&row, w, cx);
                            }
                        }
                    } else {
                        let n = s.rows.len();
                        let start = s.selected_row.map_or(0, |i| i + 1);
                        s.selected_row = (0..n).map(|i| (start + i) % n).find(|&i| {
                            key == "f8" || (!s.rows[i].income && s.rows[i].special.is_none())
                        });
                        if let Some(i) = s.selected_row {
                            s.ledger_scroll.1.scroll_to_item(i);
                        }
                        cx.notify();
                    }
                });
                cx.stop_propagation();
                return;
            }
            let choice_key = matches!(key, "f6" | "f7" | "f8") && !mods.control;
            if (choice_key || (matches!(key, "r" | "s" | "t" | "up" | "down") && mods.control))
                && !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
            {
                let Some(owner) = owner.upgrade() else { return };
                let s = owner.read(cx);
                let Some(d) = s.draft.as_ref() else { return };
                if s.busy || s.uncertain || s.preview() || d.deleting || d.fields.menu.is_some() {
                    return;
                }
                if key != "s"
                    && d.review.is_none()
                    && [&d.amount, &d.note, &d.merchant, &d.clock]
                        .iter()
                        .any(|input| input.focus_handle(cx).is_focused(w))
                {
                    if choice_key {
                        owner.update(cx, |s, cx| {
                            let draft = s.draft.as_mut().unwrap();
                            if key == "f6" {
                                draft.cycle_direction();
                            } else {
                                draft.fields.cycle_category(key == "f8");
                            }
                            cx.notify();
                        });
                    } else if key != "r" {
                        owner.update(cx, |s, cx| {
                            let d = s.draft.as_mut().unwrap();
                            let selected = if key == "t" {
                                crate::calendar::local_day()
                            } else {
                                d.fields
                                    .date
                                    .or_else(crate::calendar::local_day)
                                    .map(|day| crate::calendar::adjacent(day, key == "down"))
                            };
                            if let Some(date) = selected {
                                d.fields.select_date(date);
                                d.error = None;
                            } else {
                                d.error = Some("无法读取本地日期，请手动选择");
                            }
                            cx.notify();
                        });
                    } else {
                        owner.update(cx, |s, cx| s.review_entry(w, cx));
                    }
                } else if key == "s" && d.review.is_some() && d.review_focus.is_focused(w) {
                    owner.update(cx, |s, cx| s.finish_entry(w, cx));
                }
                cx.stop_propagation();
                return;
            }
            if event.keystroke.key == "n"
                && mods.control
                && !mods.shift
                && !mods.alt
                && !mods.platform
                && !mods.function
            {
                if let Some(owner) = owner.upgrade() {
                    let s = owner.read(cx);
                    if !s.busy && !s.uncertain && s.draft.is_none() && !s.preview() {
                        owner.update(cx, |s, cx| s.open_entry(w, cx));
                        cx.stop_propagation();
                    }
                }
                return;
            }
            if event.keystroke.key != "tab"
                || mods.control
                || mods.alt
                || mods.platform
                || mods.function
            {
                return;
            }
            let Some(owner) = owner.upgrade() else {
                return;
            };
            let s = owner.read(cx);
            let Some(d) = s.draft.as_ref() else {
                return;
            };
            if s.busy || d.review.is_some() || d.fields.menu.is_some() {
                return;
            }
            let inputs = [&d.amount, &d.note, &d.merchant, &d.clock];
            if let Some(index) = inputs
                .iter()
                .position(|input| input.focus_handle(cx).is_focused(w))
            {
                let next = (index + if mods.shift { inputs.len() - 1 } else { 1 }) % inputs.len();
                let target = inputs[next].focus_handle(cx).downgrade();
                w.defer(cx, move |w, cx| {
                    if let Some(t) = target.upgrade() {
                        w.focus(&t, cx);
                    }
                });
                cx.stop_propagation();
            }
        })
    }
    pub(super) fn allow_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy {
            return false;
        }
        // 结果未知时允许按提示重启核对，不能退回编辑或另发一笔。
        if self.worker.is_some()
            && self.import_page.preview.is_some()
            && !self.uncertain
            && self.draft.as_ref().is_none_or(|d| d.deleting)
        {
            if self.draft.is_some() {
                self.close_entry(window, cx);
            }
            self.switch_page(super::Page::Import);
            self.confirm_preview_close();
            cx.notify();
            return false;
        }
        if self.uncertain || self.draft.as_ref().is_none_or(|d| d.deleting) {
            return true;
        }
        self.leave_review(window, cx);
        self.draft.as_mut().unwrap().error = Some("尚未保存，点击「放弃草稿」退出，或继续编辑");
        false
    }
    fn leave_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.uncertain {
            return;
        }
        if self.draft.as_ref().is_some_and(|d| d.deleting) {
            self.close_entry(window, cx);
            return;
        }
        let d = self.draft.as_mut().unwrap();
        d.discarding = false;
        d.review = None;
        window.focus(&d.amount.focus_handle(cx), cx);
        cx.notify()
    }
    pub(super) fn open_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.is_none() {
            let amount = cx.new(ime_input);
            let restore = window.focused(cx);
            window.focus(&amount.focus_handle(cx), cx);
            let initial_date = crate::calendar::local_day();
            self.draft = Some(Draft {
                initial_date,
                discarding: false,
                amount,
                note: cx.new(ime_input),
                merchant: cx.new(ime_input),
                clock: cx.new(ime_input),
                fields: Fields {
                    date: initial_date,
                    ..Fields::from_catalog(&self.catalog, None)
                },
                review_focus: cx.focus_handle(),
                restore,
                error: None,
                review: None,
                ai: false,
                assistant_manual: false,
                original: None,
                deleting: false,
                operation: format!(
                    "{:032x}-{:016x}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos(),
                    std::process::id()
                ),
            });
        }
        cx.notify();
    }
    pub(super) fn open_refund(&mut self, row: &Row, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.draft.is_some()
            || self.preview()
            || row.income
            || row.special.is_some()
        {
            return;
        }
        let mut fields = Fields::from_catalog(&self.catalog, None);
        let Some(index) = fields
            .categories()
            .iter()
            .position(|name| name == &row.category)
        else {
            self.status = "请先启用原支出分类，再记关联退款".into();
            cx.notify();
            return;
        };
        fields.category = index;
        fields.special = Some(Special::Refund(Some(row.id.clone())));
        self.open_entry(w, cx);
        let draft = self.draft.as_mut().unwrap();
        fields.date = draft.fields.date;
        draft.fields = fields;
    }
    pub(super) fn open_row(
        &mut self,
        row: &Row,
        deleting: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.draft.is_some() || self.preview() {
            return;
        }

        self.fill_entry(&row.entry, Some(row), deleting, w, cx);
    }
    pub(super) fn open_ai_draft(
        &mut self,
        entry: &Entry,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy || self.draft.is_some() || self.preview() {
            return false;
        }
        self.fill_entry(entry, None, false, w, cx);
        self.draft.is_some()
    }
    fn fill_entry(
        &mut self,
        row: &Entry,
        original: Option<&Row>,
        deleting: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut fields = Fields {
            income: row.income,
            special: original.and_then(|r| r.special.clone()),
            ..Fields::from_catalog(&self.catalog, original)
        };
        let Some(category) = fields
            .categories()
            .iter()
            .position(|x| *x == row.category)
            .or_else(|| (deleting || fields.special == Some(Special::Transfer)).then_some(0))
        else {
            self.status = "无法识别原分类".into();
            cx.notify();
            return;
        };
        let mut parts = row.day.split('-');
        let (Some(y), Some(m), Some(day)) = (
            parts.next().and_then(|v| v.parse().ok()),
            parts.next().and_then(|v| v.parse().ok()),
            parts.next().and_then(|v| v.parse().ok()),
        ) else {
            return;
        };
        fields.category = category;
        fields.date = Some((y, m, day));
        fields.month = Some((y, m));
        self.open_entry(w, cx);
        let d = self.draft.as_mut().unwrap();
        d.original = original.cloned();
        d.ai = original.is_none();
        d.deleting = deleting;
        d.fields = fields;
        let amount = format!("{}.{:02}", row.fen / 100, row.fen % 100);
        d.amount
            .update(cx, |t, cx| t.set_text(amount.clone(), w, cx));
        d.note
            .update(cx, |t, cx| t.set_text(row.note.clone(), w, cx));
        d.merchant.update(cx, |t, cx| {
            t.set_text(row.merchant.clone().unwrap_or_default(), w, cx)
        });
        d.clock.update(cx, |t, cx| {
            t.set_text(row.occurred_time.clone().unwrap_or_default(), w, cx)
        });
        if deleting {
            d.review = Some(format!(
                "{} · {} · {} · ¥{}",
                row.day,
                original
                    .and_then(|r| r.special.as_ref())
                    .map_or(if row.income { "收入" } else { "支出" }, |s| s.label()),
                row.category,
                amount
            ));
            w.focus(&d.review_focus, cx)
        }
        cx.notify();
    }
    pub(super) fn finish_saved_draft(&mut self) {
        self.keys.assistant_return = None;
        let Some(draft) = self.draft.take() else {
            return;
        };
        if draft.assistant_manual {
            self.assistant.message = "手动记账已保存，请勿重复记账".into();
        } else if draft.ai {
            self.assistant.message = "AI 草稿已保存，请勿重复记账".into();
        }
        self.overlays.outgoing = Some(draft);
    }
    fn request_discard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.uncertain {
            return;
        }
        let Some(d) = self.draft.as_mut() else { return };
        if d.discarding || d.deleting {
            return;
        }
        let filled = d.original.is_some()
            || d.ai
            || d.fields.date != d.initial_date
            || d.fields.category != 0
            || d.fields.income
            || d.fields.special.is_some()
            || [&d.amount, &d.note, &d.merchant, &d.clock]
                .iter()
                .any(|field| !field.read(cx).text().trim().is_empty());
        if !filled {
            self.close_entry(w, cx);
            return;
        }
        d.fields.menu = None;
        d.discarding = true;
        w.focus(&d.review_focus, cx);
        cx.notify();
    }
    fn close_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.as_ref().is_some_and(|d| d.ai) {
            self.assistant.message = "已放弃 AI 草稿，未入账".into();
        }
        self.overlays.outgoing = self.draft.take();
        if let Some(handle) = self
            .overlays
            .outgoing
            .as_mut()
            .and_then(|d| d.restore.take())
        {
            window.focus(&handle, cx)
        } else {
            window.blur(cx)
        }
        cx.notify();
    }
    fn review_entry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let d = self.draft.as_mut().unwrap();
        d.fields.menu = None;
        match d
            .fields
            .summary(d.amount.read(cx).text())
            .and_then(|s| details(d.merchant.read(cx).text(), d.clock.read(cx).text()).map(|_| s))
        {
            Ok(summary) => {
                if self.worker.is_some() && self.status.starts_with("保存失败") {
                    self.status = "正在核对草稿".into();
                }
                d.review = Some(summary);
                w.focus(&d.review_focus, cx);
                d.error = None
            }
            Err(error) => d.error = Some(error),
        }
        cx.notify()
    }
    fn finish_entry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.preview() {
            self.close_entry(w, cx);
            return;
        }
        if self.busy || self.worker.is_none() {
            return;
        }
        let Some(d) = self.draft.as_ref() else { return };
        if d.deleting {
            if let Some(row) = d.original.clone() {
                self.request(Some(Change::Delete(row)), cx)
            }
            return;
        }
        let f = &d.fields;
        let Some((y, m, day)) = f.date else { return };
        let Ok(amount) = Money::parse_yuan(d.amount.read(cx).text()) else {
            return;
        };
        let Ok((merchant, occurred_time)) =
            details(d.merchant.read(cx).text(), d.clock.read(cx).text())
        else {
            return;
        };
        let e = Entry {
            merchant,
            occurred_time,
            income: f.income,
            day: format!("{y:04}-{m:02}-{day:02}"),
            category: f.category_name().expect("核对时已验证分类").to_owned(),
            fen: amount.fen(),
            note: d.note.read(cx).text().to_owned(),
        };
        self.request(
            Some(match d.original.clone() {
                Some(row) => Change::Replace(row, e),
                None => match f.special.clone() {
                    Some(event) => Change::CreateSpecial(d.operation.clone(), e, event),
                    None => Change::Create(d.operation.clone(), e),
                },
            }),
            cx,
        );
    }
    pub(super) fn entry_modal(&self, draft: &Draft, cx: &mut Context<Self>) -> Modal {
        let modal = Modal::new(if draft.discarding {
            "是否放弃编辑？"
        } else if draft.deleting {
            "删除账单"
        } else if draft.original.is_some() {
            "编辑账单"
        } else if draft.ai {
            "AI 草稿 · 请核对后保存"
        } else if self.preview() {
            "记一笔 · 输入预览"
        } else {
            "记一笔"
        })
        .id("entry")
        .initial_focus(gpui_widgets::OverlayInitialFocus::Handle(
            if draft.discarding || draft.review.is_some() {
                draft.review_focus.clone()
            } else {
                draft.amount.focus_handle(cx)
            },
        ))
        .width(px(460.))
        .mask_closable(
            !draft.discarding
                && !draft.deleting
                && self.draft.is_some()
                && !self.busy
                && !self.uncertain,
        )
        .on_close({
            let owner = cx.weak_entity();
            move |w, cx| {
                let _ = owner.update(cx, |s, cx| s.request_discard(w, cx));
            }
        })
        .keyboard_closable(false)
        .closable(false);
        use crate::KeyTip;
        let button = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .debug_selector(move || id.to_string())
                .cursor_pointer()
                .rounded(px(theme::RADIUS))
                .px_4()
                .py_2()
                .bg(rgb(if active { theme::PRIMARY } else { theme::BG }))
                .text_color(rgb(if active {
                    theme::ON_PRIMARY
                } else {
                    theme::INK
                }))
                .caption(self.keys.visible && !self.busy, label)
        };
        if draft.discarding {
            return modal
                .child(
                    div()
                        .track_focus(&draft.review_focus)
                        .child("本次未保存的内容将丢失。"),
                )
                .footer(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("keep-editing", "继续编辑 Esc", true)
                                .on_click(cx.listener(|s, _, w, cx| s.leave_review(w, cx)))
                                .apply(|el| crate::motion::feedback(el, theme::PRIMARY)),
                        )
                        .child(
                            button("confirm-discard", "确认放弃 Enter", false)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    if !s.busy
                                        && !s.uncertain
                                        && s.draft.as_ref().is_some_and(|d| d.discarding)
                                    {
                                        s.close_entry(w, cx)
                                    }
                                }))
                                .apply(|el| crate::motion::feedback(el, theme::BG)),
                        ),
                );
        }
        if let Some(summary) = draft.review.clone() {
            return modal
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .track_focus(&draft.review_focus)
                        .child(summary)
                        .when(!draft.merchant.read(cx).text().is_empty(), |el| {
                            el.child(
                                div()
                                    .truncate()
                                    .child(format!("商户：{}", draft.merchant.read(cx).text())),
                            )
                        })
                        .when(!draft.clock.read(cx).text().is_empty(), |el| {
                            el.child(format!("时间：{}", draft.clock.read(cx).text()))
                        })
                        .child(format!("备注：{}", draft.note.read(cx).text()))
                        .child(if self.preview() {
                            "仅预览，不会保存到账本。".to_string()
                        } else if self.busy
                            || self.worker.is_none()
                            || self.status.starts_with("保存失败")
                            || self.uncertain
                        {
                            self.status.clone()
                        } else {
                            if draft.deleting {
                                "确认删除这笔记录？删除后将不再显示在账单中。"
                            } else {
                                "请确认金额、日期和分类"
                            }
                            .to_string()
                        }),
                )
                .footer(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button(
                                "back",
                                if self.uncertain {
                                    "等待核对"
                                } else {
                                    if draft.deleting {
                                        "取消 Esc"
                                    } else {
                                        "继续编辑"
                                    }
                                },
                                false,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.leave_review(window, cx);
                            }))
                            .apply(|el| crate::motion::feedback(el, theme::BG)),
                        )
                        .child(
                            button(
                                "done",
                                if self.preview() {
                                    "结束预览"
                                } else if self.worker.is_none() {
                                    "账本不可用"
                                } else if self.busy {
                                    "处理中…"
                                } else {
                                    if self.uncertain {
                                        "重试同一笔"
                                    } else {
                                        if draft.deleting {
                                            "确认删除 Ctrl+Shift+D"
                                        } else {
                                            "确认保存 Ctrl+S"
                                        }
                                    }
                                },
                                true,
                            )
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.finish_entry(w, cx);
                            }))
                            .apply(|el| crate::motion::feedback(el, theme::PRIMARY)),
                        ),
                );
        }
        let f = &draft.fields;
        let mut direction = div().flex().gap_2();
        let directions = draft.directions();
        if directions.is_empty() {
            if let Some(event) = &f.special {
                direction = direction.child(event.label());
            }
        } else {
            for (income, id, label, event) in directions {
                let selected = f.income == income && f.special == event;
                direction = direction.child(
                    button(id, label, selected)
                        .tip(self.keys.visible && selected, "F6 切换类型")
                        .aria_label(if selected {
                            format!("{label}，已选中")
                        } else {
                            label.to_owned()
                        })
                        .when(selected, |el| el.underline())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let fields = &mut this.draft.as_mut().unwrap().fields;
                            fields.switch(income);
                            fields.special = event.clone();
                            cx.notify()
                        }))
                        .apply(|el| {
                            crate::motion::feedback(
                                el,
                                if selected { theme::PRIMARY } else { theme::BG },
                            )
                        }),
                );
            }
        }

        let field_frame = || {
            div()
                .w_full()
                .min_w_0()
                .border_1()
                .bg(rgb(theme::SELECTED))
                .border_color(rgb(0x73859e))
                .rounded_md()
        };
        let date = crate::calendar::picker(
            "entry-date",
            f.date,
            f.month,
            f.menu == Some(Menu::Date),
            false,
            cx.listener(|this, m: &(i32, u32), _, cx| {
                this.draft.as_mut().unwrap().fields.month = Some(*m);
                cx.notify()
            }),
            cx.listener(|this, date: &Option<(i32, u32, u32)>, _, cx| {
                let f = &mut this.draft.as_mut().unwrap().fields;
                if let Some(date) = *date {
                    f.select_date(date);
                }
                cx.notify()
            }),
        )
        .on_open_change(cx.listener(|this, open: &bool, _, cx| {
            let f = &mut this.draft.as_mut().unwrap().fields;
            if *open {
                f.menu = Some(Menu::Date)
            } else if f.menu == Some(Menu::Date) {
                f.menu = None
            }
            cx.notify()
        }));
        let category = Select::new("entry-category", f.categories().iter().cloned(), f.category)
            .open(f.menu == Some(Menu::Category))
            .on_open_change(cx.listener(|this, open: &bool, _, cx| {
                let f = &mut this.draft.as_mut().unwrap().fields;
                if *open {
                    f.menu = Some(Menu::Category)
                } else if f.menu == Some(Menu::Category) {
                    f.menu = None
                }
                cx.notify()
            }))
            .on_select(cx.listener(|this, index: &usize, _, cx| {
                let f = &mut this.draft.as_mut().unwrap().fields;
                f.category = *index;
                f.menu = None;
                cx.notify()
            }));
        modal
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(direction)
                    .child(if draft.directions().is_empty() {
                        "金额（元）"
                    } else {
                        "金额（元）"
                    })
                    .child(
                        field_frame()
                            .id("entry-field-0")
                            .role(Role::Group)
                            .aria_label("金额（元，必填）")
                            .child(draft.amount.clone()),
                    )
                    .child(
                        div()
                            .child(match f.date {
                                Some((year, month, day)) => {
                                    format!("交易日期：{year:04}-{month:02}-{day:02}")
                                }
                                None => "交易日期".to_owned(),
                            })
                            .tip(self.keys.visible, "Ctrl+T 今天 · Ctrl+↑↓ 前后一天"),
                    )
                    .child(field_frame().child(date))
                    .when(matches!(f.special, Some(Special::Refund(Some(_)))), |el| {
                        el.child(format!(
                            "沿用原单分类：{}",
                            f.category_name().unwrap_or_default()
                        ))
                    })
                    .when(
                        matches!(f.special, None | Some(Special::Refund(None))),
                        |el| {
                            el.child(
                                div()
                                    .child("分类")
                                    .tip(self.keys.visible, "F7 上一项 · F8 下一项"),
                            )
                            .child(field_frame().child(category))
                        },
                    )
                    .child("备注（选填）")
                    .child(
                        field_frame()
                            .id("entry-field-1")
                            .role(Role::Group)
                            .aria_label("备注（选填）")
                            .child(draft.note.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().child("商户（选填）").child(
                                    field_frame()
                                        .id("entry-field-2")
                                        .role(Role::Group)
                                        .aria_label("商户（选填）")
                                        .child(draft.merchant.clone()),
                                ),
                            )
                            .child(
                                div().w(px(185.)).child("时间 HH:MM:SS（选填）").child(
                                    field_frame()
                                        .id("entry-field-3")
                                        .role(Role::Group)
                                        .aria_label("交易时间（时分秒，选填）")
                                        .child(draft.clock.clone()),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme::ERROR))
                            .id("entry-error")
                            .when_some(draft.error, |el, message| {
                                el.role(Role::Alert)
                                    .aria_label(message)
                                    // Windows raises LiveRegionChanged only for named live nodes.
                                    .a11y_synthetic_children(|tree| {
                                        tree.parent_node()
                                            .set_live(gpui::accesskit::Live::Assertive);
                                    })
                                    .child(message)
                            }),
                    ),
            )
            .footer(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("discard", "放弃草稿 Esc", false)
                            .on_click(cx.listener(|this, _, w, cx| this.request_discard(w, cx)))
                            .apply(|el| crate::motion::feedback(el, theme::BG)),
                    )
                    .child(
                        button(
                            "review",
                            if self.preview() {
                                "核对输入"
                            } else {
                                "核对输入 Ctrl+R"
                            },
                            true,
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.review_entry(w, cx);
                        }))
                        .apply(|el| crate::motion::feedback(el, theme::PRIMARY)),
                    ),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::{Fields, Special};
    #[test]
    fn optional_transaction_details() {
        assert_eq!(super::details("", ""), Ok((None, None)));
        for bad in ["24:00:00", "00:60:00", "12:34:60", "09:30", "0:00:00"] {
            assert!(super::details("店", bad).is_err());
        }
        assert!(super::details(&"店".repeat(201), "").is_err());
    }
    #[test]
    fn special_review_preserves_meaning() {
        let mut f = Fields {
            date: Some((2026, 1, 2)),
            special: Some(Special::Transfer),
            ..Default::default()
        };
        assert!(f.summary("1").unwrap().contains("内部转账 · 不计入收支"));
        f.special = Some(Special::Refund(None));
        assert!(f.summary("1").is_err());
        f.choices[0].push("餐饮".into());
        assert!(f.summary("1").unwrap().contains("未关联原单"));
        f.special = Some(Special::Refund(Some("order1".into())));
        assert!(f.summary("1").unwrap().contains("原单 order1"));
        f.switch(true);
        assert!(f.special.is_none());
    }
    #[test]
    fn catalog_only_retains_inactive_choice_for_its_original_row() {
        use expenses_track::storage::{Catalog, Category, Entry, Row};
        let catalog = Catalog {
            revision: 1,
            items: [
                ("猫粮", true, false),
                ("旧分类", false, false),
                ("旧分类", false, true),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (name, active, income))| Category {
                id: i.to_string(),
                name: name.into(),
                active,
                income,
            })
            .collect(),
        };
        let row = Row {
            source_label: "非导入",
            category_net: None,
            special: None,
            id: "row".into(),
            version: 1,
            entry: Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                category: "旧分类".into(),
                day: "2026-02-01".into(),
                fen: 1,
                note: String::new(),
            },
        };
        assert_eq!(Fields::from_catalog(&catalog, None).categories(), ["猫粮"]);
        let mut edit = Fields::from_catalog(&catalog, Some(&row));
        assert_eq!(edit.categories(), ["猫粮", "旧分类"]);
        edit.switch(true);
        assert!(edit.categories().is_empty());
    }
    #[test]
    fn changing_direction_resets_incompatible_category() {
        let mut f = Fields {
            category: 6,
            choices: [vec![], vec!["工资".into()]],
            date: Some((2026, 12, 14)),
            ..Default::default()
        };
        f.switch(true);
        assert_eq!(
            f.summary("0.29").unwrap(),
            "2026-12-14 · 收入 · 工资 · ¥0.29"
        );
    }
    #[test]
    fn selecting_entry_date_replaces_browsed_month() {
        let mut fields = Fields {
            month: Some((2025, 12)),
            menu: Some(super::Menu::Date),
            ..Default::default()
        };
        fields.select_date((2026, 1, 1));
        assert_eq!(fields.date, Some((2026, 1, 1)));
        assert_eq!(fields.month, Some((2026, 1)));
        assert!(fields.menu.is_none());
    }
    #[test]
    fn review_requires_date_and_exact_amount() {
        let mut f = Fields::default();
        f.choices[0].push("餐饮".into());
        assert!(f.summary("1").is_err());
        f.date = Some((2026, 1, 2));
        assert!(f.summary("1.001").is_err());
        assert_eq!(
            f.summary("35.5").unwrap(),
            "2026-01-02 · 支出 · 餐饮 · ¥35.50"
        );
    }
}
