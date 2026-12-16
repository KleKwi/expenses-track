use super::*;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Default)]
pub(super) struct Selection {
    pub(super) trash: trash::Trash,
    pub(super) revision: i64,
    filter: Filter,
    targets: BTreeMap<String, Option<bool>>,
    picked: BTreeSet<String>,
    anchor: Option<usize>,
    amounts: Vec<(String, i64)>,
    mode: Mode,
}
#[derive(Default, PartialEq)]
enum Mode {
    #[default]
    Idle,
    Delete,
    Category,
}
impl Selection {
    pub(super) fn refresh(&mut self, mut filter: Filter, m: &mut expenses_track::storage::Matches) {
        filter.page = 0;
        if self.revision != m.revision || self.filter != filter || self.targets != m.targets {
            self.clear()
        }
        self.trash.refresh(std::mem::take(&mut m.deleted));
        self.amounts = std::mem::take(&mut m.ordered_amounts);
        self.filter = filter;
        self.revision = m.revision;
        self.targets = std::mem::take(&mut m.targets);
        self.mode = Mode::Idle;
    }
    pub(super) fn clear(&mut self) {
        self.anchor = None;
        self.picked.clear();
        self.mode = Mode::Idle;
    }
    fn pick(&mut self, id: &str, shift: bool) {
        let Some(pos) = self.amounts.iter().position(|(key, _)| key == id) else {
            return;
        };
        self.mode = Mode::Idle;
        if shift && let Some(start) = self.anchor {
            self.picked.extend(
                self.amounts[start.min(pos)..=start.max(pos)]
                    .iter()
                    .map(|(key, _)| key.clone()),
            );
            return;
        }
        self.anchor = Some(pos);
        if !self.picked.remove(id) {
            self.picked.insert(id.to_owned());
        }
    }
    fn all(&mut self) {
        self.anchor = None;
        self.picked = self.targets.keys().cloned().collect();
    }
    pub(super) fn summary(&self) -> String {
        let total: i128 = self
            .amounts
            .iter()
            .filter(|(id, _)| self.picked.contains(id))
            .map(|(_, v)| i128::from(*v))
            .sum();
        format!(
            "已选 {} 笔 · 金额合计 {}（不抵扣）",
            self.picked.len(),
            yuan(total)
        )
    }
    fn direction(&self) -> Option<bool> {
        let first = self.targets.get(self.picked.first()?).copied().flatten()?;
        self.picked
            .iter()
            .all(|id| self.targets.get(id) == Some(&Some(first)))
            .then_some(first)
    }
}
#[cfg(test)]
mod tests {
    use super::Selection;
    #[test]
    fn shift_uses_ledger_order_across_pages() {
        let mut s = Selection::default();
        s.amounts = (0..35).map(|n| (n.to_string(), 100)).collect();
        s.pick("32", false);
        s.pick("2", true);
        assert_eq!(s.picked.len(), 31);
        assert!(!s.picked.contains("1"));
        s.clear();
        s.pick("4", true);
        assert_eq!(s.picked.len(), 1);
    }
}
impl Desktop {
    pub(super) fn select_all_bills(&mut self, cx: &mut Context<Self>) {
        if self.bulk_ready() && self.bulk.mode == Mode::Idle {
            self.bulk.all();
            cx.notify();
        }
    }
    pub(super) fn has_bill_selection(&self) -> bool {
        !self.bulk.picked.is_empty()
    }
    pub(super) fn bulk_ready(&self) -> bool {
        !self.busy
            && !self.uncertain
            && self.worker.is_some()
            && self.page == Page::Ledger
            && self.draft.is_none()
            && self.keys.assistant_return.is_none()
            && self.ledger_scroll.0 == self.applied
    }
    pub(super) fn check_row(
        &self,
        index: usize,
        row: &Row,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = row.id.clone();
        let checked = self.bulk.picked.contains(&id);
        div()
            .id(("pick", index))
            .debug_selector(move || format!("pick-{index}"))
            .role(Role::Button)
            .aria_label(format!(
                "{}第{}笔",
                if checked { "取消选择" } else { "选择" },
                index + 1
            ))
            .w(px(20.))
            .flex_shrink_0()
            .text_color(rgb(if checked { theme::BRAND } else { theme::MUTED }))
            .child(if checked { "☑" } else { "☐" })
            .on_click(cx.listener(move |s, event: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                if s.bulk_ready() && s.bulk.targets.contains_key(&id) {
                    s.bulk.pick(&id, event.modifiers().shift);
                    cx.notify()
                }
            }))
            .apply(motion::quiet)
    }
    fn bulk_write(&mut self, category_id: Option<String>, cx: &mut Context<Self>) {
        if !self.bulk_ready()
            || self.bulk.picked.is_empty()
            || (category_id.is_none() && self.bulk.mode != Mode::Delete)
            || (category_id.is_some() && self.bulk.mode != Mode::Category)
        {
            return;
        }
        self.bulk.mode = Mode::Idle;
        self.request(
            Some(Change::Bulk {
                revision: self.bulk.revision,
                ids: self.bulk.picked.iter().cloned().collect(),
                category_id,
            }),
            cx,
        );
    }
    pub(super) fn bulk_bar(&self, cx: &mut Context<Self>) -> Div {
        let trash = self.trash_entry(cx).into_any_element();
        let count = self.bulk.picked.len();
        let direction = self.bulk.direction();
        let total = self.bulk.targets.len();
        let action =
            |id: &'static str, label: String, cb: fn(&mut Desktop, &mut Context<Desktop>)| {
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .cursor_pointer()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .text_color(rgb(if id == "bulk-confirm" {
                        0xff8989
                    } else {
                        theme::BRAND
                    }))
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.bulk_ready() {
                            cb(s, cx);
                            cx.notify()
                        }
                    }))
                    .apply(motion::quiet)
            };
        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .text_sm()
            .mb_2();
        let cancel = action("bulk-cancel", "取消".into(), |s, _| {
            s.bulk.mode = Mode::Idle
        });
        match self.bulk.mode {
            Mode::Delete => bar
                .child(format!("确定删除所选 {count} 笔账单？"))
                .child(cancel)
                .child(action("bulk-confirm", "确认删除".into(), |s, cx| {
                    s.bulk_write(None, cx)
                })),
            Mode::Category => bar.child(cancel).child(format!("将 {count} 笔改为")).child(
                div()
                    .id("bulk-categories")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .children(
                        self.catalog
                            .items
                            .iter()
                            .filter(|c| c.active && Some(c.income) == direction)
                            .enumerate()
                            .map(|(i, c)| {
                                let id = c.id.clone();
                                let name = c.name.clone();
                                div()
                                    .id(("bulk-cat", i))
                                    .debug_selector(move || format!("bulk-cat-{name}"))
                                    .role(Role::Button)
                                    .aria_label(c.name.clone())
                                    .cursor_pointer()
                                    .px_2()
                                    .py_1()
                                    .text_color(rgb(theme::BRAND))
                                    .child(c.name.clone())
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.bulk_write(Some(id.clone()), cx)
                                    }))
                                    .apply(motion::quiet)
                            }),
                    ),
            ),
            Mode::Idle => bar
                .child(trash)
                .child(action(
                    "bulk-all",
                    format!("全选筛选结果（{total}）"),
                    |s, _| s.bulk.all(),
                ))
                .when(count > 0, |p| {
                    p.child(self.bulk.summary())
                        .child(action("bulk-clear", "取消选择".into(), |s, _| {
                            s.bulk.clear()
                        }))
                        .child(action("bulk-delete", "批量删除".into(), |s, _| {
                            s.bulk.mode = Mode::Delete
                        }))
                        .when(direction.is_some(), |p| {
                            p.child(action("bulk-category", "修改分类".into(), |s, _| {
                                s.bulk.mode = Mode::Category
                            }))
                        })
                        .when(direction.is_none(), |p| {
                            p.child("改分类请分开选择收支，排除转账")
                        })
                }),
        }
    }
}
