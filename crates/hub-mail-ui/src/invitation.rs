//! An invitation in a mail: what it is, what else there is that day, and whether somebody comes.

use std::rc::Rc;

use gpui_kit::component::{input::InputState, tooltip::Tooltip};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Entity, FontWeight, Hsla, SharedString, Window, div, px};
use hub_app::{Account, can_undo, did_not_work, gone, online};
use hub_calendar_ui::{here, open_event_of, when as said_when};
use hub_client::{
    Session,
    protocol::{
        calendar::When,
        mail::{Answer, AnswerInvitation, Guest, GuestAnswer, Invitation, InvitationState, Party, ReplyIdea},
    },
};
use hub_ui::{ActiveStyle, Button, Field, Icon, Kind, StyledText, region, smooth};
use hub_views::mail::{self, invitation};
use jiff::tz::TimeZone;
use uuid::Uuid;

/// More guests than this are only counted.
const FACES: usize = 8;

/// What somebody wants to do about it.
pub enum Deed {
    Say(Answer),
    /// Takes it out of the calendar.
    Remove,
    /// Asks for another time, with a mail that the assistant writes.
    AnotherTime(ReplyIdea),
    /// To the video call. Its address came with the mail, so it can lead anywhere.
    Join(String),
}

type OnDeed = Rc<dyn Fn(Deed, &mut Window, &mut App)>;

/// How much of it there is room for.
pub enum Size<'a> {
    /// In its mail, where somebody can also add a few words.
    Whole { note: Option<&'a Entity<InputState>>, on_note: Rc<dyn Fn(&mut Window, &mut App)> },
    /// Among other things.
    Small,
}

pub struct Shown<'a> {
    pub mail: Uuid,
    pub invitation: &'a Invitation,
    pub size: Size<'a>,
    /// Whether the assistant may write a mail about it.
    pub can_write: bool,
}

/// Tells the hub, and lets somebody take it back. `took` hears how it is after that, or nothing if it did not work.
pub fn say(
    mail: Uuid,
    invitation: &Invitation,
    said: Option<AnswerInvitation>,
    took: impl FnOnce(Option<Invitation>, &mut App) + 'static,
    cx: &mut App,
) {
    let is_mail = invitation.state == InvitationState::Asks;
    let whom = invitation::whom(invitation);
    let answer = online(cx, tell(Account::session(cx), mail, said.clone()));
    let back = async move |session: Session| {
        let before = AnswerInvitation { answer: Answer::Yes, words: String::new() };
        // Nobody hears of what is only in their own calendar.
        tell(session, mail, said.is_none().then_some(before)).await.map(drop)
    };
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(now) => {
                if is_mail {
                    gone(format!("Sending your reply to {whom}…"), back, cx)
                } else {
                    can_undo(back, cx)
                }
                took(Some(now), cx);
            }
            Err(error) => {
                let what = if is_mail { "Couldn't send your reply." } else { "Couldn't change your calendar." };
                did_not_work(what, &error, cx);
                took(None, cx);
            }
        });
    })
    .detach();
}

async fn tell(session: Session, mail: Uuid, said: Option<AnswerInvitation>) -> Result<Invitation, hub_client::Error> {
    match said {
        Some(said) => session.answer_invitation(mail, &said).await,
        None => session.take_back_answer(mail).await,
    }
}

