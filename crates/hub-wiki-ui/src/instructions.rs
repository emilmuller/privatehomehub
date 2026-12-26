//! What people want the assistant to do. [`Instructions`] has what is about one thing, such as a mail account, and also
//! stands in the settings of that thing. [`AllInstructions`] is the page of the wiki with all of them.

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, px};
use hub_app::{Account, Loaded, audiences, can_undo, failure, on_change, online, seen_by, seen_by_icon, visible_to};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        wiki::{AppliesTo, NewInstruction, SaveWikiPage, Topic, WikiCard, WikiLine, WikiPage, WikiTopic, with_notes},
    },
};
use hub_elements_ui::links::safe_links;
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Field, Icon, Kind, Notice, PAGE_EDGE, Picked, Scrolls, StyledText, Tone,
    Toolbar, in_order, page_column, row, screen, smooth,
};
use uuid::Uuid;

use crate::{
    blocks::{Change, heading, mark, rewritten},
    change::{unchanged, undo},
    reading::Leads,
    sign::sign,
    subject::Pages,
};

/// The instructions for one thing, to read, to add to and to change. Goes into any page.
pub struct Instructions {
    /// What they are about, and then whatever that is a part of, because those apply as well.
    about: Vec<AppliesTo>,
    /// Those who can have a page about it, the ones that are asked for a new instruction first.
    whose: Vec<Audience>,
    pages: Loaded<Vec<WikiPage>>,
    /// What each topic is called, if there are several.
    topics: Loaded<Vec<WikiTopic>>,
    new: Entity<InputState>,
    new_of: Audience,
    new_about: usize,
    writing: Option<Writing>,
    is_busy: bool,
    trouble: Option<SharedString>,
    _typing: Subscription,
}

/// Somebody changes a line.
struct Writing {
    page: Uuid,
    line: u32,
    text: Entity<InputState>,
    _typing: Subscription,
}

impl Instructions {
    /// For something that only this person has, such as a mail account. What they want for all of their mail is there, too.
    pub fn own(topic: &Topic, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let about = topic.with_all_above().into_iter().rev().map(AppliesTo::from).collect();
        Self::of(about, vec![Audience::Private], window, cx)
    }

