//! The whole page: chats on the left, the open one in the middle, and what there is to know about it on the right.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, FontWeight, MouseButton, MouseDownEvent, Pixels,
    Role, SharedString, Stateful, Subscription, Task, Window, div, px,
};
use hub_app::{
    BRING, Hit, HomeAssistant, HubIs, Sign, Thing, go_to, go_to_and, keep_in, now_showing, own_window, show, show_and,
};
use hub_chat_ui::{Assistant, Back, ComeForward, days::short_time};
use hub_client::{
    messenger::{Address, Body, ChatKind, ChatView, MemberRole, Message},
    protocol::{HubKey, ai::ConversationState},
};
use hub_ui::{
    ActiveStyle, Beside, Button, Edge, Field, Icon, Kind, Notice, Picked, Portrait, StyledText, Tone, Toolbar, badge,
    motion::Rise, open_menu, page_width, progress_ring, screen, side, side_title, side_width, to_go_to,
};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    MESSAGES,
    chats::Chats,
    conversation::Conversation,
    details::{self, details},
    faces::{ai_face, face, others},
    glance::last_words,
    old::{self, OldChats, OldTalk, old_face},
    rows::{first_name, in_short},
    start::NewChat,
};

const LIST_WIDTH: f32 = 292.;
/// What a conversation needs before something stands beside it.
const LEAST: f32 = 360.;
/// With less over a chat, its tools say less, so that its name keeps its room.
const ROOM_FOR_WORDS: f32 = 640.;
/// With even less, what the list can do as well is left to it.
const ROOM_FOR_TOOLS: f32 = 540.;
/// With less room than this there is only the list.
const NARROW: Pixels = px(700.);

/// What is next to the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Chat(Uuid),
    /// One from another app.
    Old(Uuid),
    /// The assistant, with the topic that is shown on its own.
    Assistant(Option<Uuid>),
}

/// Stands before a [`Spot`] in the keys of windows. A chat without it has the window for itself.
const IN: &str = "in:";
const WITH_ASSISTANT: &str = "assistant";

impl Spot {
    fn from_key(key: &str) -> Option<Self> {
        let place = key.strip_prefix(IN)?;
        if let Some(old) = old::from_key(place) {
            return Some(Self::Old(old));
        }
        match place.strip_prefix(WITH_ASSISTANT) {
            Some("") => Some(Self::Assistant(None)),
            Some(topic) => Some(Self::Assistant(Some(topic.strip_prefix(':')?.parse().ok()?))),
            None => Some(Self::Chat(place.parse().ok()?)),
        }
    }

    fn key(self) -> String {
        match self {
            Self::Chat(id) => format!("{IN}{id}"),
            Self::Old(id) => format!("{IN}{}", old::key_of(id)),
            Self::Assistant(None) => format!("{IN}{WITH_ASSISTANT}"),
            Self::Assistant(Some(topic)) => format!("{IN}{WITH_ASSISTANT}:{topic}"),
        }
    }
}

/// The key of the page with this next to the list.
fn whole(spot: Option<Spot>) -> SharedString {
    match spot {
        Some(spot) => format!("{}:{}", MESSAGES.id, spot.key()).into(),
        None => MESSAGES.id.into(),
    }
}

/// Whether a window with this key has the list of all chats.
pub fn is_whole(key: &str) -> bool {
    let place = key.strip_prefix(MESSAGES.id);
    place.is_some_and(|place| place.is_empty() || place.strip_prefix(':').is_some_and(|place| place.starts_with(IN)))
}

pub struct Messages {
    chats: Entity<Chats>,
    open: Option<Entity<Conversation>>,
    /// The one from another app that is shown instead.
    old: Option<Entity<OldTalk>>,
    old_chats: Entity<OldChats>,
    /// They are out of the way at first.
    shows_old: bool,
    /// Those that were opened since the app started, so that going back to one is instant.
    known: HashMap<Uuid, Entity<Conversation>>,
    /// The one this window is for. It shows nothing else then.
    only: Option<Uuid>,
    /// The chat with the assistant, first in the list.
    assistant: Option<Entity<Assistant>>,
    /// Whether it is the open one.
    is_with_assistant: bool,
    search: Entity<InputState>,
    shows_details: bool,
    /// There is only room for the list, so chats open in windows next to it.
    is_narrow: bool,
    /// What somebody left here, while the chats are still being opened.
    back_to: Option<Spot>,
    /// What the window knows that this shows.
    told: Option<Spot>,
    _changes: Vec<Subscription>,
}