/// Draws one. `on` hears what somebody wants to do about it.
pub fn card(shown: &Shown, on: impl Fn(Deed, &mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let on: OnDeed = Rc::new(on);
    match &shown.size {
        Size::Small => small(shown, &on, cx),
        Size::Whole { note, on_note } => whole(shown, *note, on_note, &on, cx),
    }
}

fn whole(
    shown: &Shown,
    note: Option<&Entity<InputState>>,
    on_note: &Rc<dyn Fn(&mut Window, &mut App)>,
    on: &OnDeed,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let one = shown.invitation;
    let title = div()
        .text_subtitle(&style)
        .when(one.state == InvitationState::Cancelled, |this| this.line_through().text_color(c.text_secondary))
        .child(one.details.title.clone());
    let from = invitation::from_said(one).map(|said| div().text_caption(&style).child(said));
    let head =
        div().flex().items_center().gap(px(16.)).child(leaf(&one.when, invitation::is_open(one), 58., cx)).child(
            div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).children(from).child(title).child(time(one, cx)),
        );
    let facts = div().flex_1().min_w(px(240.)).flex().flex_col().gap(px(10.)).child(head).child(facts(shown, on, cx));
    let top = div().flex().flex_wrap().items_start().gap(px(20.)).child(facts).children(that_day(one, cx));
    let field = note.map(|note| Field::new(note, "Note"));
    let buttons = buttons(shown, on).map(|buttons| {
        let begin = on_note.clone();
        let add = (one.state == InvitationState::Asks && note.is_none()).then(|| {
            Button::new(SharedString::from(format!("note-{}", shown.mail)), "Add a note")
                .kind(Kind::Subtle)
                .icon(Icon::Comment)
                .on_click(move |_, window, cx| begin(window, cx))
        });
        buttons.children(add)
    });
    let deeds = div()
        .flex()
        .flex_col()
        .child(
            smooth(SharedString::from(format!("note-field-{}", shown.mail)))
                .children(field.map(|field| div().pb(px(10.)).child(field))),
        )
        .children(buttons);
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .p(px(18.))
        .rounded(px(14.))
        .bg(c.card)
        .child(top)
        .child(deeds)
        .child(div().text_caption(&style).text_color(c.text_tertiary).child(invitation::what_happens(one)))
        .into_any_element()
}

/// Its leaf of the calendar, and what somebody needs to know to answer.
fn small(shown: &Shown, on: &OnDeed, cx: &App) -> AnyElement {
    let style = cx.style();
    let one = shown.invitation;
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().text_strong(&style).child(one.details.title.clone()))
        .child(time(one, cx))
        .children(fits(one, cx));
    let head =
        div().flex().items_center().gap(px(14.)).child(leaf(&one.when, invitation::is_open(one), 50., cx)).child(words);
    div().flex().flex_col().gap(px(12.)).child(head).children(buttons(shown, on)).into_any_element()
}

/// The day, as on a leaf of a calendar.
fn leaf(when: &When, is_open: bool, size: f32, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let day = here(when).start().date();
    let (band, on_band) = if is_open { (c.accent_ground, c.on_accent) } else { (c.selected, c.text_secondary) };
    div()
        .flex_none()
        .w(px(size))
        .rounded(px(12.))
        .overflow_hidden()
        .bg(c.control)
        .border_1()
        .border_color(c.control_border)
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .w_full()
                .bg(band)
                .flex()
                .justify_center()
                .py(px(1.))
                .text_fine(&style)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(on_band)
                .child(day.strftime("%b").to_string()),
        )
        .child(
            div()
                .pt(px(2.))
                .text_strong(&style)
                .text_as_large_as(px(size * 0.4))
                .when(!is_open, |this| this.text_color(c.text_secondary))
                .child(day.day().to_string()),
        )
        .child(div().pb(px(4.)).text_fine(&style).text_color(c.text_secondary).child(day.strftime("%a").to_string()))
}

/// When it is, and when it was before that.
fn time(one: &Invitation, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let before = one
        .was
        .as_ref()
        .map(|was| div().text_caption(&style).line_through().text_color(c.text_tertiary).child(said_when(was)));
    let is_moved = before.is_some();
    div().flex().flex_col().children(before).child(
        div()
            .text_body(&style)
            .when(is_moved, |this| this.text_color(c.accent_text))
            .when(!invitation::is_open(one), |this| this.text_color(c.text_secondary))
            .child(said_when(&one.when)),
    )
}

/// How it repeats, where it is, and who else comes.
fn facts(shown: &Shown, on: &OnDeed, cx: &App) -> Div {
    let one = shown.invitation;
    let style = cx.style();
    let c = &style.colors;
    let row = |icon: Icon, what: AnyElement| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .text_body(&style)
            .child(icon.size(px(16.)).flex_none().text_color(c.text_secondary))
            .child(div().flex_1().min_w_0().child(what))
    };
    let text = |words: &str| div().child(words.to_owned()).into_any_element();
    let place = one.details.location.trim();
    // Many programs write the address of the meeting where the place goes.
    let place = Some(place).filter(|place| !place.is_empty() && !place.contains("://"));
    let join = one.link.clone().filter(|_| invitation::is_open(one)).map(|link| {
        let on = on.clone();
        let button = Button::new(SharedString::from(format!("join-{}", shown.mail)), "Join video call")
            .kind(Kind::Subtle)
            .hint(hub_sites::site(&link).unwrap_or_default())
            .on_click(move |_, window, cx| on(Deed::Join(link.clone()), window, cx));
        div().flex().ml(-Button::EDGE).child(button).into_any_element()
    });
    let guests = (!one.guests.is_empty()).then(|| guests(&one.guests, cx));
    div()
        .flex()
        .flex_col()
        .gap(px(7.))
        .children(one.repeats.as_deref().map(|repeats| row(Icon::Repeat, text(repeats))))
        .children(place.map(|place| row(Icon::Place, text(place))))
        .children(join.map(|join| row(Icon::Video, join)))
        .children(guests.map(|guests| row(Icon::People, guests)))
}

