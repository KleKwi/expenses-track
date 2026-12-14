use crate::{Desktop, input, theme};
use expenses_track::{
    authorization::{Purpose, Session, Target},
    draft,
    storage::Entry,
};
use gpui::{prelude::*, *};
use gpui_widgets::TextInput;
use std::sync::Arc;

pub(super) struct Assistant {
    pub message: String,
    input: Entity<TextInput>,
    pub active: Option<(Target, Arc<Session>)>,
    running: Option<Arc<()>>,
    ready: Option<(String, Entry)>,
}
impl Assistant {
    pub fn new(cx: &mut Context<Desktop>) -> Self {
        Self {
            input: cx.new(input::ime_input),
            message: "请先在设置中配置并授权 AI 服务，也可以直接手填。".into(),
            active: None,
            running: None,
            ready: None,
        }
    }
    pub fn cancel(&mut self) {
        if self.running.take().is_some() {
            self.message = "已取消等待，已发送的内容无法撤回".into();
        }
    }
    fn finish(
        &mut self,
        id: Arc<()>,
        source: String,
        result: Result<Entry, &'static str>,
        cx: &App,
    ) {
        if !self.running.as_ref().is_some_and(|v| Arc::ptr_eq(v, &id)) {
            return;
        }
        self.running = None;
        if self.input.read(cx).text() != source {
            self.message = "输入已变更，请重新发送".into();
            return;
        }
        match result {
            Ok(e) => {
                self.ready = Some((source, e));
                self.message = "已生成草稿，尚未入账".into()
            }
            Err(e) => self.message = e.into(),
        }
    }
    fn send(&mut self, cx: &mut Context<Desktop>) {
        if self.running.is_some() || self.ready.is_some() {
            return;
        }
        let Some((t, s)) = &self.active else {
            self.message = "请先到设置授权 AI 服务".into();
            return;
        };
        let Some(permit) = s.authorize(t, Purpose::Draft) else {
            self.message = "授权失效，请重新配置".into();
            return;
        };
        let source = self.input.read(cx).text().to_owned();
        let s = s.clone();
        let id = Arc::new(());
        self.running = Some(id.clone());
        self.message = "正在生成草稿…".into();
        let text = source.clone();
        let weak = Arc::downgrade(&id);
        drop(id);
        let token = weak.clone();
        let task = cx.background_executor().spawn(async move {
            let today: String = rusqlite::Connection::open_in_memory()
                .and_then(|db| db.query_row("SELECT date('now','localtime')", [], |r| r.get(0)))
                .map_err(|_| "本地日期读取失败")?;
            let prompt = draft::prompt(&text, &today)?;
            if weak.upgrade().is_none() {
                return Err("已取消");
            }
            let reply = s.request(permit, Purpose::Draft, &prompt)?;
            draft::parse(&reply, &today)
        });

        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |v, cx| {
                if let Some(token) = token.upgrade() {
                    v.assistant.finish(token, source, result, cx);
                }
                cx.notify()
            });
        })
        .detach();
    }
}
#[cfg(all(test, debug_assertions))]
impl Assistant {
    pub(super) fn simulate_cancel(&mut self, cx: &App) {
        let id = Arc::new(());
        self.running = Some(id.clone());
        self.cancel();
        self.finish(id, String::new(), Err("迟到的错误"), cx);
        assert!(self.message.starts_with("已取消"));
    }
}
impl Desktop {
    pub(super) fn assistant_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = &self.assistant;
        let destination = a
            .active
            .as_ref()
            .map(|(t, _)| format!("发送至 {} · {}", t.destination(), "单笔记账"))
            .unwrap_or_else(|| "未授权 · 不会发送数据".into());
        let label = if a.running.is_some() {
            "取消等待"
        } else if a.ready.is_some() {
            "核对草稿"
        } else {
            "授权发送并生成草稿"
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .bg(rgb(theme::SURFACE))
            .rounded(px(theme::RADIUS))
            .child("记一笔 · 例如：昨天中午在麦当劳花了35块5")
            .child(a.input.clone())
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::MUTED))
                    .child(destination),
            )
            .child("仅发送本次输入、本地日期、分类选项及解析说明。确认保存前不写入账本。")
            .child(
                div()
                    .id("ai-action")
                    .debug_selector(|| "ai-action".into())
                    .cursor_pointer()
                    .bg(rgb(theme::BRAND))
                    .text_color(rgb(0xffffff))
                    .p_3()
                    .rounded_md()
                    .child(label)
                    .on_click(cx.listener(|v, _, w, cx| {
                        if v.assistant.running.is_some() {
                            v.assistant.cancel()
                        } else if let Some((source, e)) = v.assistant.ready.take() {
                            if source != v.assistant.input.read(cx).text() {
                                v.assistant.message = "输入已变更，请重新发送".into()
                            } else if v.open_ai_draft(&e, w, cx) {
                                v.assistant.message = "请核对草稿，只有确认保存才会入账".into()
                            } else {
                                v.assistant.ready = Some((source, e))
                            }
                        } else {
                            v.assistant.send(cx)
                        }
                        cx.notify()
                    })),
            )
    }
}
