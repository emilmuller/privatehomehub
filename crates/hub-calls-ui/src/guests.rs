//! Meeting links, and the small window that says that someone with such a link wants to join.

use std::{collections::HashSet, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, ClickEvent, ClipboardItem, Context, ElementId, SharedString, Task, WeakEntity, Window, div,
    px,
};
use hub_app::{Reveals, failure, online, reveals, words::until};
use hub_call_in::{Waiting, link_of};
use hub_calls::Stage;
use hub_client::{
    Chats as Client,
    messenger::{Address, ChatKind, ChatView, Wish},
    protocol::chats::Contact,
};
use hub_ui::{ActiveStyle, Avatar, Button, CARD_EDGE, Follows, FormGroup, Icon, Style, StyledText, form_row, smooth};
use uuid::Uuid;

use crate::{
    Calls, going,
    quiet::is_quiet,
    ringing::{in_corner, nobody, open_in_corner},
};

/// How long a button says that it copied something.
const COPIED: Duration = Duration::from_secs(3);

/// Who asks to join, and what became of the window about it.
#[derive(Default)]
pub(crate) struct Door {
    waiting: Vec<Waiting>,
    window: Option<AnyWindowHandle>,
    is_opening: bool,
    /// Those who were heard already.
    heard: HashSet<Uuid>,
    /// Those whom the person does not want to hear of on this device.
    dismissed: HashSet<Uuid>,
}

impl Door {
    pub(crate) fn close(&mut self) -> Option<AnyWindowHandle> {
        self.window.take()
    }
}

impl Calls {
    pub(crate) fn hear_guests(&mut self, waiting: Vec<Waiting>) {
        self.door.waiting = waiting;
        let is_there = |guest: &Uuid| self.door.waiting.iter().any(|it| it.guest == *guest);
        self.door.heard.retain(is_there);
        self.door.dismissed.retain(is_there);
    }

    fn talks_in(&self, chat: Uuid) -> bool {
        self.active().is_some_and(|call| call.chat == chat && matches!(call.stage, Stage::Talking { .. }))
    }

    /// Whoever asks to join a chat.
    pub(crate) fn waiting(&self, chat: Uuid) -> Vec<Waiting> {
        self.door.waiting.iter().filter(|it| it.chat == chat).cloned().collect()
    }

    /// Those whom only this device can tell about: they want to join the call that it is in, or one that nobody is in.
    fn at_door(&self, cx: &App) -> Vec<Waiting> {
        let talking = self.everywhere(cx);
        let is_mine = |it: &&Waiting| {
            let is_empty = !talking.iter().any(|(chat, _)| *chat == it.chat);
            self.talks_in(it.chat) || is_empty && !self.door.dismissed.contains(&it.guest)
        };
        let first = self.door.waiting.iter().find(is_mine).map(|it| it.chat);
        first.map(|chat| self.waiting(chat)).unwrap_or_default()
    }

    /// Makes the sound and the window in the corner fit who is waiting.
    pub(crate) fn see_to_door(&mut self, cx: &mut Context<Self>) {
        let at_door = self.at_door(cx);
        let talks = at_door.first().is_some_and(|it| self.talks_in(it.chat));
        // The window of the call says it, too, as long as somebody looks at it.
        let is_seen = talks && self.window.is_some() && cx.active_window() == self.window;
        let is_wanted = !at_door.is_empty() && (talks || !is_quiet());
        if is_wanted && at_door.iter().fold(false, |new, it| self.door.heard.insert(it.guest) || new) {
            self.caller.knock();
        }
        if !is_wanted || is_seen {
            if let Some(window) = self.door.window.take() {
                cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
            }
        } else if self.door.window.is_none() && !self.door.is_opening {
            self.door.is_opening = true;
            let (calls, kept) = (cx.weak_entity(), cx.weak_entity());
            let above = self.ringing.len();
            let make = move |window: &mut Window, cx: &mut Context<AtDoor>| AtDoor::new(calls, window, cx);
            let keep = move |window: AnyWindowHandle, cx: &mut App| {
                let kept = kept.update(cx, |calls, cx| {
                    calls.door.is_opening = false;
                    let is_wanted = !calls.at_door(cx).is_empty();
                    calls.door.window = is_wanted.then_some(window);
                    is_wanted
                });
                kept.unwrap_or(false)
            };
            cx.defer(move |cx| open_in_corner(above, make, keep, cx));
        }
    }

