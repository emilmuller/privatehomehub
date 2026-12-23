//! What there is to know about the chat with the assistant, on its right side: the topics in it, how to find one, and
//! what the assistant does by itself.

use std::{ops::Range, rc::Rc, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, HighlightStyle, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Subscription, Task, Window, div, px,
};
use hub_app::{Account, Hit, HomeAssistant, Loaded, failure, go_to, go_to_and, online, own_window, show};
use hub_client::protocol::ai::{Conversation, ConversationChange, ConversationKind, ConversationState, Found};
use hub_ui::{ActiveStyle, Button, Field, Icon, Light, Picked, StyledText, Sure, open_menu, side_heading, side_item};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    ASSISTANT,
    days::short_time,
    jobs,
    mind::MIND,
    page::{Assistant, thing_of, window_of},
};

pub const ABOUT_WIDTH: f32 = 272.;

/// Chats between people are sealed, and this one cannot be. It says so where the others say that they are.
const WHO_READS: &str =
    "Nobody else at home can read this. The hub and the AI model you chose read it, so that they can answer.";

/// How long nobody types before the hub is asked. Titles are searched here and at once.
const PAUSE: Duration = Duration::from_millis(140);

/// Letters shown around a word that was found.
const BEFORE: usize = 14;
const SHOWN: usize = 62;

/// What people are doing with the list.
#[derive(Default)]
pub struct Finder {
    field: Option<(Entity<InputState>, Subscription)>,
    /// What was said, for the words that are in the field.
    found: Vec<Found>,
    /// Whether the hub has answered for these words.
    is_done: bool,
    looking: Option<Task<()>>,
    naming: Option<(Uuid, Entity<InputState>, Subscription)>,
}

impl Finder {
    fn words(&self, cx: &gpui_kit::App) -> Vec<String> {
        self.field.as_ref().map(|(field, _)| words(&field.read(cx).value())).unwrap_or_default()
    }
}

impl Assistant {
    pub(crate) fn about(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = self.find_field(window, cx);
        let words = self.finder.words(cx);
        let lines = if words.is_empty() { self.all_lines(cx) } else { self.found_lines(&words, cx) };
        // A few are quicker to look through than to search.
        let is_long = self.topics().count() > 9;
        let running = self.jobs(cx).read(cx).running();
        let style = cx.style();
        let c = &style.colors;
        let count = (running > 0).then(|| running.to_string().into());
        let jobs = side_item("jobs", Icon::Clock, jobs::NAME, count, false, cx)
            .on_click(cx.listener(|this, _, _, cx| this.show_jobs(cx)));
        let knows = side_item("knows", Icon::Book, "What I know about you", None, false, cx)
            .on_click(|_, _, cx| go_to(MIND.id, cx));
        div()
            .w(px(ABOUT_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .bg(c.side)
            .border_l_1()
            .border_color(c.divider)
            .child(div().flex_none().flex().flex_col().gap(px(2.)).px(px(8.)).pt(px(10.)).child(jobs).child(knows))
            .child(side_heading("Topics", cx).px(px(18.)))
            .children(is_long.then(|| div().flex_none().px(px(10.)).pb(px(6.)).child(field)))
            .child(div().id("topics").flex_1().min_h_0().overflow_y_scroll().px(px(8.)).pb(px(10.)).child(lines))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(8.))
                    .p(px(14.))
                    .border_t_1()
                    .border_color(c.divider)
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(div().flex_none().pt(px(2.)).child(Icon::Info.size(px(12.))))
                    .child(div().min_w_0().child(WHO_READS)),
            )
            .into_any_element()
    }

