//! Inviting the guests of an event by email. The hub writes these emails and hears what the guests answer, see
//! [`hub_client::protocol::mail::GuestList`]. The app asks before anybody gets one, and says who gets what.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, component::input::TextareaState, div, px};
use hub_app::{Account, Loaded, failure, go_to_and, gone, online, went_wrong, window_used_last};
use hub_calls_ui::meeting_link;
use hub_client::{
    Session,
    protocol::{
        calendar::Guest,
        contacts::{CONTACTS, Contacts},
        mail::{DRAFTS, GuestList, MAIL, Mailbox, TellGuests},
    },
};
use hub_ui::{ActiveStyle, Choice, LongField, StyledText, Sure, smooth, switch};
use hub_views::calendar::guests::{self, Offer, Shape, on_their_way, what_they_miss};
use jiff::civil::Date;
use uuid::Uuid;

use crate::{CALENDAR, open::open_event_of};

/// The part of a form that invites guests by email, with all that the app knows about them for it.
pub struct Inviting {
    /// None if it is still to be saved.
    event: Option<Uuid>,
    guests: Vec<Guest>,
    shape: Shape,
    mailboxes: Loaded<Vec<Mailbox>>,
    contacts: Loaded<Contacts>,
    list: Loaded<GuestList>,
    /// What the person says. Before that, only those hear of changes who were invited.
    is_on: Option<bool>,
    /// Where somebody has already decided to send something, there is no switch.
    is_decided: bool,
    mailbox: Option<Uuid>,
    words: Entity<TextareaState>,
}

impl Inviting {
    pub fn new(event: Option<Uuid>, guests: &[Guest], window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &[MAIL],
            |this: &mut Self| &mut this.mailboxes,
            |session| async move { session.mailboxes().await },
        );
        Loaded::follow(
            cx,
            &[CONTACTS],
            |this: &mut Self| &mut this.contacts,
            |session| async move { session.contacts().await },
        );
        if let Some(event) = event {
            let list = move |session: Session| async move { session.guest_list(event).await };
            Loaded::follow(cx, &["events", CONTACTS, DRAFTS, MAIL], |this: &mut Self| &mut this.list, list);
        }
        Self {
            event,
            guests: guests.to_vec(),
            shape: Shape::default(),
            mailboxes: Loaded::Loading,
            contacts: Loaded::Loading,
            list: Loaded::Loading,
            is_on: None,
            is_decided: false,
            mailbox: None,
            words: cx.new(|cx| TextareaState::new(window, cx).placeholder("Add a message")),
        }
    }

    /// How the event is in the form.
    pub fn follow(&mut self, guests: &[Guest], shape: Shape, cx: &mut Context<Self>) {
        if (self.guests.as_slice(), self.shape) != (guests, shape) {
            (self.guests, self.shape) = (guests.to_vec(), shape);
            cx.notify();
        }
    }

    /// Without the switch, for somebody who has chosen to send something.
    pub fn decide(&mut self, cx: &mut Context<Self>) {
        (self.is_on, self.is_decided) = (Some(true), true);
        cx.notify();
    }

    /// What the hub knows about the guests. Nothing without a mailbox.
    pub fn list(&self) -> Option<&GuestList> {
        self.list.ready()
    }

    /// Who gets what as it is now.
    fn now(&self) -> guests::Inviting<'_> {
        guests::Inviting {
            guests: &self.guests,
            contacts: self.contacts.ready().map(|all| all.contacts.as_slice()).unwrap_or_default(),
            list: self.list(),
            is_new: self.event.is_none(),
            mailboxes: self.mailboxes.ready().map(Vec::as_slice),
            shape: self.shape,
            is_on: self.is_on,
            mailbox: self.mailbox,
        }
    }

    /// Whether there is somebody to invite who has not got an invitation and does not get one now.
    pub fn can_invite(&self) -> bool {
        self.now().can_invite()
    }

    /// Whether emails go out once the event is saved.
    pub fn sends(&self) -> bool {
        self.now().sends()
    }

    /// What to do once the event is saved, or nothing.
    pub fn how(&self, cx: &App) -> Option<TellGuests> {
        self.now().how(&self.words.read(cx).value())
    }

    /// The mailbox where the emails come from, for somebody who has several.
    fn mailbox_choice(&self, cx: &mut Context<Self>) -> Choice {
        let all = self.mailboxes.ready().map(Vec::as_slice).unwrap_or_default();
        let ids: Vec<Uuid> = all.iter().map(|mailbox| mailbox.id).collect();
        let selected = self.now().from().and_then(|from| ids.iter().position(|id| *id == from.id));
        let options = all.iter().map(|mailbox| mailbox.address.clone().into()).collect();
        let pick = cx.listener(move |this, index: &usize, _, cx| {
            this.mailbox = Some(ids[*index]);
            cx.notify();
        });
        let choice = Choice::new("invite-from", options, selected).label("From");
        choice.on_pick(move |index, window, cx| pick(&index, window, cx))
    }
}