    /// How many windows are in the corner of the screen.
    pub(crate) fn in_corner(&self) -> usize {
        self.ringing.len() + usize::from(self.door.window.is_some() || self.door.is_opening)
    }

    /// Lets guests in or not.
    pub(crate) fn decide(&self, guests: &[Uuid], is_in: bool) {
        for guest in guests {
            if is_in { self.caller.admit(*guest) } else { self.caller.remove(*guest) }
        }
    }
}

/// `Maria wants to join`, `Maria and Jonas want to join` or `Maria and 2 others want to join`.
pub(crate) fn who_wants_to_join(waiting: &[Waiting]) -> String {
    match waiting {
        [] => String::new(),
        [one] => format!("{} wants to join", one.name),
        [one, two] => format!("{} and {} want to join", one.name, two.name),
        [one, more @ ..] => format!("{} and {} others want to join", one.name, more.len()),
    }
}

/// The small window about whoever wants to join.
struct AtDoor {
    calls: WeakEntity<Calls>,
    _follows: Follows,
}

impl AtDoor {
    fn new(calls: WeakEntity<Calls>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if let Some(calls) = calls.upgrade() {
            cx.observe(&calls, |_, _, cx| cx.notify()).detach();
        }
        Self { calls, _follows: Style::follow_system(window, cx) }
    }
}

impl Render for AtDoor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let Some(calls) = self.calls.upgrade() else { return div() };
        let calls = calls.read(cx);
        let waiting = calls.at_door(cx);
        let Some(first) = waiting.first() else { return div() };
        let (chat, talks) = (first.chat, calls.talks_in(first.chat));
        let title = calls.chat(chat).map(|chat| chat.title.clone()).unwrap_or_default();
        let guests: Vec<Uuid> = waiting.iter().map(|it| it.guest).collect();
        let decide = |is_in: bool| {
            let guests = guests.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                let _ = this.calls.update(cx, |calls, _| calls.decide(&guests, is_in));
            })
        };
        let buttons = div().flex().flex_none().gap(px(8.));
        let buttons = if talks {
            buttons
                .child(Button::new("deny", "Deny").on_click(decide(false)))
                .child(Button::new("admit", "Admit").primary().on_click(decide(true)))
        } else {
            let dismiss = cx.listener({
                let guests = guests.clone();
                move |this, _: &ClickEvent, _, cx| {
                    let _ = this.calls.update(cx, |calls, cx| {
                        calls.door.dismissed.extend(guests.iter().copied());
                        cx.notify();
                    });
                }
            });
            let join = Button::new("join", "Join").primary().on_click(move |_, _, cx| meet(chat, true, cx));
            buttons.child(Button::new("dismiss", "Dismiss").on_click(dismiss)).child(join)
        };
        // Everybody in the call hears who it is, so there is nothing to hide from them.
        if !talks && reveals(cx) == Reveals::Nothing {
            let words =
                div().text_caption(&style).text_color(style.colors.text_secondary).child("Someone wants to join");
            let face = nobody(Icon::Named("video-call"), px(48.));
            return in_corner(face, "Meeting".into(), words, buttons.into_any_element(), cx);
        }
        let words = match waiting.as_slice() {
            [_] => "Wants to join".to_owned(),
            [_, more @ ..] => format!("And {} more want to join", more.len()),
            [] => String::new(),
        };
        let words = div()
            .text_caption(&style)
            .text_color(style.colors.text_secondary)
            .child(div().truncate().child(words))
            .child(div().truncate().child(title));
        let face = Avatar::new(first.name.clone()).size(px(48.));
        in_corner(face, first.name.clone(), words, buttons.into_any_element(), cx)
    }
}

/// Begins a meeting in a chat, or joins the call that goes on there. Nobody's device rings.
pub fn meet(chat: Uuid, video: bool, cx: &mut App) {
    let Some(calls) = Calls::here(cx) else { return };
    let video = going(chat, cx).map_or(video, |going| going.video && video);
    calls.read(cx).caller.meet(chat, video);
}

/// What guests read before they join. A chat with one other person is called after them, which says nothing to a guest.
fn title_for_guests(chat: &ChatView) -> String {
    if chat.kind == ChatKind::Group { chat.title.clone() } else { String::new() }
}

