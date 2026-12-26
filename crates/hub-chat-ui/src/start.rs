//! The page where a chat begins that belongs to no project: a greeting over the field, and under it what the assistant has
//! to say by itself, and a few things to ask for.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, FontWeight, Stateful, Window, div, px};
use hub_app::{Account, HomeAssistant, open_thing_from_afar, words::ago};
use hub_client::protocol::ai::{Content, Conversation, ConversationState, Notification, handling::CameFrom};
use hub_ui::{ActiveStyle, Icon, Scrolls, StyledText, high, side_heading};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{assistant::InView, composer::WIDEST, news::beginning, page::Page, talk::listening};

/// The icon of the assistant over the greeting.
pub(crate) const GREETING: &str = "greeting";

impl Page {
    /// While the page goes with the first words, `calm` goes to 0 and nothing but the icon is left. The room under it gets
    /// higher by `below` then, and it stays where it is until it glides to its place in the chat.
    pub(crate) fn greeting(&self, calm: f32, below: f32, cx: &App) -> AnyElement {
        let style = cx.style();
        let name = &cx.global::<Account>().me.person.name;
        let name = name.split_whitespace().next().unwrap_or(name).to_owned();
        let greeting = match ZonedDateTime::now().hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        let (mood, letters) = listening(self.doing(cx), self.written);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .pb(px(28. + below))
            .gap(px(18.))
            .child(HomeAssistant::face(GREETING, px(72.), cx).of(&self.light).mood(mood).letters(letters))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .opacity(calm)
                    .child(div().text_title(&style).child(format!("{greeting}, {name}")))
                    .child(
                        div()
                            .letters(style.metrics.subtitle)
                            .text_color(style.colors.text_secondary)
                            .child("How can I help?"),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn first_steps(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        const IDEAS: [(Icon, &str, &str); 3] = [
            (Icon::Table, "Make a shopping list", "Make a shopping list that everyone at home can add to"),
            (Icon::Calendar, "Plan the weekend", "What should we do this weekend?"),
            (Icon::Idea, "What can you do?", "What can you do for us?"),
        ];
        let assistant = self.assistant.read(cx);
        let waiting: Vec<Conversation> =
            assistant.chats().filter(|chat| chat.state == ConversationState::Waiting).take(3).cloned().collect();
        let news: Vec<Notification> = assistant.latest_news().cloned().collect();
        self.has_seen(&news, window, cx);
        let ideas = IDEAS.into_iter().map(|(icon, name, words)| self.idea(icon, name, words, cx));
        // Nobody would guess that a photo of a letter becomes events and reminders.
        let letter = chip(Icon::Named("mail-open"), "Add a letter", cx).on_click(cx.listener(|this, _, window, cx| {
            if let Some(composer) = &this.composer {
                composer.update(cx, |composer, cx| composer.choose_files(window, cx));
            }
        }));
        let ideas = std::iter::once(letter.into_any_element()).chain(ideas);
        let ideas = div().flex().flex_wrap().justify_center().gap(px(8.)).children(ideas.collect::<Vec<_>>());
        let news: Vec<_> = news.iter().map(|news| self.news_card(news, cx)).collect();
        let part = |name: &'static str, rows: Vec<AnyElement>, cx: &App| {
            let is_there = !rows.is_empty();
            is_there.then(|| div().flex().flex_col().gap(px(1.)).child(side_heading(name, cx)).children(rows))
        };
        let waiting: Vec<_> = waiting.iter().map(|chat| self.chat_row(chat, cx)).collect();
        div()
            .id("to-begin-with")
            .size_full()
            .scrolls()
            .flex()
            .flex_col()
            .items_center()
            .px(px(24.))
            .pt(px(18.))
            .pb(px(20.))
            .child(
                div()
                    .w_full()
                    .max_w(px(WIDEST))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(ideas)
                    .children(part("Waiting for you", waiting, cx))
                    .children(part("New", news, cx)),
            )
            .into_any_element()
    }

    /// Whoever has the page in front of them has read what is on it.
    fn has_seen(&self, news: &[Notification], window: &Window, cx: &mut Context<Self>) {
        let new: Vec<Uuid> = news.iter().filter(|news| !news.read).map(|news| news.id).collect();
        if new.is_empty() || !window.is_window_active() || self.in_view() != InView::News {
            return;
        }
        let assistant = self.assistant.clone();
        cx.defer(move |cx| assistant.update(cx, |assistant, cx| assistant.read_these(&new, cx)));
    }

    /// Something to ask for with a click.
    pub(crate) fn idea(&self, icon: Icon, name: &'static str, words: &'static str, cx: &Context<Self>) -> AnyElement {
        chip(icon, name, cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.say(vec![Content::Text { text: words.into() }], window, cx);
                this.write(window, cx);
            }))
            .into_any_element()
    }

    /// Something the assistant said without being asked.
    fn news_card(&self, news: &Notification, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (chat, about) = (news.conversation, news.about.clone());
        div()
            .id(("news", news.id.as_u64_pair().1))
            .flex()
            .gap(px(12.))
            .px(px(12.))
            .py(px(10.))
            .rounded(style.metrics.control_radius)
            .when(chat.is_some() || about.is_some(), |this| {
                this.hover(|this| this.bg(c.subtle_hover)).active(|this| this.bg(c.subtle_pressed)).on_click(
                    cx.listener(move |this, _, window, cx| match (&about, chat) {
                        (Some(CameFrom { thing, .. }), _) => open_thing_from_afar(thing, cx),
                        (None, Some(chat)) => {
                            this.show(chat, cx);
                            this.write(window, cx);
                        }
                        (None, None) => {}
                    }),
                )
            })
            .child(div().flex_none().pt(px(2.)).child(Icon::Bell.size(px(16.)).text_color(c.accent_text)))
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
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_body(&style)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(news.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_caption(&style)
                                    .text_color(c.text_tertiary)
                                    .child(ago(news.created_at)),
                            ),
                    )
                    .child(
                        div()
                            .text_caption(&style)
                            .text_color(c.text_secondary)
                            .line_clamp(2)
                            .child(beginning(&news.text)),
                    ),
            )
            .into_any_element()
    }
}

/// Something to begin with, under the field.
fn chip(icon: Icon, name: &'static str, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    div()
        .id(name)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(high(36.))
        .px(px(14.))
        .rounded_full()
        .border_1()
        .border_color(c.control_border)
        .bg(c.control)
        .text_body(&style)
        .text_color(c.text_secondary)
        .hover(|this| this.bg(c.control_hover).text_color(c.text))
        .active(|this| this.bg(c.control_pressed))
        .child(icon.size(px(16.)).text_color(c.accent_text))
        .child(name)
}