    fn find_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Field {
        let (field, _) = self.finder.field.get_or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
            let changes = cx.subscribe_in(&field, window, |this, field, event, window, cx| match event {
                InputEvent::Change => this.find(cx),
                InputEvent::PressEnter { .. } => {
                    if let Some(first) = this.first_found(cx) {
                        field.update(cx, |field, cx| field.set_value("", window, cx));
                        this.find(cx);
                        this.show(first, cx);
                        this.write(window, cx);
                    }
                }
                _ => {}
            });
            (field, changes)
        });
        Field::new(field, "Search in what was said").bare().icon(Icon::Search)
    }

    /// Asks the hub what was said with these words or about the same thing.
    fn find(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.finder.is_done = false;
        let words = self.finder.words(cx).join(" ");
        if words.is_empty() {
            self.finder.found.clear();
            self.finder.looking = None;
            return;
        }
        let ai = Account::session(cx).ai();
        // The one before is dropped, so only the last words count.
        self.finder.looking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(answer) = this.update(cx, |_, cx| online(cx, async move { ai.search(&words).await })) else {
                return;
            };
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.finder.is_done = true;
                match answer {
                    Ok(found) => this.finder.found = found,
                    Err(error) => {
                        failure(&error, cx);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn first_found(&self, cx: &gpui_kit::App) -> Option<Uuid> {
        let words = self.finder.words(cx);
        let named = self.named(&words).next().map(|conversation| conversation.id);
        named.or_else(|| self.finder.found.first().map(|found| found.conversation))
    }

    /// Those whose title has all of the words, also when they were put away.
    fn named<'a>(&'a self, words: &'a [String]) -> impl Iterator<Item = &'a Conversation> {
        let all = self.conversations.ready().map(Vec::as_slice).unwrap_or_default();
        let is_named = |conversation: &&Conversation| {
            let title = conversation.title.to_lowercase();
            !words.is_empty() && words.iter().all(|word| title.contains(word))
        };
        all.iter().filter(|conversation| conversation.kind != ConversationKind::Tidying).filter(is_named)
    }

    fn selected(&self, cx: &Context<Self>) -> Option<Uuid> {
        self.open.as_ref().filter(|_| !self.shows_jobs).and_then(|open| open.read(cx).id)
    }

    fn all_lines(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected(cx);
        let style = cx.style();
        self.conversations.show(cx, |_| {
            let mut topics = self.topics().peekable();
            if topics.peek().is_none() {
                let words = "Whatever you talk about is sorted into topics here, so that you can find it again.";
                return div().px(px(10.)).py(px(4.)).text_caption(&style).child(words).into_any_element();
            }
            let lines: Vec<_> = topics.map(|topic| self.line(topic, selected, cx)).collect();
            div().flex().flex_col().gap(px(1.)).children(lines).into_any_element()
        })
    }

    fn found_lines(&self, words: &[String], cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected(cx);
        let named: Vec<_> = self.named(words).take(8).map(|one| self.line(one, selected, cx)).collect();
        // The best place of each conversation is enough to recognize it.
        let mut seen = Vec::new();
        let places: Vec<_> = self
            .finder
            .found
            .iter()
            .filter(|found| {
                let is_new = !seen.contains(&found.conversation);
                seen.push(found.conversation);
                is_new
            })
            .take(20)
            .map(|found| self.place(found, words, cx))
            .collect();
        let style = cx.style();
        let nothing = named.is_empty() && places.is_empty() && self.finder.is_done;
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .when(!named.is_empty(), |this| this.child(self.heading("By name", cx)).children(named))
            .when(!places.is_empty(), |this| this.child(self.heading("In what was said", cx)).children(places))
            .when(nothing, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.))
                        .pt(px(44.))
                        .px(px(20.))
                        .text_center()
                        .text_body(&style)
                        .text_color(style.colors.text_tertiary)
                        .child(Icon::Search.size(px(20.)))
                        .child("Nothing found. Try another word."),
                )
            })
            .into_any_element()
    }

    /// Something that was said, with the words that were searched for lit up.
    fn place(&self, found: &Found, words: &[String], cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (text, lit) = excerpt(&found.text, words);
        let light = HighlightStyle {
            color: Some(c.accent_text),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let text = gpui_kit::StyledText::new(text).with_highlights(lit.into_iter().map(|range| (range, light)));
        let (conversation, entry) = (found.conversation, found.entry);
        div()
            .id(("place", entry.as_u128() as u64))
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(12.))
            .py(px(8.))
            .rounded(style.metrics.control_radius)
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(cx.listener(move |this, _, _, cx| this.show_place(conversation, entry, cx)))
            .child(div().truncate().text_body(&style).child(title(&found.title)))
            .child(div().text_caption(&style).text_color(c.text_secondary).line_clamp(2).child(text))
            .into_any_element()
    }

    fn heading(&self, words: &'static str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        div()
            .px(px(12.))
            .pt(px(14.))
            .pb(px(4.))
            .text_caption(&style)
            .text_color(style.colors.text_tertiary)
            .child(words)
    }

    fn line(&self, conversation: &Conversation, selected: Option<Uuid>, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = conversation.id;
        if let Some((_, name, _)) = self.finder.naming.as_ref().filter(|(naming, ..)| *naming == id) {
            return div().px(px(2.)).py(px(2.)).child(Field::new(name, "Name").bare()).into_any_element();
        }
        let is_selected = selected == Some(id);
        let mark = match conversation.state {
            ConversationState::Working => {
                Some(Light::new(("light", id.as_u128() as u64), px(12.)).working(true).into_any_element())
            }
            ConversationState::Waiting => Some(div().size(px(8.)).rounded_full().bg(c.waiting).into_any_element()),
            ConversationState::Failed => {
                Some(Icon::Warning.size(px(12.)).text_color(c.waiting_text).into_any_element())
            }
            ConversationState::Idle => {
                let at = short_time(conversation.updated_at, &ZonedDateTime::now());
                let at = div().text_caption(&style).text_size(px(11.)).text_color(c.text_tertiary).child(at);
                Some(at.into_any_element())
            }
        };
        let group = SharedString::from(format!("line-{id}"));
        let more = Button::icon_only(("more", id.as_u128() as u64), Icon::More, "More").on_click(cx.listener(
            move |this, event: &gpui_kit::ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_menu(id, event.position(), window, cx);
            },
        ));
        div()
            .id(("conversation", id.as_u128() as u64))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .pl(px(10.))
            .pr(px(10.))
            .rounded(style.metrics.control_radius)
            .cursor_pointer()
            .map(|this| match is_selected {
                true => this.bg(c.selected),
                false => this.hover(|this| this.bg(c.subtle_hover)).active(|this| this.bg(c.subtle_pressed)),
            })
            .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    return this.open_apart(id, cx);
                }
                this.show(id, cx);
                this.write(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(id, event.position, window, cx);
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_body(&style)
                    .text_color(if is_selected { c.text } else { c.text_secondary })
                    .child(title(&conversation.title)),
            )
            .children(mark)
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .opacity(0.)
                    .group_hover(group, |this| this.opacity(1.))
                    .child(div().rounded(px(6.)).bg(c.flyout).child(more)),
            )
            .into_any_element()
    }

    fn open_menu(&self, id: Uuid, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.conversations.ready().map(Vec::as_slice).unwrap_or_default();
        let Some(conversation) = all.iter().find(|conversation| conversation.id == id) else { return };
        let options = vec![
            Picked::from("Open in its own window").icon(Icon::Apart),
            Picked::from("Rename").icon(Icon::Edit).divided(),
            Picked::from("Delete").icon(Icon::Delete),
        ];
        let (name, this) = (title(&conversation.title), cx.weak_entity());
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let name = name.clone();
            let _ = this.update(cx, |this, cx| match index {
                0 => this.open_apart(id, cx),
                1 => this.rename(id, window, cx),
                _ => this.delete(id, name, window, cx),
            });
        };
        open_menu(at, options, on_pick, window, cx);
    }

    fn rename(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.conversations.ready().map(Vec::as_slice).unwrap_or_default();
        let Some(now) = all.iter().find(|conversation| conversation.id == id).map(|one| one.title.clone()) else {
            return;
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(now));
        let done = cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.named_so(cx);
                this.write(window, cx);
            }
            InputEvent::Blur => this.named_so(cx),
            _ => {}
        });
        self.finder.naming = Some((id, name.clone(), done));
        cx.notify();
        // The menu gives the focus back when it closes, so this has to come after it.
        window.defer(cx, move |window, cx| {
            name.update(cx, |name, cx| {
                name.focus(window, cx);
                name.select_all(window, cx);
            });
        });
    }

    fn named_so(&mut self, cx: &mut Context<Self>) {
        let Some((id, name, _)) = self.finder.naming.take() else { return };
        cx.notify();
        let name = name.read(cx).value().trim().to_owned();
        let Some(conversation) = self.known_line(id).filter(|one| !name.is_empty() && one.title != name) else {
            return;
        };
        conversation.title.clone_from(&name);
        self.change(id, ConversationChange { title: Some(name), ..Default::default() }, cx);
    }

    fn known_line(&mut self, id: Uuid) -> Option<&mut Conversation> {
        match &mut self.conversations {
            Loaded::Ready(all) => all.iter_mut().find(|conversation| conversation.id == id),
            _ => None,
        }
    }

    fn delete(&mut self, id: Uuid, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let delete = move |cx: &mut gpui_kit::App| {
            let ai = Account::session(cx).ai();
            let _ = this.update(cx, |_, cx| {
                // It leaves the list on all devices when the hub says that it is gone.
                let answer = online(cx, async move { ai.delete(id).await });
                cx.spawn(async move |this, cx| {
                    if let Err(error) = answer.await {
                        let _ = this.update(cx, |_, cx| failure(&error, cx));
                    }
                })
                .detach();
            });
        };
        let words = format!(
            "Everything you said about “{name}” is deleted for good, with what is planned in it. What the assistant made \
             or remembered there stays."
        );
        Sure::ask("Delete this topic?", words, "Delete", "Keep it", delete, window, cx);
    }
}

