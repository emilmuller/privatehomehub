//! Commands that go on while the AI does something else, such as the server of a web page that somebody tries out. They
//! stand above the field where people write.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, SharedString, div, px};
use hub_client::protocol::ai::{computer::RunningCommand, computers::Ask};
use hub_ui::{ActiveStyle, AssistantIcon, Button, Icon, Kind, Reachable, StyledText, high, smooth};
use hub_views::conversation::places::page_in;
use uuid::Uuid;

use crate::{composer::WIDEST, hands, page::Page, terminal};

impl Page {
    pub(crate) fn background(&self, cx: &mut Context<Self>) -> Option<Div> {
        let running = &self.shows()?.in_background;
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
        let page = page_in(&command.printed).filter(|_| is_here).map(|address| {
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
        let has_choice = !self.also_on(cx).is_empty();
        let place = (!is_here || has_choice).then(|| {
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
            .role(Role::Button)
            .aria_label(command.command.clone())
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .h(high(36.))
            .pl(px(14.))
            .pr(px(4.))
            .rounded(px(12.))
            .hover(|this| this.bg(c.subtle_hover))
            .reachable(cx)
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
