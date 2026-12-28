//! Chats that somebody brought along from another app, to look back at. They are sealed page by page, so only those
//! pages are opened that somebody scrolls to.

use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    rc::Rc,
};

use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, ListAlignment, ListOffset, Pixels, SharedString, StyleRefinement,
    Window, div, px,
};
use hub_app::{Account, AskHub, Loaded, Thing, failure, keep, keep_in, online, words};
use hub_chat_ui::{
    bubble::{self, Side, WIDTH},
    days::between,
    written::Writings,
};
use hub_client::{OldAuthor, OldChat, OldMessage, protocol::chats::OLD_CHATS};
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, MessageKeys, Notice, StyledText, Sure, Tone, Toolbar, emoji_row, group_tile,
    in_message, messages, only_said, progress_ring, pt, screen,
};
use hub_views::{
    chat::{OldRow, first_name, old_rows, said_before},
    emoji::only_emoji,
};
use jiff::{ZonedDateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{
    MESSAGES,
    conversation::{FACE, LONE_EMOJI, aside},
    sent::Files,
};

/// The next page is on its way before somebody gets to it.
const AHEAD: usize = 60;

/// Stands before the id of an old chat in the keys of windows.
const OLD: &str = "old:";

/// The old chats of whoever is signed in.
pub struct OldChats(Loaded<Vec<OldChat>>);

impl OldChats {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            Loaded::follow(
                cx,
                &[OLD_CHATS],
                |this: &mut Self| &mut this.0,
                |session| async move { session.old_chats().await },
            );
            Self(Loaded::Loading)
        })
    }

    pub fn all(&self) -> &[OldChat] {
        self.0.ready().map_or(&[], Vec::as_slice)
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.0, Loaded::Loading)
    }

    pub fn has(&self, id: Uuid) -> bool {
        self.chat(id).is_some()
    }

    fn chat(&self, id: Uuid) -> Option<&OldChat> {
        self.all().iter().find(|chat| chat.id == id)
    }
}

pub fn old_face(chat: &OldChat, size: Pixels) -> AnyElement {
    match chat.is_group {
        true => group_tile(&chat.title, size),
        false => Avatar::new(chat.title.clone()).size(size).into_any_element(),
    }
}

/// An old chat for a window of its own, if `key` stands for one.
pub fn thing(key: &str, cx: &mut App) -> Option<Thing> {
    let id = from_key(key)?;
    let chats = OldChats::of(cx);
    let title = chats.read(cx).chat(id).map_or_else(|| MESSAGES.name.into(), |chat| chat.title.clone());
    let key = format!("{}:{key}", MESSAGES.id);
    Some(Thing::new(key, title, Icon::History, (560., 720.), move |window, cx| {
        keep_in(window, cx, |_, cx| OldTalk::new(id, false, cx))
    }))
}

pub fn key_of(chat: Uuid) -> String {
    format!("{OLD}{chat}")
}

pub fn from_key(key: &str) -> Option<Uuid> {
    key.strip_prefix(OLD)?.parse().ok()
}

/// Stands for a row on the keyboard.
fn number_of(row: &OldRow) -> u64 {
    let mut hasher = DefaultHasher::new();
    match row {
        // Another one can become the first or last of several.
        OldRow::Said { number, .. } | OldRow::Notice(number) => number.hash(&mut hasher),
        OldRow::Day(date) => date.hash(&mut hasher),
        OldRow::Beginning => {}
    }
    hasher.finish()
}

pub struct OldTalk {
    pub id: Uuid,
    /// Next to the list of chats.
    is_inner: bool,
    chats: Entity<OldChats>,
    files: Entity<Files>,
    writings: Writings,
    /// How wide the chat is.
    pub room: Pixels,
    /// Pages that are not open yet. The last one is next.
    closed: usize,
    /// How many messages those have.
    before: usize,
    messages: Vec<Rc<OldMessage>>,
    rows: Vec<OldRow>,
    scroller: Entity<MessageScrollerState>,
    keys: MessageKeys,
    is_opening: bool,
    trouble: Option<SharedString>,
}

