//! The assistant in a small window over whatever somebody does, such as right above the taskbar of Windows. At first it is
//! only the field, and it grows with the answer. Whoever comes back soon finds the same chat there, and can go on with it
//! in the window of the assistant at any time.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, FontWeight, Pixels, Role, SharedString, Window, div, px};
use hub_app::{Loaded, keep};
use hub_client::protocol::ai::{Conversation, ConversationState};
use hub_ui::{ActiveStyle, Button, Icon, Notice, StyledText, Tone, high, smooth};
use uuid::Uuid;

use super::{Page, Place, Shown, begin, show};
use crate::{assistant::Assistant, composer::ROUND, transcript::Transcript};

/// The width of the window that it is made for, and the most that it needs in height.
pub const PANEL: (f32, f32) = (500., 640.);
/// Its corners go around those of the field.
pub const PANEL_RADIUS: Pixels = px(ROUND + BESIDE);
const BESIDE: f32 = 7.;
/// As high as a chat gets.
const MOST: Pixels = px(420.);
/// Until the first words are there.
const LEAST: Pixels = px(72.);
/// So many other chats stand over the field. The window of the assistant has them all.
const MOST_WAITING: usize = 3;

/// What was there last, for as long as somebody is signed in.
#[derive(Default)]
struct Last {
    chat: Option<(Uuid, Entity<Transcript>)>,
    /// How high it was, so that it does not open small and grow.
    height: Option<Pixels>,
}

/// Makes one for a window that has nothing else: with the answer to this question, or else with what was there last.
pub fn panel(question: Option<String>, window: &mut Window, cx: &mut Context<Page>) -> Page {
    let mut page = Page::new(Place::Panel, window, cx);
    match question {
        Some(question) => page.ask(question, None, window, cx),
        None => page.come_back_to_last(cx),
    }
    page
}

/// What a field that opens it says, somewhere else on the screen. Others may see it, so it does not say what this is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtField {
    pub words: &'static str,
    pub is_working: bool,
    /// The assistant has a question or an answer for somebody.
    pub waits: bool,
}

pub fn at_field(cx: &mut App) -> AtField {
    let last = keep(cx, |_| Last::default()).read(cx).chat.as_ref().map(|(id, _)| *id);
    let assistant = Assistant::listening(cx);
    let assistant = assistant.read(cx);
    let state = last.and_then(|last| Some(assistant.conversation(last)?.state));
    let has_answer = assistant.waiting().any(|chat| Some(chat.id) == last);
    let (words, is_working) = match state {
        Some(ConversationState::Working) => ("Working…", true),
        Some(ConversationState::Waiting) => ("Question", false),
        _ if has_answer => ("New answer", false),
        _ => ("Ask anything", false),
    };
    AtField { words, is_working, waits: assistant.waiting().next().is_some() }
}

/// Does this whenever [`at_field`] may say something else, for as long as somebody is signed in.
pub fn when_at_field(does: impl Fn(&mut App) + Clone + 'static, cx: &mut App) {
    let (last, does_too) = (keep(cx, |_| Last::default()), does.clone());
    cx.observe(&last, move |_, cx| does_too(cx)).detach();
    let assistant = Assistant::listening(cx);
    cx.observe(&assistant, move |_, cx| does(cx)).detach();
}

impl Page {
    fn come_back_to_last(&mut self, cx: &mut Context<Self>) {
        let last = keep(cx, |_| Last::default());
        let Some((id, transcript)) = last.read(cx).chat.clone() else { return };
        if self.goes_on(id, cx) {
            // It is in view at once, and gets what it has missed meanwhile.
            transcript.update(cx, Transcript::load);
            self.watch(&transcript, cx);
            self.known.insert(id, transcript);
            self.show(id, cx);
        }
    }

    /// Notes what is in view for the next time.
    pub(super) fn remember_last(&self, cx: &mut Context<Self>) {
        let last = keep(cx, |_| Last::default());
        let (chat, height) = match &self.shown {
            Shown::Chat(open) => {
                // It has no name of its own before the hub has made it.
                let Some(id) = open.transcript.read(cx).id else { return };
                (Some((id, open.transcript.clone())), open.timeline.read(cx).height())
            }
            _ => (None, None),
        };
        last.update(cx, |last, cx| {
            let is_other = last.chat.as_ref().map(|(id, _)| id) != chat.as_ref().map(|(id, _)| id);
            *last = Last { chat, height };
            if is_other {
                cx.notify();
            }
        });
    }

