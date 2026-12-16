use crate::ApplyMotion as _;
use crate::{Desktop, input, theme};
use expenses_track::{
    ai::Protocol,
    authorization::{PendingService, Session, Target, TestedService, WindowsVault},
};
use gpui::{prelude::*, *};
use gpui_widgets::TextInput;
use std::sync::Arc;
#[path = "category_panel.rs"]
mod category_panel;
#[path = "data_panel.rs"]
mod data_panel;
enum Stage {
    Categories(category_panel::Editor),
    Data,
    Replace(
        std::path::PathBuf,
        expenses_track::storage::Snapshot,
        i64,
        std::path::PathBuf,
    ),
    Edit,
    Review(Target),
    Restore(Target),
    Testing(Arc<()>),
    Passed(TestedService),
    Remove,
}
pub(super) struct Settings {
    protocol: Protocol,
    base: Entity<TextInput>,
    model: Entity<TextInput>,
    backups: Vec<(std::path::PathBuf, expenses_track::storage::Snapshot)>,
    stage: Stage,
    models: bool,
    pub message: String,
}
#[cfg(all(test, debug_assertions))]
impl Settings {
    pub(super) fn simulate_testing(&mut self) -> std::sync::Weak<()> {
        let token = Arc::new(());
        let guard = Arc::downgrade(&token);
        self.stage = Stage::Testing(token);
        guard
    }

    pub(super) fn simulate_restore(&mut self) {
        self.stage =
            Stage::Restore(Target::new(Protocol::Claude, "https://qa.invalid", "qa").unwrap());
    }
}

impl Settings {
    pub(super) fn route(&self) -> &'static str {
        match &self.stage {
            Stage::Categories(editor) => editor.route(),
            Stage::Data => "backup",
            Stage::Replace(..) => "replace-backup",
            Stage::Edit if !self.models => "preferences",
            Stage::Edit => "models",
            Stage::Review(_) => "review-model",
            Stage::Restore(_) => "restore-model",
            Stage::Testing(_) => "test-model",
            Stage::Passed(_) => "tested-model",
            Stage::Remove => "remove-model",
        }
    }
    pub fn new(cx: &mut Context<Desktop>) -> Self {
        Self {
            protocol: Protocol::OpenAi,
            base: cx.new(input::ime_input),
            model: cx.new(input::ime_input),
            stage: Stage::Edit,
            backups: Vec::new(),
            models: false,
            message: "个人账本 · 人民币（CNY） · AI 默认关闭".into(),
        }
    }
    pub fn reset(&mut self) {
        if matches!(
            self.stage,
            Stage::Categories(_) | Stage::Data | Stage::Replace(..)
        ) {
            self.stage = Stage::Edit;
            self.message = "个人账本 · 人民币（CNY）".into();
            return;
        }
        if !matches!(self.stage, Stage::Edit) {
            self.message = match self.stage {
                Stage::Review(_) => "已取消核对，未发送测试请求",
                Stage::Testing(_) | Stage::Passed(_) => "配置操作已取消，已发送的请求无法撤回",
                _ => "配置操作已取消",
            }
            .into();
            self.stage = Stage::Edit;
        }
    }
    fn test(&mut self, t: Target, cx: &mut Context<Desktop>) -> Result<(), &'static str> {
        let key = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .ok_or("请先复制密钥")?;
        let pending = PendingService::new(t, key)?;
        let id = Arc::new(());
        let token = Arc::downgrade(&id);
        self.stage = Stage::Testing(id);
        self.message = "测试中，请自行清理剪贴板中的密钥".into();
        let task = cx.background_executor().spawn(async move {
            token.upgrade().ok_or("已取消")?;
            pending.test_connection()
        });
        let Stage::Testing(id) = &self.stage else {
            unreachable!()
        };
        let guard = Arc::downgrade(id);
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                if guard.upgrade().is_none() {
                    return;
                }
                let a = &mut s.settings;
                match result {
                    Ok(v) => {
                        a.stage = Stage::Passed(v);
                        a.message = "连接测试通过，尚未启用新配置；不代表记账验证通过".into()
                    }
                    Err(e) => {
                        a.stage = Stage::Edit;
                        a.message = e.into()
                    }
                }
                cx.notify()
            });
        })
        .detach();
        Ok(())
    }
}
use crate::KeyTip;
fn button(show: bool, id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .cursor_pointer()
        .rounded(px(7.))
        .px_3()
        .py_2()
        .border_1()
        .border_color(rgb(theme::LINE))
        .bg(rgb(theme::NAV))
        .text_color(rgb(theme::INK))
        .caption(show, label)
}
fn settings_card() -> Div {
    div()
        .min_w_0()
        .px(px(26.))
        .py(px(21.))
        .bg(rgb(theme::SURFACE))
        .border_1()
        .border_color(rgb(theme::LINE))
        .rounded(px(theme::RADIUS))
        .flex()
        .flex_col()
        .gap_3()
}

