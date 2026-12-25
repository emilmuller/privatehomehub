//! What one conversation looks like in the list.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, ElementId, FontWeight, Pixels, Point, Role, SharedString, Stateful, Toggled, Window,
    div, px,
};
use hub_app::{HomePeople, drag_label};
use hub_chat_ui::days::short_time;
use hub_client::protocol::mail::{Label, ThreadLine};
use hub_ui::{ActiveStyle, Avatar, Icon, StyledText, high, pt, to_go_to};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{ENVELOPE, labels, when, words};

/// Every line is as high as the others, so that a list of thousands scrolls as easily as a short one.
pub const HEIGHT: f32 = 84.;
/// How much of the words the tools take.
const TOOLS: f32 = 134.;

/// Conversations that somebody drags to another place.
#[derive(Clone)]
pub struct DraggedMail {
    pub threads: Vec<Uuid>,
    /// What stands next to the pointer.
    pub name: SharedString,
    /// Where the pointer took hold of them.
    pub held: Point<Pixels>,
}

impl Render for DraggedMail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        drag_label(ENVELOPE, self.name.clone(), self.threads.len(), self.held, cx)
    }
}

pub struct Look<'a> {
    /// The addresses of whoever looks at it.
    pub mine: &'a [String],
    /// Those that say something here.
    pub labels: &'a [&'a Label],
    pub is_open: bool,
    /// One of several that somebody picked.
    pub is_chosen: bool,
    /// Whether it says that somebody waits for an answer. Where all of them do, nobody has to.
    pub says_to_answer: bool,
}

/// `choose` picks it as one of several, with a click on its picture.
pub fn draw(
    line: &ThreadLine,
    look: &Look,
    now: &ZonedDateTime,
    tools: impl IntoElement,
    choose: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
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
    // When it comes back says more than when it came.
    let caption = || div().flex_none().text_caption(&style);
    let time = match line.snoozed_until {
        Some(until) => caption().text_color(c.accent_text).child(when::said_of(until)),
        None => caption().child(short_time(line.at, now)),
    };
    let state = |words: &'static str| {
        div()
            .flex_none()
            .px(px(7.))
            .rounded_full()
            .bg(c.waiting_background)
            .text_size(pt(11.))
            .line_height(pt(17.))
            .text_color(c.waiting_text)
            .child(words)
    };
    let state = match line {
        _ if line.is_back && line.is_answered => Some(state("No reply yet")),
        _ if line.is_back => Some(state("Snoozed")),
        _ if line.to_answer && look.says_to_answer => Some(state("Needs reply")),
        _ => None,
    };
    let chips: Vec<_> = look.labels.iter().take(2).map(|label| labels::chip(label, cx)).collect();
    let subject_line =
        || div().flex_1().min_w_0().truncate().text_body(&style).font_weight(weight).child(subject.clone());
    let about_line = || div().truncate().text_body(&style).text_color(c.text_secondary).child(about.clone());
    let below = div()
        .relative()
        .child(
            div()
                .group_hover(group.clone(), |this| this.invisible())
                .child(div().flex().items_center().gap(px(6.)).child(subject_line()).children(chips).children(state))
                .child(about_line()),
        )
        // While the pointer is over it, the tools stand there, and the words end before them.
        .child(
            div()
                .absolute()
                .inset_0()
                .pr(px(TOOLS))
                .invisible()
                .group_hover(group.clone(), |this| this.visible())
                .child(div().flex().child(subject_line()))
                .child(about_line()),
        );
    let warns = if line.is_doubtful { ". Suspicious" } else { "" };
    let row = div()
        .id(ElementId::Uuid(line.id))
        .group(group.clone())
        .role(Role::Tab)
        .aria_label(format!("{who}. {subject}. {about}{warns}"))
        .aria_selected(look.is_open)
        .relative()
        .flex()
        .items_start()
        .gap(px(12.))
        .w_full()
        .h(high(HEIGHT) - px(2.))
        .pl(px(14.))
        .pr(px(12.))
        .pt(px(10.));
    to_go_to(row, look.is_open || look.is_chosen, cx)
        // What is new has the one orange thing in the row.
        .when(line.unread, |this| {
            this.child(div().absolute().left(px(4.)).top(px(24.)).size(px(7.)).rounded_full().bg(c.waiting))
        })
        .child(
            div()
                .id("choose")
                .role(Role::CheckBox)
                .aria_label("Select")
                .aria_toggled(if look.is_chosen { Toggled::True } else { Toggled::False })
                .flex_none()
                .pt(px(1.))
                .relative()
                .on_click(choose)
                .child(avatar)
                .when(!look.is_chosen, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(1.))
                            .left_0()
                            .size(px(36.))
                            .rounded_full()
                            .bg(c.flyout)
                            .border_2()
                            .border_color(c.accent)
                            .invisible()
                            .hover(|this| this.visible()),
                    )
                }),
        )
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
                        .when(line.is_doubtful, |this| this.child(sign(Icon::Warning).text_color(c.critical)))
                        .when(line.has_files, |this| this.child(sign(Icon::Attach).text_color(c.text_tertiary)))
                        .when(line.to_remember, |this| this.child(sign(Icon::Calendar)))
                        .when(line.muted, |this| this.child(sign(Icon::Named("mute")).text_color(c.text_tertiary)))
                        .when(line.flagged, |this| this.child(sign(Icon::Named("flag"))))
                        .child(time),
                )
                .child(below),
        )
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