    fn of(about: Vec<AppliesTo>, whose: Vec<Audience>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new = cx.new(|cx| InputState::new(window, cx).placeholder("Add an instruction"));
        let typing = cx.subscribe_in(&new, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.add(window, cx),
            _ => cx.notify(),
        });
        let (topics, all) = (about.clone(), whose.clone());
        Loaded::follow(
            cx,
            &["wiki"],
            |this: &mut Self| &mut this.pages,
            move |session| {
                let (topics, all) = (topics.clone(), all.clone());
                async move {
                    let mut pages = Vec::new();
                    for about in &topics {
                        for of in &all {
                            pages.extend(session.wiki_instructions(*of, about).await?);
                        }
                    }
                    Ok(pages)
                }
            },
        );
        if about.len() > 1 {
            Loaded::follow(
                cx,
                &["mailboxes"],
                |this: &mut Self| &mut this.topics,
                |session| async move { session.wiki_topics().await },
            );
        }
        Self {
            about,
            new_of: whose[0],
            new_about: 0,
            whose,
            pages: Loaded::Loading,
            topics: Loaded::Loading,
            new,
            writing: None,
            is_busy: false,
            trouble: None,
            _typing: typing,
        }
    }

    /// Asks the hub for a change. What is on the pages by then comes by itself.
    fn ask<T: Send + 'static, F: Future<Output = Result<T, Error>> + Send + 'static>(
        &mut self,
        call: impl FnOnce(Session) -> F,
        then: impl FnOnce(T, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        (self.is_busy, self.trouble) = (true, None);
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_busy = false;
                match answer {
                    Ok(value) => {
                        this.writing = None;
                        then(value, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.new.read(cx).value().trim().to_owned();
        if text.is_empty() || self.is_busy {
            return;
        }
        self.new.update(cx, |new, cx| new.set_value("", window, cx));
        let new = NewInstruction { of: self.new_of, applies_to: self.about[self.new_about].clone(), text };
        self.ask(async move |session: Session| session.instruct(&new).await, |_, _| {}, cx);
    }

    fn write(&mut self, page: Uuid, line: &WikiLine, window: &mut Window, cx: &mut Context<Self>) {
        let words = mark(&line.text).1.to_owned();
        let text = cx.new(|cx| InputState::new(window, cx).default_value(words));
        text.update(cx, |text, cx| text.focus(window, cx));
        let typing = cx.subscribe(&text, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.write_done(cx),
            _ => cx.notify(),
        });
        self.writing = Some(Writing { page, line: line.number, text, _typing: typing });
        cx.notify();
    }

    fn write_done(&mut self, cx: &mut Context<Self>) {
        let Some(writing) = &self.writing else { return };
        let (page, line) = (writing.page, writing.line);
        let words = writing.text.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" ");
        self.change(page, line, Some(words).filter(|words| !words.is_empty()), cx);
    }

    /// Says something else in a line, or takes it away.
    fn change(&mut self, page: Uuid, number: u32, words: Option<String>, cx: &mut Context<Self>) {
        let pages = self.pages.ready().map_or(&[][..], |pages| pages);
        let Some(page) = pages.iter().find(|other| other.card.id == page) else { return };
        let Some(line) = page.lines.iter().find(|line| line.number == number) else { return };
        let before = unchanged(page);
        let is_last = page.lines.iter().all(|line| line.number == number || heading(&line.text).is_some());
        if words.is_none() && is_last {
            let (of, id, version) = (page.card.of, page.card.id, page.version);
            let call = async move |session: Session| session.remove_wiki_page(of, id).await;
            let then = move |(), cx: &mut App| {
                can_undo(async move |session: Session| session.go_back_in_wiki(of, id, version).await.map(drop), cx);
            };
            return self.ask(call, then, cx);
        }
        let with = words.map(|words| {
            with_notes(&format!("{}{words}", mark(&line.text).0), line.sources.iter().map(|cite| cite.source))
        });
        let save = SaveWikiPage { text: rewritten(page, &Change::Replace { line: number, with }), ..before.clone() };
        let call = async move |session: Session| session.save_wiki_page(&save).await;
        self.ask(call, |saved, cx| can_undo(move |session| undo(session, before, unchanged(&saved.page)), cx), cx);
    }

    fn name_of(&self, about: &AppliesTo) -> Option<SharedString> {
        let topic = self.topics.ready()?.iter().find(|topic| topic.applies_to == *about)?;
        Some(topic.name.clone().into())
    }

    fn line(&self, page: &WikiPage, line: &WikiLine, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, number) = (page.card.id, line.number);
        let key = SharedString::from(format!("{id}-{number}"));
        if let Some(writing) = self.writing.as_ref().filter(|writing| (writing.page, writing.line) == (id, number)) {
            let cancel =
                Button::cancel("cancel-instruction").kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                    this.writing = None;
                    cx.notify();
                }));
            let save = Button::new("save-instruction", "Save")
                .primary()
                .busy(self.is_busy)
                .on_click(cx.listener(|this, _, _, cx| this.write_done(cx)));
            return div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(16.))
                .py(px(7.))
                .child(div().flex_1().child(Field::new(&writing.text, "Instruction").bare()))
                .child(cancel)
                .child(save)
                .into_any_element();
        }
        let words = mark(&line.text).1.to_owned();
        let is_heading = heading(&line.text).is_some();
        let text = safe_links(TextView::markdown(key.clone(), words)).selectable(true);
        let text = if is_heading { text.text_strong(&style) } else { text.text_body(&style) };
        let wider = page.card.applies_to.as_ref().filter(|about| **about != self.about[0]);
        let wider = wider.and_then(|about| self.name_of(about)).map(|name| div().text_caption(&style).child(name));
        let seen = (self.whose.len() > 1).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .text_caption(&style)
                .child(seen_by_icon(page.card.of).size(px(12.)).flex_none().text_color(c.text_tertiary))
                .child(seen_by(page.card.of, cx))
        });
        let edited = line.clone();
        let edit = Button::icon_only("edit", Icon::Edit, "Edit")
            .on_click(cx.listener(move |this, _, window, cx| this.write(id, &edited, window, cx)));
        let remove = Button::icon_only("remove", Icon::Delete, "Delete")
            .on_click(cx.listener(move |this, _, _, cx| this.change(id, number, None, cx)));
        div()
            .id(key)
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(16.))
            .pr(px(8.))
            .py(px(7.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(text).children(wider).children(seen))
            .child(edit)
            .child(remove)
            .into_any_element()
    }
}

