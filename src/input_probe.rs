use crate::theme;
use expenses_track::money::Money;
use gpui::{prelude::*, *};
use gpui_widgets::TextInput;

// gpui-widgets 0.4.0 rejects caret bounds when the shaped placeholder
// differs from the empty buffer. Keep hints outside the editable text.
fn ime_input(cx: &mut Context<TextInput>) -> TextInput {
    TextInput::new(cx).on_change(|_, window, _| {
        // Composition updates arrive before the new line is painted.
        // Re-query the active input handler after layout, in window coordinates.
        window.on_next_frame(|window, _| window.invalidate_character_coordinates());
    })
}

pub struct InputProbe {
    amount: Entity<TextInput>,
    note: Entity<TextInput>,
    result: String,
}
impl InputProbe {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            amount: cx.new(ime_input),
            note: cx.new(ime_input),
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
            .child("金额（元） · 例如 35.50")
            .child(self.amount.clone())
            .child("备注 · 试试中文输入、选词与粘贴")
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