    pub(super) fn in_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let panel = div().relative().w_full().flex().flex_col();
        match self.assistant.read(cx).status_now().clone() {
            Loaded::Ready(status) if !status.ready => {
                let set_up = Button::new("set-up", "Set up").primary().on_click(|_, _, cx| begin(None, cx));
                let words = div().flex_1().min_w_0().child("No AI model is set up yet.");
                return panel.child(div().flex().items_center().gap(px(12.)).p(px(16.)).child(words).child(set_up));
            }
            Loaded::Ready(_) => {}
            other => return panel.child(div().p(px(16.)).child(other.show(cx, |_| div().into_any_element()))),
        }
        let composer = self.composer(window, cx);
        let waiting = matches!(self.shown, Shown::Start(_)).then(|| self.waiting(cx)).flatten();
        let is_bare = matches!(self.shown, Shown::Start(_)) && waiting.is_none();
        composer.update(cx, |composer, _| composer.is_bare = is_bare);
        let chat = match &self.shown {
            Shown::Chat(open) => {
                let known = open.timeline.read(cx).height();
                let height = known.or_else(|| keep(cx, |_| Last::default()).read(cx).height).unwrap_or(LEAST);
                // The chat always has all the room, so nothing in it moves while there is more and more to see of it.
                let whole = div().h(MOST).child(open.timeline.clone());
                Some(div().h(height.clamp(LEAST, MOST)).overflow_hidden().child(whole))
            }
            _ => None,
        };
        let head = chat.is_some().then(|| self.panel_head(cx));
        let trouble = self.trouble.clone().map(|words| {
            div().px(px(12.)).pt(px(12.)).child(Notice::new(Tone::Critical, "Something went wrong").text(words))
        });
        panel
            .child(smooth("head").children(head))
            .child(smooth("waiting").children(waiting))
            .child(smooth("chat").children(chat))
            .child(smooth("trouble").children(trouble))
            .child(div().p(px(BESIDE)).child(composer))
    }

    /// What the assistant has for somebody in other chats. It can wait until they have asked what they came for.
    fn waiting(&self, cx: &mut Context<Self>) -> Option<Div> {
        let style = cx.style();
        let c = &style.colors;
        let assistant = self.assistant.read(cx);
        let line = |chat: &Conversation| {
            let id = chat.id;
            let what = if chat.state == ConversationState::Waiting { "Question" } else { "New answer" };
            let title = assistant.title_of(id).unwrap_or("New chat".into());
            div()
                .id(SharedString::from(format!("waiting-{id}")))
                .role(Role::Button)
                .aria_label(format!("{what}: {title}"))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(high(38.))
                .px(px(12.))
                .rounded(px(ROUND + BESIDE - 6.))
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show(id, cx);
                    this.write(window, cx);
                }))
                .child(div().flex_none().size(px(7.)).rounded_full().bg(c.waiting))
                .child(div().flex_1().min_w_0().truncate().text_body(&style).child(title))
                .child(div().flex_none().text_caption(&style).text_color(c.text_secondary).child(what))
        };
        let lines: Vec<_> = assistant.waiting().take(MOST_WAITING).map(line).collect();
        (!lines.is_empty()).then(|| div().flex().flex_col().px(px(6.)).pt(px(6.)).children(lines))
    }

    /// What the chat is called, and where else it can go on.
    fn panel_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let id = self.open_id(cx);
        let title: SharedString = match id.and_then(|id| self.assistant.read(cx).title_of(id)) {
            Some(title) => title,
            None => "New chat".into(),
        };
        let again =
            Button::icon_only("new-chat", Icon::Compose, "New chat").on_click(cx.listener(|this, _, window, cx| {
                this.start(None, cx);
                this.write(window, cx);
            }));
        let elsewhere = id.map(|id| {
            Button::icon_only("window", Icon::Apart, "Open in new window").on_click(move |_, _, cx| show(id, cx))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(high(44.))
            .pl(px(18.))
            .pr(px(10.))
            .border_b_1()
            .border_color(style.colors.divider)
            .child(Icon::Assistant.size(px(18.)).flex_none().text_color(style.colors.accent_text))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(again)
            .children(elsewhere)
    }
}