impl Messages {
    /// The page in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        Self::back_to(None, window, cx)
    }

    /// The same, as somebody left it.
    fn back_to(spot: Option<Spot>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| {
            let mut this = Self::new(None, window, cx);
            (this.back_to, this.told) = (spot, spot);
            this.come_back(window, cx);
            this
        })
    }

    fn new(only: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let chats = Chats::of(cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let old_chats = OldChats::of(cx);
        let mut changes = vec![
            cx.observe_in(&chats, window, |this, _, window, cx| {
                this.come_back(window, cx);
                cx.notify();
            }),
            cx.observe_in(&old_chats, window, |this, _, window, cx| {
                this.come_back(window, cx);
                cx.notify();
            }),
            // Nobody can be called without the hub.
            cx.observe_global::<HubIs>(|_, cx| cx.notify()),
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        let assistant = only.is_none().then(|| Assistant::of(window, cx));
        if let Some(assistant) = &assistant {
            changes.push(cx.observe(assistant, |_, _, cx| cx.notify()));
            assistant.update(cx, |assistant, cx| assistant.get_ready(cx));
            changes.push(cx.subscribe(assistant, |this, _, _: &ComeForward, cx| {
                this.back_to = None;
                this.is_with_assistant = true;
                cx.notify();
            }));
        }
        let mut this = Self {
            chats,
            open: None,
            old: None,
            old_chats,
            shows_old: false,
            known: HashMap::new(),
            only,
            assistant,
            is_with_assistant: false,
            search,
            shows_details: false,
            is_narrow: page_width(window, cx) < NARROW,
            back_to: None,
            told: None,
            _changes: changes,
        };
        if let Some(only) = only {
            this.show(only, window, cx);
            // Its name may change, or arrive only now.
            cx.observe_in(&this.chats.clone(), window, move |_, _, window, cx| {
                let (title, sign) = (title_of(only, cx), sign_of(only, cx));
                now_showing(window_of(only), title, sign, window, cx);
            })
            .detach();
        }
        this
    }

    pub fn chats(&self) -> &Entity<Chats> {
        &self.chats
    }

    /// What is next to the list now.
    fn spot(&self, cx: &App) -> Option<Spot> {
        if self.back_to.is_some() {
            return self.back_to;
        }
        if self.is_with_assistant {
            return Some(Spot::Assistant(self.assistant.as_ref()?.read(cx).topic(cx)));
        }
        let old = self.old.as_ref().map(|old| Spot::Old(old.read(cx).id));
        old.or_else(|| Some(Spot::Chat(self.open.as_ref()?.read(cx).id)))
    }

    /// Opens what somebody left here, as soon as it is there. Whoever has gone on to something else stays with that.
    fn come_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spot) = self.back_to else { return };
        let chats = self.chats.read(cx);
        let (is_there, may_come) = match spot {
            // A device that is new here gets them one after the other.
            Spot::Chat(id) => (chats.view().chat(id).is_some(), !chats.view().online && chats.trouble().is_none()),
            Spot::Old(id) => (self.old_chats.read(cx).has(id), self.old_chats.read(cx).is_loading()),
            Spot::Assistant(_) => (true, false),
        };
        if !is_there && may_come {
            return;
        }
        self.back_to = None;
        if !is_there {
            return;
        }
        // They may be typing somewhere else by now.
        let is_free = window.focused(cx).is_none();
        match spot {
            Spot::Chat(id) => self.put(id, is_free && !self.is_narrow, window, cx),
            Spot::Old(id) => self.old = Some(cx.new(|cx| OldTalk::new(id, true, cx))),
            Spot::Assistant(topic) => {
                self.is_with_assistant = true;
                if let (Some(topic), Some(assistant)) = (topic, &self.assistant) {
                    assistant.update(cx, |assistant, cx| assistant.show(topic, cx));
                }
            }
        }
    }

    fn show(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_narrow && self.only.is_none() {
            return open_apart(id, cx);
        }
        self.put(id, true, window, cx);
    }

    /// Puts a chat next to the list. `writes` if somebody wants to write in it.
    fn put(&mut self, id: Uuid, writes: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.back_to = None;
        let is_open = self.old.take().is_none() && self.open.as_ref().is_some_and(|open| open.read(cx).id == id);
        let conversation = match self.known.get(&id) {
            Some(known) => {
                if !is_open {
                    known.update(cx, Conversation::arrive);
                }
                known.clone()
            }
            None => {
                let chats = self.chats.clone();
                let new = cx.new(|cx| Conversation::new(id, chats, window, cx));
                self.known.insert(id, new.clone());
                new
            }
        };
        if writes {
            conversation.read(cx).composer.clone().update(cx, |composer, cx| composer.focus(window, cx));
        }
        self.is_with_assistant = false;
        self.open = Some(conversation);
        cx.notify();
    }

    fn show_assistant(&mut self, topic: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(assistant) = &self.assistant else { return };
        assistant.update(cx, |assistant, cx| {
            match topic {
                Some(topic) => assistant.show(topic, cx),
                None => assistant.show_all(cx),
            }
            assistant.write(window, cx);
        });
    }

    fn show_old(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.is_narrow {
            if let Some(thing) = old::thing(&old::key_of(id), cx) {
                show(thing, cx);
            }
            return;
        }
        self.back_to = None;
        self.is_with_assistant = false;
        let is_open = self.old.as_ref().is_some_and(|old| old.read(cx).id == id);
        if !is_open {
            self.old = Some(cx.new(|cx| OldTalk::new(id, true, cx)));
        }
        cx.notify();
    }

    pub fn start(&mut self, with: Vec<Address>, window: &mut Window, cx: &mut Context<Self>) {
        let (this, here) = (cx.weak_entity(), window.window_handle());
        let started = move |chat: Uuid, cx: &mut App| {
            let _ = here.update(cx, |_, window, cx| this.update(cx, |this, cx| this.show(chat, window, cx)));
        };
        NewChat::ask(with, started, window, cx);
    }

    // Drawing

    fn list(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let words = self.search.read(cx).value().trim().to_lowercase();
        let view = self.chats.read(cx).view().clone();
        let now = ZonedDateTime::now();
        let selected = self.open.as_ref().filter(|_| !self.is_narrow && !self.is_with_assistant && self.old.is_none());
        let selected = selected.map(|open| open.read(cx).id);
        let mut lines: Vec<AnyElement> = Vec::new();
        lines.extend(self.assistant_line(&words, &now, cx));
        for chat in &view.chats {
            let found = (!words.is_empty()).then(|| find(chat, &words));
            if matches!(found, Some(None)) {
                continue;
            }
            lines.push(self.line(chat, found.flatten(), selected, &now, cx));
        }
        lines.extend(self.old_lines(&words, &now, cx));
        let is_empty = lines.is_empty();
        let new = Button::icon_only("new-chat", Icon::Compose, "New chat")
            .on_click(cx.listener(|this, _, window, cx| this.start(Vec::new(), window, cx)));
        let title = match self.is_narrow {
            true => Toolbar::new(MESSAGES.name).bare().right(new).into_any_element(),
            false => side_title(MESSAGES.name, new, window, cx).into_any_element(),
        };
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(title)
            .child(
                div()
                    .flex_none()
                    .px(px(10.))
                    .pb(px(8.))
                    .child(Field::new(&self.search, "Search in your chats").bare().icon(Icon::Search)),
            )
            .child(
                div()
                    .id("chats")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(6.))
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .children(lines)
                    .when(is_empty && !words.is_empty(), |this| {
                        this.child(div().p(px(16.)).text_center().text_caption(&style).child("Nobody said that"))
                    }),
            );
        if self.is_narrow {
            return content.bg(style.colors.side).into_any_element();
        }
        side("chats-list", Edge::Left, LIST_WIDTH, content, cx).into_any_element()
    }

    /// Chats from other apps, under one line that opens them. Whoever looks for something sees them right away.
    fn old_lines(&self, words: &str, now: &ZonedDateTime, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let all = self.old_chats.read(cx).all().to_vec();
        let found: Vec<_> = all.iter().filter(|chat| chat.title.to_lowercase().contains(words)).collect();
        if found.is_empty() {
            return Vec::new();
        }
        let is_open = self.shows_old || !words.is_empty();
        let head = div()
            .id("from-before")
            .role(Role::Button)
            .aria_label("Chats from other apps")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(34.))
            .mt(px(8.))
            .px(px(9.))
            .rounded(style.metrics.control_radius)
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.shows_old = !this.shows_old;
                cx.notify();
            }))
            .child((if is_open { Icon::ChevronDown } else { Icon::ChevronRight }).size(px(14.)))
            .child(div().flex_1().text_caption(&style).font_weight(FontWeight::SEMIBOLD).child("From before"))
            .child(div().text_caption(&style).text_color(c.text_tertiary).child(all.len().to_string()))
            .text_color(c.text_secondary);
        let mut lines = vec![head.into_any_element()];
        if !is_open {
            return lines;
        }
        let selected =
            self.old.as_ref().filter(|_| !self.is_narrow && !self.is_with_assistant).map(|old| old.read(cx).id);
        for chat in found {
            let id = chat.id;
            let is_selected = selected == Some(id);
            let line = div()
                .id(ElementId::Uuid(id))
                .role(Role::Tab)
                .aria_label(chat.title.clone())
                .aria_selected(is_selected)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(46.))
                .px(px(9.))
                .map(|this| to_go_to(this, is_selected, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.show_old(id, cx)))
                .child(old_face(chat, px(30.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_body(&style).child(chat.title.clone()))
                        .child(div().truncate().text_caption(&style).child(chat.service.clone())),
                )
                .children(chat.last().map(|last| {
                    div().flex_none().text_size(px(11.)).text_color(c.text_tertiary).child(short_time(last, now))
                }));
            lines.push(line.into_any_element());
        }
        lines
    }

    fn line(
        &self,
        chat: &Arc<ChatView>,
        found: Option<String>,
        selected: Option<Uuid>,
        now: &ZonedDateTime,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = chat.id;
        let writers = self.chats.read(cx).writers(chat);
        let words = match (writers.as_slice(), found) {
            (_, Some(found)) => found,
            ([writer], _) => format!("{} is writing…", first_name(&writer.name)),
            ([_, ..], _) => "Several are writing…".into(),
            _ => last_words(chat).unwrap_or_else(|| "Say hello".into()),
        };
        let entry = Entry {
            title: chat.title.clone().into(),
            words: words.into(),
            at: Some(chat.at),
            unread: chat.unread,
            is_lively: !writers.is_empty(),
            is_selected: selected == Some(id),
        };
        entry
            .draw(ElementId::Uuid(id), face(chat, px(36.), cx), now, cx)
            .when(chat.gone, |this| this.opacity(0.55))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| match event.click_count() {
                2 => open_apart(id, cx),
                _ => this.show(id, window, cx),
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                    let options = vec![
                        Picked::from("Open").icon(Icon::Comment),
                        Picked::from("Open in its own window").icon(Icon::Apart),
                    ];
                    let this = cx.weak_entity();
                    let pick = move |index: usize, window: &mut Window, cx: &mut App| match index {
                        0 => drop(this.update(cx, |this, cx| this.show(id, window, cx))),
                        _ => open_apart(id, cx),
                    };
                    open_menu(event.position, options, pick, window, cx);
                }),
            )
            .into_any_element()
    }

    /// The assistant is somebody to write to like the others, and always the first. While somebody searches it is there
    /// when one of its topics has the words in its name.
    fn assistant_line(&self, words: &str, now: &ZonedDateTime, cx: &mut Context<Self>) -> Option<AnyElement> {
        let assistant = self.assistant.as_ref()?.read(cx);
        let found = match words.is_empty() {
            true => None,
            false => Some(assistant.topic_called(words).or_else(|| {
                let is_it = HomeAssistant::name(cx).to_lowercase().contains(words);
                is_it.then(|| (None, assistant.last_words(cx).map(|(words, _)| words).unwrap_or_default()))
            })?),
        };
        let topic = found.as_ref().and_then(|(topic, _)| *topic);
        let last = assistant.last_words(cx);
        let busy = assistant.at_hand().map(|topic| topic.state == ConversationState::Working);
        let words: SharedString = match (found, busy, &last) {
            (Some((_, found)), ..) => found,
            (_, Some(true), _) => "Is working on it…".into(),
            (_, Some(false), _) => "Has a question for you".into(),
            (_, _, Some((words, _))) => words.clone(),
            _ => "Ask me anything".into(),
        };
        let entry = Entry {
            title: HomeAssistant::name(cx),
            words,
            at: last.map(|(_, at)| at),
            // A question waits like something that nobody read.
            unread: assistant.unread().max(usize::from(busy == Some(false))),
            is_lively: busy == Some(true),
            is_selected: self.is_with_assistant && !self.is_narrow,
        };
        let line = entry
            .draw("assistant".into(), ai_face(0, px(36.), busy == Some(true), cx), now, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.show_assistant(topic, window, cx)));
        Some(line.into_any_element())
    }

    fn header(&self, chat: &ChatView, room: Pixels, cx: &mut Context<Self>) -> Toolbar {
        let style = cx.style();
        let c = &style.colors;
        let names: Vec<&str> = others(chat).map(|member| first_name(&member.name)).collect();
        let words = match (names.len(), chat.gone) {
            (_, true) if chat.kind == ChatKind::Direct => "Not connected any more".to_owned(),
            (_, true) => "You are not in it any more".to_owned(),
            (2.., _) => names.join(", "),
            _ => "Sealed. Only the two of you can read it".to_owned(),
        };
        // Whose hub it goes to is the first thing to know about somebody who lives elsewhere.
        let home = others(chat).next().filter(|_| names.len() < 2 && !chat.gone).and_then(|other| other.home.as_ref());
        let has_ai = chat.has_ai();
        let going = hub_calls_ui::going(chat.id, cx);
        // Next to the call, the face alone says it, so that the name of the chat keeps its room.
        let has_words = going.is_none() && room >= px(ROOM_FOR_WORDS);
        let ai = has_ai.then(|| {
            div()
                .id("ai-is-here")
                .role(Role::Button)
                .aria_label(format!("{} takes part in this chat", HomeAssistant::begins(cx)))
                .flex()
                .items_center()
                .gap(px(7.))
                .h(px(26.))
                .pl(px(9.))
                .pr(px(if has_words { 11. } else { 9. }))
                .rounded_full()
                .bg(c.selected)
                .border_1()
                .border_color(c.selected_border)
                .cursor_pointer()
                .hover(|this| this.border_color(c.accent))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shows_details = !this.shows_details;
                    cx.notify();
                }))
                .child(HomeAssistant::face("header-light", px(16.), cx))
                .children(has_words.then(|| {
                    let words = format!("{} is here", HomeAssistant::begins(cx));
                    div().text_caption(&style).text_color(c.text).child(words)
                }))
        });
        let words = if has_ai && names.len() < 2 && !chat.gone {
            format!("Sealed. The two of you and {} can read it", HomeAssistant::called(cx))
        } else {
            words
        };
        let words = home.map_or(words.clone(), |home| format!("{home} · {words}"));
        let id = chat.id;
        let about = if self.shows_details { "Hide the details" } else { "About this chat" };
        let mut toolbar =
            Toolbar::new(chat.title.clone()).sign(div().pr(px(4.)).child(face(chat, px(28.), cx))).detail(words);
        let now = Timestamp::now();
        let live = chat.messages.iter().rev().filter(
            |message| matches!(&message.body, Body::Location { sharing, .. } if sharing.can_see && !sharing.is_over(now)),
        );
        let live: Vec<&Message> = live.collect();
        if let [newest, ..] = live.as_slice() {
            let name = match live.as_slice() {
                [one] if one.is_mine => "You share where you are".to_owned(),
                [one] => format!("{} shares where they are", first_name(&one.name)),
                more => format!("{} share where they are", more.len()),
            };
            let newest = newest.id;
            let lead = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                if let Some(open) = &this.open {
                    open.update(cx, |open, cx| open.lead_to(newest, cx));
                }
            });
            let button = Button::icon_only("live-locations", Icon::Named("place"), name).on_click(lead);
            toolbar = toolbar.right(div().text_color(c.waiting_text).child(button));
        }
        if let Some(ai) = ai {
            toolbar = toolbar.right(div().pr(px(6.)).child(ai));
        }
        if let Some(going) = going {
            let people = if going.people == 1 { "1 person".to_owned() } else { format!("{} people", going.people) };
            let words = match room >= px(ROOM_FOR_WORDS) {
                true if going.is_here => "You are in the call".to_owned(),
                true => format!("Join the call · {people}"),
                false if going.is_here => "In the call".to_owned(),
                false => "Join".to_owned(),
            };
            let green = hub_calls_ui::GREEN;
            toolbar = toolbar.right(
                div()
                    .id("join")
                    .role(Role::Button)
                    .aria_label(words.clone())
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .h(px(26.))
                    .pl(px(9.))
                    .pr(px(11.))
                    .rounded_full()
                    .bg(green.opacity(0.14))
                    .border_1()
                    .border_color(green.opacity(0.4))
                    .cursor_pointer()
                    .hover(|this| this.border_color(green))
                    .on_click(move |_, _, cx| hub_calls_ui::call(id, false, cx))
                    .child(
                        Icon::Named(if going.video { "video-call" } else { "call" })
                            .size(px(16.))
                            .plain()
                            .text_color(green),
                    )
                    .child(div().text_caption(&style).text_color(c.text).child(words)),
            );
        } else if hub_calls_ui::can_call(chat, cx) {
            toolbar = toolbar
                .right(
                    Button::icon_only("call", Icon::Named("call"), "Call")
                        .on_click(move |_, _, cx| hub_calls_ui::call(id, false, cx)),
                )
                .right(
                    Button::icon_only("video-call", Icon::Named("video-call"), "Video call")
                        .on_click(move |_, _, cx| hub_calls_ui::call(id, true, cx)),
                );
        }
        if self.only.is_none() {
            let apart = Button::icon_only("apart", Icon::Apart, "Open in its own window")
                .on_click(move |_, _, cx| open_apart(id, cx));
            toolbar = toolbar.inner();
            if room >= px(ROOM_FOR_TOOLS) {
                toolbar = toolbar.right(apart);
            }
        }
        toolbar.right(Button::icon_only("details-button", Icon::Named("properties"), about).on_click(cx.listener(
            |this, _, _, cx| {
                this.shows_details = !this.shows_details;
                cx.notify();
            },
        )))
    }

    /// Nothing is open, or there is nothing yet.
    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let chats = self.chats.read(cx);
        if let Some(words) = chats.trouble() {
            return div()
                .p(px(40.))
                .child(Notice::new(Tone::Critical, "Your chats cannot be opened").text(words))
                .into_any_element();
        }
        if !chats.is_open() || self.back_to.is_some() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(progress_ring("opening", px(30.), cx))
                .into_any_element();
        }
        let is_new = chats.view().chats.is_empty() && self.old_chats.read(cx).all().is_empty();
        let me = chats.me();
        let contacts = chats.view().contacts.clone();
        let my_home = me.map(|me| me.home);
        let people = contacts
            .iter()
            .filter(|contact| !contact.is_ai() && Some(contact.address) != me && contact.identity.is_some())
            .take(6)
            .enumerate()
            .map(|(turn, contact)| {
                let address = contact.address;
                let start = cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, window, cx| {
                    match direct(this.chats.read(cx), address) {
                        Some(chat) => this.show(chat, window, cx),
                        None => this.start(vec![address], window, cx),
                    }
                });
                let portrait = Portrait::new(
                    ElementId::Uuid(address.mark()),
                    contact.name.clone(),
                    first_name(&contact.name).to_owned(),
                    start,
                )
                .of(contact.person);
                let portrait = match my_home == Some(address.home) {
                    true => portrait,
                    false => portrait.note(contact.home.clone()),
                };
                div().child(portrait).rise(("portrait", turn), turn + 1)
            });
        let people: Vec<_> = people.collect();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(div().relative().text_title(&style).child("Who do you want to talk to?"))
            .child(
                div()
                    .relative()
                    .mt(px(8.))
                    .px(px(24.))
                    .text_center()
                    .text_body(&style)
                    .text_size(px(15.))
                    .text_color(style.colors.text_secondary)
                    .child("What you write to somebody is sealed. Only they can read it, not even the hub."),
            )
            .child(div().relative().mt(px(26.)).flex().flex_wrap().justify_center().gap(px(10.)).children(people))
            .child(
                div().relative().mt(px(26.)).child(
                    Button::new("start-group", "Start a group")
                        .icon(Icon::People)
                        .on_click(cx.listener(|this, _, window, cx| this.start(Vec::new(), window, cx))),
                ),
            )
            .when(is_new, |this| {
                let bring = Button::new("bring", "Bring old chats along").kind(Kind::Subtle);
                let bring = bring.icon(Icon::Named("package")).on_click(|_, _, cx| go_to(BRING, cx));
                this.child(div().relative().mt(px(8.)).child(bring))
            })
            .into_any_element()
    }
}

