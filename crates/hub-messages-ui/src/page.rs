//! The whole page: chats on the left, the open one in the middle, and what there is to know about it on the right.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::base::motion::transition;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, ElementId, Entity, FontWeight, Role, SharedString, Subscription, Window, div,
    linear_color_stop, linear_gradient, px,
};
use hub_app::keep;
use hub_chat_ui::motion::{quick, smooth};
use hub_client::messenger::{Body, ChatView, MemberRole};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, Light, Notice, Portrait, StyledText, Tone, badge, glass, glow, motion::Rise,
    progress_ring, shine,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    chats::Chats,
    conversation::Conversation,
    details::{self, details},
    faces::{face, others},
    glance::last_words,
    rows::{first_name, in_short, short_time},
    start::{NewChat, Started},
};

const LIST_WIDTH: f32 = 316.;
/// What the navigation of the app takes away.
const NAVIGATION: f32 = 236.;

pub struct Messages {
    chats: Entity<Chats>,
    open: Option<Entity<Conversation>>,
    /// Those that were opened since the app started, so that going back to one is instant.
    known: HashMap<Uuid, Entity<Conversation>>,
    /// To open as soon as there is a window to do it in.
    wanted: Option<Uuid>,
    search: Option<Entity<InputState>>,
    shows_details: bool,
    /// Counts what was opened, so that each one moves into view.
    visit: usize,
    subscriptions: Vec<Subscription>,
}

impl Messages {
    /// The page of whoever is signed in.
    pub fn of(cx: &mut gpui_kit::App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        let chats = Chats::of(cx);
        let changes = cx.observe(&chats, |_, _, cx| cx.notify());
        Self {
            chats,
            open: None,
            known: HashMap::new(),
            wanted: None,
            search: None,
            shows_details: false,
            visit: 0,
            subscriptions: vec![changes],
        }
    }

    pub fn chats(&self) -> &Entity<Chats> {
        &self.chats
    }

    /// Opens a chat from somewhere else in the app.
    pub fn show_soon(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.wanted = Some(id);
        cx.notify();
    }

    fn show(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let is_open = self.open.as_ref().is_some_and(|open| open.read(cx).id == id);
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
        conversation.read(cx).composer.clone().update(cx, |composer, cx| composer.focus(window, cx));
        if !is_open {
            self.visit += 1;
        }
        self.open = Some(conversation);
        cx.notify();
    }

    fn start(&mut self, with: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = NewChat::ask(with, window, cx);
        self.subscriptions.push(cx.subscribe_in(&dialog, window, |this, _, Started(chat), window, cx| {
            this.show(*chat, window, cx);
        }));
    }

    // Drawing