/// For the search for everything: conversations by name first, and then what was said in them.
pub fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let words: Vec<String> = words.split_whitespace().map(str::to_owned).collect();
    let show = |id: Uuid, entry: Option<Uuid>| -> Rc<dyn Fn(&mut Window, &mut App)> {
        Rc::new(move |_, cx| {
            if own_window(&window_of(id), cx).is_some() && entry.is_none() {
                return show(thing_of(id, "".into()), cx);
            }
            let show = move |window: &mut Window, cx: &mut App| {
                Assistant::of(window, cx).update(cx, |this, cx| match entry {
                    Some(entry) => this.show_place(id, entry, cx),
                    None => this.show(id, cx),
                });
            };
            go_to_and(ASSISTANT.id, show, cx);
        })
    };
    let listening = Assistant::listening(cx);
    let hit =
        |name: &str, note: SharedString, open| Hit { icon: Icon::Sparkle, color: None, title: title(name), note, open };
    let mut hits: Vec<Hit> = Vec::new();
    let mut known = Vec::new();
    let topic = SharedString::from(format!("Topic with {}", HomeAssistant::called(cx)));
    for conversation in listening.read(cx).named(&words).take(4) {
        known.push(conversation.id);
        hits.push(hit(&conversation.title, topic.clone(), show(conversation.id, None)));
    }
    let ai = Account::session(cx).ai();
    let asked = words.join(" ");
    let answer = online(cx, async move { ai.search(&asked).await });
    cx.spawn(async move |_| {
        for found in answer.await.unwrap_or_default() {
            if !known.contains(&found.conversation) && hits.len() < 6 {
                known.push(found.conversation);
                let note = excerpt(&found.text, &words).0.into();
                hits.push(hit(&found.title, note, show(found.conversation, Some(found.entry))));
            }
        }
        hits
    })
}

