use super::{Desktop, KeyTip, theme, yuan as money};
use crate::ApplyMotion as _;
use expenses_track::{
    import::{self, Outcome},
    storage::{FilePreview, Preview, Status},
};
use gpui::{prelude::*, *};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
struct PreviewTask(Option<Arc<AtomicBool>>);
impl PreviewTask {
    fn start(&mut self) -> Arc<AtomicBool> {
        self.cancel();
        let token = Arc::new(AtomicBool::new(false));
        self.0 = Some(token.clone());
        token
    }
    fn cancel(&mut self) {
        if let Some(token) = self.0.take() {
            token.store(true, Ordering::Release);
        }
    }
    fn finish(&mut self, token: &Arc<AtomicBool>) -> bool {
        if !self
            .0
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, token))
        {
            return false;
        }
        self.0 = None;
        true
    }
}
#[cfg(all(test, debug_assertions))]
impl ImportPage {
    pub(super) fn start_test_preview(&mut self) -> Arc<AtomicBool> {
        self.loading.start()
    }
}
impl Drop for PreviewTask {
    fn drop(&mut self) {
        self.cancel();
    }
}
#[core::prelude::v1::test]
fn canceled_preview_cannot_replace_a_newer_selection() {
    let mut task = PreviewTask::default();
    let first = task.start();
    task.cancel();
    assert!(first.load(Ordering::Acquire));
    let second = task.start();
    assert!(!task.finish(&first));
    assert!(task.finish(&second));
    assert!(!task.finish(&second));
    let third = task.start();
    drop(task);
    assert!(third.load(Ordering::Acquire));
}
#[derive(Default)]
pub(super) struct ImportPage {
    overview: Option<Result<expenses_track::storage::ImportOverview, ()>>,
    overview_token: Option<Arc<()>>,
    pub message: String,
    pub(super) export: Option<crate::export_page::Export>,
    pub(super) preview: Option<Preview>,
    confirm: bool,
    replacing: bool,
    cursor: Option<usize>,
    review_source: String,
    category_menu: Option<(String, usize)>,
    from_recent: bool,
    batch_cursor: Option<usize>,
    batch_scroll: ScrollHandle,
    detail_cursor: Option<usize>,
    detail_scroll: UniformListScrollHandle,
    scroll: UniformListScrollHandle,
    pub(super) closing: bool,
    loading: PreviewTask,
    history: Option<(u32, Vec<expenses_track::storage::History>)>,
    detail_title: String,
    details: Option<Vec<expenses_track::storage::Posting>>,
}
fn batch_title(h: &expenses_track::storage::History) -> String {
    let period = match &h.period {
        Some((a, b)) if a == b => a.clone(),
        Some((a, b)) => format!("{a} 至 {b}"),
        None => "无入账日期".into(),
    };
    format!("{} · {period}", h.source)
}
impl ImportPage {
    pub(super) fn route(&self) -> &'static str {
        if self.closing {
            "close-preview"
        } else if self.details.is_some() {
            "batch-details"
        } else if self.history.is_some() {
            "history"
        } else if self.export.is_some() {
            "export"
        } else if self.replacing {
            "replace-file"
        } else if self.confirm {
            "confirm-import"
        } else if self.preview.is_some() {
            "preview"
        } else {
            "import"
        }
    }
}
#[core::prelude::v1::test]
fn signed_import_totals() {
    assert_eq!(money(-1001), "−¥10.01");
    assert_eq!(money(-1), "−¥0.01");
    assert_eq!(money(0), "¥0.00");
    assert_eq!(money(101), "¥1.01");
}
#[cfg(test)]
pub(super) fn decode(path: &std::path::Path) -> Result<Vec<import::Candidate>, String> {
    read_statement(path).map(|(rows, _, _)| rows)
}
pub(super) fn read_statement(
    path: &std::path::Path,
) -> Result<(Vec<import::Candidate>, import::StatementFormat, [u8; 32]), String> {
    let f = std::fs::File::open(path).map_err(|_| "无法读取文件，请检查路径和权限")?;
    let bytes = import::read_limited(f)?;
    let digest = import::statement_digest(&bytes)?;
    let (format, rows) = import::decode_statement(&bytes)?;
    Ok((rows, format, digest))
}