/// One chat in the list.
struct Entry {
    title: SharedString,
    /// What was said last, or what goes on.
    words: SharedString,
    at: Option<jiff::Timestamp>,
    unread: usize,
    is_lively: bool,
    is_selected: bool,
}

impl Entry {
    fn draw(self, id: ElementId, face: AnyElement, now: &ZonedDateTime, cx: &App) -> Stateful<Div> {
        let style = cx.style();
        let c = &style.colors;
        let is_new = self.unread > 0;
        let time = self.at.map(|at| {
            div()
                .flex_none()
                .text_caption(&style)
                .text_size(px(11.))
                .text_color(if is_new { c.waiting_text } else { c.text_tertiary })
                .child(short_time(at, now))
        });
        let title = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_body(&style)
            .font_weight(if is_new { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .child(self.title.clone());
        let words = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_caption(&style)
            .text_color(match (self.is_lively, is_new) {
                (true, _) => c.accent_text,
                (_, true) => c.text,
                _ => c.text_secondary,
            })
            .child(self.words);
        let number = is_new.then(|| badge(self.unread, &style));
        div()
            .id(id)
            .role(Role::Tab)
            .aria_label(self.title)
            .aria_selected(self.is_selected)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(54.))
            .px(px(9.))
            .map(|this| to_go_to(this, self.is_selected, cx))
            .child(face)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().flex().items_center().gap(px(8.)).child(title).children(time))
                    .child(div().flex().items_center().gap(px(8.)).h(px(18.)).child(words).children(number)),
            )
    }
}

