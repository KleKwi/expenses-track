use super::*;
use expenses_track::storage::DeletedBill;
use std::collections::BTreeSet;
const SIZE: usize = 30;
#[derive(Default)]
pub(super) struct Trash {
    pub open: bool,
    pub rows: Vec<DeletedBill>,
    selected: BTreeSet<String>,
    page: usize,
    pending: Option<Vec<String>>,
}
impl Trash {
    pub fn refresh(&mut self, rows: Vec<DeletedBill>) {
        self.pending = None;
        self.rows = rows;
        self.selected.clear();
        self.page = self.page.min(self.rows.len().saturating_sub(1) / SIZE);
    }
    pub fn close(&mut self) {
        if self.pending.take().is_some() {
            return;
        }
        self.open = false;
        self.page = 0;
        self.selected.clear();
    }
}
impl Desktop {
    fn trash_button(
        &self,
        id: &'static str,
        label: String,
        action: fn(&mut Desktop, &mut Context<Desktop>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(label.clone())
            .cursor_pointer()
            .px_2()
            .py_1()
            .rounded_md()
            .text_sm()
            .text_color(rgb(
                if matches!(id, "trash-purge" | "trash-empty" | "trash-confirm") {
                    theme::ERROR
                } else {
                    theme::BRAND
                },
            ))
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.bulk_ready() {
                    action(s, cx);
                    cx.notify()
                }
            }))
            .apply(motion::quiet)
    }
    pub(super) fn trash_entry(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.trash_button(
            "trash-open",
            format!("回收站（{}）", self.bulk.trash.rows.len()),
            |s, _| {
                s.bulk.clear();
                s.bulk.trash.open = true;
            },
            cx,
        )
    }
    pub(super) fn trash_panel(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.bulk.trash;
        let n = t.selected.len();
        let total = t.rows.len();
        if let Some(ids) = &t.pending {
            return div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(gpui::rgba(0x000000aa))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .rounded_xl()
                        .p_6()
                        .bg(rgb(theme::SURFACE))
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(format!(
                            "{} {} 笔账单？",
                            if ids.len() == total {
                                "清空回收站，共"
                            } else {
                                "彻底删除所选"
                            },
                            ids.len()
                        ))
                        .child(
                            div()
                                .text_sm()
                                .child("无法从回收站恢复。导入历史、去重编号和已有备份会保留。"),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_4()
                                .child(self.trash_button(
                                    "trash-cancel",
                                    "取消".into(),
                                    |s, _| s.bulk.trash.pending = None,
                                    cx,
                                ))
                                .child(self.trash_button(
                                    "trash-confirm",
                                    "确认彻底删除".into(),
                                    |s, cx| {
                                        if let Some(ids) = s.bulk.trash.pending.take() {
                                            s.request(
                                                Some(Change::Purge {
                                                    revision: s.bulk.revision,
                                                    ids,
                                                }),
                                                cx,
                                            )
                                        }
                                    },
                                    cx,
                                )),
                        ),
                );
        }
        let bar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(format!("回收站 · 全部 {total} 笔"))
            .when(total > 0, |p| {
                p.child(self.trash_button(
                    "trash-all",
                    if n == total { "取消全选" } else { "全选" }.into(),
                    |s, _| {
                        let t = &mut s.bulk.trash;
                        if t.selected.len() == t.rows.len() {
                            t.selected.clear()
                        } else {
                            t.selected = t.rows.iter().map(|r| r.id.clone()).collect()
                        }
                    },
                    cx,
                ))
            })
            .when(n > 0, |p| {
                p.child(self.trash_button(
                    "trash-restore",
                    format!("恢复 {n} 笔"),
                    |s, cx| {
                        let ids = s.bulk.trash.selected.iter().cloned().collect();
                        s.request(
                            Some(Change::RestoreDeleted {
                                revision: s.bulk.revision,
                                ids,
                            }),
                            cx,
                        )
                    },
                    cx,
                ))
            })
            .when(n > 0, |p| {
                p.child(self.trash_button(
                    "trash-purge",
                    format!("彻底删除 {n} 笔"),
                    |s, _| {
                        s.bulk.trash.pending = Some(s.bulk.trash.selected.iter().cloned().collect())
                    },
                    cx,
                ))
            })
            .when(total > 0, |p| {
                p.child(self.trash_button(
                    "trash-empty",
                    "清空回收站".into(),
                    |s, _| {
                        s.bulk.trash.pending =
                            Some(s.bulk.trash.rows.iter().map(|r| r.id.clone()).collect())
                    },
                    cx,
                ))
            })
            .when(t.page > 0, |p| {
                p.child(self.trash_button(
                    "trash-prev",
                    "上一页".into(),
                    |s, _| s.bulk.trash.page -= 1,
                    cx,
                ))
            })
            .when((t.page + 1) * SIZE < total, |p| {
                p.child(self.trash_button(
                    "trash-next",
                    "下一页".into(),
                    |s, _| s.bulk.trash.page += 1,
                    cx,
                ))
            })
            .child(self.trash_button(
                "trash-close",
                "返回账单".into(),
                |s, _| s.bulk.trash.close(),
                cx,
            ));
        let list = div()
            .id(("trash-list", t.page))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when(total == 0, |p| p.child("回收站为空"))
            .children(
                t.rows
                    .iter()
                    .skip(t.page * SIZE)
                    .take(SIZE)
                    .enumerate()
                    .map(|(i, row)| {
                        let id = row.id.clone();
                        let on = t.selected.contains(&id);
                        let kind = match row.kind.as_str() {
                            "income" => "收入",
                            "refund" => "退款",
                            "transfer" => "转账",
                            _ => "支出",
                        };
                        let title = format!(
                            "{}  {}  {kind}  {}  {}  {}",
                            if on { "☑" } else { "☐" },
                            row.day,
                            row.category,
                            yuan(row.fen.into()),
                            row.description
                        );
                        div()
                            .id(("trash-row", i))
                            .debug_selector(move || format!("trash-row-{i}"))
                            .role(Role::Button)
                            .aria_label(format!("{title} 删除于 {}", row.deleted))
                            .cursor_pointer()
                            .p_3()
                            .border_b_1()
                            .border_color(rgb(theme::LINE))
                            .text_sm()
                            .text_color(rgb(if on { theme::BRAND } else { theme::INK }))
                            .child(div().truncate().child(title))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("删除于 {}", row.deleted)),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.bulk_ready() {
                                    let set = &mut s.bulk.trash.selected;
                                    if !set.remove(&id) {
                                        set.insert(id.clone());
                                    }
                                    cx.notify()
                                }
                            }))
                            .apply(motion::quiet)
                    }),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000088))
            .p_10()
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_xl()
                    .bg(rgb(theme::SURFACE))
                    .p_5()
                    .child(bar)
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::MUTED))
                            .child(format!("账单页反馈（当前筛选） · {}", self.status)),
                    )
                    .child(list),
            )
    }
}
