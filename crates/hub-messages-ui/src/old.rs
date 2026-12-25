//! Chats that somebody brought along from another app, to look back at. They are sealed page by page, so only those
//! pages are opened that somebody scrolls to.

use std::rc::Rc;

use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, ListAlignment, ListOffset, Pixels, SharedString, StyleRefinement,
    Window, div, px,
};
use hub_app::{Account, Loaded, Thing, failure, keep, keep_in, online, words};
use hub_chat_ui::{
    bubble::{self, Side, WIDEST, WIDTH},
    days::{between, day_name},
    written::Writings,
};
use hub_client::{OldChat, OldMessage, protocol::chats::OLD_CHATS};
use hub_ui::{
    ActiveStyle, Avatar, Button, Coming, Icon, Notice, StyledText, Sure, Tone, Toolbar, colors_of, progress_ring, pt,
    screen,
};
use jiff::{ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{
    MESSAGES,
    conversation::{FACE, aside},
    faces::emblem,
    rows::{SAME_BREATH, first_name, is_only_emoji, is_same_day},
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
        true => emblem("💬", &chat.title, size),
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

/// Messages are numbered from the beginning of the chat, however many of them are open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Beginning,
    Day(Date),
    Notice(usize),
    Said { number: usize, opens: bool, closes: bool },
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
    rows: Vec<Row>,
    scroller: Entity<MessageScrollerState>,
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
        let files = cx.new(|cx| Files::new(id, cx));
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
        let coming = self.rows.is_empty().then(|| Coming::new(cx));
        let (session, chat) = (Account::session(cx), self.id);
        let answer = online(cx, async move { session.old_page(chat, page).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_opening = false;
                match answer {
                    Ok(messages) => this.put_before(messages, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
            drop(coming);
        })
        .detach();
    }

    fn put_before(&mut self, page: Vec<OldMessage>, cx: &mut Context<Self>) {
        self.trouble = None;
        self.closed -= 1;
        self.before = self.before.saturating_sub(page.len());
        self.messages.splice(0..0, page.into_iter().map(Rc::new));
        let new = rows(&self.messages, self.before, self.closed == 0, &TimeZone::system());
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
        if index < AHEAD && self.closed > 0 && !self.is_opening && self.trouble.is_none() {
            self.open_page(cx);
        }
        let Some(row) = self.rows.get(index).cloned() else { return div().into_any_element() };
        let gap = match (&row, index.checked_sub(1).map(|before| &self.rows[before])) {
            (Row::Said { opens: false, .. }, _) => 3.,
            (Row::Said { .. }, Some(Row::Said { .. })) => 14.,
            (Row::Notice(_), Some(Row::Notice(_))) => 2.,
            (Row::Day(_), _) => 22.,
            _ => 12.,
        };
        let is_last = index + 1 == self.rows.len();
        let content = match row {
            Row::Beginning => self.beginning(cx),
            Row::Day(day) => between(day_name(day, ZonedDateTime::now().date()).into(), cx),
            Row::Notice(number) => aside(self.messages[number - self.before].text.clone().into(), cx),
            Row::Said { number, opens, closes } => self.said(number, opens, closes, window, cx),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(24.))
            .pt(px(gap))
            .when(is_last, |this| this.pb(px(24.)))
            .child(div().w_full().max_w(px(WIDTH)).child(content))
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

    fn said(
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
        let ink = if is_mine { c.on_said } else { c.text };

        let frame = div().max_w(px(WIDEST)).min_w_0();
        let bubble = if message.files.is_empty() && !message.is_left_out && is_only_emoji(&message.text) {
            let emoji = message.text.trim().to_owned();
            frame.text_emoji().text_size(pt(46.)).line_height(pt(58.)).px(px(4.)).child(emoji)
        } else {
            let room = self.room;
            let files = self.files.update(cx, |files, cx| files.of(&message.files, id, side, room, window, cx));
            let words = (!message.text.trim().is_empty())
                .then(|| self.writings.draw(id, &message.text, ink, side == Side::Mine, cx))
                .map(|words| div().px(px(15.)).py(px(9.)).child(words));
            let left_out = message.is_left_out.then(|| {
                div()
                    .px(px(15.))
                    .pt(px(9.))
                    .when(words.is_none(), |this| this.pb(px(9.)))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_body(&style)
                    .text_color(ink.opacity(0.65))
                    .child(Icon::Photos.size(px(16.)))
                    .child("Attachment not included in the export")
            });
            frame.relative().child(bubble::background(side, bubble::corners(side, opens, closes), 0., cx)).child(
                div().relative().flex().flex_col().text_color(ink).children(files).children(left_out).children(words),
            )
        };
        let time = closes.then(|| {
            let time = message.at.to_zoned_datetime(TimeZone::system()).strftime("%H:%M").to_string();
            let time = div().px(px(8.)).pt(px(5.)).text_caption(&style).text_size(pt(11.5)).child(time);
            time.text_color(c.text_tertiary)
        });
        let named = (opens && is_group && !is_mine).then(|| {
            let color = if style.dark { colors_of(&name).0 } else { colors_of(&name).1 };
            div()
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
        Sure::ask(
            "Delete this imported chat?",
            format!("This deletes “{title}” from all your devices. The original in the other app isn't affected."),
            "Delete",
            "Cancel",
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

/// Who speaks for how long, days, and what the other app said in between.
fn rows(messages: &[Rc<OldMessage>], before: usize, is_whole: bool, zone: &TimeZone) -> Vec<Row> {
    let mut rows = Vec::with_capacity(messages.len() + messages.len() / 8);
    if is_whole {
        rows.push(Row::Beginning);
    }
    let mut day = None;
    for (at, message) in messages.iter().enumerate() {
        let number = before + at;
        let date = message.at.to_zoned_datetime(zone.clone()).date();
        if day.replace(date) != Some(date) {
            rows.push(Row::Day(date));
        }
        if message.from.is_none() {
            rows.push(Row::Notice(number));
            continue;
        }
        let together = |a: &OldMessage, b: &OldMessage| {
            a.from == b.from && is_same_day(a.at, b.at, zone) && b.at.duration_since(a.at) < SAME_BREATH
        };
        let opens = !at.checked_sub(1).is_some_and(|other| together(&messages[other], message));
        let closes = !messages.get(at + 1).is_some_and(|other| together(message, other));
        rows.push(Row::Said { number, opens, closes });
    }
    rows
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
            return screen(Toolbar::new(MESSAGES.name).bare(), words, cx).into_any_element();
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
        let (viewer, trouble) = self.files.update(cx, |files, cx| (files.viewer(window, cx), files.trouble(cx)));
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
            false => MessageScroller::new("old-messages", self.scroller.clone(), move |index, window, cx| {
                this.update(cx, |this, cx| this.row(index, window, cx))
            })
            .with_row_style(StyleRefinement::default().pb(px(0.)).px(px(0.)))
            .with_jump_button_label("Go to the end")
            .with_jump_button_style(hub_chat_ui::look::jump(&cx.style()))
            .size_full()
            .into_any_element(),
        };
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().w_full().child(content))
            .children(trouble.map(|trouble| div().flex_none().px(px(24.)).pb(px(12.)).child(trouble)))
            .children(viewer);
        screen(toolbar, body, cx).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(at: &str, from: Option<usize>) -> Rc<OldMessage> {
        Rc::new(OldMessage {
            mark: vec![].into(),
            at: at.parse().unwrap(),
            from,
            text: "Hello".into(),
            files: vec![],
            is_left_out: false,
        })
    }

    /// Opening an earlier page changes nothing further down than the seam, so what people look at stays in place.
    #[test]
    fn earlier_pages_only_change_the_seam() {
        let all = [
            message("2024-05-01T10:00:00Z", None),
            message("2024-05-01T10:01:00Z", Some(0)),
            message("2024-05-02T10:00:00Z", Some(0)),
            message("2024-05-02T10:01:00Z", Some(0)),
            message("2024-05-02T10:02:00Z", Some(1)),
        ];
        let said = |number, opens, closes| Row::Said { number, opens, closes };
        let day = |day| Row::Day(Date::new(2024, 5, day).unwrap());
        let end = rows(&all[3..], 3, false, &TimeZone::UTC);
        assert_eq!(end, [day(2), said(3, true, true), said(4, true, true)]);
        let whole = rows(&all, 0, true, &TimeZone::UTC);
        let expected = [
            Row::Beginning,
            day(1),
            Row::Notice(0),
            said(1, true, true),
            day(2),
            said(2, true, false),
            said(3, false, true),
            said(4, true, true),
        ];
        assert_eq!(whole, expected);
    }
}