impl Render for Inviting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let line = |words: String| div().text_caption(&style).child(words);
        let content = match self.now().offer() {
            Offer::Nothing => None,
            Offer::Only(words) => Some(div().child(line(words))),
            Offer::Switch { label, is_on, chooses_mailbox, lines } => {
                let change = cx.listener(|this, on: &bool, _, cx| {
                    this.is_on = Some(*on);
                    cx.notify();
                });
                let choice = (!self.is_decided).then(|| {
                    let change = move |on, window: &mut Window, cx: &mut App| change(&on, window, cx);
                    switch("invite", label, is_on, cx, change).into_any_element()
                });
                let from = if chooses_mailbox { Some(self.mailbox_choice(cx)) } else { None };
                // Not only once something is different, or the fields below it would move while somebody types in them.
                let message = is_on.then(|| LongField::new(&self.words, "Message").height(px(56.)));
                let lines = div().flex().flex_col().gap(px(6.)).children(lines.into_iter().map(line));
                let more = smooth("invite-more").children(from.map(|from| div().pt(px(10.)).child(from)));
                let more = more.children(message.map(|message| div().pt(px(10.)).child(message)));
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .children(choice)
                        .child(div().when(!self.is_decided, |this| this.pt(px(6.))).child(lines))
                        .child(more),
                )
            }
        };
        let begins = if self.is_decided { px(0.) } else { px(12.) };
        smooth("inviting").children(content.map(|content| content.pt(begins)))
    }
}

/// Tells the guests of these events what is new for them, or remembers that they need not know. They are one event and
/// what became of a part of it. `meeting` is the chat of the video meeting, whose link the guests get.
pub fn tell(events: Vec<Uuid>, how: TellGuests, meeting: Option<Uuid>, day: Date, cx: &mut App) {
    let Some(event) = events.last().copied() else { return };
    let link = meeting.filter(|_| !how.quietly).map(|chat| meeting_link(chat, true, cx));
    let session = Account::session(cx);
    cx.spawn(async move |cx| {
        let link = match link {
            Some(link) => match link.await {
                Ok(link) => Some(link),
                Err(why) => return cx.update(|cx| not_told(event, day, &why, cx)),
            },
            None => None,
        };
        let (asked, how) = (events.clone(), TellGuests { link, ..how });
        let told = cx.update(|cx| online(cx, async move { session.tell_all_guests(&asked, &how).await })).await;
        cx.update(|cx| match told {
            Ok(guests) => {
                let Some(words) = on_their_way(&guests) else { return };
                gone(words, async move |session| session.stop_telling_all(&events).await, cx);
            }
            Err(error) => {
                let why = failure(&error, cx);
                not_told(event, day, &why, cx);
            }
        });
    })
    .detach();
}

fn not_told(event: Uuid, day: Date, why: &SharedString, cx: &mut App) {
    let open = move |cx: &mut App| {
        go_to_and(CALENDAR.id, move |window, cx| open_event_of(event, day, window, cx), cx);
    };
    went_wrong(format!("The event was saved, but its guests didn't get an email. {why}"), open, cx);
}

/// Asks whether the guests should hear of a change that was not made in the form, if the person has invited any of them.
/// `was` are those who came before it.
pub fn ask(events: Vec<Uuid>, title: String, was: &[Guest], day: Date, cx: &mut App) {
    let me = cx.global::<Account>().me.person.id;
    if !was.iter().any(|guest| guest.invited_by == Some(me)) {
        return;
    }
    let (session, asked) = (Account::session(cx), events.clone());
    let lists = online(cx, async move { session.outdated_guests(&asked).await });
    cx.spawn(async move |cx| {
        // If it cannot be asked now, a notice on Home does it later.
        let Ok(lists) = lists.await else { return };
        let Some((heading, words, yes)) = what_they_miss(&lists, &title) else { return };
        let send = |quietly| {
            let events = events.clone();
            move |cx: &mut App| {
                tell(events.clone(), TellGuests { quietly, ..TellGuests::default() }, None, day, cx);
            }
        };
        cx.update(|cx| {
            // They may have changed it in the small window of the event, which is no page.
            let Some(window) = cx.active_window().or_else(|| window_used_last(cx)) else { return };
            let _ = window.update(cx, |_, window, cx| {
                Sure::either(heading, words, (yes, send(false)), ("Don't send", send(true)), window, cx);
            });
        });
    })
    .detach();
}