/// The others, each with what they said.
fn guests(all: &[Guest], cx: &App) -> AnyElement {
    let style = cx.style();
    let faces = all.iter().take(FACES).enumerate().map(|(index, guest)| {
        let name = guest.party.called().to_owned();
        let said = guest.answer.map_or_else(|| name.clone(), |answer| format!("{name}: {}", answer.name()));
        face(&guest.party, guest.answer, 28., cx)
            .id(index)
            .tooltip(move |window, cx| Tooltip::new(said.clone()).build(window, cx))
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .children(faces.collect::<Vec<_>>())
        .child(div().text_caption(&style).child(mail::guests(all)))
        .into_any_element()
}

/// Whether they can come, as far as their calendar knows.
fn fits(one: &Invitation, cx: &App) -> Option<Div> {
    let style = cx.style();
    let c = &style.colors;
    one.plans.as_ref()?;
    let (icon, said, color) = match one.clash() {
        Some(clash) => (Icon::Warning, format!("Overlaps with “{clash}”"), c.waiting_text),
        None => (Icon::Check, "You're free".to_owned(), c.text_secondary),
    };
    let line = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_caption(&style)
        .text_color(color)
        .child(icon.size(px(13.)).flex_none())
        .child(div().min_w_0().truncate().child(said));
    Some(line)
}

/// What else they have, with the invitation among it.
fn that_day(one: &Invitation, cx: &App) -> Option<Div> {
    let style = cx.style();
    let c = &style.colors;
    let day = invitation::that_day(one, &TimeZone::system())?;
    let rows = day.into_iter().map(|(is_itself, plan)| {
        let at = match &plan.when {
            When::Days { .. } => "All day".to_owned(),
            When::Times { start, .. } => region().time(start.time()),
        };
        let ink = if is_itself {
            c.accent_text
        } else if plan.clashes {
            c.waiting_text
        } else {
            c.text_secondary
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(7.))
            .when(is_itself, |this| this.bg(c.selected))
            .text_caption(&style)
            .text_color(ink)
            .child(div().flex_none().w(px(46.)).child(at))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(is_itself, |this| this.font_weight(FontWeight::SEMIBOLD))
                    .child(plan.title.clone()),
            )
            .when(plan.clashes, |this| this.child(Icon::Warning.size(px(13.)).flex_none()))
    });
    let rows: Vec<_> = rows.collect();
    Some(
        div()
            .flex_none()
            .w(px(230.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(10.))
            .rounded(px(12.))
            .bg(c.subtle_hover)
            .child(div().px(px(8.)).text_caption(&style).child("Your calendar that day"))
            .child(div().flex().flex_col().gap(px(1.)).children(rows))
            .children(fits(one, cx).map(|fits| div().px(px(8.)).child(fits))),
    )
}

/// What somebody can do about it. Nothing if it is too late for that.
fn buttons(shown: &Shown, on: &OnDeed) -> Option<Div> {
    let one = shown.invitation;
    let id = |what: &str| SharedString::from(format!("{what}-{}", shown.mail));
    let row = || div().flex().flex_wrap().items_center().gap(px(8.));
    let click = |deed: fn() -> Deed| {
        let on = on.clone();
        move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            on(deed(), window, cx);
        }
    };
    let is_whole = matches!(shown.size, Size::Whole { .. });
    // On the page about its mail there is room to say where it is.
    let kept = one.event.filter(|_| is_whole).map(|event| {
        let day = here(&one.when).start().date();
        Button::new(id("kept"), "In your calendar")
            .kind(Kind::Subtle)
            .icon(Icon::Calendar)
            .on_click(move |_, window, cx| open_event_of(event, day, window, cx))
    });
    match one.state {
        InvitationState::Asks => {
            let answers = [
                (Answer::Yes, click(|| Deed::Say(Answer::Yes))),
                (Answer::Maybe, click(|| Deed::Say(Answer::Maybe))),
                (Answer::No, click(|| Deed::Say(Answer::No))),
            ];
            let answers = answers.map(|(answer, click)| {
                let is_it = one.answer == Some(answer);
                let button = Button::new(id(answer.name()), answer.name()).on_click(click);
                if is_it { button.primary().icon(Icon::Check) } else { button }
            });
            // Somebody who can come does not need it, and in a list it would only be one more thing to read.
            let has_clash = one.clash().is_some();
            let another = (shown.can_write && one.answer != Some(Answer::Yes) && (is_whole || has_clash)).then(|| {
                let (on, idea) = (on.clone(), invitation::another_time(one));
                Button::new(id("another"), "Suggest another time")
                    .kind(if has_clash { Kind::Standard } else { Kind::Subtle })
                    .icon(Icon::Assistant)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on(Deed::AnotherTime(idea.clone()), window, cx);
                    })
            });
            Some(row().children(answers).children(another).children(kept))
        }
        InvitationState::Offers if one.event.is_some() => {
            let remove = Button::new(id("remove"), "Remove from calendar").kind(Kind::Subtle);
            Some(row().children(kept).child(remove.on_click(click(|| Deed::Remove))))
        }
        InvitationState::Offers => {
            let words = match one.events {
                1 => "Add to calendar".to_owned(),
                events => format!("Add {events} events to calendar"),
            };
            let add = Button::new(id("add"), words).icon(Icon::Calendar);
            Some(row().child(add.on_click(click(|| Deed::Say(Answer::Yes)))))
        }
        InvitationState::Hosts => kept.map(|kept| row().ml(-Button::EDGE).child(kept)),
        InvitationState::Cancelled | InvitationState::Outdated | InvitationState::Over => None,
    }
}

