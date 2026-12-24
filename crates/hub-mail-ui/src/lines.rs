//! What one conversation looks like in the list.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, ElementId, FontWeight, Role, SharedString, Stateful, div, px};
use hub_app::HomePeople;
use hub_chat_ui::days::short_time;
use hub_client::protocol::mail::ThreadLine;
use hub_ui::{ActiveStyle, Avatar, Icon, StyledText, to_go_to};
use jiff::ZonedDateTime;

use crate::words;

/// Every line is as high as the others, so that a list of thousands scrolls as easily as a short one.
pub const HEIGHT: f32 = 84.;

pub struct Look<'a> {
    /// The addresses of whoever looks at it.
    pub mine: &'a [String],
    pub is_open: bool,
    /// One of several that somebody picked.
    pub is_chosen: bool,
    /// Whether it says that somebody waits for an answer. Where all of them do, nobody has to.
    pub says_to_answer: bool,
}

pub fn draw(line: &ThreadLine, look: &Look, now: &ZonedDateTime, tools: impl IntoElement, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let who = words::people(&line.people, look.mine);
    let face = line.people.iter().rfind(|party| !words::is_mine(party, look.mine)).or(line.people.last());
    let face = face.map_or_else(String::new, |party| party.called().to_owned());
    let subject = words::subject(&line.subject);
    let weight = if line.unread { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
    let group = SharedString::from(line.id.to_string());
    let sign = |icon: Icon| icon.size(px(14.)).flex_none();
    let about = line.gist.clone().unwrap_or_else(|| line.beginning.clone());
    let avatar = match look.is_chosen {
        true => div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.))
            .rounded_full()
            .bg(c.accent)
            .child(Icon::Check.size(px(18.)).text_color(c.on_accent))
            .into_any_element(),
        false => Avatar::new(face.clone()).of(HomePeople::called(&face, cx)).size(px(36.)).into_any_element(),
    };
    let row = div()
        .id(ElementId::Uuid(line.id))
        .group(group.clone())
        .role(Role::Tab)
        .aria_label(format!("{who}. {subject}. {about}"))
        .aria_selected(look.is_open)
        .relative()
        .flex()
        .items_start()
        .gap(px(12.))
        .w_full()
        .h(px(HEIGHT - 2.))
        .pl(px(14.))
        .pr(px(12.))
        .pt(px(10.))
        .cursor_pointer();
    to_go_to(row, look.is_open || look.is_chosen, cx)
        // What is new has the one orange thing in the row.
        .when(line.unread, |this| {
            this.child(div().absolute().left(px(4.)).top(px(24.)).size(px(7.)).rounded_full().bg(c.waiting))
        })
        .child(div().flex_none().pt(px(1.)).child(avatar))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().truncate().text_body(&style).font_weight(weight).child(who))
                        .when(line.mails > 1, |this| {
                            this.child(
                                div()
                                    .flex_none()
                                    .text_caption(&style)
                                    .text_color(c.text_tertiary)
                                    .child(line.mails.to_string()),
                            )
                        })
                        .when(line.has_files, |this| this.child(sign(Icon::Attach).text_color(c.text_tertiary)))
                        .when(line.to_remember, |this| this.child(sign(Icon::Calendar)))
                        .when(line.flagged, |this| this.child(sign(Icon::Named("flag"))))
                        .child(div().flex_none().text_caption(&style).child(short_time(line.at, now))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().truncate().text_body(&style).font_weight(weight).child(subject))
                        .when(line.to_answer && look.says_to_answer, |this| {
                            this.child(
                                div()
                                    .flex_none()
                                    .px(px(7.))
                                    .rounded_full()
                                    .bg(c.waiting_background)
                                    .text_size(px(11.))
                                    .line_height(px(17.))
                                    .text_color(c.waiting_text)
                                    // The tools need the place.
                                    .group_hover(group.clone(), |this| this.invisible())
                                    .child("Needs reply"),
                            )
                        }),
                )
                .child(div().truncate().text_body(&style).text_color(c.text_secondary).child(about)),
        )
        // Only while the pointer is over it, and over the words.
        .child(
            div()
                .absolute()
                .right(px(8.))
                .bottom(px(9.))
                .invisible()
                .group_hover(group, |this| this.visible())
                .child(tools),
        )
}
