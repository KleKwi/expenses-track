use super::*;

use expenses_track::storage::{Catalog, Category, CategoryChange};
const SIZE: usize = 5;
pub(crate) struct Editor {
    income: bool,
    page: usize,
    cursor: usize,
    form: Option<Form>,
}
enum Form {
    Name(Option<Category>, Entity<TextInput>),
    Toggle(Category),
}
impl Editor {
    pub(super) fn route(&self) -> &'static str {
        match &self.form {
            None => "categories",
            Some(Form::Name(..)) => "category-name",
            Some(Form::Toggle(_)) => "category-toggle",
        }
    }
    fn items<'a>(&self, c: &'a Catalog) -> impl Iterator<Item = &'a Category> {
        let income = self.income;
        c.items.iter().filter(move |x| x.income == income)
    }
}
impl Desktop {
    pub(super) fn load_categories(&mut self, cx: &mut Context<Self>) {
        self.settings.stage = Stage::Categories(Editor {
            income: false,
            page: 0,
            cursor: 0,
            form: None,
        });
        self.category_job(None, cx)
    }
    fn category_job(&mut self, change: Option<CategoryChange>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(w) = &self.worker else {
            self.settings.message = "账本不可用".into();
            return;
        };
        let saving = change.is_some();
        let rx = match change {
            Some(c) => w.change_category(self.catalog.revision, c),
            None => w.catalog(),
        };
        let rx = match rx {
            Ok(rx) => rx,
            Err(e) => {
                self.settings.message = e;
                return;
            }
        };
        self.busy = true;
        self.settings.message = "正在处理分类…".into();
        let task = cx.background_executor().spawn(async move {
            rx.recv()
                .unwrap_or_else(|_| Err("未收到回执，请重新进入分类管理核对".into()))
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Err(e) => s.settings.message = e,
                    Ok(c) => {
                        s.catalog = c;
                        if let Stage::Categories(editor) = &mut s.settings.stage {
                            if let Some(Form::Name(None, _)) = editor.form {
                                editor.page =
                                    editor.items(&s.catalog).count().saturating_sub(1) / SIZE;
                            }
                            editor.form = None;
                        }
                        if saving {
                            s.overview = None;
                            s.rows.clear();
                            s.filters = crate::Filters::new(cx);
                            s.applied = Default::default();
                            s.pages = 1;
                            s.assistant.cancel();
                            s.settings.message =
                                "分类已保存 · 账单筛选已重置，导入前请重新预览".into()
                        } else {
                            s.settings.message = "分类管理 · 停用不会删除历史流水".into()
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
    fn category_row(&mut self, i: usize, rename: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || i >= SIZE {
            return;
        }
        let Stage::Categories(e) = &mut self.settings.stage else {
            return;
        };
        if e.form.is_some() {
            return;
        }
        let Some(t) = e.items(&self.catalog).nth(e.page * SIZE + i).cloned() else {
            return;
        };
        if t.name == "未分类" {
            return;
        }
        e.cursor = i;
        e.form = Some(if rename {
            let field = cx.new(input::ime_input);
            field.update(cx, |f, cx| f.set_text(t.name.clone(), w, cx));
            w.focus(&field.focus_handle(cx), cx);
            Form::Name(Some(t), field)
        } else {
            Form::Toggle(t)
        });
        cx.notify();
    }
    pub(crate) fn category_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Stage::Categories(e) = &mut self.settings.stage {
            if matches!(key, "up" | "down" | "f2" | "f4") && e.form.is_none() && !self.busy {
                let i = e.cursor;
                match key {
                    "up" => e.cursor = i.saturating_sub(1),
                    "down" => {
                        let count = e
                            .items(&self.catalog)
                            .skip(e.page * SIZE)
                            .take(SIZE)
                            .count();
                        if i + 1 < count {
                            e.cursor += 1;
                        }
                    }
                    _ => self.category_row(i, key == "f2", w, cx),
                }
                cx.notify();
                return true;
            }
        }
        let id = match (&self.settings.stage, key) {
            (Stage::Edit, "g") => {
                if !self.busy {
                    self.load_categories(cx);
                }
                return true;
            }
            (Stage::Categories(_), "escape") => "cat-back",
            (Stage::Categories(_), "f6") => "cat-switch",
            (Stage::Categories(_), "f7") => "cat-prev",
            (Stage::Categories(_), "f8") => "cat-next",
            (Stage::Categories(_), "f9") => "cat-add",
            (Stage::Categories(_), "s") => "cat-save",
            _ => return false,
        };
        self.category_action(id, w, cx);
        true
    }
    fn category_action(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Stage::Categories(e) = &mut self.settings.stage else {
            return;
        };
        let editing = e.form.is_some();
        if id != "cat-back" && (id == "cat-save") != editing {
            return;
        }
        match id {
            "cat-back" => {
                if e.form.take().is_none() {
                    self.settings.reset()
                } else {
                    self.settings.message = "已取消修改".into()
                }
            }
            "cat-switch" => {
                e.income = !e.income;
                e.cursor = 0;
                e.page = 0
            }
            "cat-prev" if e.page > 0 => {
                e.page -= 1;
                e.cursor = 0;
            }
            "cat-next" if (e.page + 1) * SIZE < e.items(&self.catalog).count() => {
                e.page += 1;
                e.cursor = 0;
            }
            "cat-add" => {
                let field = cx.new(input::ime_input);
                w.focus(&field.focus_handle(cx), cx);
                e.form = Some(Form::Name(None, field));
            }
            "cat-save" => {
                let change = match &e.form {
                    Some(Form::Name(target, field)) => {
                        let name = field.read(cx).text().to_string();
                        match target {
                            Some(t) => CategoryChange::Rename {
                                id: t.id.clone(),
                                name,
                            },
                            None => CategoryChange::Add {
                                income: e.income,
                                name,
                            },
                        }
                    }
                    Some(Form::Toggle(t)) => CategoryChange::SetActive {
                        id: t.id.clone(),
                        active: !t.active,
                    },
                    None => return,
                };
                self.category_job(Some(change), cx)
            }
            _ => {}
        }
        cx.notify();
    }
    pub(super) fn category_panel(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let direction = if e.income { "收入" } else { "支出" };
        use crate::KeyTip;
        let row = || div().flex().flex_wrap().items_center().gap_3();
        let action = |id: &'static str, label: &'static str| {
            button(self.hints(), id, label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.category_action(id, w, cx);
                }))
                .apply(|el| {
                    crate::motion::feedback(
                        el,
                        if matches!(id, "cat-add" | "cat-save") {
                            theme::PRIMARY
                        } else {
                            theme::NAV
                        },
                    )
                })
        };
        if let Some(form) = &e.form {
            let panel = settings_card()
                .max_w(px(520.))
                .w_full()
                .mx_auto()
                .child(heading(format!("{direction}分类")));
            return match form {
                Form::Name(target, field) => panel
                    .child(
                        target
                            .as_ref()
                            .map(|t| format!("修改「{}」· 历史流水将同步显示新名称", t.name))
                            .unwrap_or_else(|| "新增分类名称".into()),
                    )
                    .child(
                        div()
                            .debug_selector(|| "cat-input".into())
                            .id("category-name")
                            .role(gpui::Role::Group)
                            .aria_label("分类名称")
                            .child(field.clone()),
                    ),
                Form::Toggle(t) => panel.child(format!(
                    "{}「{}」？历史流水仍保留关联。",
                    if t.active { "停用" } else { "重新启用" },
                    t.name
                )),
            }
            .child(
                row().child(action("cat-back", "取消 Esc")).child(
                    action("cat-save", "确认保存 Ctrl+S")
                        .bg(rgb(theme::PRIMARY))
                        .text_color(rgb(theme::ON_PRIMARY)),
                ),
            );
        }
        let pages = e.items(&self.catalog).count().div_ceil(SIZE).max(1);
        let mut panel = settings_card()
            .child(
                row()
                    .child(heading(format!("{direction}分类")).flex_1())
                    .child(
                        action("cat-add", "＋ 新增分类 F9")
                            .bg(rgb(theme::PRIMARY))
                            .text_color(rgb(theme::ON_PRIMARY)),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::MUTED))
                    .child("未分类不可修改 · 停用后历史账单仍保留")
                    .tip(self.hints(), "↑↓ 选本页分类"),
            );
        for (i, t) in e
            .items(&self.catalog)
            .skip(e.page * SIZE)
            .take(SIZE)
            .enumerate()
        {
            let selected = e.cursor == i;
            let mut line = div()
                .flex()
                .items_center()
                .gap_3()
                .min_h(px(58.))
                .px_3()
                .border_t_1()
                .border_color(rgb(theme::LINE))
                .when(selected, |d| d.bg(rgb(theme::SELECTED)).rounded_md())
                .child(
                    div()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded_full()
                        .bg(rgb(if t.active {
                            crate::charts::color(e.page * SIZE + i)
                        } else {
                            theme::MUTED
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(t.name.clone())
                        .when(selected, |d| d.underline()),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(if t.active { 0x4dd0b8 } else { theme::MUTED }))
                        .child(if t.active { "使用中" } else { "已停用" }),
                );
            if t.name != "未分类" {
                for rename in [true, false] {
                    let id = if rename {
                        ["rename0", "rename1", "rename2", "rename3", "rename4"][i]
                    } else {
                        ["toggle0", "toggle1", "toggle2", "toggle3", "toggle4"][i]
                    };
                    line = line.child(
                        button(
                            false,
                            id,
                            if rename {
                                "改名"
                            } else if t.active {
                                "停用"
                            } else {
                                "启用"
                            },
                        )
                        .tip(
                            self.hints() && e.cursor == i,
                            if rename { "F2" } else { "F4" },
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.category_row(i, rename, w, cx);
                        }))
                        .apply(|el| crate::motion::feedback(el, theme::NAV)),
                    )
                }
            }
            panel = panel.child(line)
        }
        let panel = panel.child(
            row()
                .child(action("cat-back", "返回设置 Esc"))
                .child(div().flex_1())
                .border_t_1()
                .border_color(rgb(theme::LINE))
                .pt_3()
                .when(e.page > 0, |r| r.child(action("cat-prev", "上一页 F7")))
                .child(format!("{} / {pages}", e.page + 1))
                .when(e.page + 1 < pages, |r| {
                    r.child(action("cat-next", "下一页 F8"))
                }),
        );
        let other = if e.income { "支出" } else { "收入" };
        let names = self
            .catalog
            .items
            .iter()
            .filter(|t| t.income != e.income && t.active)
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join("、");
        div()
            .flex()
            .flex_col()
            .gap_3()
            .min_w_0()
            .child(panel)
            .child(
                settings_card()
                    .debug_selector(|| "cat-other".into())
                    .child(heading(format!("{other}分类")))
                    .child(
                        row()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().child(names))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(theme::MUTED))
                                            .child("收入与支出独立管理"),
                                    ),
                            )
                            .child(action(
                                "cat-switch",
                                if e.income {
                                    "管理支出 F6"
                                } else {
                                    "管理收入 F6"
                                },
                            )),
                    ),
            )
    }
}