impl Desktop {
    pub(super) fn statement_button(&self, id: &'static str, label: &'static str) -> Stateful<Div> {
        div()
            .id(id)
            .when(self.draft.is_none(), |el| {
                el.role(gpui::Role::Button).aria_label(label)
            })
            .debug_selector(move || id.into())
            .cursor_pointer()
            .rounded_md()
            .px_4()
            .py_2()
            .bg(rgb(theme::SELECTED))
            .text_color(rgb(theme::BRAND))
            .caption(self.hints(), label)
    }
    pub(super) fn sync_import_home(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.import_page;
        if self.page != super::Page::Import
            || self.busy
            || p.route() != "import"
            || p.loading.0.is_some()
        {
            p.overview = None;
            p.overview_token = None;
            return;
        }
        if p.overview.is_some() || p.overview_token.is_some() {
            return;
        }
        let Some(worker) = &self.worker else { return };
        let Ok(rx) = worker.import_overview() else {
            p.overview = Some(Err(()));
            return;
        };
        let token = Arc::new(());
        p.overview_token = Some(token.clone());
        let task = cx
            .background_executor()
            .spawn(async move { rx.recv().ok().and_then(Result::ok).ok_or(()) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                let p = &mut s.import_page;
                if p.overview_token
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    p.overview_token = None;
                    p.overview = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn fetch_history<T: Send + 'static>(
        &mut self,
        query: impl FnOnce(
            &expenses_track::storage::Worker,
        ) -> Result<std::sync::mpsc::Receiver<Result<T, String>>, String>,
        apply: impl FnOnce(&mut ImportPage, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(worker) = &self.worker else { return };
        let Ok(rx) = query(worker) else {
            self.import_page.message = "暂时无法查询，请重试".into();
            cx.notify();
            return;
        };
        self.busy = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move { rx.recv() });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(Ok(value)) => {
                        apply(&mut s.import_page, value);
                        s.import_page.message =
                            "导入历史 · 时间为 UTC，原始金额不随账单修改".into();
                    }
                    _ => s.import_page.message = "读取历史失败，请重试".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn open_export(&mut self, cx: &mut Context<Self>) {
        let p = &self.import_page;
        if self.busy
            || self.uncertain
            || p.loading.0.is_some()
            || p.history.is_some()
            || p.export.is_some()
            || p.closing
            || p.replacing
            || p.confirm
        {
            return;
        }
        self.import_page.export = Some(Default::default());
        self.import_page.message = "选择导出范围 · 未应用筛选时默认全部流水".into();
        cx.notify();
    }
    pub(super) fn open_history(&mut self, cx: &mut Context<Self>) {
        let p = &self.import_page;
        if self.busy
            || self.uncertain
            || p.loading.0.is_some()
            || p.history.is_some()
            || p.export.is_some()
            || p.closing
            || p.replacing
            || p.confirm
        {
            return;
        }
        self.history_page(0, cx);
    }
    pub(super) fn in_history(&self) -> bool {
        self.import_page.history.is_some()
    }
    pub(super) fn back_history(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.import_page.closing || !self.in_history() {
            return;
        }
        let p = &mut self.import_page;
        if p.details.take().is_none() || p.from_recent {
            p.from_recent = false;
            p.history = None;
            p.message.clear();
        } else {
            p.message = "导入历史 · 时间为 UTC，原始金额不随账单修改".into();
        }
        cx.notify();
    }
    fn history_page(&mut self, n: u32, cx: &mut Context<Self>) {
        self.fetch_history(
            |w| w.history(n),
            move |p, rows| {
                p.batch_scroll = Default::default();
                p.batch_cursor = None;
                p.history = Some((n, rows));
                p.details = None;
            },
            cx,
        )
    }
    fn show_batch(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.busy || self.import_page.closing || self.import_page.details.is_some() {
            return;
        }
        let Some((_, rows)) = &self.import_page.history else {
            return;
        };
        let Some(row) = rows.get(i) else {
            return;
        };
        let id = row.id.clone();
        self.import_page.detail_title = batch_title(row);
        self.import_page.batch_cursor = Some(i);
        self.fetch_history(
            |w| w.batch_rows(id),
            |p, lines| {
                p.detail_cursor = None;
                p.detail_scroll = Default::default();
                p.details = Some(lines)
            },
            cx,
        );
    }
    pub(super) fn history_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let p = &mut self.import_page;
        if self.busy || p.closing {
            return;
        }
        if let Some(details) = &p.details {
            let n = details.len();
            if n == 0 {
                return;
            }
            let i = match key {
                "pageup" => 0,
                "pagedown" => n - 1,
                "f7" => p.detail_cursor.map_or(n - 1, |i| (i + n - 1) % n),
                "f8" => p.detail_cursor.map_or(0, |i| (i + 1) % n),
                _ => return,
            };
            p.detail_cursor = Some(i);
            p.detail_scroll.scroll_to_item(i, ScrollStrategy::Center);
            cx.notify();
            return;
        }
        let Some((page, rows)) = &p.history else {
            return;
        };
        let n = rows.len();
        let page = *page;
        match key {
            "pageup" if page > 0 => self.history_page(page - 1, cx),
            "pagedown" if rows.first().is_some_and(|h| h.has_next_page) => {
                self.history_page(page + 1, cx)
            }
            "f2" => {
                if let Some(i) = p.batch_cursor {
                    self.show_batch(i, cx);
                }
            }
            "f7" | "f8" if n > 0 => {
                let i = if key == "f7" {
                    p.batch_cursor.map_or(n - 1, |i| (i + n - 1) % n)
                } else {
                    p.batch_cursor.map_or(0, |i| (i + 1) % n)
                };
                p.batch_cursor = Some(i);
                p.batch_scroll.scroll_to_item(i);
                cx.notify();
            }
            _ => {}
        }
    }
    fn history_view(
        &self,
        panel: Div,
        n: u32,
        rows: &[expenses_track::storage::History],
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(details) = &self.import_page.details {
            let posted = details.iter().filter(|p| p.action.is_ok()).count();
            return panel
                .max_w(px(840.))
                .mx_auto()
                .w_full()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(theme::LINE))
                .rounded(px(theme::RADIUS))
                .p_3()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("批次详情"),
                        )
                        .child(
                            self.statement_button("batch-ledger", "查看账单 ›")
                                .on_click(
                                    cx.listener(|s, _, _, cx| s.navigate(super::Page::Ledger, cx)),
                                )
                                .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                        )
                        .child(
                            self.statement_button(
                                "history-back",
                                if self.import_page.from_recent {
                                    "返回导入 Esc"
                                } else {
                                    "返回批次列表 Esc"
                                },
                            )
                            .on_click(cx.listener(|s, _, _, cx| s.back_history(cx)))
                            .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "batch-summary".into())
                        .bg(rgb(theme::SELECTED))
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .child(
                            div()
                                .truncate()
                                .child(self.import_page.detail_title.clone()),
                        )
                        .child(format!(
                            "已入账 {posted} 笔　跳过 {} 行",
                            details.len() - posted
                        )),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child("以下为导入时的快照，跳过的记录未计入收支。")
                        .tip(
                            self.hints(),
                            "F7 上一行 · F8 下一行 · Ctrl+PgUp 首行 · Ctrl+PgDn 末行",
                        ),
                )
                .child(
                    uniform_list(
                        "batch-lines",
                        details.len(),
                        cx.processor(|s, range: std::ops::Range<usize>, _, _| -> Vec<Div> {
                            let Some(lines) = &s.import_page.details else {
                                return vec![];
                            };
                            range
                                .filter_map(|i| lines.get(i).map(|p| (i, p)))
                                .map(|(i, p)| {
                                    let selected = s.import_page.detail_cursor == Some(i);
                                    let text = match &p.action {
                                        Ok(e) => format!(
                                            "{} {} · {} {} · {}",
                                            e.day,
                                            e.occurred_time.as_deref().unwrap_or_default(),
                                            match &p.event {
                                                Some(
                                                    expenses_track::storage::ImportEvent::Transfer,
                                                ) => "内部转账",
                                                Some(
                                                    expenses_track::storage::ImportEvent::Refund(_),
                                                ) => "退款",
                                                None if e.income => "收入",
                                                None => "支出",
                                            },
                                            money(e.fen.into()),
                                            e.category
                                        ),
                                        Err(reason) => format!("跳过 · {reason}"),
                                    };
                                    let info = match &p.action {
                                        Ok(e) => [e.merchant.as_deref(), Some(e.note.as_str())]
                                            .into_iter()
                                            .flatten()
                                            .filter(|v| !v.is_empty())
                                            .collect::<Vec<_>>()
                                            .join(" · "),
                                        Err(_) => String::new(),
                                    };
                                    div()
                                        .debug_selector(move || format!("detail-{i}-{selected}"))
                                        .h(px(96.))
                                        .p_2()
                                        .flex()
                                        .flex_col()
                                        .bg(rgb(theme::SURFACE))
                                        .child(div().truncate().child(format!(
                                            "{}第 {} 行 · 导入时 · {}",
                                            if selected { "▶ " } else { "" },
                                            p.line,
                                            text
                                        )))
                                        .child(div().truncate().child(info))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_color(rgb(theme::MUTED))
                                                .child(p.external_id.clone()),
                                        )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.import_page.detail_scroll)
                    .flex_1(),
                );
        }
        panel
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        self.statement_button("history-close", "返回导入 Esc")
                            .on_click(cx.listener(|s, _, _, cx| s.back_history(cx)))
                            .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                    )
                    .when(n > 0, |d| {
                        d.child(
                            self.statement_button("history-prev", "上一页 Ctrl+PgUp")
                                .on_click(cx.listener(move |s, _, _, cx| s.history_page(n - 1, cx)))
                                .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                        )
                    })
                    .child(format!("第 {} 页", n + 1))
                    .when(rows.first().is_some_and(|h| h.has_next_page), |d| {
                        d.child(
                            self.statement_button("history-next", "下一页 Ctrl+PgDn")
                                .on_click(cx.listener(move |s, _, _, cx| s.history_page(n + 1, cx)))
                                .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                        )
                    }),
            )
            .child(div().child("历史批次").tip(
                self.hints(),
                "F7 上一批 · F8 下一批 · F2 查看明细 · Ctrl+PgUp/PgDn 翻页",
            ))
            .when(rows.is_empty(), |d| d.child("本页暂无导入记录"))
            .child(
                div()
                    .id("history-scroll")
                    .track_scroll(&self.import_page.batch_scroll)
                    .overflow_y_scroll()
                    .flex_1()
                    .children(rows.iter().enumerate().map(|(i, h)| {
                        let marker = if self.import_page.batch_cursor == Some(i) {
                            "▶ "
                        } else {
                            ""
                        };
                        let summary = |t: &expenses_track::storage::Totals| {
                            format!(
                                "{} 笔 · 收入 {} · 净支出 {}",
                                t.count,
                                money(t.income),
                                money(t.expense)
                            )
                        };
                        div()
                            .id(("batch", i))
                            .debug_selector(move || format!("batch-{i}"))
                            .cursor_pointer()
                            .bg(rgb(if self.import_page.batch_cursor == Some(i) {
                                theme::SELECTED
                            } else {
                                theme::SURFACE
                            }))
                            .border_t_1()
                            .border_color(rgb(theme::LINE))
                            .px_4()
                            .py_3()
                            .child(format!(
                                "{marker}{} · {} · {} UTC · {} · 跳过 {} 行 · 查看明细 ›",
                                h.source,
                                match &h.period {
                                    Some((a, b)) if a == b => a.clone(),
                                    Some((a, b)) => format!("{a} 至 {b}"),
                                    None => "无入账日期".into(),
                                },
                                h.created_utc,
                                h.id,
                                h.skipped
                            ))
                            .child(div().text_color(rgb(theme::MUTED)).child(format!(
                                "原始 {}　　当前 {}",
                                summary(&h.original),
                                summary(&h.current)
                            )))
                            .on_click(cx.listener(move |s, _, _, cx| s.show_batch(i, cx)))
                            .apply(|el| {
                                crate::motion::feedback(
                                    el,
                                    if self.import_page.batch_cursor == Some(i) {
                                        theme::SELECTED
                                    } else {
                                        theme::SURFACE
                                    },
                                )
                            })
                    })),
            )
    }
    fn select_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(worker) = self.worker.clone() else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let token = self.import_page.loading.start();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let mut review_source = String::new();
            let result = match paths.await {
                Ok(Ok(Some(paths))) if paths.len() == 1 => {
                    let path = paths[0].clone();
                    let canceled = token.clone();
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    review_source = name.into_owned();
                    Some(
                        cx.background_executor()
                            .spawn(async move {
                                if canceled.load(Ordering::Acquire) {
                                    return Err("已取消".into());
                                }
                                let (rows, format, digest) = read_statement(&path)?;
                                if canceled.load(Ordering::Acquire) {
                                    return Err("已取消".into());
                                }
                                worker
                                    .preview_file(rows, format, digest)?
                                    .recv()
                                    .map_err(|_| "预览线程已关闭")?
                            })
                            .await,
                    )
                }
                Ok(Ok(_)) => None,
                _ => Some(Err("无法打开文件选择器".into())),
            };
            let _ = view.update(cx, |s, cx| {
                if !s.import_page.loading.finish(&token) {
                    return;
                }
                if let Some(result) = result {
                    match result {
                        Ok(FilePreview::Previous {
                            id,
                            details,
                            history,
                        }) => {
                            s.import_page = ImportPage {
                                message: format!("同一文件已导入，本次新增 0 笔 · 历史批次 {id}"),
                                detail_title: history
                                    .iter()
                                    .find(|h| h.id == id)
                                    .map(batch_title)
                                    .unwrap_or_else(|| format!("历史批次 {id}")),
                                history: Some((0, history)),
                                details: Some(details),
                                ..Default::default()
                            };
                        }
                        Ok(FilePreview::New(p)) => {
                            s.import_page = ImportPage {
                                review_source,
                                message: "核对下方交易。确认前不会写入账本。".into(),
                                preview: Some(p),
                                ..Default::default()
                            }
                        }
                        Err(message) => {
                            s.import_page.message = if s.import_page.preview.is_some() {
                                format!("{message}。仍显示原文件的核对结果。")
                            } else {
                                message
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn submit_import(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.import_page.confirm {
            return;
        }
        let Some(worker) = &self.worker else { return };
        let Some(p) = &self.import_page.preview else {
            return;
        };
        let t = p.totals();
        let reply = match p.batch().and_then(|b| worker.post_batch(b)) {
            Ok(r) => r,
            Err(e) => {
                self.import_page.message = e;
                cx.notify();
                return;
            }
        };
        self.busy = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move { reply.recv() });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                s.busy = false;
                s.import_page.confirm = false;
                match result {
                    Ok(Ok(_)) => {
                        s.import_page = ImportPage {
                            message: format!(
                                "已入账 {} 笔 · 收入 {} · 净支出 {}",
                                t.count,
                                money(t.income),
                                money(t.expense)
                            ),
                            ..Default::default()
                        };
                        s.overview = None;
                    }
                    Ok(Err(e)) => s.import_page.message = e,
                    Err(_) => {
                        s.worker = None;
                        s.import_page.message = "结果未知，请重启后核对流水，不要重复导入".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn confirm_preview_close(&mut self) {
        let page = &mut self.import_page;
        if page.loading.0.is_some() {
            page.loading.cancel();
            page.message = "已取消更换文件，保留原文件的核对结果。".into();
        }
        page.replacing = false;
        page.closing = true;
    }
    pub(super) fn pick_statement(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.import_page;
        if self.busy
            || self.uncertain
            || self.worker.is_none()
            || self.draft.is_some()
            || p.closing
            || p.replacing
            || p.history.is_some()
            || p.export.is_some()
            || p.loading.0.is_some()
        {
            return;
        }
        if p.preview.is_some() {
            p.confirm = false;
            p.replacing = true;
            cx.notify();
        } else {
            self.select_file(cx);
        }
    }
    pub(super) fn review_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.import_page.category_menu.take().is_some() {
            cx.notify();
            if key == "escape" {
                return;
            }
        }
        let page = &mut self.import_page;
        if self.busy
            || self.uncertain
            || page.closing
            || page.replacing
            || page.loading.0.is_some()
            || page.history.is_some()
            || page.export.is_some()
        {
            return;
        }
        let Some(p) = page.preview.as_mut() else {
            return;
        };
        if page.confirm {
            match key {
                "s" => self.submit_import(cx),
                "escape" => {
                    page.confirm = false;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if key == "r" {
            let totals = p.totals();
            if totals.pending == 0 && totals.count > 0 {
                page.confirm = true;
                cx.notify();
            }
            return;
        }
        let n = p.items.len();
        if n == 0 {
            return;
        }
        let i = match key {
            "f7" => page.cursor.map_or(n - 1, |i| (i + n - 1) % n),
            "f8" => page.cursor.map_or(0, |i| (i + 1) % n),
            "f9" | "f10" => {
                let Some(i) = page.cursor else { return };
                let _ = p.choose(i, key == "f9");
                i
            }
            _ => return,
        };
        page.cursor = Some(i);
        page.scroll.scroll_to_item(i, ScrollStrategy::Center);
        cx.notify();
    }
    pub(super) fn replacing_statement(&self) -> bool {
        self.import_page.replacing
    }
    pub(super) fn keep_statement(&mut self, cx: &mut Context<Self>) {
        if self.import_page.replacing {
            self.import_page.replacing = false;
            cx.notify();
        }
    }
    pub(super) fn import_panel(&self, cx: &mut Context<Self>) -> Div {
        let panel = div().flex().flex_col().flex_1().min_h_0().gap_3();
        if self.busy {
            return panel.child("正在处理…");
        }
        if self.worker.is_none() {
            return panel.child("账本不可用");
        }
        if self.import_page.closing {
            return panel
                .child("当前导入预览尚未入账，放弃将丢失勾选和核对结果。")
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            self.statement_button("resume-preview", "继续核对")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.import_page.closing = false;
                                    cx.notify()
                                }))
                                .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                        )
                        .child(
                            self.statement_button("discard-preview", "放弃预览")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if s.import_page.closing && !s.busy {
                                        s.import_page = ImportPage {
                                            message: "已放弃预览，未写入账本。".into(),
                                            ..Default::default()
                                        };
                                        cx.notify()
                                    }
                                }))
                                .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                        ),
                );
        }
        if let Some((n, rows)) = &self.import_page.history {
            return self.history_view(panel, *n, rows, cx);
        }
        if let Some(e) = &self.import_page.export {
            return self.export_panel(panel, e, cx);
        }
        if self.import_page.loading.0.is_some() {
            return panel
                .child("正在生成预览，可切换页面。取消后将忽略后台结果，不会写入账本。")
                .child(
                    self.statement_button("cancel-preview", "取消预览")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.import_page.loading.cancel();
                            s.import_page.message = if s.import_page.preview.is_some() {
                                "已取消新预览，保留原文件的核对结果。"
                            } else {
                                "已取消预览，未写入账本。"
                            }
                            .into();
                            cx.notify();
                        }))
                        .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                );
        }
        if self.import_page.replacing {
            return panel.child("要更换文件吗？新文件预览成功后，当前勾选和核对结果将丢失。已入账的流水不受影响。")
                .child(div().flex().gap_3()
.child(self.statement_button("keep-preview", "继续核对原文件 Esc").on_click(cx.listener(|s, _, _, cx| s.keep_statement(cx))).apply(|el| crate::motion::feedback(el,theme::SELECTED)))
                    .child(self.statement_button("replace-preview", "确认更换文件").on_click(cx.listener(|s, _, _, cx| {
                        if s.import_page.replacing {
                            s.import_page.replacing = false;
                            s.select_file(cx);
                        }
                    })).apply(|el| crate::motion::feedback(el,theme::SELECTED))));
        }
        let pick = self
            .statement_button("pick-import", "选择 CSV / XLSX · Ctrl+O")
            .bg(rgb(theme::PRIMARY))
            .text_color(rgb(theme::ON_PRIMARY))
            .on_click(cx.listener(|s, _, _, cx| s.pick_statement(cx)))
            .apply(|el| crate::motion::feedback(el, theme::PRIMARY));
        let toolbar = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                self.statement_button("export-open", "导出 CSV Ctrl+E")
                    .on_click(cx.listener(|s, _, _, cx| s.open_export(cx)))
                    .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
            )
            .child(
                self.statement_button("history-open", "导入历史 Ctrl+H")
                    .on_click(cx.listener(|s, _, _, cx| s.open_history(cx)))
                    .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
            );
        let Some(p) = &self.import_page.preview else {
            let card = || {
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p(px(24.))
                    .rounded(px(theme::RADIUS))
                    .border_1()
                    .border_color(rgb(theme::LINE))
                    .bg(rgb(theme::SURFACE))
            };
            let upload = card()
                .w(px(531.))
                .max_w_full()
                .flex_grow(1.77)
                .min_w(px(360.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child("导入账单")
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::BRAND))
                                .child("01  选择文件  /  02  核对  /  03  完成"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .min_h(px(255.))
                        .p_4()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgb(theme::PRIMARY))
                        .bg(rgb(theme::NAV))
                        .child(div().text_3xl().text_color(rgb(theme::BRAND)).child("↑"))
                        .child(div().text_size(px(19.)).child("选择一份账单开始核对"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::MUTED))
                                .child("微信支付 XLSX · 支付宝 CSV · 账本流水 CSV / XLSX"),
                        )
                        .child(div().mt_2().flex().child(pick))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::MUTED))
                                .child("文件仅在本机解析，确认后才会写入账本。"),
                        ),
                );
            let mut formats = card()
                .w(px(300.))
                .max_w_full()
                .flex_grow(1.)
                .child("本月导入");
            formats = match &self.import_page.overview {
                None => formats.child("正在读取…"),
                Some(Err(_)) => formats.child("读取失败，请重新进入导入中心"),
                Some(Ok(data)) => {
                    let total = data.sources.values().sum::<usize>();
                    formats
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::MUTED))
                                .child(format!("{} · 按交易日期", data.month)),
                        )
                        .child(div().text_size(px(24.)).child(format!("{total} 笔已入账")))
                        .children(data.sources.iter().map(|(label, n)| {
                            let share = *n as f32 / total.max(1) as f32;
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .child(*label)
                                        .child(format!("{n} 笔   {:.1}%", 100. * share)),
                                )
                                .child(
                                    div().h(px(5.)).rounded_full().bg(rgb(theme::LINE)).child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .w(relative(share))
                                            .bg(rgb(theme::PRIMARY)),
                                    ),
                                )
                        }))
                        .child(div().text_sm().text_color(rgb(theme::MUTED)).child(format!(
                            "本月另有 {} 笔非导入记录，不计入导入数量。",
                            data.other
                        )))
                }
            };
            return panel.child(
                div()
                    .id("statement-start")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(18.))
                            .child(upload)
                            .child(formats),
                    )
                    .child(
                        card().mt(px(18.)).child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .justify_between()
                                .gap_3()
.child("导入历史")
.child(toolbar),
).when_some(self.import_page.overview.as_ref().and_then(|v|v.as_ref().ok()),|card,data|{
let columns=|source:Div,time:String,posted:String,skipped:String,status:&'static str,action:&'static str|div().flex().items_center().gap_2().text_sm()
.child(source.flex_1().min_w_0())
.child(div().w(px(148.)).text_color(rgb(theme::MUTED)).child(time))
.child(div().w(px(74.)).child(posted)).child(div().w(px(68.)).child(skipped))
.child(div().w(px(56.)).text_color(rgb(theme::BRAND)).child(status))
.child(div().w(px(54.)).text_color(rgb(theme::BRAND)).child(action));
card.when(data.recent.is_empty(),|d|d.child(div().text_color(rgb(theme::MUTED)).child("暂无导入记录")))
.when(!data.recent.is_empty(),|d|d.child(div().text_color(rgb(theme::MUTED)).child(columns(div().child("来源与账期"),"导入时间 · UTC".into(),"已入账".into(),"跳过".into(),"状态","操作"))))
.children(data.recent.iter().enumerate().map(|(i,h)|{
let period=match &h.period {Some((a,b)) if a==b=>a.clone(),Some((a,b))=>format!("{a} 至 {b}"),None=>"无入账日期".into()};
let id=h.id.clone();
div().id(("recent-import",i)).cursor_pointer().border_t_1().border_color(rgb(theme::LINE)).pt_2()
.when(self.draft.is_none(),|d|d.role(gpui::Role::Button).aria_label(format!("查看{} {} 批次详情",h.source,period)))
.child(columns(div().child(h.source).child(div().text_xs().text_color(rgb(theme::MUTED)).child(period)),h.created_utc.clone(),format!("{} 笔",h.original.count),format!("{} 行",h.skipped),"已完成","详情 ›"))
.on_click(cx.listener(move|s,_,_,cx|{
if s.busy||s.uncertain||s.draft.is_some()||s.page!=super::Page::Import||s.import_page.route()!="import"||s.import_page.loading.0.is_some(){return;}
let Some(Ok(data))=&s.import_page.overview else{return};
if !data.recent.get(i).is_some_and(|h|h.id==id){return;}
let title=batch_title(&data.recent[i]);s.fetch_history(|w|w.batch_rows(id.clone()),move |p,lines|{p.detail_title=title;p.history=Some((0,Vec::new()));p.from_recent=true;p.detail_cursor=None;p.detail_scroll=Default::default();p.details=Some(lines);},cx);
})).apply(|d|crate::motion::feedback(d,theme::SURFACE))
}))
}),
                    ),
            );
        };
        let t = p.totals();
        if self.import_page.confirm {
            let summary = div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_md()
                .bg(rgb(theme::SELECTED))
                .child(format!(
                    "选中 {} 笔　跳过 {} 笔",
                    t.count,
                    p.items.len() - t.count
                ))
                .child(format!(
                    "净支出 {}　收入 {}",
                    money(t.expense),
                    money(t.income)
                ))
                .child(div().text_sm().child(format!(
                    "支出原额 {}　退款 {}",
                    money(t.expense + t.refunds),
                    money(t.refunds)
                )))
                .child(
                    div()
                        .text_sm()
                        .child(format!("内部转账 {}（不计收支）", money(t.transfers))),
                );
            let card = div()
                .debug_selector(|| "confirm-card".into())
                .w_full()
                .max_w(px(520.))
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded(px(theme::RADIUS))
                .border_1()
                .border_color(rgb(theme::LINE))
                .bg(rgb(theme::SURFACE))
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("确认导入"),
                )
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child(self.import_page.review_source.clone()),
                )
                .child(summary)
                .child(
                    div()
                        .text_sm()
                        .child("未勾选的记录不会入账。暂不支持整批撤销，建议先备份。"),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_3()
                        .child(
                            self.statement_button("cancel-import", "返回核对 Esc")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.import_page.confirm = false;
                                    cx.notify()
                                }))
                                .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                        )
                        .child(
                            self.statement_button("commit-import", "确认导入 Ctrl+S")
                                .bg(rgb(theme::PRIMARY))
                                .text_color(rgb(theme::ON_PRIMARY))
                                .on_click(cx.listener(|s, _, _, cx| s.submit_import(cx)))
                                .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                        ),
                );
            return panel.items_center().justify_center().child(card);
        }
        let title = "核对账单";
        let panel = panel.gap_2().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title)
                        .tip(self.hints(), "F7 上一行 · F8 下一行 · F9 保留 · F10 跳过"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child(self.import_page.review_source.clone()),
                )
                .when(!self.import_page.confirm, |row| {
                    row.child(pick).child(
                        self.statement_button("request-discard-preview", "取消导入")
                            .on_click(cx.listener(|s, _, _, cx| {
                                if !s.busy && s.import_page.route() == "preview" {
                                    s.confirm_preview_close();
                                    cx.notify();
                                }
                            }))
                            .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                    )
                }),
        );
        let panel = panel
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        (
                            "已选 / 总行数",
                            format!("{} / {}", t.count, p.items.len()),
                            theme::INK,
                        ),
                        ("收入", money(t.income), 0x4dd0b8),
                        ("净支出", money(t.expense), 0xff925c),
                        (
                            "待核对",
                            format!("{} 笔", t.pending),
                            if t.pending > 0 { 0xffda85 } else { theme::INK },
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (title, value, color))| {
                        div()
                            .debug_selector(move || format!("import-stat-{index}"))
                            .flex_1()
                            .min_w(px(102f32.max(24. + value.chars().count() as f32 * 10.)))
                            .rounded(px(theme::RADIUS))
                            .border_1()
                            .border_color(rgb(theme::LINE))
                            .bg(rgb(theme::SURFACE))
                            .px_3()
                            .py_1()
                            .child(div().text_xs().text_color(rgb(theme::MUTED)).child(title))
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_base()
                                    .text_color(rgb(color))
                                    .child(value),
                            )
                    }),
                ),
            )
            .child(div().text_color(rgb(theme::MUTED)).child(format!(
                "支出原额 {} · 退款 {} · 内部转账 {}（不计收支）",
                money(t.expense + t.refunds),
                money(t.refunds),
                money(t.transfers)
            )))
            .when(t.pending_possible > 0, |panel| {
                panel.child(
                    div()
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(0x382e20))
                        .text_color(rgb(0xffda85))
                        .child(format!(
                            "{} 笔疑似重复未选中：日期、方向和金额相同。请对照后保留或跳过。",
                            t.pending_possible
                        )),
                )
            });

        let grid = || {
            div()
                .w_full()
                .flex()
                .items_center()
                .px_3()
                .gap_2()
                .text_sm()
                .bg(rgb(theme::SURFACE))
                .border_b_1()
                .border_color(rgb(theme::LINE))
        };
        let col = |w: f32| div().flex_1().flex_grow(w).min_w_0().overflow_hidden();
        let header = grid()
            .h(px(32.))
            .text_color(rgb(theme::MUTED))
            .children(
                [
                    ("商户 / 说明", 2.),
                    ("交易时间", 1.2),
                    ("分类", 1.),
                    ("金额", 1.),
                    ("核对结果", 1.),
                ]
                .into_iter()
                .map(|(name, w)| col(w).child(name)),
            )
            .child(div().w(px(72.)).child("选择"));
        let footer = div()
            .debug_selector(|| "review-footer".into())
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_1()
            .bg(rgb(theme::SURFACE))
            .child(div().text_sm().child(format!(
                "选中 {} 笔　净支出 {}",
                t.count,
                money(t.expense)
            )))
            .child(div().flex_1())
            .when(t.pending > 0, |d| {
                d.child(
                    div().flex().child(
                        self.statement_button("skip-pending", "跳过所有待核对项")
                            .on_click(cx.listener(|s, _, _, cx| {
                                if !s.busy
                                    && !s.import_page.confirm
                                    && let Some(p) = &mut s.import_page.preview
                                {
                                    for i in 0..p.items.len() {
                                        if p.items[i].selected().is_none() {
                                            let _ = p.choose(i, false);
                                        }
                                    }
                                    cx.notify()
                                }
                            }))
                            .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                    ),
                )
            })
            .when(t.pending == 0 && t.count > 0, |d| {
                d.child(
                    div().flex().child(
                        self.statement_button("review-import", "核对并导入 Ctrl+R")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.review_key("r", cx);
                                cx.notify()
                            }))
                            .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
                    ),
                )
            })
            .when(t.pending == 0 && t.count == 0, |d| {
                d.child(div().text_color(rgb(theme::MUTED)).child("请至少选择一笔"))
            });
        panel
            .child(header)
            .child(
                uniform_list(
                    "import-lines",
                    p.items.len(),
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| -> Vec<Div> {
                        let p = s.import_page.preview.as_ref().unwrap();
                        range
                            .map(|i| {
                                let item = &p.items[i];
                                let c = &item.source;
                                use expenses_track::storage::ImportEvent;
                                let active = s.import_page.cursor == Some(i);
                                let (status, color) = match item.status {
                                    Status::New => ("可入账", 0x4dd0b8),
                                    Status::Possible => ("疑似重复", 0xffda85),
                                    Status::Manual => ("手动确认", 0xffda85),
                                    Status::Conflict => ("编号冲突", 0xffa479),
                                    Status::Existing => ("已经导入", theme::MUTED),
                                    Status::Invalid => ("格式错误", 0xffa479),
                                    Status::Review => ("待核对", 0xffda85),
                                    Status::Skipped => ("已跳过", theme::MUTED),
                                };
                                let allowed = matches!(
                                    item.status,
                                    Status::New | Status::Possible | Status::Manual
                                );
                                let pair = |w, a: &str, b: &str| {
                                    col(w).child(div().truncate().child(a.to_owned())).child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child(b.to_owned()),
                                    )
                                };
                                let row = grid()
                                    .debug_selector(move || format!("review-row-{i}"))
                                    .h(px(64.))
                                    .when(active, |d| d.bg(rgb(theme::SELECTED)));
                                let row = match &c.state {
                                    Outcome::Ready(e) => {
                                        let (sign, tone) = match &c.event {
                                            Some(ImportEvent::Transfer) => ("转账 ", theme::INK),
                                            Some(ImportEvent::Refund(_)) => ("退款 ", theme::BRAND),
                                            None if e.income => ("+", 0x4dd0b8),
                                            None => ("−", 0xffa479),
                                        };
                                        let merchant =
                                            e.merchant.as_deref().filter(|m| !m.is_empty());
                                        row.child(pair(
                                            2.,
                                            merchant.unwrap_or(if e.note.is_empty() {
                                                "无说明"
                                            } else {
                                                &e.note
                                            }),
                                            if merchant.is_some() { &e.note } else { "" },
                                        ))
                                        .child(pair(
                                            1.2,
                                            &e.day,
                                            e.occurred_time.as_deref().unwrap_or(""),
                                        ))
                                        .child(if let Some(current) = item.editable_category() {
                                            let income = e.income;
                                            let names: Vec<String> = s
                                                .catalog
                                                .items
                                                .iter()
                                                .filter(|cat| cat.active && cat.income == income)
                                                .map(|cat| cat.name.clone())
                                                .collect();
                                            let id = p.batch_id().to_owned();
                                            let token = id.clone();
                                            let open = s.import_page.category_menu.as_ref()
                                                == Some(&(id.clone(), i));
                                            if let Some(index) =
                                                names.iter().position(|name| name == current)
                                            {
                                                let select = gpui_widgets::Select::new(
                                                    ("review-category", i),
                                                    names.clone(),
                                                    index,
                                                )
                                                .open(open)
                                                .on_open_change(cx.listener(
                                                    move |s, b: &bool, _, cx| {
                                                        let page = &mut s.import_page;
                                                        if page
                                                            .preview
                                                            .as_ref()
                                                            .is_none_or(|p| p.batch_id() != token)
                                                        {
                                                            return;
                                                        }
                                                        if *b {
                                                            page.category_menu =
                                                                Some((token.clone(), i));
                                                        } else if page
                                                            .category_menu
                                                            .as_ref()
                                                            .is_some_and(|(_, row)| *row == i)
                                                        {
                                                            page.category_menu = None;
                                                        }
                                                        cx.notify()
                                                    },
                                                ))
                                                .on_select(cx.listener(
                                                    move |s, n: &usize, _, cx| {
                                                        let page = &mut s.import_page;
                                                        if s.busy
                                                            || s.uncertain
                                                            || page.route() != "preview"
                                                            || page.loading.0.is_some()
                                                        {
                                                            return;
                                                        }
                                                        if let Some(name) = names.get(*n)
                                                            && s.catalog.items.iter().any(|cat| {
                                                                cat.active
                                                                    && cat.name == *name
                                                                    && cat.income == income
                                                            })
                                                            && let Some(p) = page
                                                                .preview
                                                                .as_mut()
                                                                .filter(|p| p.batch_id() == id)
                                                            && let Some(item) = p.items.get_mut(i)
                                                        {
                                                            if let Err(error) =
                                                                item.set_category(name)
                                                            {
                                                                page.message = error;
                                                            }
                                                            page.category_menu = None;
                                                            cx.notify();
                                                        }
                                                    },
                                                ));
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .debug_selector(move || {
                                                        format!("review-category-{i}")
                                                    })
                                                    .child(select)
                                            } else {
                                                col(1.).truncate().child(current.to_owned())
                                            }
                                        } else {
                                            col(1.).truncate().child(e.category.clone())
                                        })
                                        .child(
                                            col(1.)
                                                .text_color(rgb(tone))
                                                .truncate()
                                                .child(format!("{sign}{}", money(e.fen.into()))),
                                        )
                                    }
                                    _ => row
                                        .child(pair(2., &format!("第 {} 行", c.line), &item.reason))
                                        .child(col(1.2).child("—"))
                                        .child(col(1.).child("—"))
                                        .child(col(1.).child("—")),
                                };
                                let selected = item.selected();
                                let keep = allowed && selected != Some(true);
                                let enabled = allowed || selected.is_none();
                                let choice = |keep: bool, label: &'static str| {
                                    div()
                                        .id((if keep { "keep" } else { "skip" }, i))
                                        .debug_selector(move || {
                                            format!("{}-{i}", if keep { "keep" } else { "skip" })
                                        })
                                        .role(Role::Button)
                                        .aria_label(format!(
                                            "第 {} 行{}",
                                            c.line,
                                            if keep { "保留" } else { "跳过" }
                                        ))
                                        .p_1()
                                        .rounded_md()
                                        .child(label)
                                        .tip(active && s.hints(), if keep { "F9" } else { "F10" })
                                        .when(enabled, |d| {
                                            d.cursor_pointer()
                                                .hover(|d| d.bg(rgb(theme::NAV)))
                                                .on_click(cx.listener(move |s, _, _, cx| {
                                                    if !s.busy
                                                        && !s.import_page.confirm
                                                        && let Some(p) =
                                                            s.import_page.preview.as_mut()
                                                    {
                                                        let _ = p.choose(i, keep);
                                                        cx.notify()
                                                    }
                                                }))
                                        })
                                        .when(!enabled, |d| d.opacity(0.4))
                                };
                                row.child(
                                    col(1.)
                                        .id(("row-info", i))
                                        .cursor_pointer()
                                        .text_color(rgb(color))
                                        .child(div().truncate().child(status))
                                        .child(div().text_xs().child(if active {
                                            "收起 ›"
                                        } else {
                                            "详情 ›"
                                        }))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            s.import_page.cursor = (!active).then_some(i);
                                            cx.notify()
                                        })),
                                )
                                .child(
                                    div()
                                        .w(px(72.))
                                        .flex()
                                        .items_center()
                                        .child(choice(
                                            keep,
                                            if selected == Some(true) { "☑" } else { "☐" },
                                        ))
                                        .when(allowed && selected.is_none(), |d| {
                                            d.child(choice(false, "跳过"))
                                        }),
                                )
                            })
                            .collect()
                    }),
                )
                .w_full()
                .track_scroll(&self.import_page.scroll)
                .flex_1(),
            )
            .child(footer)
            .when_some(
                self.import_page.cursor.and_then(|i| p.items.get(i)),
                |panel, item| {
                    let c = &item.source;
                    let peer = item
                        .counterpart
                        .as_ref()
                        .map(|e| {
                            format!(
                                " · 对照 {} {} {} {}",
                                e.day,
                                money(e.fen.into()),
                                e.category,
                                e.note
                            )
                        })
                        .unwrap_or_default();
                    let info = match &c.state {
                        Outcome::Ready(e) => format!(
                            "{} {} {} {}",
                            e.merchant.as_deref().unwrap_or(""),
                            e.note,
                            e.category,
                            money(e.fen.into())
                        ),
                        _ => String::new(),
                    };
                    panel.child(
                        div()
                            .id("review-detail")
                            .max_h(px(112.))
                            .overflow_y_scroll()
                            .p_3()
                            .bg(rgb(theme::SURFACE))
                            .text_sm()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(
                                if item.selected().is_none() {
                                    "需要核对的交易"
                                } else {
                                    "交易详情"
                                },
                            ))
                            .child(format!("第 {} 行 · {}　{}", c.line, c.external_id, info))
                            .child(
                                div()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("{}{peer}", item.reason)),
                            ),
                    )
                },
            )
    }
}
#[cfg(test)]
mod tests {
    use super::decode;
    #[test]
    #[ignore = "仅显式指定本地样本时运行，不打印交易明细"]
    fn local_statement_probe() {
        use expenses_track::import::Outcome;
        for key in ["ALI_SAMPLE", "WX_SAMPLE"] {
            let path = std::env::var_os(key).expect("缺少样本路径");
            let rows = decode(std::path::Path::new(&path)).unwrap();
            let mut counts = [0; 4];
            for row in &rows {
                counts[match row.state {
                    Outcome::Ready(_) => {
                        assert!(!row.external_id.is_empty() && !row.account.is_empty());
                        0
                    }
                    Outcome::Skipped(_) => 1,
                    Outcome::Review(_) => 2,
                    Outcome::Invalid(reason) => {
                        println!("{key}: {reason}");
                        3
                    }
                }] += 1;
            }
            println!(
                "{key}: {} rows ready/skipped/review/invalid {counts:?}",
                rows.len()
            );
            assert!(counts[0] > 0);
            let ready = rows.iter().filter_map(|row| match &row.state {
                Outcome::Ready(e) => Some(e),
                _ => None,
            });
            let merchants = ready.clone().filter(|e| e.merchant.is_some()).count();
            let clocks = ready.filter(|e| e.occurred_time.is_some()).count();
            println!("{key}: detail coverage merchants={merchants} clocks={clocks}");
            assert_eq!(clocks, counts[0]);
            use expenses_track::import::{Decision, compare};
            let mut new = 0;
            for (row, decision) in rows.iter().zip(compare(&rows, &[], std::iter::empty())) {
                match decision {
                    Decision::New => new += 1,
                    Decision::NotReady => (),
                    other => println!("{key}: line {} {other:?}", row.line),
                }
            }
            println!("{key}: new after in-file comparison {new}");
            let dir = std::env::temp_dir().join(format!(
                "preview-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&dir).unwrap();
            let db = expenses_track::storage::Worker::start(dir.join("probe.db")).unwrap();
            let preview = db.preview(rows).unwrap().recv().unwrap().unwrap();
            db.shutdown().unwrap();
            for name in ["probe.db", "probe.lock"] {
                std::fs::remove_file(dir.join(name)).unwrap();
            }
            std::fs::remove_dir(dir).unwrap();
            let mut groups = std::collections::BTreeMap::new();
            for item in &preview.items {
                if item.source.manual_only {
                    assert_ne!(item.selected(), Some(true));
                }
                groups
                    .entry(format!(
                        "{:?} {:?}",
                        item.status,
                        match &item.source.event {
                            Some(expenses_track::storage::ImportEvent::Transfer) => "transfer",
                            Some(_) => "refund",
                            None => "-",
                        }
                    ))
                    .or_insert_with(Vec::new)
                    .push(item.source.line);
            }
            println!(
                "{key}: default {} pending {}",
                preview.totals().count,
                preview.totals().pending
            );
            for (group, lines) in groups {
                println!("{key}: {group} {lines:?}");
            }
        }
    }
    #[test]
    fn import_sample_file() {
        let rows = decode(std::path::Path::new("ledger-v1.csv")).unwrap();
        assert_eq!(rows.len(), 3);
    }
}