/// Something in a chat with these words in it. Its name counts too, and then there is nothing more to show.
fn find(chat: &ChatView, words: &str) -> Option<String> {
    let said = chat.messages.iter().rev().find(|message| match &message.body {
        Body::Text { text, files, .. } => {
            text.to_lowercase().contains(words) || files.iter().any(|file| file.name.to_lowercase().contains(words))
        }
        _ => false,
    });
    if let Some(message) = said {
        let text = in_short(message);
        // Begins shortly before what was looked for, so that it is in view.
        let at = text.to_lowercase().find(words).unwrap_or(0);
        let from =
            text.char_indices().map(|(place, _)| place).take_while(|place| *place + 14 <= at).last().unwrap_or(0);
        let start = if from > 0 { "…" } else { "" };
        return Some(format!("{}: {start}{}", first_name(&message.name), &text[from..]));
    }
    let is_named = chat.title.to_lowercase().contains(words)
        || chat
            .members
            .iter()
            .any(|member| member.role != MemberRole::Ai && !member.is_me && member.name.to_lowercase().contains(words));
    is_named.then(|| last_words(chat).unwrap_or_default())
}

/// The key of the window that shows only this chat.
pub fn window_of(chat: Uuid) -> SharedString {
    format!("{}:{chat}", MESSAGES.id).into()
}