/// Whether this person is in the chat of a meeting.
pub fn can_join(chat: Uuid, cx: &App) -> bool {
    Calls::here(cx).is_some_and(|calls| calls.read(cx).chat(chat).is_some_and(|chat| !chat.gone))
}

/// Starts a chat for a meeting that somebody plans. `people` are who it is for, or everybody at home if there are none.
pub fn plan_meeting(title: &str, emoji: &str, people: Option<&[Uuid]>, cx: &App) -> Option<Uuid> {
    let calls = Calls::here(cx)?;
    let client = &calls.read(cx).client;
    let others = who_comes(client, people);
    let chat = client.start(ChatKind::Group, title, emoji, &others, false);
    chat.inspect_err(|error| tracing::warn!(%error, "a meeting has no chat")).ok()
}

/// The event of a meeting has another name, or more people come. Nobody is removed, because they may have the link.
pub fn change_meeting(chat: Uuid, before: &str, title: &str, people: Option<&[Uuid]>, cx: &App) {
    let Some(calls) = Calls::here(cx) else { return };
    let calls = calls.read(cx);
    let Some(view) = calls.chat(chat).filter(|chat| !chat.gone) else { return };
    let mut wishes = Vec::new();
    if before != title && view.title == before {
        wishes.push(Wish::Rename(title.into()));
        let (guests, title) = (calls.phone.guests.clone(), title.to_owned());
        online(cx, async move {
            if let Err(error) = guests.rename(chat, &title).await {
                tracing::warn!(%error, "guests see the old name of a meeting");
            }
        })
        .detach();
    }
    if people.is_some() {
        let mut new = who_comes(&calls.client, people);
        new.retain(|who| view.member(*who).is_none());
        wishes.extend((!new.is_empty()).then_some(Wish::Add(new)));
    }
    for wish in wishes {
        if let Err(error) = calls.client.change(chat, wish) {
            tracing::warn!(%error, "the chat of a meeting stays as it was");
        }
    }
}

fn who_comes(client: &Client, people: Option<&[Uuid]>) -> Vec<Address> {
    let view = client.view().borrow().clone();
    let me = client.me();
    let comes = |contact: &&Contact| {
        let is_meant = match people {
            Some(people) => contact.person.is_some_and(|person| people.contains(&person)),
            None => contact.address.home == me.home,
        };
        is_meant && !contact.is_ai() && contact.identity.is_some() && contact.address != me
    };
    view.contacts.iter().filter(comes).map(|contact| contact.address).collect()
}

/// The meeting link of a chat, which is created if there is none. One that is `planned` works during the events of the
/// meeting, and any other for a day.
pub fn meeting_link(chat: Uuid, planned: bool, cx: &mut App) -> Task<Result<String, SharedString>> {
    let calls = Calls::here(cx).map(|calls| (calls.read(cx).phone.guests.clone(), calls.read(cx).chat(chat)));
    let Some((guests, Some(view))) = calls else {
        return Task::ready(Err("Couldn't create the link. Try again in a moment.".into()));
    };
    let title = title_for_guests(&view);
    let made = online(cx, async move { guests.link(chat, &title, planned).await });
    cx.spawn(async move |cx| {
        let made = made.await;
        cx.update(|cx| made.map_err(|error| failure(&error, cx)))
    })
}

/// Copies the meeting link of a chat, see [`meeting_link`].
pub fn copy_link(chat: Uuid, planned: bool, cx: &mut App) -> Task<Result<(), SharedString>> {
    let link = meeting_link(chat, planned, cx);
    cx.spawn(async move |cx| {
        let link = link.await?;
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(link)));
        Ok(())
    })
}

/// Turns the meeting link of a chat off. Guests who are in the call stay.
pub fn turn_off_link(chat: Uuid, cx: &mut App) -> Task<Result<(), SharedString>> {
    let Some(guests) = Calls::here(cx).map(|calls| calls.read(cx).phone.guests.clone()) else {
        return Task::ready(Ok(()));
    };
    let done = online(cx, async move { guests.turn_off(chat).await });
    cx.spawn(async move |cx| {
        let done = done.await;
        cx.update(|cx| done.map_err(|error| failure(&error, cx)))
    })
}

/// Whether a chat has a meeting link that works.
pub fn has_link(chat: &ChatView) -> bool {
    link_of(chat).is_some()
}

#[derive(Default)]
struct Link {
    is_busy: bool,
    is_copied: bool,
    trouble: Option<SharedString>,
}

