mod entry;
mod input;
mod input_probe;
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
use expenses_track::storage::{Change, Failure, Row, Worker};
struct Desktop {
    worker: Option<std::sync::Arc<Worker>>,
    rows: Vec<Row>,
    busy: bool,
    uncertain: bool,
    status: String,
    draft: Option<entry::Draft>,
    probe: bool,
    input: Option<Entity<input_probe::InputProbe>>,
    page: Page,
}

impl Desktop {
    fn preview(&self) -> bool {
        self.probe || self.input.is_some()
    }
    fn request(&mut self, write: Option<Change>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let saving = write.is_some();
        let deleting = matches!(write, Some(Change::Delete(_)));
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        let Ok(reply) = worker.request(write) else {
            self.worker = None;
            self.status = "账本暂不可用，请重新启动".into();
            cx.notify();
            return;
        };
        self.busy = true;
        self.status = if saving {
            "正在保存…"
        } else {
            "正在打开账本…"
        }
        .into();
        cx.notify();
        let task = cx.background_executor().spawn(async move { reply.recv() });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(rows)) => {
                        this.uncertain = false;
                        this.rows = rows;
                        if saving {
                            this.draft = None;
                            this.page = Page::Ledger;
                            this.status = if deleting {
                                "已删除"
                            } else {
                                "已保存 · 按交易日期显示最近 100 笔"
                            }
                            .into()
                        } else {
                            this.status = if this.rows.is_empty() {
                                "暂无交易记录"
                            } else {
                                "按交易日期显示最近 100 笔"
                            }
                            .into()
                        }
                    }
                    Ok(Err(Failure::Conflict)) => {
                        this.uncertain = false;
                        this.status = "保存失败：记录已变更或删除，请保留草稿内容，重启核对".into();
                    }
                    Ok(Err(Failure::Write)) if !this.uncertain => {
                        this.status = "保存失败，请检查日期、分类和磁盘空间后重试".into();
                    }
                    Ok(Err(Failure::Refresh)) if saving => {
                        this.draft = None;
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
impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = div()
            .flex()
            .flex_col()
            .w(px(theme::SIDEBAR))
            .h_full()
            .p_4()
            .gap_2()
            .bg(rgb(theme::SURFACE))
            .border_r_1()
            .border_color(rgb(theme::LINE))
            .child(div().p_3().text_xl().child("账本 · Expenses"))
            .child(
                div()
                    .id("new-entry")
                    .cursor_pointer()
                    .rounded(px(theme::RADIUS))
                    .bg(rgb(theme::BRAND))
                    .text_color(rgb(theme::SURFACE))
                    .p_3()
                    .child("＋ 记一笔")
                    .on_click(cx.listener(|this, _, w, cx| this.open_entry(w, cx))),
            );
        for (index, page) in Page::ALL.into_iter().enumerate() {
            let active = page == self.page;
            nav = nav.child(
                div()
                    .id(("nav", index))
                    .px_4()
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .rounded(px(theme::RADIUS))
                    .cursor_pointer()
                    .bg(rgb(if active {
                        theme::SELECTED
                    } else {
                        theme::SURFACE
                    }))
                    .text_color(rgb(if active { theme::BRAND } else { theme::MUTED }))
                    .hover(|s| s.bg(rgb(theme::SELECTED)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page = page;
                        cx.notify();
                    }))
                    .child(page.title()),
            );
        }
        div()
            .size_full()
            .flex()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::INK))
            .font_family(theme::FONT)
            .text_sm()
            .child(nav)
            .child(
                div()
                    .flex_1()
                    .p_8()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(div().text_2xl().child(self.page.title()))
                    .child(
                        div()
                            .rounded(px(theme::RADIUS))
                            .bg(rgb(theme::SURFACE))
                            .p_6()
                            .child(
                                match self.page {
                                    Page::Overview if self.preview() => "验证模式 · 不写入账本",
                                    Page::Overview => self.status.as_str(),
                                    Page::Ledger if self.probe => {
                                        "性能验证 · 10,000 笔合成流水，不写入账本"
                                    }
                                    Page::Ledger => self.status.as_str(),
                                    Page::Assistant => "尚未配置 AI 服务",
                                    Page::Import => "暂无导入记录",
                                    Page::Settings => "个人账本 · 人民币（CNY）",
                                }
                                .to_owned(),
                            ),
                    )
                    .when(self.page == Page::Overview, |panel| {
                        panel.children(self.input.clone())
                    })
                    .when(
                        !self.probe && self.page == Page::Ledger && !self.rows.is_empty(),
                        |panel| {
                            panel.child(
                                div()
                                    .id("real-entries")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .children(self.rows.iter().enumerate().map(|(index, e)| {
                                        let edit = e.clone();
                                        let delete = e.clone();
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_4()
                                            .p_3()
                                            .bg(rgb(theme::SURFACE))
                                            .border_b_1()
                                            .border_color(rgb(theme::LINE))
                                            .child(e.day.clone())
                                            .child(e.category.clone())
                                            .child(div().flex_1().truncate().child(e.note.clone()))
                                            .child(format!(
                                                "{} ¥{}.{:02}",
                                                if e.income { "+" } else { "−" },
                                                e.fen / 100,
                                                e.fen % 100
                                            ))
                                            .child(
                                                div()
                                                    .id(("edit", index))
                                                    .cursor_pointer()
                                                    .text_color(rgb(theme::BRAND))
                                                    .child("编辑")
                                                    .on_click(cx.listener(
                                                        move |this, _, w, cx| {
                                                            this.open_row(&edit, false, w, cx)
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id(("delete", index))
                                                    .cursor_pointer()
                                                    .text_color(rgb(theme::MUTED))
                                                    .child("删除")
                                                    .on_click(cx.listener(
                                                        move |this, _, w, cx| {
                                                            this.open_row(&delete, true, w, cx)
                                                        },
                                                    )),
                                            )
                                    })),
                            )
                        },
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
                    }),
            )
            .when(self.draft.is_some(), |root| {
                root.child(self.entry_modal(cx))
            })
    }
}

fn main() {
    let probe = std::env::args_os().any(|a| a == "--probe-list" || a == "--probe-input");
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
    let worker = owner.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_widgets::text_input::bind_keys(cx);
        gpui_widgets::theme::set_theme(gpui_widgets::Theme::light().with_accent(rgb(theme::BRAND)));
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
                    title: Some("Expenses Track".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(move |cx| {
                    let mut ui = Desktop {
                        worker,
                        rows: vec![],
                        busy: false,
                        uncertain: false,
                        status: if probe {
                            "验证模式 · 不写入账本"
                        } else {
                            "账本不可用，请检查 EXPENSES_DATA_DIR 或 LOCALAPPDATA 是否为有效绝对路径"
                        }
                        .into(),
                        draft: None,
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
            Ok(_) => cx.update(|cx| cx.activate(true)),
            Err(error) => {
                eprintln!("无法创建记账窗口: {error}");
                cx.update(|cx| cx.quit())
            }
        })
        .detach();
    });
    if let Some(worker) = owner.and_then(std::sync::Arc::into_inner) {
        let _ = worker.shutdown();
    }
}