/// Whether somebody can get messages from whoever is signed in.
pub fn can_write_to(person: Uuid, cx: &mut App) -> bool {
    address_of(person, cx).is_some()
}

pub fn address_of(person: Uuid, cx: &mut App) -> Option<Address> {
    let chats = Chats::of(cx);
    let chats = chats.read(cx);
    let me = chats.me();
    let mut contacts = chats.view().contacts.iter();
    let contact = contacts.find(|contact| contact.person == Some(person) && contact.identity.is_some())?;
    (Some(contact.address) != me).then_some(contact.address)
}

/// Somebody who lives in another home, by what this hub knows them by, and their name.
pub type Friend = (Uuid, String);

/// Everybody whom one can write to in other homes, by the name of the home.
pub fn friends(cx: &mut App) -> Vec<(String, Vec<Friend>)> {
    let chats = Chats::of(cx);
    let chats = chats.read(cx);
    let Some(me) = chats.me() else { return Vec::new() };
    let mut homes: Vec<(HubKey, String, Vec<Friend>)> = Vec::new();
    let others = chats.view().contacts.iter().filter(|other| other.address.home != me.home && other.identity.is_some());
    for (contact, person) in others.filter_map(|contact| Some((contact, contact.person?))) {
        let friend = (person, contact.name.clone());
        match homes.iter_mut().find(|(home, ..)| *home == contact.address.home) {
            Some((.., people)) => people.push(friend),
            None => homes.push((contact.address.home, contact.home.clone(), vec![friend])),
        }
    }
    homes.sort_by_key(|(_, name, _)| name.to_lowercase());
    homes.into_iter().map(|(_, name, people)| (name, people)).collect()
}