/// The meeting link of a chat, to copy it or to turn it off.
#[derive(IntoElement)]
pub struct MeetingLink {
    chat: Uuid,
    /// Whether there is one, and until when it works.
    link: Option<Option<jiff::Timestamp>>,
    planned: bool,
}

impl MeetingLink {
    pub fn new(chat: &ChatView) -> Self {
        Self { chat: chat.id, link: link_of(chat).map(|link| link.until), planned: false }
    }

    /// For a meeting in the calendar. `None` for people who are not in its chat.
    pub fn planned(chat: Uuid, cx: &App) -> Option<Self> {
        let chat = Calls::here(cx)?.read(cx).chat(chat).filter(|chat| !chat.gone)?;
        Some(Self { planned: true, ..Self::new(&chat) })
    }
}

impl Link {
    fn copy(&mut self, chat: Uuid, planned: bool, cx: &mut Context<Self>) {
        self.act(copy_link(chat, planned, cx), true, cx);
    }

    fn turn_off(&mut self, chat: Uuid, cx: &mut Context<Self>) {
        self.act(turn_off_link(chat, cx), false, cx);
    }

    fn act(&mut self, act: Task<Result<(), SharedString>>, copies: bool, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        *self = Self { is_busy: true, ..Self::default() };
        cx.spawn(async move |this, cx| {
            let done = act.await;
            this.update(cx, |this, cx| {
                (this.is_busy, this.is_copied, this.trouble) = (false, copies && done.is_ok(), done.err());
                cx.notify();
            })?;
            cx.background_executor().timer(COPIED).await;
            this.update(cx, |this, cx| {
                this.is_copied = false;
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl RenderOnce for MeetingLink {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { chat, link, planned } = self;
        let style = cx.style();
        let c = &style.colors;
        let state = window.use_keyed_state((ElementId::Uuid(chat), "meeting-link"), cx, |_, _| Link::default());
        let Link { is_busy, is_copied, ref trouble } = *state.read(cx);
        let trouble = trouble.clone();
        let words = match link {
            Some(Some(end)) => format!("Anyone with the link can ask to join until {}.", until(end)),
            Some(None) => "Anyone with the link can ask to join during the event.".to_owned(),
            None => "Invite people without an account. They join from a browser once someone admits them.".to_owned(),
        };
        let (icon, label) = if is_copied { (Icon::Check, "Copied") } else { (Icon::Link, "Copy link") };
        let (copies, turns_off) = (state.clone(), state);
        let copy = Button::new("copy-meeting-link", label)
            .icon(icon)
            .busy(is_busy)
            .on_click(move |_, _, cx| copies.update(cx, |link, cx| link.copy(chat, planned, cx)));
        let join = planned.then(|| {
            let join = Button::new("join-meeting", "Join").icon(Icon::Named("video-call")).primary();
            join.on_click(move |_, _, cx| meet(chat, true, cx))
        });
        let turn_off = link.is_some().then(|| {
            Button::new("turn-off-meeting-link", "Turn off")
                .disabled(is_busy)
                .on_click(move |_, _, cx| turns_off.update(cx, |link, cx| link.turn_off(chat, cx)))
        });
        let trouble = trouble.map(|trouble| div().text_caption(&style).text_color(c.critical).child(trouble));
        let buttons = div().flex().flex_wrap().gap(px(8.)).children(join).child(copy).children(turn_off);
        if !planned {
            let trouble = trouble.map(|trouble| trouble.px(CARD_EDGE).pb(px(9.)));
            return FormGroup::new()
                .child(form_row("Meeting link", buttons, cx))
                .child(smooth("meeting-link-trouble").children(trouble))
                .note(words)
                .into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().text_caption(&style).text_color(c.text_secondary).child(words))
            .child(buttons)
            .child(smooth("meeting-link-trouble").in_gap(px(8.)).children(trouble))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_who_wants_to_join() {
        let named = |names: &[&str]| {
            let one = |name: &&str| Waiting { chat: Uuid::nil(), guest: Uuid::now_v7(), name: (*name).into() };
            who_wants_to_join(&names.iter().map(one).collect::<Vec<_>>())
        };
        assert_eq!(named(&["Maria"]), "Maria wants to join");
        assert_eq!(named(&["Maria", "Jonas"]), "Maria and Jonas want to join");
        assert_eq!(named(&["Maria", "Jonas", "Ada"]), "Maria and 2 others want to join");
    }
}