fn title(title: &str) -> SharedString {
    match title.trim() {
        "" => "New topic".into(),
        title => title.to_owned().into(),
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

/// A line or two around the first of the words, and where the words are in it.
fn excerpt(text: &str, words: &[String]) -> (String, Vec<Range<usize>>) {
    // Only the words matter here, not how the answer looked.
    let plain: String = text.chars().filter(|letter| !matches!(letter, '*' | '#' | '`' | '|')).collect();
    let plain = plain.split_whitespace().filter(|word| *word != "-").collect::<Vec<_>>().join(" ");
    let first = matches(&plain, words).first().map_or(0, |range| range.start);
    let mut start = plain[..first].char_indices().rev().nth(BEFORE).map_or(0, |(at, _)| at);
    if start > 0 {
        // Begins with a whole word.
        start = plain[start..first].find(' ').map_or(first, |space| start + space + 1);
    }
    let end = plain[start..].char_indices().nth(SHOWN).map_or(plain.len(), |(at, _)| start + at);
    let mut shown = String::new();
    if start > 0 {
        shown.push('…');
    }
    shown.push_str(plain[start..end].trim_end());
    if end < plain.len() {
        shown.push('…');
    }
    let lit = matches(&shown, words);
    (shown, lit)
}

/// Where words begin with one of these, from first to last and without overlaps.
fn matches(text: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut is_start = true;
    let mut until = 0;
    for (at, letter) in text.char_indices() {
        let begins = is_start && letter.is_alphanumeric() && at >= until;
        is_start = !letter.is_alphanumeric();
        if !begins {
            continue;
        }
        let longest = words.iter().filter_map(|word| begins_with(&text[at..], word)).max();
        if let Some(length) = longest {
            until = at + length;
            found.push(at..until);
        }
    }
    found
}

/// How long the beginning is that is the same as `word`, which is in small letters.
fn begins_with(text: &str, word: &str) -> Option<usize> {
    let mut wanted = word.chars().peekable();
    for (at, letter) in text.char_indices() {
        if wanted.peek().is_none() {
            return Some(at);
        }
        if !letter.to_lowercase().all(|letter| wanted.next() == Some(letter)) {
            return None;
        }
    }
    wanted.peek().is_none().then_some(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_words_that_were_found() {
        let (text, lit) = excerpt("**Leo's** dentist\nis on Tuesday.", &words("TUES dent"));
        assert_eq!(text, "Leo's dentist is on Tuesday.");
        assert_eq!(lit.into_iter().map(|range| &text[range]).collect::<Vec<_>>(), ["dent", "Tues"]);
    }

    #[test]
    fn long_texts_begin_near_the_word() {
        let long = format!("{}æøå the blåbær are ripe {}", "one two three ".repeat(30), "and more ".repeat(40));
        let (text, lit) = excerpt(&long, &words("Blåbær"));
        assert!(text.starts_with('…') && text.ends_with('…') && text.chars().count() < SHOWN + 3, "{text}");
        assert_eq!(&text[lit[0].clone()], "blåbær");
        assert_eq!(excerpt("", &words("a")), (String::new(), vec![]));
        assert_eq!(excerpt("İstanbul", &words("ist")).0, "İstanbul");
    }
}
