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
struct Desktop {
    draft: Option<entry::Draft>,
    probe: bool,
    input: Option<Entity<input_probe::InputProbe>>,
    page: Page,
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
                            .child(match self.page {
                                Page::Overview => "暂无收支数据",
                                Page::Ledger if self.probe => {
                                    "性能验证 · 10,000 笔合成流水，不写入账本"
                                }
                                Page::Ledger => "暂无交易记录",
                                Page::Assistant => "尚未配置 AI 服务",
                                Page::Import => "暂无导入记录",
                                Page::Settings => "个人账本 · 人民币（CNY）",
                            }),
                    )
                    .when(self.page == Page::Overview, |panel| {
                        panel.children(self.input.clone())
                    })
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
    gpui_platform::application().run(|cx: &mut App| {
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
            |_, cx| {
                cx.new(|cx| Desktop {
                    draft: None,
                    input: std::env::args_os()
                        .any(|a| a == "--probe-input")
                        .then(|| cx.new(input_probe::InputProbe::new)),
                    page: Page::default(),
                    probe: std::env::args_os().any(|a| a == "--probe-list"),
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
}