/// Opens the chat with somebody, or begins one.
pub fn write_to(person: Uuid, cx: &mut App) {
    let Some(address) = address_of(person, cx) else { return };
    match direct(Chats::of(cx).read(cx), address) {
        Some(chat) => open_apart(chat, cx),
        None => go_to_and(
            MESSAGES.id,
            move |window, cx| Messages::of(window, cx).update(cx, |page, cx| page.start(vec![address], window, cx)),
            cx,
        ),
    }
}

/// Begins a message to somebody, who is at home here or a friend. Whoever writes reads it over and sends it.
pub fn begin_message(to: Uuid, text: String, cx: &mut App) {
    let Some(address) = address_of(to, cx) else { return };
    let chats = Chats::of(cx);
    let chats = chats.read(cx);
    let lives_here = chats.me().is_some_and(|me| me.home == address.home);
    let Some(chat) = direct(chats, address).or_else(|| chats.start(&[address], "", "", lives_here)) else { return };
    let begin = move |window: &mut Window, cx: &mut App| {
        Messages::of(window, cx).update(cx, |page, cx| {
            page.show(chat, window, cx);
            let Some(open) = &page.open else { return };
            open.read(cx).composer.clone().update(cx, |composer, cx| composer.begin(&text, window, cx));
        });
    };
    let thing = thing_of(chat, cx);
    show_and(thing, Some(Box::new(begin)), cx);
}

