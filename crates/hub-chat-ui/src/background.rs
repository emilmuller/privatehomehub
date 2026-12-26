//! Commands that go on while the AI does something else, such as the server of a web page that somebody tries out. They
//! stand above the field where people write.

use std::sync::{Arc, LazyLock};

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, div, px};
use hub_client::protocol::ai::{computer::RunningCommand, computers::Ask};
use hub_ui::{ActiveStyle, AssistantIcon, Button, Icon, Kind, StyledText, high, smooth};
use regex::Regex;
use uuid::Uuid;

use crate::{composer::WIDEST, hands, page::Page, terminal};

impl Page {
    pub(crate) fn background(&self, cx: &mut Context<Self>) -> Option<Div> {
        let open = self.open()?.read(cx);
        let running = open.talk().ready()?.in_background();
        if running.is_empty() {
            return None;
        }
        let lines = running.iter().map(|command| self.running(command, cx)).collect::<Vec<_>>();
        Some(div().w_full().max_w(px(WIDEST)).mx_auto().flex().flex_col().gap(px(2.)).pb(px(8.)).children(lines))
    }

    fn stop_command(&self, computer: Uuid, conversation: Uuid, number: u32, cx: &mut Context<Self>) {
        let stopped = hands::ask::<()>(computer, Ask::StopCommand { conversation, number }, cx);
        let assistant = self.assistant.clone();
        cx.spawn(async move |_, cx| {
            if let Err(why) = stopped.await {
                assistant.update(cx, |assistant, cx| assistant.fails(why, cx));
            }
        })
        .detach();
    }

    fn running(&self, command: &Arc<RunningCommand>, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let call = SharedString::from(command.call.clone());
        let is_watched = self.watched.as_ref() == Some(&call);
        let (computer, conversation, number) = (command.device_id, command.conversation, command.number);
        let (is_here, is_on) = (hands::here(cx) == computer, hands::is_on(computer, cx));
        let id = |name: &'static str| (name, u64::from(number));
        // On another computer the address leads nowhere.
        let page = address(&command.printed).filter(|_| is_here).map(|address| {
            Button::new(id("page"), "Open").icon(Icon::Globe).kind(Kind::Subtle).hint(address.clone()).on_click(
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.show_page(address.clone(), cx);
                }),
            )
        });
        // It goes on when the computer is back, and until then nobody can stop it.
        let stop = is_on.then(|| {
            Button::icon_only(id("stop"), Icon::Named("stop"), "Stop").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.stop_command(computer, conversation, number, cx);
            }))
        });
        let last = match is_on {
            true => command.printed.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default(),
            false => hands::OFF,
        };
        let place = (!is_here).then(|| {
            div()
                .flex_none()
                .max_w(px(180.))
                .truncate()
                .text_caption(&style)
                .text_color(c.text_secondary)
                .child(hands::name_by_id(computer, cx))
        });
        let line = div()
            .id(id("running"))
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .h(high(36.))
            .pl(px(14.))
            .pr(px(4.))
            .rounded(px(12.))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.watched = if is_watched { None } else { Some(call.clone()) };
                cx.notify();
            }))
            .child(AssistantIcon::new(id("runs"), px(14.)).working(is_on))
            .child(
                div()
                    .flex_none()
                    .max_w(px(280.))
                    .truncate()
                    .text_code(&style)
                    .text_color(c.text)
                    .child(SharedString::from(command.command.clone())),
            )
            .children(place)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(SharedString::from(last.trim().to_owned())),
            )
            .children(page)
            .children(stop);
        let output = is_watched.then(|| div().w_full().pt(px(4.)).pb(px(4.)).child(terminal::live(command, cx)));
        div().w_full().flex().flex_col().child(line).child(smooth(id("output")).children(output))
    }
}

/// Where the page is that a command shows, if it said so.
fn address(printed: &str) -> Option<String> {
    static ADDRESS: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"https?://(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\])(?::\d+)?(?:/[\w./~%?&=#-]*)?").ok()
    });
    let found = ADDRESS.as_ref()?.find_iter(printed).last()?.as_str();
    // What listens everywhere is found here, too.
    Some(found.replace("0.0.0.0", "localhost").replace("[::]", "localhost"))
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn the_address_of_a_page_is_found_in_what_a_server_prints() {
        let printed =
            "  VITE v9.0.1  ready in 312 ms\n\n  ➜  Local:   http://localhost:5173/\n  ➜  Network: use --host";
        assert_eq!(address(printed).as_deref(), Some("http://localhost:5173/"));
        let printed = "Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ...";
        assert_eq!(address(printed).as_deref(), Some("http://localhost:8000/"));
        assert_eq!(address("See https://example.com for more"), None);
    }
}