impl Render for Instructions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let pages = match &self.pages {
            Loaded::Ready(pages) => pages.as_slice(),
            _ => &[],
        };
        let rows: Vec<(SharedString, AnyElement)> = pages
            .iter()
            .flat_map(|page| page.lines.iter().map(move |line| (page, line)))
            .filter(|(_, line)| !line.text.trim().is_empty())
            .enumerate()
            .map(|(at, (page, line))| {
                let key = format!("{}-{}", page.card.id, line.number).into();
                let row = div().when(at > 0, |this| this.border_t_1().border_color(c.divider));
                (key, row.child(self.line(page, line, cx)).into_any_element())
            })
            .collect();
        let has_rows = !rows.is_empty();
        let is_writing = !self.new.read(cx).value().trim().is_empty();
        let this = cx.weak_entity();
        let names: Option<Vec<Picked>> = self.about.iter().map(|about| Some(self.name_of(about)?.into())).collect();
        let about = names.filter(|names| names.len() > 1 && is_writing).map(|names| {
            let this = this.clone();
            let choice = Choice::new("new-instruction-about", names, Some(self.new_about)).label("Applies to");
            choice.width(px(230.)).on_pick(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.new_about = index;
                    cx.notify();
                });
            })
        });
        let whom = (self.whose.len() > 1 && is_writing).then(|| {
            let choice = visible_to("new-instruction-for", self.new_of, cx, move |of, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.new_of = of;
                    cx.notify();
                });
            });
            choice.width(px(190.))
        });
        let add = Button::new("add-instruction", "Add")
            .busy(self.is_busy && self.writing.is_none())
            .disabled(!is_writing)
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let new = div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .when(has_rows, |this| this.border_t_1().border_color(c.divider))
            .child(div().flex_1().min_w(px(220.)).child(Field::new(&self.new, "Add an instruction").bare()))
            .children(about)
            .children(whom)
            .child(add);
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().pb(px(10.)).child(Notice::new(Tone::Caution, "Couldn't save").text(words)));
        div()
            .w_full()
            .child(smooth("trouble").children(trouble))
            .child(Card::new().flush().child(in_order("instructions", px(0.), rows)).child(new))
    }
}

/// Everything that the assistant has been told, in one place.
pub struct AllInstructions {
    pages: Entity<Pages>,
    topics: Loaded<Vec<WikiTopic>>,
    each: HashMap<AppliesTo, Entity<Instructions>>,
}

impl EventEmitter<Leads> for AllInstructions {}

impl AllInstructions {
    pub fn new(pages: &Entity<Pages>, cx: &mut Context<Self>) -> Self {
        cx.observe(pages, |_, _, cx| cx.notify()).detach();
        Loaded::follow(
            cx,
            &["wiki", "mailboxes"],
            |this: &mut Self| &mut this.topics,
            |session| async move { session.wiki_topics().await },
        );
        on_change(cx, &["accounts"], |_, cx| cx.notify());
        Self { pages: pages.clone(), topics: Loaded::Loading, each: HashMap::new() }
    }

    fn about(&mut self, applies_to: AppliesTo, window: &mut Window, cx: &mut Context<Self>) -> Entity<Instructions> {
        if let Some(known) = self.each.get(&applies_to) {
            return known.clone();
        }
        let whose = match applies_to {
            // Only this person has it.
            AppliesTo::Topic(_) => vec![Audience::Private],
            _ => {
                let mut whose = audiences(cx);
                whose.sort_by_key(|of| *of != Audience::Private);
                whose
            }
        };
        let new = cx.new(|cx| Instructions::of(vec![applies_to.clone()], whose, window, cx));
        self.each.insert(applies_to, new.clone());
        new
    }

    /// Pages that say how to do something, which the assistant reads when it does that.
    fn skills(&self, cards: &[WikiCard], cx: &mut Context<Self>) -> AnyElement {
        let skills = cards.iter().filter(|card| card.applies_to == Some(AppliesTo::WhenItFits));
        let rows: Vec<AnyElement> = skills
            .enumerate()
            .map(|(at, card)| {
                let (of, id) = (card.of, card.id);
                let open = Button::new(("open-skill", at), "Open")
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id))));
                row(
                    sign(card, px(20.), cx),
                    card.name.clone(),
                    card.about.clone(),
                    vec![open.into_any_element()],
                    at == 0,
                    cx,
                )
                .into_any_element()
            })
            .collect();
        if rows.is_empty() {
            let style = cx.style();
            let nothing = div().px(px(16.)).py(px(18.)).text_note(&style).child("No skills yet");
            return Card::new().flush().child(nothing).into_any_element();
        }
        Card::new().flush().children(rows).into_any_element()
    }
}

fn part(title: impl Into<SharedString>, about: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .child(div().text_strong(&style).child(title.into()))
                .children((!about.is_empty()).then(|| div().text_caption(&style).child(about))),
        )
        .child(content)
        .into_any_element()
}

impl Render for AllInstructions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let topics = self.topics.ready().cloned().unwrap_or_default();
        let general = self.about(AppliesTo::Everything, window, cx);
        let mut parts = vec![part("Every conversation", "Your assistant always follows these.", general, cx)];
        for topic in topics {
            let about = self.about(topic.applies_to, window, cx);
            parts.push(part(topic.name, "", about, cx));
        }
        let cards = self.pages.read(cx).cards().to_vec();
        let skills = self.skills(&cards, cx);
        parts.push(part("Skills", "How your assistant does something. It reads a skill when it needs it.", skills, cx));
        let style = cx.style();
        let about = "What you want your assistant to do, and how. You can also tell it in a chat.";
        let content = div().id("wiki-instructions").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(48.)).child(
            page_column()
                .gap(px(26.))
                .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about))
                .children(parts),
        );
        screen(Toolbar::new("Instructions").inner(), content, cx)
    }
}