fn heading(label: impl Into<SharedString>) -> Div {
    let label: SharedString = label.into();
    div()
        .text_size(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

impl Desktop {
    pub(super) fn settings_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(self.settings.stage, Stage::Edit) && matches!(key, "f6" | "f7" | "f8" | "f9") {
            self.settings.models = true;
            cx.notify();
        }
        let id = match (&self.settings.stage, key) {
            (Stage::Edit, "b") => "data-panel",
            (Stage::Edit, "f6") => "config-switch",
            (Stage::Edit, "f7" | "f8") => {
                let field = if key == "f7" {
                    &self.settings.base
                } else {
                    &self.settings.model
                };
                w.focus(&field.focus_handle(cx), cx);
                return true;
            }
            (Stage::Edit, "f9") => "config-review",
            (
                Stage::Review(_)
                | Stage::Testing(_)
                | Stage::Passed(_)
                | Stage::Restore(_)
                | Stage::Remove,
                "escape",
            ) => "config-back",
            (Stage::Data, "s") => "data-save",
            (Stage::Data, "o") => "data-open",
            (Stage::Data, "escape") => "config-back",
            (Stage::Replace(..), "escape") => "data-cancel",
            _ => return false,
        };
        if let Err(err) = self.configure(id, cx) {
            self.settings.message = err.into();
        }
        cx.notify();
        true
    }
    fn configure(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), &'static str> {
        if self.busy {
            return Ok(());
        }
        if matches!(
            id,
            "prefs-home" | "prefs-models" | "categories" | "data-panel"
        ) && matches!(self.settings.route(), "categories" | "backup")
        {
            if (id == "categories" && self.settings.route() == "categories")
                || (id == "data-panel" && self.settings.route() == "backup")
            {
                return Ok(());
            }
            self.settings.reset();
        }
        if matches!(self.settings.stage, Stage::Edit) {
            match id {
                "prefs-home" | "prefs-models" | "prefs-service" => {
                    self.settings.models = id != "prefs-home";
                    return Ok(());
                }
                "prefs-export" => {
                    if self.uncertain || self.import_page.route() != "import" {
                        return Err("请先完成导入中心的当前操作");
                    }
                    self.navigate(super::Page::Import, cx);
                    self.open_export(cx);
                    return Ok(());
                }
                "prefs-categories" => return self.configure("categories", cx),
                "prefs-data" => return self.configure("data-panel", cx),
                _ => {}
            }
        }
        if id == "categories" && matches!(self.settings.stage, Stage::Edit) {
            self.load_categories(cx);
            return Ok(());
        }
        if id.starts_with("data-") {
            return self.data_action(id, cx);
        }
        let a = &mut self.settings;
        match (id, &a.stage) {
            ("config-back", _) => a.reset(),
            ("config-load", Stage::Edit) => {
                let target = WindowsVault.saved_target()?;
                a.stage = Stage::Restore(target);
                a.message = "请核对已保存的服务。恢复不会发送测试请求。".into();
            }
            ("config-restore", Stage::Restore(t)) => {
                let mut session = Session::default();
                WindowsVault.restore(&mut session, t.clone())?;
                self.assistant.cancel();
                self.assistant.active = Some((t.clone(), Arc::new(session)));
                self.assistant.message = "已恢复授权，请在发送前核对接收方".into();
                a.stage = Stage::Edit;
                a.message = "已恢复系统凭据，本次会话 AI 已启用".into();
            }
            ("config-switch", Stage::Edit) => {
                a.protocol = if a.protocol == Protocol::Claude {
                    Protocol::OpenAi
                } else {
                    Protocol::Claude
                }
            }
            ("config-review", Stage::Edit) => {
                let t = Target::new(
                    a.protocol,
                    &a.base.read(cx).text(),
                    &a.model.read(cx).text(),
                )?;
                a.stage = Stage::Review(t);
                a.message = "请确认接收方，测试可能产生费用".into()
            }
            ("config-test", Stage::Review(t)) => a.test(t.clone(), cx)?,
            ("config-save" | "config-session", Stage::Passed(v)) => {
                let mut vault = WindowsVault;
                let active = v.activate(
                    v.target(),
                    if id == "config-save" {
                        Some(&mut vault)
                    } else {
                        None
                    },
                )?;
                self.assistant.cancel();
                self.assistant.active = Some(active);
                self.assistant.message = "AI 已启用，每次发送前请确认接收方".into();
                a.stage = Stage::Edit;
                a.message = if id == "config-save" {
                    "已启用并保存系统凭据"
                } else {
                    "仅本次会话启用，未更改系统凭据"
                }
                .into()
            }
            ("config-remove", Stage::Edit) => {
                a.stage = Stage::Remove;
                a.message = "删除本应用保存的 Windows 凭据并关闭 AI？此操作不可撤销。".into()
            }
            ("config-off", Stage::Edit) | ("config-confirm", Stage::Remove) => {
                self.assistant.cancel();
                self.assistant.active = None;
                self.assistant.message = "AI 已关闭".into();
                a.stage = Stage::Edit;
                if id == "config-confirm" {
                    Session::default().forget(&mut WindowsVault)?;
                    a.message = "已关闭 AI 并清除系统凭据".into()
                } else {
                    a.message = "AI 已关闭，系统凭据未删除".into()
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn settings_panel(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let a = &self.settings;
        let action = |id: &'static str, label: &'static str| {
            let selected = matches!(
                (id, a.route()),
                ("prefs-home", "preferences")
                    | ("categories", "categories")
                    | ("prefs-models", "models")
                    | ("data-panel", "backup")
            );
            button(self.hints(), id, label)
                .when(
                    matches!(
                        id,
                        "prefs-home" | "categories" | "prefs-models" | "data-panel"
                    ),
                    |d| d.flex().items_center().justify_between().gap_3().child("›"),
                )
                .when(selected, |d| {
                    d.border_color(rgb(theme::BRAND))
                        .text_color(rgb(theme::BRAND))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .aria_label(format!("当前偏好：{label}"))
                })
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Err(e) = s.configure(id, cx) {
                        s.settings.message = e.into()
                    }
                    cx.notify()
                }))
                .apply(|el| {
                    crate::motion::feedback(
                        el,
                        if selected {
                            theme::SELECTED
                        } else if id == "config-review" {
                            theme::PRIMARY
                        } else {
                            theme::NAV
                        },
                    )
                })
        };
        let row = || div().flex().flex_wrap().items_center().gap_3();
        let actions = || row().justify_end().mt_2();
        let back = || action("config-back", "取消 Esc");
        let notice = || {
            div()
                .rounded(px(9.))
                .px_4()
                .py_3()
                .bg(rgb(theme::SELECTED))
                .text_color(rgb(theme::BRAND))
        };
        let panel = settings_card()
            .child(row().justify_between().child(heading("AI 模型服务")).child(
                div().text_sm().text_color(rgb(theme::BRAND)).child(
                    if self.assistant.active.is_some() {
                        "已启用"
                    } else {
                        "已关闭"
                    },
                ),
            ))
            .child(
                notice().child(
                    self.assistant
                        .active
                        .as_ref()
                        .map(|(t, _)| format!("当前服务 · {}", t.destination()))
                        .unwrap_or_else(|| {
                            "核对服务地址和模型后，再授权测试连接。测试不发送账单。".into()
                        }),
                ),
            );
        let rail = || {
            settings_card()
                .when(wide, |d| d.w(px(232.)).flex_shrink_0())
                .child(heading("偏好设置"))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .when(wide, |d| d.flex_col())
                        .when(!wide, |d| d.flex_wrap().items_center())
                        .children(
                            [
                                ("prefs-home", "账本与数据"),
                                ("categories", "分类管理 Ctrl+G"),
                                ("prefs-models", "AI 模型服务"),
                                ("data-panel", "备份与恢复 Ctrl+B"),
                            ]
                            .into_iter()
                            .map(|(id, label)| action(id, label).when(wide, |d| d.w_full())),
                        ),
                )
                .child(
                    row()
                        .border_t_1()
                        .border_color(rgb(theme::LINE))
                        .pt_3()
                        .when(wide, |d| d.mt_6())
                        .child(div().size(px(9.)).rounded_full().bg(rgb(0x4dd0b8)))
                        .child("本机存储")
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::MUTED))
                                .child("账本可离线使用"),
                        ),
                )
        };
        let layout = |content: Div| {
            div()
                .flex()
                .gap(px(18.))
                .when(wide, |d| d.items_start())
                .when(!wide, |d| d.flex_col())
                .child(rail())
                .child(content.when(wide, |d| d.flex_1().min_w_0()))
        };
        let item = |title: &'static str, desc: &'static str| {
            row()
                .min_h(px(70.))
                .border_t_1()
                .border_color(rgb(theme::LINE))
                .child(
                    div()
                        .flex_1()
                        .child(title)
                        .child(div().text_sm().text_color(rgb(theme::MUTED)).child(desc)),
                )
        };
        match &a.stage {
Stage::Categories(editor)=>{let categories=self.category_panel(editor,cx);if editor.route()=="categories" {layout(categories)} else {categories}},
Stage::Data=>{
let mut records=settings_card().child(heading("备份记录")).child(div().text_sm().text_color(rgb(theme::MUTED)).child(if a.backups.is_empty(){"本次运行尚未创建备份。可选择已有备份文件。"}else{"本次运行最近创建的 3 份备份"}));
for (i,(path,info)) in a.backups.iter().enumerate(){records=records.child(row().border_t_1().border_color(rgb(theme::LINE)).pt_2().child(div().flex_1().min_w_0().child(format!("{} UTC · {} 笔",info.created,info.count)).child(div().truncate().text_sm().text_color(rgb(theme::MUTED)).child(path.display().to_string()))).child(action(["data-recent0","data-recent1","data-recent2"][i],"恢复此版本")));}
layout(div().flex().flex_col().gap(px(18.)).child(settings_card().child(heading("本地备份"))
.child(notice().child("备份未加密，包含账单、分类及导入历史，不包含 AI 密钥。"))
.child(item("创建完整备份","请选择可信的本地目录。").child(action("data-save","创建备份 Ctrl+S").bg(rgb(theme::PRIMARY)).text_color(rgb(theme::ON_PRIMARY))))
.child(item("从备份恢复","覆盖前先创建安全副本，创建失败则停止恢复。").child(action("data-open","选择备份 Ctrl+O")))
.child(actions().child(action("config-back","返回 Esc")))).child(records))},
Stage::Replace(path, info, _, safe) => settings_card().max_w(px(620.)).w_full().mx_auto()
.child(heading("确认恢复账本")).child(notice().child(format!("备份：{}",path.display())))
                .child(format!("{} UTC · 有效流水 {} 笔 · 版本 {}", info.created, info.count, info.revision))
                .child(format!("恢复前安全副本：{}", safe.display()))
                .child(div().text_color(rgb(theme::ERROR)).child("整本替换当前交易、分类及导入历史，不合并。未提交的导入预览和问答将清除。只恢复可信来源的文件。"))
                .child(actions()
                    .child(action("data-replace", "确认整本替换"))
                    .child(action("data-cancel", "取消恢复 Esc"))),
            Stage::Edit => {

                let field = |label: &'static str, key: &'static str| {
                    div().text_color(rgb(theme::MUTED)).child(label).tip(self.hints(), key)
                };
let service=panel.child(div().flex().gap_3().when(!wide,|d|d.flex_col()).child(div().flex().flex_col().gap_2().child(field("接口协议","F6")).child(action(
                        "config-switch",
                        if a.protocol == Protocol::OpenAi {
                            "OpenAI · 切换协议 F6"
                        } else {
                            "Claude · 切换协议 F6"
                        },
                    ))).child(div().flex().flex_col().gap_2().min_w_0().when(wide,|d|d.flex_1()).debug_selector(||"model-column".into())                    .child(field("模型名称", "F8"))
                    .child(div().id("service-model").role(gpui::Role::Group)
                        .aria_label("AI 模型名称").child(a.model.clone()))))
                    .child(field("服务地址 · HTTPS Base URL", "F7"))
                    .child(div().id("service-url").role(gpui::Role::Group)
                        .aria_label("AI 服务地址（HTTPS Base URL）").child(a.base.clone()))
.child(div().debug_selector(||"key-guidance".into()).child("API Key").child(div().text_sm().text_color(rgb(theme::MUTED)).child("下一步核对目标后，可从剪贴板粘贴密钥并授权测试。")))
                    .child(actions().border_t_1().border_color(rgb(theme::LINE)).pt_4()
                        .child(action("config-load", "读取已保存配置"))
                        .child(action("config-off", "关闭 AI"))
                        .child(action("config-remove", "清除凭据").text_color(rgb(theme::ERROR))).child(action("config-review", "核对配置 F9")
                            .bg(rgb(theme::PRIMARY)).text_color(rgb(theme::ON_PRIMARY))));
layout(if a.models {div().flex().flex_col().gap(px(18.)).child(service).child(settings_card().child(heading("数据权限")).child(item("账单解读","每次发送前核对数据范围，不自动上传账单。").child("逐次确认")).child(item("快速唤起","打开智能助手").child("Ctrl + 3")))} else {
let group=|title:&'static str|settings_card().gap_0().child(heading(title).pb_3());
div().flex().flex_col().gap(px(18.)).when(wide,|d|d.flex_1())
.child(group("账本信息").debug_selector(||"prefs-info".into()).child(item("当前账本","账本数据保存在这台电脑上").child("小账本")).child(item("记账币种","金额精确到分").child("人民币　CNY")).child(item("分类管理","维护分类名称与启用状态").child(action("prefs-categories","管理分类　›"))))
.child(group("数据管理").child(item("导出账单","按日期或当前筛选条件导出 CSV").child(action("prefs-export","导出账单"))).child(item("备份与恢复","完整保存账本及历史记录").child(action("prefs-data","管理备份　›"))))
.child(group("智能助手").child(item("模型服务","配置 OpenAI 或 Claude 兼容接口").child(action("prefs-service","配置服务　›"))))
})
            }
            Stage::Restore(t) => panel.child(t.destination()).child(
                actions().child(action("config-restore", "确认恢复并启用")).child(back()),
            ),
Stage::Review(t) => panel.max_w(px(560.)).w_full().mx_auto().child(heading("核对配置")).child(notice().child(t.destination())).child("请复制 API Key。点击测试将读取剪贴板文本作为密钥，向上述服务发送最小测试，不含账本。请注意剪贴板历史与同步风险。").child(actions().child(back()).child(action("config-test", "粘贴密钥并授权测试").bg(rgb(theme::PRIMARY)).text_color(rgb(theme::ON_PRIMARY)))),
            Stage::Passed(v) => panel.child(v.target().destination()).child(
                actions().child(action("config-session", "仅本次启用"))
                    .child(action("config-save", "保存凭据并启用")).child(back()),
            ),
            Stage::Testing(_) => panel.child(back()),
            Stage::Remove => panel.child(actions()
                .child(action("config-confirm", "确认删除凭据").text_color(rgb(theme::ERROR)))
                .child(back())),
        }
    }
}
