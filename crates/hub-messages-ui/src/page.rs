//! The whole page: chats on the left, and the open one beside them.

use std::{collections::HashMap, path::PathBuf, rc::Rc, sync::Arc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, FontWeight, Pixels, Role, SharedString,
    Stateful, StyleRefinement, Subscription, Task, Window, div, px,
};
use hub_app::{
    AccessChip, BRING, Fact, Go, Hit, HubIs, InTab, Reference, Sign, Taker, Thing, go_to, go_to_and, keep_in, kept,
    model_of_home, own_window, show, show_and,
    words::{capital, listed, many, short_time},
};
use hub_client::{
    Source,
    messenger::{Address, Body, ChatKind, ChatView, Emblem, MemberView, Message},
    protocol::{Audience, ai::AiUse, chats::Contact},
};
use hub_ui::{
    ActiveStyle, AfterClick, Button, Edge, Faces, Field, Icon, Kind, LEAST_FACE, ListKey, ListKeys, Portrait,
    Reachable, RightClickMenu, Scrolls, StyledText, Toolbar, Tools, Turn, badge, fold_arrow, high, in_order, list_room,
    main_row, menu, motion::Appears, name_and_time, only_said, page_width, progress_ring, quiet_badge, region, screen,
    side, side_title, smooth, wide, with_list,
};
use hub_views::{
    called::Typed,
    chat::{
        self, all_called, asked, find_chat, find_said, first_name, has_member, label, last_words, others, who_reads,
    },
};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    MESSAGES, album,
    assistants::ai_face,
    calls,
    chats::Chats,
    composer::{Composer, has_draft},
    conversation::Conversation,
    deeds::{deeds, describe, leave},
    details::Details,
    faces::face,
    group::new_group,
    old::{self, OldChats, OldTalk, old_face},
    start::{NewChat, NewMeeting, WhichAis},
};

const LIST: &str = "chats-list";
const LIST_WIDTH: f32 = 292.;
/// With less over a chat, its tools say less, so that its name keeps its room.
const ROOM_FOR_WORDS: f32 = 640.;
/// Who can read the chat is only an icon with less.
const ROOM_FOR_ACCESS: f32 = 780.;
/// With more than this, there is a button for each kind of call.
const ROOM_FOR_CALLS: f32 = 500.;
/// With less room than this there is only the list, until a chat is open.
const NARROW: f32 = 700.;

/// What is next to the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Chat(Uuid),
    /// One from another app.
    Old(Uuid),
}

/// Stands before a [`Spot`] in the keys of windows. A chat without it has the window for itself.
const IN: &str = "in:";

impl Spot {
    fn from_key(key: &str) -> Option<Self> {
        let place = key.strip_prefix(IN)?;
        if let Some(old) = old::from_key(place) {
            return Some(Self::Old(old));
        }
        Some(Self::Chat(place.parse().ok()?))
    }