/// How an answer looks beside the face of whoever gave it.
fn mark_of(answer: Answer, cx: &App) -> (Icon, Hsla) {
    let c = &cx.style().colors;
    match answer {
        Answer::Yes => (Icon::Check, c.added),
        Answer::Maybe => (Icon::Named("minus"), c.waiting_text),
        Answer::No => (Icon::Close, c.critical),
    }
}

/// The face of a guest, with what they said.
fn face(party: &Party, answer: Option<Answer>, size: f32, cx: &App) -> Div {
    let c = &cx.style().colors;
    let mark = answer.map(|answer| mark_of(answer, cx)).map(|(icon, color)| {
        div()
            .absolute()
            .right(px(-4.))
            .bottom(px(-3.))
            .size(px(size * 0.54))
            .rounded_full()
            .bg(c.on_pane(c.card))
            .flex()
            .items_center()
            .justify_center()
            .child(icon.size(px(size * 0.42)).text_color(color))
    });
    div().relative().flex_none().child(crate::who::avatar(party, px(size))).children(mark)
}

/// What a guest says to an invitation of the person.
pub fn guest_answer(mail: Uuid, one: &GuestAnswer, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let said = invitation::guest_said(one);
    let about = format!("{} · {}", one.title, said_when(&one.when));
    let words = (!one.words.trim().is_empty())
        .then(|| div().text_body(&style).text_color(c.text_secondary).child(format!("“{}”", one.words.trim())));
    let open = one.event.map(|event| {
        let day = here(&one.when).start().date();
        Button::new(SharedString::from(format!("answered-{mail}")), "Open in calendar")
            .kind(Kind::Subtle)
            .icon(Icon::Calendar)
            .on_click(move |_, window, cx| open_event_of(event, day, window, cx))
    });
    let head = div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(face(&one.guest, one.answer.filter(|_| !one.suggests), 40., cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_strong(&style).child(said))
                .child(div().text_body(&style).text_color(c.text_secondary).child(about))
                .children(words),
        )
        .children(open);
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(18.))
        .rounded(px(14.))
        .bg(c.card)
        .child(head)
        .child(div().text_caption(&style).text_color(c.text_tertiary).child(invitation::what_it_did(one)))
        .into_any_element()
}