impl OldTalk {
    pub fn new(id: Uuid, is_inner: bool, cx: &mut Context<Self>) -> Self {
        let chats = OldChats::of(cx);
        cx.observe(&chats, |this, _, cx| {
            // In a window of its own it can be there before the list is.
            if this.rows.is_empty() {
                this.begin(cx);
            }
            cx.notify();
        })
        .detach();
        let talk = cx.weak_entity();
        let files = cx.new(|cx| Files::new(id, Some(talk), cx));
        cx.observe(&files, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            id,
            is_inner,
            chats,
            files,
            writings: Writings::default(),
            room: px(WIDTH),
            closed: 0,
            before: 0,
            messages: Vec::new(),
            rows: Vec::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom)),
            keys: MessageKeys::new(cx),
            is_opening: false,
            trouble: None,
        };
        this.begin(cx);
        this
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.read(cx).chat(self.id) {
            (self.closed, self.before) = (chat.pages.len(), chat.count());
            self.open_page(cx);
        }
    }

    /// Opens the page before those that are open.
    fn open_page(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.read(cx).chat(self.id) else { return };
        let Some(page) = self.closed.checked_sub(1).and_then(|at| chat.pages.get(at)) else { return };
        let page = page.id;
        if self.is_opening {
            return;
        }
        self.is_opening = true;
        let (session, chat) = (Account::session(cx), self.id);
        cx.ask(async move { session.old_page(chat, page).await }, |this, answer, cx| {
            this.is_opening = false;
            match answer {
                Ok(messages) => this.put_before(messages, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    /// Opens the page before those that are open, unless that is being done or did not work.
    pub fn look_back(&mut self, cx: &mut Context<Self>) {
        if self.closed > 0 && !self.is_opening && self.trouble.is_none() {
            self.open_page(cx);
        }
    }

    /// What is said on the pages that are open, and by whom.
    pub fn said<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = (&'a OldMessage, Option<&'a OldAuthor>)> {
        let people = self.chats.read(cx).chat(self.id).map(|chat| &chat.people);
        self.messages.iter().map(move |message| (&**message, message.from.and_then(|from| people?.get(from))))
    }

    fn put_before(&mut self, page: Vec<OldMessage>, cx: &mut Context<Self>) {
        self.trouble = None;
        self.closed -= 1;
        self.before = self.before.saturating_sub(page.len());
        self.messages.splice(0..0, page.into_iter().map(Rc::new));
        let said = self.messages.iter().map(|message| (message.at, message.from));
        let new = old_rows(said, self.before, self.closed == 0, &TimeZone::system());
        let same = new.iter().rev().zip(self.rows.iter().rev()).take_while(|(new, old)| new == old).count();
        let (added, gone) = (new.len() - same, self.rows.len() - same);
        self.rows = new;
        self.scroller.update(cx, |scroller, cx| {
            let top = scroller.logical_scroll_top();
            scroller.splice(0..gone, added, cx);
            // Whoever was at the very top goes on reading there.
            if same > 0 && top.item_ix < gone {
                scroller.scroll_to_offset(ListOffset { item_ix: added, offset_in_item: px(0.) }, cx);
            }
        });
    }

    fn row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if index < AHEAD {
            self.look_back(cx);
        }
        let Some(row) = self.rows.get(index).cloned() else { return div().into_any_element() };
        let gap = match (&row, index.checked_sub(1).map(|before| &self.rows[before])) {
            (OldRow::Said { opens: false, .. }, _) => 3.,
            (OldRow::Said { .. }, Some(OldRow::Said { .. })) => 14.,
            (OldRow::Notice(_), Some(OldRow::Notice(_))) => 2.,
            (OldRow::Day(_), _) => 22.,
            _ => 12.,
        };
        let is_last = index + 1 == self.rows.len();
        let number_of_row = number_of(&row);
        let content = match row {
            OldRow::Beginning => self.beginning(cx),
            OldRow::Day(day) => between(words::day_name(day, ZonedDateTime::now().date()).into(), cx),
            OldRow::Notice(number) => aside(self.messages[number - self.before].text.clone().into(), cx),
            OldRow::Said { number, opens, closes } => self.bubble(number, opens, closes, window, cx),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(24.))
            .pt(px(gap))
            .when(is_last, |this| this.pb(px(24.)))
            .child(div().w_full().max_w(px(WIDTH)).child(self.keys.row(number_of_row, content)))
            .into_any_element()
    }

    fn beginning(&self, cx: &Context<Self>) -> AnyElement {
        let Some(chat) = self.chats.read(cx).chat(self.id) else { return div().into_any_element() };
        let style = cx.style();
        let c = &style.colors;
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(36.))
            .pb(px(12.))
            .child(old_face(chat, px(84.)))
            .child(div().mt(px(16.)).text_subtitle(&style).text_as_large_as(pt(27.)).child(chat.title.clone()))
            .child(div().mt(px(6.)).text_body(&style).text_color(c.text_secondary).child(format!(
                "{} from {}",
                words::many(chat.count(), "message", "messages"),
                chat.service
            )))
            .child(
                div()
                    .mt(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(Icon::Lock.size(px(12.)))
                    .child("End-to-end encrypted. Only you can read it."),
            )
            .into_any_element()
    }

    fn bubble(
        &mut self,
        number_in_chat: usize,
        opens: bool,
        closes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let message = self.messages[number_in_chat - self.before].clone();
        let chats = self.chats.read(cx);
        let chat = chats.chat(self.id);
        let author = message.from.and_then(|from| chat?.people.get(from));
        let is_mine = author.is_some_and(|author| author.is_me);
        let is_group = chat.is_some_and(|chat| chat.is_group);
        let name = author.map(|author| author.name.clone()).unwrap_or_default();
        let id = number_in_chat as u64;
        let side = if is_mine { Side::Mine } else { Side::Theirs };

        let frame = div().max_w(bubble::widest(&style)).min_w_0();
        let alone = only_emoji(&message.text).filter(|_| message.files.is_empty() && !message.is_left_out);
        let bubble = if let Some(emoji) = alone {
            frame.p(px(4.)).child(emoji_row(emoji, pt(LONE_EMOJI)))
        } else {
            let room = self.room;
            self.writings.hug(bubble::room_for_words(room, &style));
            let says = in_message(is_mine, cx, |cx| {
                let style = cx.style();
                let files = self.files.update(cx, |files, cx| files.of(&message.files, &[], id, room, window, cx));
                let words = (!message.text.trim().is_empty())
                    .then(|| self.writings.draw(id, &message.text, cx))
                    .map(|words| div().px(bubble::BESIDE).py(px(8.)).child(words));
                let left_out = message.is_left_out.then(|| {
                    div()
                        .px(px(15.))
                        .pt(px(9.))
                        .when(words.is_none(), |this| this.pb(px(9.)))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_body(&style)
                        .text_color(style.colors.text_secondary)
                        .child(Icon::Photos.size(px(16.)))
                        .child("Attachment not included in the export")
                });
                div().relative().flex().flex_col().children(files).children(left_out).children(words)
            });
            let ground = bubble::background(side, bubble::corners(side, opens, closes), cx);
            frame.relative().child(ground).child(says)
        };
        let before_it = said_before((!is_mine).then(|| first_name(&name)), None, &message.files, false);
        let time = closes.then(|| {
            let time = div().px(px(8.)).pt(px(5.)).text_caption(&style).child(words::time(message.at));
            time.text_color(c.text_tertiary)
        });
        let named = (opens && is_group && !is_mine).then(|| {
            let color = style.colors.of_name(&name);
            div()
                .aria_hidden()
                .pl(px(16.))
                .pb(px(4.))
                .text_caption(&style)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(first_name(&name).to_owned())
        });
        let column = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .map(|this| if is_mine { this.items_end() } else { this.items_start() })
            .child(only_said(before_it))
            .children(named)
            .child(bubble)
            .children(time);
        let front = (is_group && !is_mine).then(|| {
            // Next to the last bubble, not next to the time under it.
            div()
                .flex_none()
                .w(FACE)
                .flex()
                .flex_col()
                .justify_end()
                .pb(px(22.))
                .when(closes, |this| this.child(Avatar::new(name).size(FACE)))
        });
        div().w_full().flex().gap(px(10.)).children(front).child(column).into_any_element()
    }

    fn delete(&self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (id, this) = (self.id, cx.weak_entity());
        Sure::lose(
            "Delete this imported chat?",
            format!("This deletes “{title}” from all your devices. The original in the other app isn't affected."),
            "Delete",
            move |cx| {
                let session = Account::session(cx);
                let answer = online(cx, async move { session.delete_old_chat(id).await });
                let this = this.clone();
                cx.spawn(async move |cx| {
                    if let Err(error) = answer.await {
                        this.update(cx, |this, cx| {
                            this.trouble = Some(failure(&error, cx));
                            cx.notify();
                        })
                        .ok();
                    }
                })
                .detach();
            },
            window,
            cx,
        );
    }
}

impl Render for OldTalk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let Some(chat) = self.chats.read(cx).chat(self.id).cloned() else {
            let words = div().size_full().flex().items_center().justify_center();
            let words = words.child(match self.chats.read(cx).0.ready() {
                Some(_) => div().text_body(&cx.style()).child("This chat no longer exists.").into_any_element(),
                None => progress_ring("opening-old", px(30.), cx).into_any_element(),
            });
            return screen(Toolbar::new(MESSAGES.name), words, cx).into_any_element();
        };
        let title = chat.title.clone();
        let toolbar = Toolbar::new(chat.title.clone())
            .sign(div().pr(px(4.)).child(old_face(&chat, px(28.))))
            .detail(format!("Imported from {}, read-only", chat.service))
            .right(
                Button::icon_only("delete-old", Icon::Delete, "Delete imported chat")
                    .on_click(cx.listener(move |this, _, window, cx| this.delete(&title, window, cx))),
            );
        let toolbar = if self.is_inner { toolbar.inner() } else { toolbar };
        if !self.is_inner {
            self.room = window.viewport_size().width;
        }
        let trouble = self.files.update(cx, |files, cx| files.trouble(cx));
        let trouble = trouble.or_else(|| {
            let again = Button::new("again", "Try again").on_click(cx.listener(|this, _, _, cx| {
                this.trouble = None;
                this.open_page(cx);
                cx.notify();
            }));
            let words = self.trouble.clone()?;
            let notice = Notice::new(Tone::Critical, "Couldn't load part of this chat").text(words);
            Some(notice.child(div().flex().pt(px(6.)).child(again)).into_any_element())
        });
        let content = match self.rows.is_empty() && self.is_opening {
            true => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(progress_ring("opening-old", px(30.), cx))
                .into_any_element(),
            false => {
                let shown = MessageScroller::new("old-messages", self.scroller.clone(), move |index, window, cx| {
                    this.update(cx, |this, cx| this.row(index, window, cx))
                })
                .with_row_style(StyleRefinement::default().pb(px(0.)).px(px(0.)))
                .with_jump_button_label("Go to the end");
                let shown = messages("all", &self.scroller, shown, hub_chat_ui::look::jump(&cx.style()));
                let rows = self.rows.iter().map(|row| Some(number_of(row)));
                self.keys.around(rows, &self.scroller, shown, |_, _, _, _| false, window, cx).into_any_element()
            }
        };
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().w_full().child(content))
            .children(trouble.map(|trouble| div().flex_none().px(px(24.)).pb(px(12.)).child(trouble)));
        screen(toolbar, body, cx).into_any_element()
    }
}
