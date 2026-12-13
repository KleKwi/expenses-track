use expenses_track::Page;
use gpui::{prelude::*, *};

struct Desktop {
    page: Page,
}

impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = div()
            .flex()
            .flex_col()
            .w(px(220.))
            .h_full()
            .p_4()
            .gap_2()
            .bg(rgb(0xffffff))
            .border_r_1()
            .border_color(rgb(0xe2e8f0))
            .child(div().p_3().text_xl().child("账本 · Expenses"));
        for (index, page) in Page::ALL.into_iter().enumerate() {
            let active = page == self.page;
            nav = nav.child(
                div()
                    .id(("nav", index))
                    .px_4()
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .bg(rgb(if active { 0xedf2ff } else { 0xffffff }))
                    .text_color(rgb(if active { 0x2457f5 } else { 0x55657d }))
                    .hover(|s| s.bg(rgb(0xedf2ff)))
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
            .bg(rgb(0xf5f7fb))
            .text_color(rgb(0x0f172a))
            .font_family("Microsoft YaHei")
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
                            .rounded(px(8.))
                            .bg(rgb(0xffffff))
                            .p_6()
                            .child(match self.page {
                                Page::Overview => "暂无收支数据",
                                Page::Ledger => "暂无交易记录",
                                Page::Assistant => "尚未配置 AI 服务",
                                Page::Import => "暂无导入记录",
                                Page::Settings => "个人账本 · 人民币（CNY）",
                            }),
                    ),
            )
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Expenses Track".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| Desktop {
                    page: Page::default(),
                })
            },
        )
        .expect("无法创建记账窗口");
        cx.activate(true);
    });
}