/// The chat with nobody but this person.
pub fn direct(chats: &Chats, who: Address) -> Option<Uuid> {
    chats.view().chats.iter().find_map(|chat| {
        let is_theirs = chat.kind == ChatKind::Direct && others(chat).any(|member| member.address == who);
        (is_theirs && !chat.gone).then_some(chat.id)
    })
}

/// Gives a chat a window of its own.
pub fn open_apart(chat: Uuid, cx: &mut App) {
    let thing = thing_of(chat, cx);
    show(thing, cx);
}

/// One chat, for a window or a tab, or the whole page with something next to the list.
pub fn thing(chat: &str, cx: &mut App) -> Option<Thing> {
    if let Some(spot) = Spot::from_key(chat) {
        let page = move |window: &mut Window, cx: &mut App| Messages::back_to(Some(spot), window, cx);
        return Some(MESSAGES.thing_at(whole(Some(spot)), page));
    }
    if let Some(old) = old::thing(chat, cx) {
        return Some(old);
    }
    Some(thing_of(chat.parse().ok()?, cx))
}

fn thing_of(chat: Uuid, cx: &mut App) -> Thing {
    let title = title_of(chat, cx);
    Thing::new(window_of(chat), title, sign_of(chat, cx), (560., 720.), move |window, cx| {
        keep_in(window, cx, |window, cx| Messages::new(Some(chat), window, cx))
    })
}

fn title_of(chat: Uuid, cx: &mut App) -> SharedString {
    let chats = Chats::of(cx);
    chats.read(cx).view().chat(chat).map_or_else(|| MESSAGES.name.into(), |chat| chat.title.clone().into())
}

/// Whose face stands for a chat.
fn sign_of(chat: Uuid, cx: &mut App) -> Sign {
    let chats = Chats::of(cx);
    let Some(chat) = chats.read(cx).view().chat(chat) else { return MESSAGES.icon.into() };
    let mut others = others(chat);
    let person = others.next().filter(|_| others.next().is_none()).and_then(|other| other.person);
    Sign::Face { name: chat.title.clone().into(), person }
}