    fn list(&self, search: &Entity<InputState>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let words = search.read(cx).value().trim().to_lowercase();
        let view = self.chats.read(cx).view().clone();
        let now = ZonedDateTime::now();
        let selected = self.open.as_ref().map(|open| open.read(cx).id);
        let mut lines: Vec<AnyElement> = Vec::new();
        for chat in &view.chats {
            let found = (!words.is_empty()).then(|| find(chat, &words));
            if matches!(found, Some(None)) {
                continue;
            }
            lines.push(self.line(chat, found.flatten(), selected, &now, cx));
        }
        let is_empty = lines.is_empty();
        let radius = style.metrics.card_radius;
        div()
            .flex_none()
            .w(px(LIST_WIDTH))
            .h_full()
            .pt(px(12.))
            .pb(px(16.))
            .pr(px(12.))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .rounded(radius)
                    .child(glass(radius))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .flex_none()
                            .h(px(60.))
                            .pl(px(20.))
                            .pr(px(12.))
                            .child(div().flex_1().text_subtitle(&style).child("Messages"))
                            .child(
                                Button::icon_only("new-chat", Icon::Compose, "New chat")
                                    .on_click(cx.listener(|this, _, window, cx| this.start(Vec::new(), window, cx))),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .px(px(12.))
                            .pb(px(10.))
                            .child(Field::new(search, "Search in your chats").bare().icon(Icon::Search)),
                    )
                    .child(
                        div()
                            .id("chats")
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(8.))
                            .pb(px(10.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(lines)
                            .when(is_empty && !words.is_empty(), |this| {
                                this.child(
                                    div().p(px(16.)).text_center().text_caption(&style).child("Nobody said that"),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn line(
        &self,
        chat: &Arc<ChatView>,
        found: Option<String>,
        selected: Option<Uuid>,
        now: &ZonedDateTime,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = chat.id;
        let is_selected = selected == Some(id);
        let is_new = chat.unread > 0;
        let writers = self.chats.read(cx).writers(chat);
        let words = match (writers.as_slice(), found) {
            (_, Some(found)) => found,
            ([writer], _) => format!("{} is writing…", first_name(&writer.name)),
            ([_, ..], _) => "Several are writing…".into(),
            _ => last_words(chat).unwrap_or_else(|| "Say hello".into()),
        };
        let is_lively = !writers.is_empty();
        div()
            .id(ElementId::Uuid(id))
            .role(Role::Tab)
            .aria_label(chat.title.clone())
            .aria_selected(is_selected)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(66.))
            .px(px(11.))
            .rounded(px(17.))
            .border_1()
            .border_color(if is_selected { c.glow_border } else { gpui_kit::transparent_black() })
            .cursor_pointer()
            .map(|this| match is_selected {
                true => this.bg(c.glow_along()),
                false => this.hover(|this| this.bg(c.subtle_hover)).active(|this| this.bg(c.subtle_pressed)),
            })
            .when(chat.gone, |this| this.opacity(0.55))
            .on_click(cx.listener(move |this, _, window, cx| this.show(id, window, cx)))
            .child(face(chat, px(44.), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_body(&style)
                                    .font_weight(if is_new { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                    .child(chat.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_caption(&style)
                                    .text_size(px(11.5))
                                    .text_color(if is_new { c.accent_text } else { c.text_tertiary })
                                    .child(short_time(chat.at, now)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(20.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_caption(&style)
                                    .text_size(px(13.))
                                    .text_color(match (is_lively, is_new) {
                                        (true, _) => c.accent_text,
                                        (_, true) => c.text,
                                        _ => c.text_secondary,
                                    })
                                    .child(words),
                            )
                            .when(is_new, |this| this.child(badge(chat.unread, &style))),
                    ),
            )
            .into_any_element()
    }

    fn header(&self, chat: &ChatView, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let names: Vec<&str> = others(chat).map(|member| first_name(&member.name)).collect();
        let words = match (names.len(), chat.gone) {
            (_, true) => "You are not in it any more".to_owned(),
            (2.., _) => names.join(", "),
            _ => "Only for the two of you".to_owned(),
        };
        let has_ai = chat.has_ai();
        let ai = has_ai.then(|| {
            div()
                .id("ai-is-here")
                .role(Role::Button)
                .aria_label("The AI takes part in this chat")
                .flex()
                .items_center()
                .gap(px(9.))
                .h(px(34.))
                .pl(px(11.))
                .pr(px(14.))
                .rounded_full()
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(glow::violet().opacity(0.16), 0.),
                    linear_color_stop(glow::amber().opacity(0.14), 1.),
                ))
                .border_1()
                .border_color(glow::violet().opacity(0.22))
                .cursor_pointer()
                .hover(|this| this.border_color(glow::violet().opacity(0.5)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shows_details = !this.shows_details;
                    cx.notify();
                }))
                .child(Light::new("header-light", px(13.)))
                .child(div().text_caption(&style).text_color(c.text).child("The AI is here"))
        });
        let words =
            if has_ai && names.len() < 2 && !chat.gone { "The two of you and the AI".to_owned() } else { words };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(13.))
            .h(px(72.))
            .pl(px(20.))
            .pr(px(14.))
            .child(face(chat, px(42.), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_subtitle(&style).line_height(px(26.)).truncate().child(chat.title.clone()))
                    .child(div().text_caption(&style).truncate().child(words)),
            )
            .children(ai)
            .child(
                Button::icon_only(
                    "details-button",
                    Icon::Info,
                    if self.shows_details { "Hide the details" } else { "About this chat" },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shows_details = !this.shows_details;
                    cx.notify();
                })),
            )
            .into_any_element()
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
        if !chats.is_open() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(progress_ring("opening", px(30.), cx))
                .into_any_element();
        }
        let me = chats.me().map(|me| me.account);
        let contacts = chats.view().contacts.clone();
        let people = contacts
            .iter()
            .filter(|contact| !contact.is_ai() && Some(contact.account) != me && contact.identity.is_some())
            .take(6)
            .enumerate()
            .map(|(turn, contact)| {
                let account = contact.account;
                let start = cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, window, cx| {
                    let known = this.chats.read(cx).view().chats.iter().find_map(|chat| {
                        let is_theirs = chat.kind == hub_client::messenger::ChatKind::Direct
                            && others(chat).any(|member| member.address.account == account);
                        (is_theirs && !chat.gone).then_some(chat.id)
                    });
                    match known {
                        Some(chat) => this.show(chat, window, cx),
                        None => this.start(vec![account], window, cx),
                    }
                });
                let portrait = Portrait::new(
                    ElementId::Uuid(account),
                    contact.name.clone(),
                    first_name(&contact.name).to_owned(),
                    start,
                );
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
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(shine(glow::amber(), px(480.), if style.dark { 0.12 } else { 0.18 }))
                    .child(shine(glow::rose(), px(420.), if style.dark { 0.08 } else { 0.10 })),
            )
            .child(div().relative().text_title(&style).child("Who do you want to talk to?"))
            .child(
                div()
                    .relative()
                    .mt(px(8.))
                    .text_body(&style)
                    .text_size(px(15.))
                    .text_color(style.colors.text_secondary)
                    .child("What you write is only for them."),
            )
            .child(div().relative().mt(px(26.)).flex().flex_wrap().justify_center().gap(px(10.)).children(people))
            .child(
                div().relative().mt(px(26.)).child(
                    Button::new("start-group", "Start a group")
                        .icon(Icon::People)
                        .on_click(cx.listener(|this, _, window, cx| this.start(Vec::new(), window, cx))),
                ),
            )
            .into_any_element()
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

impl Render for Messages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let search = self.search.get_or_insert_with(|| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
            self.subscriptions.push(cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()));
            search
        });
        let search = search.clone();
        let view = self.chats.read(cx).view().clone();
        if let Some(wanted) = self.wanted.take_if(|wanted| view.chat(*wanted).is_some()) {
            self.show(wanted, window, cx);
        }
        let chat = self.open.as_ref().and_then(|open| view.chat(open.read(cx).id).cloned());
        if chat.is_none() {
            self.open = None;
        }
        let shows = self.shows_details && chat.is_some();
        let width = transition("details", if shows { details::WIDTH } else { 0. }, smooth(), window, cx);
        let strength = transition("details-strength", if shows { 1.0_f32 } else { 0. }, quick(), window, cx);
        if let Some(open) = &self.open {
            let room = window.viewport_size().width - px(LIST_WIDTH + NAVIGATION + width);
            open.update(cx, |open, _| open.is_narrow = room < px(560.));
        }
        let side = chat.as_ref().filter(|_| width > 0.).map(|chat| details(chat, cx));

        let middle = match (&chat, &self.open) {
            (Some(chat), Some(open)) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.header(chat, cx))
                // Words that scroll away end at a line that fades out to both sides.
                .child(div().flex().flex_none().h(px(1.)).px(px(28.)).children([90., 270.].map(|to| {
                    div().flex_1().h_full().bg(linear_gradient(
                        to,
                        linear_color_stop(style.colors.divider.opacity(0.), 0.),
                        linear_color_stop(style.colors.divider, 1.),
                    ))
                })))
                .child(div().flex_1().min_h_0().child(open.clone()))
                .rise(("visit", self.visit), 0)
                .into_any_element(),
            _ => self.welcome(cx),
        };
        let is_offline = self.chats.read(cx).is_open() && !view.online;
        let has_chats = !view.chats.is_empty();
        div()
            .size_full()
            .flex()
            .when(has_chats, |this| this.child(self.list(&search, cx)))
            .child(div().relative().flex_1().min_w_0().h_full().child(middle).when(is_offline, |this| {
                let words: SharedString = "Your hub is out of reach. What you write goes out later.".into();
                this.child(
                    div().absolute().top(px(82.)).left_0().right_0().flex().justify_center().child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .px(px(14.))
                            .py(px(8.))
                            .rounded_full()
                            .bg(style.colors.flyout)
                            .border_1()
                            .border_color(style.colors.card_border)
                            .shadow_md()
                            .text_caption(&style)
                            .child(progress_ring("reaching", px(13.), cx))
                            .child(words),
                    ),
                )
            }))
            .children(side.map(|side| {
                div()
                    .flex_none()
                    .w(px(width))
                    .h_full()
                    .pt(px(12.))
                    .pb(px(16.))
                    .overflow_hidden()
                    .opacity(strength)
                    .child(side)
            }))
    }
}