    fn key(self) -> String {
        match self {
            Self::Chat(id) => format!("{IN}{id}"),
            Self::Old(id) => format!("{IN}{}", old::key_of(id)),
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
    search: Entity<InputState>,
    /// There is no room for the list and a chat. See [`is_alone`](Self::is_alone).
    is_narrow: bool,
    keys: ListKeys,
    /// The row that is selected while there is only room for the list.
    picked: Option<Spot>,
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
        let changes = vec![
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
        let mut this = Self {
            chats,
            open: None,
            old: None,
            old_chats,
            shows_old: false,
            known: HashMap::new(),
            only,
            search,
            is_narrow: page_width(window, cx) < wide(NARROW),
            keys: ListKeys::new("Chats", cx),
            picked: None,
            back_to: None,
            told: None,
            _changes: changes,
        };
        if let Some(only) = only {
            this.show(only, window, cx);
            let tab = InTab::here(window, cx);
            // Its name may change, or arrive only now.
            cx.observe_in(&this.chats.clone(), window, move |_, _, window, cx| {
                let (title, sign) = (title_of(only, cx), sign_of(only, cx));
                tab.shows(window_of(only), title, sign, window, cx);
            })
            .detach();
        }
        this
    }

    /// What is next to the list now.
    fn spot(&self, cx: &App) -> Option<Spot> {
        if self.back_to.is_some() {
            return self.back_to;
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
            Spot::Chat(id) => (chats.view().chat(id).is_some(), !chats.view().online && chats.closed().is_none()),
            Spot::Old(id) => (self.old_chats.read(cx).has(id), self.old_chats.read(cx).is_loading()),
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
            Spot::Chat(id) => self.put(id, is_free, window, cx),
            Spot::Old(id) => self.old = Some(cx.new(|cx| OldTalk::new(id, true, cx))),
        }
    }

    /// Whether the list is all there is in a narrow window, so that chats open in windows next to it. Where a chat was open
    /// already when the window got narrow, the chat stays, and its title opens the list.
    fn is_alone(&self) -> bool {
        self.is_narrow && self.only.is_none() && self.open.is_none() && self.old.is_none()
    }

    /// The selected row of the list.
    fn selected(&self, cx: &App) -> Option<Spot> {
        if self.is_alone() { self.picked } else { self.spot(cx) }
    }

    fn on_key(&mut self, key: &ListKey<Spot>, window: &mut Window, cx: &mut Context<Self>) {
        match *key {
            ListKey::Select(spot) if self.is_alone() => self.picked = Some(spot),
            ListKey::Select(Spot::Chat(id)) => self.put(id, false, window, cx),
            ListKey::Select(Spot::Old(id)) | ListKey::Open(Spot::Old(id)) => self.show_old(id, cx),
            ListKey::Open(Spot::Chat(id)) => self.show(id, window, cx),
            ListKey::Rename(Spot::Chat(id)) if self.is_group(id, cx) => describe(id, window, cx),
            ListKey::Delete(Spot::Chat(id)) if self.is_group(id, cx) => leave(id, window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn is_group(&self, id: Uuid, cx: &App) -> bool {
        self.chats.read(cx).view().chat(id).is_some_and(|chat| chat.kind == ChatKind::Group && chat.can_be_changed())
    }

    fn show(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // Whoever looks for something wants to see it, and not what was said last.
        if let Some(message) = self.found_in(id, cx) {
            return self.show_message(id, Some(message), window, cx);
        }
        if self.is_alone() {
            self.picked = Some(Spot::Chat(id));
            cx.notify();
            return open_apart(id, cx);
        }
        self.put(id, true, window, cx);
    }

    /// The newest message in a chat with the words that somebody looks for.
    fn found_in(&self, id: Uuid, cx: &App) -> Option<Uuid> {
        let typed = Typed::new(&self.search.read(cx).value());
        let view = self.chats.read(cx).view();
        find_said(view.chat(id)?, &typed).next().map(|said| said.message)
    }

    fn show_message(&mut self, id: Uuid, message: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_alone() {
            let lead = move |window: &mut Window, cx: &mut App| {
                Self::of(window, cx).update(cx, |page, cx| page.lead_to(message, cx));
            };
            return show_and(thing_of(id, cx), Some(Box::new(lead)), cx);
        }
        self.put(id, true, window, cx);
        self.lead_to(message, cx);
    }

    fn lead_to(&self, message: Option<Uuid>, cx: &mut Context<Self>) {
        if let (Some(open), Some(message)) = (&self.open, message) {
            open.update(cx, |open, cx| open.lead_to(message, cx));
        }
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
        self.open = Some(conversation);
        cx.notify();
    }

    fn show_old(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.is_alone() {
            self.picked = Some(Spot::Old(id));
            cx.notify();
            if let Some(thing) = old::thing(&old::key_of(id), cx) {
                show(thing, cx);
            }
            return;
        }
        self.back_to = None;
        let is_open = self.old.as_ref().is_some_and(|old| old.read(cx).id == id);
        if !is_open {
            self.old = Some(cx.new(|cx| OldTalk::new(id, true, cx)));
        }
        cx.notify();
    }

    /// Starts a chat with this person, or asks with whom.
    pub fn start(&mut self, with: Option<Address>, window: &mut Window, cx: &mut Context<Self>) {
        match with {
            Some(who) => {
                if let Some(chat) = WhichAis::default().start(who, &self.chats, cx) {
                    self.show(chat, window, cx);
                }
            }
            None => NewChat::ask(self.shows_new(cx), window, cx),
        }
    }

    pub fn start_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        new_group(Vec::new(), self.shows_new(cx), window, cx);
    }

    /// Shows a chat here that has just begun.
    fn shows_new(&self, cx: &Context<Self>) -> impl Fn(Uuid, &mut Window, &mut App) + 'static + use<> {
        let this = cx.weak_entity();
        move |chat, window, cx| drop(this.update(cx, |this, cx| this.show(chat, window, cx)))
    }

    // Drawing

    /// Somebody only had a look at the chat with a person. It comes into the list of both with its first message. One that
    /// was read already has some, even if they are not on this device.
    fn is_untouched(&self, chat: &ChatView, cx: &mut Context<Self>) -> bool {
        chat.kind == ChatKind::Direct
            && chat.messages.is_empty()
            && chat.read == 0
            && !has_draft(chat.id, cx)
            && self.chats.read(cx).writers(chat).is_empty()
    }

    /// The list, and its rows from the top to the bottom.
    fn list(&self, window: &Window, cx: &mut Context<Self>) -> (Div, Vec<Spot>) {
        let style = cx.style();
        let words = self.search.read(cx).value().trim().to_lowercase();
        let view = self.chats.read(cx).view().clone();
        let now = ZonedDateTime::now();
        let selected = self.selected(cx);
        let (mut lines, mut rows) = (Vec::new(), Vec::new());
        let typed = Typed::new(&words);
        let find = |chat: &ChatView| {
            let is_named = || find_chat(chat, &typed).is_some() || has_member(chat, &typed);
            let said = find_said(chat, &typed).next().map(|said| said.text);
            said.or_else(|| is_named().then(|| last_words(chat).unwrap_or_default()))
        };
        for chat in &view.chats {
            let found = (!words.is_empty()).then(|| find(chat));
            let is_here = selected == Some(Spot::Chat(chat.id));
            if matches!(found, Some(None)) || found.is_none() && !is_here && self.is_untouched(chat, cx) {
                continue;
            }
            rows.push((Spot::Chat(chat.id), chat.title.clone().into()));
            lines.push((chat.id, self.line(chat, found.flatten(), is_here, &now, cx)));
        }
        let old = self.old_lines(&words, selected, &mut rows, &now, cx);
        let is_empty = lines.is_empty() && old.is_empty();
        let new = Button::icon_only("new-chat", Icon::Compose, "New chat")
            .on_click(cx.listener(|this, _, window, cx| this.start(None, window, cx)));
        let new_meeting = Button::icon_only("new-meeting", Icon::Named("video-call"), "New meeting")
            .on_click(|_, window, cx| NewMeeting::ask(window, cx));
        let new_meeting = (*cx.global::<HubIs>() == HubIs::There).then_some(new_meeting);
        let tools = new_meeting.into_iter().chain([new]).fold(Tools::new(), Tools::tool);
        let title = match self.is_alone() {
            true => Toolbar::new(MESSAGES.name).right(tools).into_any_element(),
            false => side_title(MESSAGES.name, tools, window, cx).into_any_element(),
        };
        let on_key = || {
            let on_key = cx.listener(Self::on_key);
            move |key: ListKey<Spot>, window: &mut Window, cx: &mut App| on_key(&key, window, cx)
        };
        let search = self.search.clone();
        let clear = move |window: &mut Window, cx: &mut App| {
            search.update(cx, |search, cx| search.set_value("", window, cx));
        };
        let spots = rows.iter().map(|(spot, _)| *spot).collect();
        let field = div().child(Field::new(&self.search, "Search chats").bare().icon(Icon::Search));
        let field = self.keys.field_over(field, rows.clone(), on_key(), clear);
        let content =
            div().size_full().flex().flex_col().child(title).child(field.flex_none().px(px(10.)).pb(px(8.))).child(
                self.keys
                    .over(div(), rows, selected.as_ref(), on_key(), cx)
                    .id("chats")
                    .track_scroll(self.keys.scroll())
                    .flex_1()
                    .min_h_0()
                    .scrolls()
                    .px(px(6.))
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    // Otherwise it is next to the list.
                    .children(
                        self.chats.read(cx).closed().filter(|_| self.is_alone()).map(|why| div().p(px(8.)).child(why)),
                    )
                    // The chat with the newest message goes to the top.
                    .child(in_order("in-order", px(1.), lines))
                    .children(old)
                    .when(is_empty && !words.is_empty(), |this| {
                        this.child(div().p(px(16.)).text_center().text_caption(&style).child("No results"))
                    }),
            );
        (content, spots)
    }

    fn list_beside(&self, page: impl IntoElement, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (list, spots) = self.list(window, cx);
        let list = side(LIST, Edge::Left, LIST_WIDTH, list, cx);
        let whole = with_list(list, page, AfterClick::Goes, window, cx);
        let select = cx.listener(|this, spot: &Spot, window, cx| match *spot {
            Spot::Chat(id) => this.show(id, window, cx),
            Spot::Old(id) => this.show_old(id, cx),
        });
        let select = move |spot: Spot, window: &mut Window, cx: &mut App| select(&spot, window, cx);
        self.keys.from_anywhere(whole, spots, self.selected(cx).as_ref(), select)
    }

    /// Chats from other apps, under one line that opens them. Whoever looks for something sees them right away.
    fn old_lines(
        &self,
        words: &str,
        selected: Option<Spot>,
        rows: &mut Vec<(Spot, SharedString)>,
        now: &ZonedDateTime,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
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
            .aria_label("Imported chats")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(high(34.))
            .mt(px(8.))
            .px(px(9.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .reachable(cx)
            .on_click(cx.listener(|this, _, _, cx| {
                this.shows_old = !this.shows_old;
                cx.notify();
            }))
            .child(fold_arrow(is_open, px(14.), cx))
            .child(div().flex_1().text_caption(&style).font_weight(FontWeight::SEMIBOLD).child("Imported chats"))
            .child(div().text_caption(&style).text_color(c.text_tertiary).child(all.len().to_string()))
            .text_color(c.text_secondary);
        let lines = found.into_iter().map(|chat| {
            let id = chat.id;
            let is_selected = selected == Some(Spot::Old(id));
            if is_open {
                rows.push((Spot::Old(id), chat.title.clone().into()));
            }
            main_row(is_selected, cx, |cx| self.old_line(chat, is_selected, now, cx))
        });
        let lines = div().flex().flex_col().gap(px(1.)).children(lines);
        let lines = smooth("chats-from-before").in_gap(px(1.)).folded(!is_open).child(lines);
        vec![head.into_any_element(), lines.into_any_element()]
    }

    fn old_line(
        &self,
        chat: &hub_client::OldChat,
        is_selected: bool,
        now: &ZonedDateTime,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let style = cx.style();
        let id = chat.id;
        let time = chat
            .last()
            .map(|last| div().text_caption(&style).text_color(style.colors.text_tertiary).child(short_time(last, now)));
        div()
            .id(ElementId::Uuid(id))
            .aria_label(chat.title.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(high(52.))
            .px(px(9.))
            .map(|this| self.keys.row(this, is_selected, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.keys.focus(window, cx);
                this.show_old(id, cx);
            }))
            .child(div().flex().flex_none().justify_center().w(FACE).child(old_face(chat, px(36.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name_and_time(div().text_body(&style).child(chat.title.clone()), time, &style))
                    .child(div().truncate().text_caption(&style).child(chat.service.clone())),
            )
    }

    fn line(
        &self,
        chat: &Arc<ChatView>,
        found: Option<String>,
        is_selected: bool,
        now: &ZonedDateTime,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = chat.id;
        let writers = self.chats.read(cx).writers(chat);
        let asked = asked(chat).next().filter(|_| !chat.gone).map(|(_, words)| words);
        let is_lively = !writers.is_empty() || asked.is_some();
        let words = match (writers.as_slice(), found.or(asked)) {
            (_, Some(found)) => found,
            ([writer], _) => format!("{} is typing…", first_name(&writer.name)),
            ([_, ..], _) => "Several people are typing…".into(),
            _ if chat.locked.is_some() => "Waiting for permission".into(),
            _ => last_words(chat).unwrap_or_else(|| "No messages yet".into()),
        };
        let entry = Entry {
            title: chat.title.clone().into(),
            words: words.into(),
            at: Some(chat.at),
            unread: chat.unread,
            is_pinned: chat.options.pinned,
            is_muted: chat.options.is_muted(Timestamp::now()),
            is_lively,
        };
        main_row(is_selected, cx, |cx| {
            let row = entry.draw(ElementId::Uuid(id), face(chat, FACE, cx), now, cx);
            self.keys
                .row(row, is_selected, cx)
                .when(chat.gone, |this| this.opacity(0.55))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| match event.click_count() {
                    2 => open_apart(id, cx),
                    _ => this.show(id, window, cx),
                }))
                .right_click_menu({
                    let chat = chat.clone();
                    move |_, cx| deeds(&chat, false, cx)
                })
        })
    }

    fn header(&self, chat: &ChatView, room: Pixels, cx: &mut Context<Self>) -> Toolbar {
        let style = cx.style();
        let c = &style.colors;
        let id = chat.id;
        let names: Vec<&str> = others(chat).map(|member| first_name(&member.name)).collect();
        let words = match (names.len(), chat.gone) {
            (_, true) if chat.kind == ChatKind::Direct => "No longer connected".to_owned(),
            (_, true) => "You're no longer in this chat".to_owned(),
            (2.., _) => names.join(", "),
            _ => "End-to-end encrypted".to_owned(),
        };
        // Whose hub it goes to is the first thing to know about somebody who lives elsewhere.
        let home = others(chat).next().filter(|_| names.len() < 2 && !chat.gone).and_then(|other| other.home.as_ref());
        let ais: Vec<&MemberView> = chat.ais().collect();
        let going = calls::going(chat.id, cx);
        // Next to the call, the face alone says it, so that the name of the chat keeps its room.
        let has_words = going.is_none() && room >= wide(ROOM_FOR_WORDS);
        let ai = (!ais.is_empty()).then(|| {
            let rim = c.window;
            // Those behind look out from under the ones before them.
            let faces = ais.iter().take(3).enumerate().map(|(index, ai)| {
                let face = ai_face(2_000 + index as u64, ai.home.as_deref(), LEAST_FACE, Default::default(), cx);
                div().when(index > 0, |this| this.ml(px(-9.)).p(px(2.)).rounded_full().bg(rim)).child(face)
            });
            div()
                .id("ai-is-here")
                .role(Role::Button)
                .aria_label(format!("Members. {} can read this chat", capital(&all_called(chat))))
                .flex()
                .items_center()
                .gap(px(7.))
                .h(high(34.))
                .pl(px(3.))
                .pr(px(if has_words { 12. } else { 3. }))
                .rounded_full()
                .bg(c.selected)
                .border_1()
                .border_color(c.selected_border)
                .hover(|this| this.border_color(c.accent))
                .reachable(cx)
                .on_click(move |_, window, cx| Details::show(id, window, cx))
                .child(div().flex().items_center().children(faces.collect::<Vec<_>>()))
                .children(has_words.then(|| {
                    let words = match ais.as_slice() {
                        [ai] => label(&ai.name, ai.home.as_deref()),
                        ais => format!("{} assistants", ais.len()),
                    };
                    div().text_caption(&style).text_color(c.text).child(words)
                }))
        });
        let words = if !ais.is_empty() && names.len() < 2 && !chat.gone {
            format!("End-to-end encrypted. {} can read this chat", capital(&all_called(chat)))
        } else {
            words
        };
        let words = home.map_or(words.clone(), |home| format!("{home} · {words}"));
        let mut toolbar = Toolbar::new(chat.title.clone())
            .sign(div().pr(px(4.)).child(face(chat, px(28.), cx)))
            .detail(words)
            .on_title(if names.len() < 2 { "Contact info" } else { "Members" }, move |_, window, cx| {
                Details::show(id, window, cx)
            });
        let now = Timestamp::now();
        let live = chat.messages.iter().rev().filter(
            |message| matches!(&message.body, Body::Location { sharing, .. } if sharing.can_see && !sharing.is_over(now)),
        );
        let live: Vec<&Message> = live.collect();
        if let [newest, ..] = live.as_slice() {
            let name = match live.as_slice() {
                [one] if one.is_mine => "You're sharing your location".to_owned(),
                [one] => format!("{} is sharing their location", first_name(&one.name)),
                more => format!("{} people are sharing their location", more.len()),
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
        if !chat.gone {
            let access = who_sees_it(chat, cx);
            let access = if has_words && room >= wide(ROOM_FOR_ACCESS) { access } else { access.icon_only() };
            toolbar = toolbar.right(div().pr(px(6.)).child(access));
        }
        if let Some(ai) = ai {
            toolbar = toolbar.right(div().pr(px(6.)).child(ai));
        }
        if let Some(going) = going {
            let people = if going.people == 1 { "1 person".to_owned() } else { format!("{} people", going.people) };
            let words = match room >= wide(ROOM_FOR_WORDS) {
                true if going.is_here => "You're in this call".to_owned(),
                true => format!("Join the call · {people}"),
                false if going.is_here => "Call in progress".to_owned(),
                false => "Join".to_owned(),
            };
            let green = calls::green();
            toolbar = toolbar.right(
                div()
                    .id("join")
                    .role(Role::Button)
                    .aria_label(words.clone())
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .h(high(26.))
                    .pl(px(9.))
                    .pr(px(11.))
                    .rounded_full()
                    .bg(green.opacity(0.14))
                    .border_1()
                    .border_color(green.opacity(0.4))
                    .hover(|this| this.border_color(green))
                    .reachable(cx)
                    .on_click(move |_, _, cx| calls::call(id, false, cx))
                    .child(
                        Icon::Named(if going.video { "video-call" } else { "call" })
                            .size(px(16.))
                            .plain()
                            .text_color(green),
                    )
                    .child(div().text_caption(&style).text_color(c.text).child(words)),
            );
        } else if calls::can_call(chat, cx) && room < wide(ROOM_FOR_CALLS) {
            // One button for both leaves the name of the chat its room.
            let trigger = Button::icon_only("call", Icon::Named("call"), "Call");
            let options = vec!["Voice call".into(), "Video call".into()];
            let call = move |index, _: &mut Window, cx: &mut App| calls::call(id, index == 1, cx);
            toolbar = toolbar.right(menu("call-menu", trigger, Anchor::TopRight, options, call));
        } else if calls::can_call(chat, cx) {
            toolbar = toolbar
                .right(
                    Button::icon_only("call", Icon::Named("call"), "Voice call")
                        .on_click(move |_, _, cx| calls::call(id, false, cx)),
                )
                .right(
                    Button::icon_only("video-call", Icon::Named("video-call"), "Video call")
                        .on_click(move |_, _, cx| calls::call(id, true, cx)),
                );
        } else if calls::can_meet(chat, cx) {
            toolbar = toolbar.right(
                Button::icon_only("start-meeting", Icon::Named("video-call"), "Start meeting")
                    .on_click(move |_, _, cx| calls::meet(id, true, cx)),
            );
        }
        if self.only.is_none() {
            toolbar = toolbar.inner();
        }
        let (options, run) = deeds(chat, self.only.is_some(), cx);
        let trigger = Button::icon_only("chat-deeds", Icon::More, "More");
        toolbar.right(menu("chat-deeds-menu", trigger, Anchor::TopRight, options, run))
    }

    /// Nothing is open, or there is nothing yet.
    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let chats = self.chats.read(cx);
        if let Some(why) = chats.closed() {
            return div().p(px(40.)).child(why).into_any_element();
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
                        None => this.start(Some(address), window, cx),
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
                div().child(portrait).appears(("portrait", turn))
            });
        let people: Vec<_> = people.collect();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(div().relative().text_title(&style).child("Select a chat"))
            .child(
                div()
                    .relative()
                    .mt(px(8.))
                    .px(px(24.))
                    .text_center()
                    .text_note(&style)
                    .child("Messages are end-to-end encrypted. Only the members of a chat can read them."),
            )
            .child(div().relative().mt(px(26.)).flex().flex_wrap().justify_center().gap(px(10.)).children(people))
            .child(
                div()
                    .relative()
                    .mt(px(26.))
                    .flex()
                    .gap(px(8.))
                    .child(
                        Button::new("start-group", "New group")
                            .icon(Icon::Named("group"))
                            .on_click(cx.listener(|this, _, window, cx| this.start_group(window, cx))),
                    )
                    .when(*cx.global::<HubIs>() == HubIs::There, |this| {
                        let meet = Button::new("start-meeting", "New meeting").icon(Icon::Named("video-call"));
                        this.child(meet.on_click(|_, window, cx| NewMeeting::ask(window, cx)))
                    }),
            )
            .when(is_new, |this| {
                let bring = Button::new("bring", "Import chats").kind(Kind::Subtle);
                let bring = bring.icon(Icon::Named("package")).on_click(|_, _, cx| go_to(BRING, cx));
                this.child(div().relative().mt(px(8.)).child(bring))
            })
            .into_any_element()
    }
}

/// One chat in the list.
/// How large the face of a chat is in the list. In a group there is room for two of them.
const FACE: Pixels = px(44.);

struct Entry {
    title: SharedString,
    /// What was said last, or what goes on.
    words: SharedString,
    at: Option<jiff::Timestamp>,
    unread: usize,
    is_pinned: bool,
    is_muted: bool,
    is_lively: bool,
}

impl Entry {
    fn draw(self, id: ElementId, face: AnyElement, now: &ZonedDateTime, cx: &App) -> Stateful<Div> {
        let style = cx.style();
        let c = &style.colors;
        let is_new = self.unread > 0;
        // A muted chat does not ask for anything.
        let calls = is_new && !self.is_muted;
        let time = self
            .at
            .map(|at| div().letters(style.metrics.caption).text_color(c.text_tertiary).child(short_time(at, now)));
        let title = div().text_strong(&style).child(self.title.clone());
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
        let number = is_new.then(|| {
            let number = match calls {
                true => badge(self.unread, &style).into_any_element(),
                false => quiet_badge(self.unread, &style).into_any_element(),
            };
            let words = only_said(many(self.unread, "unread message", "unread messages"));
            div().relative().flex_none().child(words).child(div().aria_hidden().child(number))
        });
        let sign = |icon: &'static str, label: &'static str| {
            div()
                .id(icon)
                .role(Role::Image)
                .aria_label(label)
                .child(Icon::Named(icon).size(px(13.)).plain().text_color(c.text_tertiary))
        };
        let signs = [self.is_muted.then(|| sign("bell-off", "Muted")), self.is_pinned.then(|| sign("pin", "Pinned"))];
        div()
            .id(id)
            .aria_label(self.title)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(high(60.))
            .px(px(9.))
            .child(face)
            .child(
                div().flex_1().min_w_0().flex().flex_col().child(name_and_time(title, time, &style)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(high(18.))
                        .child(words)
                        .children(signs.into_iter().flatten())
                        .children(number),
                ),
            )
    }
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
    chat::address_of(chats.view(), chats.me(), person)
}

/// Opens the chat with somebody, or begins one.
pub fn write_to(person: Uuid, cx: &mut App) {
    let Some(address) = address_of(person, cx) else { return };
    match direct(Chats::of(cx).read(cx), address) {
        Some(chat) => open_apart(chat, cx),
        None => begin_with(address, cx),
    }
}

fn begin_with(address: Address, cx: &mut App) {
    let start = move |window: &mut Window, cx: &mut App| {
        Messages::of(window, cx).update(cx, |page, cx| page.start(Some(address), window, cx));
    };
    go_to_and(MESSAGES.id, start, cx);
}

/// Every chat takes files, the one with the newest message first, and after them everybody without a chat yet, which
/// begins with that. The files wait there until somebody sends them.
pub fn takers(_: &[PathBuf], cx: &mut App) -> Vec<Taker> {
    let begun = Chats::of(cx);
    let begun = begun.read(cx);
    let person = |(who, home): (&Contact, String)| {
        let address = who.address;
        let take = move |files: Vec<PathBuf>, cx: &mut App| {
            if let Some(chat) = WhichAis::default().start(address, &Chats::of(cx), cx) {
                add_files(chat, files, cx);
            }
        };
        let sign = Sign::Face { name: who.name.clone().into(), person: who.person };
        Taker::new(sign, who.name.clone(), home, take).one_of_many()
    };
    let people: Vec<_> = without_a_chat(begun).map(person).collect();
    let chats = begun.view().chats.clone();
    let taker = |chat: &Arc<ChatView>| {
        let id = chat.id;
        let names: Vec<_> = others(chat).map(|member| first_name(&member.name)).collect();
        let note = if chat.kind == ChatKind::Group { names.join(", ") } else { String::new() };
        let take = move |files: Vec<PathBuf>, cx: &mut App| add_files(id, files, cx);
        Taker::new(sign_of(id, cx), chat.title.clone(), note, take).one_of_many()
    };
    let chats: Vec<_> = chats.iter().filter(|chat| !chat.gone).map(taker).collect();
    chats.into_iter().chain(people).collect()
}

/// Everybody who can get a message and has no chat with this person yet, with the name of their home if it is another one.
fn without_a_chat(chats: &Chats) -> impl Iterator<Item = (&Contact, String)> {
    let (me, view) = (chats.me(), chats.view());
    let is_new = move |who: &&Contact| Some(who.address) != me && chat::direct(view, who.address).is_none();
    let people = view.contacts.iter().filter(|who| !who.is_ai() && who.identity.is_some()).filter(is_new);
    people.map(move |who| {
        let is_ours = me.is_some_and(|me| me.home == who.address.home);
        (who, if is_ours { String::new() } else { who.home.clone() })
    })
}

fn add_files(chat: Uuid, files: Vec<PathBuf>, cx: &mut App) {
    let files = files.into_iter().map(Source::File).collect();
    write_in(chat, move |composer, window, cx| composer.add(files, window, cx), cx);
}

/// Shows a chat in its own window, and does something where people write there.
fn write_in(chat: Uuid, does: impl FnOnce(&mut Composer, &mut Window, &mut Context<Composer>) + 'static, cx: &mut App) {
    let begin = move |window: &mut Window, cx: &mut App| {
        Messages::of(window, cx).update(cx, |page, cx| {
            page.show(chat, window, cx);
            let Some(open) = &page.open else { return };
            open.read(cx).composer.clone().update(cx, |composer, cx| does(composer, window, cx));
        });
    };
    let thing = thing_of(chat, cx);
    show_and(thing, Some(Box::new(begin)), cx);
}

/// Begins a message to somebody, who is at home here or a friend. Whoever writes reads it over and sends it.
pub fn begin_message(to: Uuid, text: String, cx: &mut App) {
    let Some(address) = address_of(to, cx) else { return };
    let chats = Chats::of(cx);
    let chat = direct(chats.read(cx), address).or_else(|| WhichAis::default().start(address, &chats, cx));
    let Some(chat) = chat else { return };
    write_in(chat, move |composer, window, cx| composer.begin(&text, window, cx), cx);
}

/// The chat with nobody but this person.
pub fn direct(chats: &Chats, who: Address) -> Option<Uuid> {
    chat::direct(chats.view(), who)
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
    if let Some(thing) = album::thing(chat, cx).or_else(|| old::thing(chat, cx)) {
        return Some(thing);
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
    let name = chat.title.clone().into();
    match &chat.emblem {
        Emblem::Emoji(emoji) if !Faces::knows(chat.id, cx) => Sign::Emoji { emoji: emoji.clone().into(), name },
        _ if chat.kind == ChatKind::Direct => {
            Sign::Face { name, person: others(chat).next().and_then(|other| other.person) }
        }
        _ => Sign::Photo { name, of: chat.id },
    }
}

/// Shows a chat from anywhere in the app: in its own window if it has one.
pub fn show_chat(chat: Uuid, cx: &mut App) {
    show_message(chat, None, cx);
}

/// The same, and leads to one message in it.
pub fn show_message(chat: Uuid, message: Option<Uuid>, cx: &mut App) {
    let show = move |window: &mut Window, cx: &mut App| {
        Messages::of(window, cx).update(cx, |page, cx| page.show_message(chat, message, window, cx));
    };
    match own_window(&window_of(chat), cx) {
        Some(_) => show_and(thing_of(chat, cx), Some(Box::new(show)), cx),
        None => go_to_and(MESSAGES.id, show, cx),
    }
}

/// Leads to a chat, or to a message in it, from what was found or written about it. Only for whoever is in the chat.
pub fn opens(thing: &Reference, cx: &App) -> Option<Go> {
    let (chat, message) = (thing.is("messages", "chat")?, thing.part);
    kept::<Chats>(cx)?.read(cx).view().chat(chat)?;
    Some(Rc::new(move |_, cx| show_message(chat, message, cx)))
}

/// For the search for everything: the chats, whoever has none yet, so that a name is enough to write to somebody, and what
/// was said. The hub cannot read that, so only the app can find it.
pub fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let (typed, now) = (Typed::new(words), ZonedDateTime::now());
    let chats = Chats::of(cx);
    let chats = chats.read(cx);
    let all = &chats.view().chats;
    let named = all.iter().filter_map(|chat| {
        let (id, good) = (chat.id, find_chat(chat, &typed)?);
        let hit = Hit::new(Icon::Comment, chat.title.clone(), "Chat", move |_, cx| show_chat(id, cx));
        Some(hit.good(good))
    });
    let people = without_a_chat(chats).filter_map(|(who, home)| {
        let (address, good) = (who.address, typed.found_in_name(&who.name)?);
        let note = if home.is_empty() { "New chat".to_owned() } else { format!("New chat · {home}") };
        Some(Hit::new(Icon::Compose, who.name.clone(), note, move |_, cx| begin_with(address, cx)).good(good))
    });
    let said = all.iter().flat_map(|chat| find_said(chat, &typed).take(MOST_FOUND).map(move |said| (chat, said)));
    let mut said: Vec<_> = said.collect();
    said.sort_by_key(|(_, said)| std::cmp::Reverse(said.at));
    let said = said.into_iter().take(MOST_FOUND).map(|(chat, said)| {
        let (id, message) = (chat.id, said.message);
        let note = format!("Message · {}", region().ago(said.at, &now));
        let open = move |_: &mut Window, cx: &mut App| show_message(id, Some(message), cx);
        let mut hit = Hit::new(Icon::Comment, chat.title.clone(), note, open).good(said.good);
        (hit.text, hit.marks) = (said.text.into(), said.marks);
        hit
    });
    Task::ready(named.chain(people).chain(said).collect())
}

/// So many messages are found at once. Whoever wants an older one types more of it.
const MOST_FOUND: usize = 50;

/// What stands beside the list.
#[derive(Clone, PartialEq)]
enum Beside {
    Chat(Entity<Conversation>),
    /// One from another app.
    Old(Entity<OldTalk>),
    Nothing,
}

/// Who can read a chat, and what the assistants in it do with that.
fn who_sees_it(chat: &ChatView, cx: &mut App) -> AccessChip {
    let mut names: Vec<String> = others(chat)
        .map(|member| match &member.home {
            Some(home) => format!("{} ({home})", member.name),
            None => member.name.clone(),
        })
        .collect();
    let words = match names.as_slice() {
        [one] => format!("You and {}", first_name(one)),
        _ => "Members".to_owned(),
    };
    names.insert(0, "You".into());
    let mut facts = vec![Fact::end_to_end()];
    if chat.ais().next().is_some() {
        facts = vec![
            Fact::new(Icon::Lock, "End-to-end encrypted. Only members can read it."),
            Fact::new(Icon::Assistant, format!("{} can read it as a member.", capital(&all_called(chat)))),
        ];
    }
    let usual = model_of_home(AiUse::Messages, cx).and_then(|now| now.model);
    facts.extend(who_reads(chat, usual.as_ref()).into_iter().map(|words| Fact::new(Icon::Chip, words)));
    AccessChip::of("chat-access", Audience::Private, listed(&names), facts).words(words)
}

impl Render for Messages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.chats.read(cx).view().clone();
        let is_there = |open: &Entity<Conversation>, cx: &App| view.chat(open.read(cx).id).is_some();
        if self.only.is_none() {
            self.open.take_if(|open| !is_there(open, cx));
        }
        let shows_list = self.only.is_none();
        let spot = self.spot(cx);
        if shows_list && self.told != spot {
            self.told = spot;
            InTab::here(window, cx).shows(whole(spot), MESSAGES.name_here(cx), MESSAGES.icon_here(cx), window, cx);
        }
        self.is_narrow = page_width(window, cx) < wide(NARROW);
        let list = if shows_list { list_room(LIST, LIST_WIDTH, window, cx) } else { 0. };
        let room = page_width(window, cx) - px(list);
        if self.is_alone() {
            return div().size_full().child(self.list(window, cx).0);
        }
        // It was deleted, or somebody else signed in.
        let old = self.old.take_if(|old| !self.old_chats.read(cx).has(old.read(cx).id));
        drop(old);
        let beside = match (&self.old, &self.open) {
            (Some(old), _) => Beside::Old(old.clone()),
            (None, Some(open)) if is_there(open, cx) => Beside::Chat(open.clone()),
            _ => Beside::Nothing,
        };
        let page = Turn::to("beside", beside, window, cx).draw(|beside| match beside {
            Beside::Old(old) => {
                old.update(cx, |old, _| old.room = room);
                old.clone().into_any_element()
            }
            Beside::Chat(open) => {
                open.update(cx, |open, _| open.room = room);
                // One that was deleted has no name any more, and is only seen while it goes.
                let chat = view.chat(open.read(cx).id).cloned();
                let header = chat.map_or_else(|| Toolbar::new("").inner(), |chat| self.header(&chat, room, cx));
                // What moves in it, such as a map, is drawn again on its own.
                let chat = open.clone().cached(StyleRefinement::default().size_full());
                screen(header, chat, cx).into_any_element()
            }
            Beside::Nothing => {
                let toolbar = Toolbar::new(if shows_list { "" } else { MESSAGES.name });
                let toolbar = if shows_list { toolbar.inner() } else { toolbar };
                screen(toolbar, self.welcome(cx), cx).into_any_element()
            }
        });
        if shows_list { self.list_beside(page, window, cx) } else { page }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_finds_back_to_what_it_showed() {
        let id = Uuid::from_u128(7);
        for spot in [Spot::Chat(id), Spot::Old(id)] {
            assert_eq!(Spot::from_key(&spot.key()), Some(spot));
            assert!(is_whole(&whole(Some(spot))));
        }
        assert!(is_whole(&whole(None)));
        // One chat on its own is something else, and so is one that nobody can read.
        for alone in [window_of(id), format!("messages:{}", old::key_of(id)).into(), "messages-of-others:in:".into()] {
            assert!(!is_whole(&alone), "{alone}");
        }
        for other in [id.to_string(), old::key_of(id), "in:".into(), "in:x".into()] {
            assert_eq!(Spot::from_key(&other), None, "{other}");
        }
    }
}
