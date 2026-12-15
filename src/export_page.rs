use super::{Desktop, Filter};
use crate::{ApplyMotion as _, theme};

use gpui::{prelude::*, *};

use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Export {
    dates: [Option<(i32, u32, u32)>; 2],
    months: [Option<(i32, u32)>; 2],
    menu: Option<usize>,
    boundary: usize,
    mode: usize,
}
fn scope_summary(f: &Filter) -> String {
    use expenses_track::{import::StatementFormat::*, storage::ExactKind::*};
    let kind = match f.exact_kind {
        Some(Expense) => "仅支出",
        Some(Refund) => "仅退款",
        Some(Transfer) => "仅转账",
        None => match f.income {
            Some(true) => "收入",
            Some(false) => "支出（含退款）",
            None => "全部类型",
        },
    };
    let source = match f.statement_format {
        Some(Wechat) => "微信支付",
        Some(Alipay) => "支付宝",
        Some(Ledger) => "账本模板",
        Some(ExportV1) => "回导 V1",
        Some(ExportV2) => "回导 V2",
        None => match f.imported {
            Some(true) => "文件导入",
            Some(false) => "非导入",
            None => "全部来源",
        },
    };
    format!(
        "{} 至 {}（含首尾） · {kind} · {source} · {} · 商户或备注：{}",
        f.start.as_deref().unwrap_or("最早"),
        f.end.as_deref().unwrap_or("最新"),
        f.category.as_deref().unwrap_or("全部分类"),
        if f.keyword.is_empty() {
            "不限"
        } else {
            &f.keyword
        }
    )
}

#[core::prelude::v1::test]
fn summary_tracks_export_scope() {
    let applied = Filter {
        exact_kind: Some(expenses_track::storage::ExactKind::Refund),
        statement_format: Some(expenses_track::import::StatementFormat::Wechat),
        keyword: "饭".into(),
        ..Default::default()
    };
    let mut e = Export::default();
    let summary = scope_summary(&e.filter(&applied).unwrap());
    assert!(summary.contains("仅退款 · 微信支付") && summary.contains("商户或备注：饭"));
    e.mode = 1;
    assert_eq!(
        scope_summary(&e.filter(&applied).unwrap()),
        scope_summary(&Filter::default())
    );
}
#[core::prelude::v1::test]
fn selecting_export_date_resets_browsed_month() {
    let mut e = Export::default();
    e.select_date(0, Some((2024, 2, 29)));
    e.months[1] = Some((2023, 12));
    e.menu = Some(1);
    e.select_date(1, Some((2024, 3, 1)));
    assert_eq!(e.months, [Some((2024, 2)), Some((2024, 3))]);
    assert_eq!(e.boundary, 1);
    assert_eq!(e.menu, None);
    e.select_date(1, None);
    assert_eq!(e.months[1], None);
    assert_eq!(e.dates, [Some((2024, 2, 29)), None]);
}

impl Export {
    fn select_date(&mut self, i: usize, date: Option<(i32, u32, u32)>) {
        self.boundary = i;
        self.dates[i] = date;
        self.months[i] = date.map(|(y, m, _)| (y, m));
        self.menu = None;
    }

