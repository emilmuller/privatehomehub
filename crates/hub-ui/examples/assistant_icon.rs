//! Shows the icon of the assistant in every size, resting, working and changing between the two, and counts how often the
//! page is drawn for it: `cargo run -p hub-ui --example assistant_icon`.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Window, div, px};
use hub_ui::{ActiveStyle, AssistantIcon, StyledText, progress_ring};

struct Page {
    drawn: usize,
    is_working: bool,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn += 1;
        let style = cx.style();
        let sizes = [12., 16., 20., 26., 40., 60., 120.];
        let row = |name: &'static str, is_working: bool| {
            let icons = sizes.map(|size| AssistantIcon::new((name, size as usize), px(size)).working(is_working));
            div()
                .flex()
                .items_center()
                .gap(px(20.))
                .text_body(&style)
                .child(div().w(px(90.)).child(name))
                .children(icons)
        };
        let list = (0..40_usize).map(|number| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .text_body(&style)
                .child(AssistantIcon::new(("row", number), px(12.)).working(true))
                .child(format!("Chat {number}"))
        });
        div()
            .size_full()
            .flex()
            .gap(px(24.))
            .p(px(24.))
            .bg(style.colors.window)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(div().text_body(&style).child(format!("Drawn {} times", self.drawn)))
                    .child(row("Resting", false))
                    .child(row("Working", true))
                    .child(row("Changing", self.is_working))
                    .child(progress_ring("ring", px(32.), cx)),
            )
            .child(div().id("list").w(px(180.)).h_full().overflow_y_scroll().children(list))
    }
}

fn main() {
    gpui_kit::application().with_assets(hub_ui::Assets).run(|cx| {
        hub_ui::init(cx);
        cx.open_window(Default::default(), |window, cx| {
            let page = cx.new(|_| Page { drawn: 0, is_working: false });
            let changing = page.downgrade();
            window
                .spawn(cx, async move |cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_secs(4)).await;
                        let change = |page: &mut Page, cx: &mut Context<Page>| {
                            page.is_working = !page.is_working;
                            cx.notify();
                        };
                        if changing.update(cx, change).is_err() {
                            break;
                        }
                    }
                })
                .detach();
            page
        })
        .detach();
    });
}
