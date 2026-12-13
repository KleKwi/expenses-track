use crate::theme;
use expenses_track::money::Money;
use gpui::{prelude::*, *};
use gpui_widgets::TextInput;

pub struct InputProbe {
    amount: Entity<TextInput>,
    note: Entity<TextInput>,
    result: String,
}
impl InputProbe {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            amount: cx.new(|cx| TextInput::new(cx).placeholder("35.50")),
            note: cx.new(|cx| TextInput::new(cx).placeholder("试试中文输入、选词与粘贴")),
            result: String::new(),
        }
    }
}
impl Render for InputProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .p_6()
            .gap_3()
            .bg(rgb(theme::SURFACE))
            .rounded(px(theme::RADIUS))
            .child("输入验证 · 不写入账本")
            .child("金额（元）")
            .child(self.amount.clone())
            .child("备注")
            .child(self.note.clone())
            .child(
                div()
                    .id("validate")
                    .cursor_pointer()
                    .bg(rgb(theme::BRAND))
                    .text_color(rgb(theme::SURFACE))
                    .p_3()
                    .rounded(px(theme::RADIUS))
                    .child("校验当前输入")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.result = match Money::parse_yuan(this.amount.read(cx).text()) {
                            Ok(amount) => format!(
                                "本次校验：{} 分，备注 {} 个字符",
                                amount.fen(),
                                this.note.read(cx).text().chars().count()
                            ),
                            Err(message) => message.to_owned(),
                        };
                        cx.notify();
                    })),
            )
            .child(self.result.clone())
    }
}