    fn filter(&self, applied: &Filter) -> Result<Filter, &'static str> {
        let mut f = match self.mode {
            0 => applied.clone(),
            1 => Filter::default(),
            _ => {
                let [start, end] = self
                    .dates
                    .map(|v| v.map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}")));
                if start.is_none() && end.is_none() {
                    return Err("请至少选择一个日期边界");
                }
                if matches!((&start,&end),(Some(a),Some(b)) if a>b) {
                    return Err("开始日期不能晚于结束日期");
                }
                Filter {
                    start,
                    end,
                    ..Default::default()
                }
            }
        };
        f.page = 0;
        Ok(f)
    }
}
impl Desktop {
    pub(super) fn export_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.busy || self.uncertain || self.import_page.closing {
            return;
        }
        let Some(e) = self.import_page.export.as_mut() else {
            return;
        };
        if e.menu.is_some() {
            if key == "escape" {
                e.menu = None;
                cx.notify();
            }
            return;
        }
        match key {
            "escape" => {
                self.import_page.export = None;
                self.import_page.message.clear();
            }
            "f6" => e.mode = 0,
            "f7" => e.mode = 1,
            "f8" => e.mode = 2,
            "f9" | "f10" if e.mode == 2 => e.boundary = usize::from(key == "f10"),
            "t" | "up" | "down" | "backspace" if e.mode == 2 => {
                let i = e.boundary;
                let date = match key {
                    "backspace" => None,
                    "t" => crate::calendar::local_day(),
                    _ => e.dates[i]
                        .or_else(crate::calendar::local_day)
                        .map(|date| crate::calendar::adjacent(date, key == "down")),
                };
                if date.is_none() && key != "backspace" {
                    self.import_page.message = "无法读取本地日期，请手动选择".into();
                } else {
                    e.select_date(i, date);
                }
            }
            "s" => {
                if let Ok(f) = e.filter(&self.applied) {
                    self.choose_export(f, cx);
                }
                return;
            }
            _ => return,
        }
        cx.notify();
    }
    fn choose_export(&mut self, f: Filter, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        self.busy = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let selected = paths.await;
            let _ = view.update(cx, |s, cx| {
                s.busy = false;
                match selected {
                    Ok(Ok(Some(mut p))) if p.len() == 1 => s.write_export(p.remove(0), f, cx),
                    Ok(Ok(_)) => {}
                    _ => s.import_page.message = "无法打开目录选择器".into(),
                };
                cx.notify()
            });
        })
        .detach();
    }
    pub(super) fn write_export(&mut self, dir: PathBuf, f: Filter, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(w) = self.worker.clone() else { return };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = dir.join(format!("expenses-{stamp}.csv"));
        let dest = path.clone();
        self.busy = true;
        self.import_page.message = "正在导出 CSV…".into();
        let task = cx.background_executor().spawn(async move {
            w.export_csv(dest, f)?
                .recv()
                .map_err(|_| "回执丢失，请先检查目标目录")?
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                s.busy = false;
                s.import_page.message = match result {
                    Ok(count) => {
                        s.import_page.export = None;
                        format!("已导出 {count} 笔 · {}", path.display())
                    }
                    Err(e) => e,
                };
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn export_panel(&self, panel: Div, e: &Export, cx: &mut Context<Self>) -> Div {
        let mut modes = div().flex().gap_3();
        for (i, (id, label)) in [
            ("export-filter", "账单已应用筛选 F6"),
            ("export-all", "全部流水 F7"),
            ("export-dates", "指定日期 F8"),
        ]
        .into_iter()
        .enumerate()
        {
            modes = modes.child(
                self.statement_button(id, label)
                    .when(e.mode == i, |b| b.border_1())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(e) = &mut s.import_page.export {
                            e.mode = i;
                            e.menu = None;
                        }
                        cx.notify()
                    }))
                    .apply(|el| crate::motion::feedback(el, theme::SELECTED)),
            )
        }
        let mut panel = panel.child(modes);
        if e.mode == 2 {
            let mut dates = div().flex().gap_3();
            for i in 0..2 {
                let picker = crate::calendar::picker(
                    if i == 0 { "export-from" } else { "export-to" },
                    e.dates[i],
                    e.months[i],
                    e.menu == Some(i),
                    true,
                    cx.listener(move |s, m: &(i32, u32), _, cx| {
                        if let Some(e) = &mut s.import_page.export {
                            e.months[i] = Some(*m)
                        }
                        cx.notify()
                    }),
                    cx.listener(move |s, d: &Option<(i32, u32, u32)>, _, cx| {
                        if let Some(e) = &mut s.import_page.export {
                            e.select_date(i, *d);
                        }
                        cx.notify()
                    }),
                )
                .on_open_change(cx.listener(move |s, b: &bool, _, cx| {
                    if let Some(e) = &mut s.import_page.export {
                        if *b {
                            e.menu = Some(i)
                        } else if e.menu == Some(i) {
                            e.menu = None
                        }
                    }
                    cx.notify()
                }));
                use crate::KeyTip;
                dates = dates.child(if i == 0 { "从" } else { "至" }).child(
                    div()
                        .w(px(170.))
                        .child(picker)
                        .tip(self.hints(), if i == 0 { "F9" } else { "F10" }),
                );
            }
            use crate::KeyTip;
            panel = panel.child(dates).child(
                div()
                    .child(if e.boundary == 0 {
                        "调整开始日期"
                    } else {
                        "调整结束日期"
                    })
                    .tip(
                        self.hints(),
                        "Ctrl+T 今天 · Ctrl+↑↓ 前后一天 · Ctrl+Backspace 清空",
                    ),
            )
        }
        let filter = e.filter(&self.applied);
        let summary = match &filter {
            Err(err) => err.to_string(),
            Ok(f) => scope_summary(f),
        };
        panel.child(summary).child("导出所有匹配页，不含已删除流水。CSV 未加密，请妥善保存。回导时选择原文件，核对后合并，不替换整本。")
 .child(div().flex().gap_3().child(self.statement_button("export-back","返回导入 Esc").on_click(cx.listener(|s,_,_,cx|{s.import_page.export=None;s.import_page.message.clear();cx.notify()})).apply(|el|crate::motion::feedback(el,theme::SELECTED))).when_some(filter.ok(),|row,f|row.child(self.statement_button("export-save","选择目录并导出 Ctrl+S").on_click(cx.listener(move|s,_,_,cx|s.choose_export(f.clone(),cx))).apply(|el|crate::motion::feedback(el,theme::SELECTED)))))
    }
}
#[core::prelude::v1::test]
fn export_scope_is_explicit() {
    let applied = Filter {
        page: 3,
        keyword: "饭".into(),
        ..Default::default()
    };
    let mut e = Export::default();
    let f = e.filter(&applied).unwrap();
    assert_eq!((f.page, f.keyword.as_str()), (0, "饭"));
    e.mode = 1;
    assert!(e.filter(&applied).unwrap().keyword.is_empty());
    e.mode = 2;
    assert!(e.filter(&applied).is_err());
    e.dates = [Some((2026, 12, 14)), Some((2026, 12, 13))];
    assert!(e.filter(&applied).is_err());
    e.dates[1] = e.dates[0];
    let f = e.filter(&applied).unwrap();
    assert_eq!(f.start, f.end);
    assert_eq!(f.start.as_deref(), Some("2026-12-14"));
}