/// Shows a chat from anywhere in the app: in its own window if it has one.
pub fn show_chat(chat: Uuid, cx: &mut App) {
    match own_window(&window_of(chat), cx) {
        Some(_) => open_apart(chat, cx),
        None => go_to_and(
            MESSAGES.id,
            move |window, cx| Messages::of(window, cx).update(cx, |page, cx| page.show(chat, window, cx)),
            cx,
        ),
    }
}

/// For the search for everything.
pub fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let chats = Chats::of(cx);
    let hits = chats.read(cx).view().chats.iter().filter_map(|chat| {
        let (id, said) = (chat.id, find(chat, words)?);
        Some(Hit {
            icon: Icon::Comment,
            color: None,
            title: chat.title.clone().into(),
            note: said.into(),
            open: Rc::new(move |_, cx| show_chat(id, cx)),
        })
    });
    Task::ready(hits.take(6).collect())
}

impl Render for Messages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.chats.read(cx).view().clone();
        let chat = self.open.as_ref().and_then(|open| view.chat(open.read(cx).id).cloned());
        if chat.is_none() && self.only.is_none() {
            self.open = None;
        }
        let shows = self.shows_details && chat.is_some();
        let shows_list = self.only.is_none();
        let spot = self.spot(cx);
        if shows_list && self.told != spot {
            self.told = spot;
            now_showing(whole(spot), MESSAGES.name, MESSAGES.icon, window, cx);
        }
        self.is_narrow = page_width(window, cx) < NARROW;
        let list = if shows_list { side_width("chats-list", LIST_WIDTH, cx) } else { 0. };
        let room = page_width(window, cx) - px(list);
        let beside = Beside::new("details", shows, details::WIDTH, LEAST, room, window, cx);
        if let Some(assistant) = &self.assistant {
            let this = cx.weak_entity();
            let back: Back = Rc::new(move |_, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.is_with_assistant = false;
                    cx.notify();
                });
            });
            let (is_in_front, is_narrow) = (self.is_with_assistant, self.is_narrow);
            assistant.update(cx, |assistant, _| {
                assistant.stand(is_in_front, !is_narrow, Some(back).filter(|_| is_narrow));
            });
            if self.is_with_assistant {
                let chat = div().flex_1().min_w_0().h_full().child(assistant.clone());
                let list = (!is_narrow).then(|| self.list(window, cx));
                return div().size_full().flex().children(list).child(chat);
            }
        }
        if self.is_narrow && shows_list {
            return div().size_full().child(self.list(window, cx));
        }
        // It was deleted, or somebody else signed in.
        let old = self.old.take_if(|old| !self.old_chats.read(cx).has(old.read(cx).id));
        drop(old);
        if let Some(old) = &self.old {
            old.update(cx, |old, _| old.room = room);
            let old = div().size_full().child(old.clone());
            return div()
                .size_full()
                .flex()
                .child(self.list(window, cx))
                .child(div().flex_1().min_w_0().h_full().child(old));
        }
        if let Some(open) = &self.open {
            let room = room - px(beside.takes());
            open.update(cx, |open, _| open.room = room);
        }
        let about = chat.as_ref().filter(|_| beside.is_there()).map(|chat| details(chat, cx));

        let (toolbar, middle) = match (&chat, &self.open) {
            (Some(chat), Some(open)) => {
                let middle = div().size_full().child(open.clone()).into_any_element();
                (self.header(chat, room, cx), middle)
            }
            _ => {
                let toolbar = Toolbar::new(if shows_list { "" } else { MESSAGES.name }).bare();
                (if shows_list { toolbar.inner() } else { toolbar }, self.welcome(cx))
            }
        };
        let this = cx.weak_entity();
        let away = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.shows_details = false;
                cx.notify();
            });
        };
        let body = beside.lay(middle, about, away, cx);
        div()
            .size_full()
            .flex()
            .when(shows_list, |this| this.child(self.list(window, cx)))
            .child(div().flex_1().min_w_0().h_full().child(screen(toolbar, body, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_finds_back_to_what_it_showed() {
        let id = Uuid::from_u128(7);
        for spot in [Spot::Chat(id), Spot::Old(id), Spot::Assistant(None), Spot::Assistant(Some(id))] {
            assert_eq!(Spot::from_key(&spot.key()), Some(spot));
            assert!(is_whole(&whole(Some(spot))));
        }
        assert!(is_whole(&whole(None)));
        // One chat on its own is something else, and so is one that nobody can read.
        for alone in [window_of(id), format!("messages:{}", old::key_of(id)).into(), "messages-of-others:in:".into()] {
            assert!(!is_whole(&alone), "{alone}");
        }
        for other in [id.to_string(), old::key_of(id), "in:".into(), "in:assistants".into(), "in:assistant:x".into()] {
            assert_eq!(Spot::from_key(&other), None, "{other}");
        }
    }
}
