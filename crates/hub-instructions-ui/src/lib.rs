//! What people want the assistant to do about one thing, such as a mail account, a project or a table: to read, to add to
//! and to change. It stands wherever the thing itself is set up, and is on a page of the wiki.

mod standing;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Subscription, Window, div, px};
use hub_app::{AccessChip, Account, AskHub, Loaded, Standings, ThereFor, audiences, can_undo, failure, seen_by_button};
use hub_client::{
    Error, Session, WikiChange,
    protocol::{
        Audience,
        search::Named,
        wiki::{AppliesTo, Instruction, InstructionIn, NewInstruction, SavedWikiPage, Topic, WikiLine, WikiPage},
    },
};
use hub_elements_ui::links::safe_links;
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Field, Icon, Kind, LineAbove, Notice, StyledText, Tone, in_order, smooth,
};
use hub_views::wiki::{
    heading, mark,
    writing::{is_last, said_anew},
};
use uuid::Uuid;

use standing::below;
pub use standing::on_their_own;

/// What the instructions about automations do, wherever they are shown.
pub const ABOUT_AUTOMATIONS: &str = "Your assistant follows these when it creates or changes an automation. Existing \
                                     automations stay the same. If not everyone at home can see an instruction, it \
                                     applies only to automations for the same people.";

/// The instructions for one thing, to read, to add to and to change. Goes into any page.
pub struct Instructions {
    /// What is shown together. A new one applies to the first.
    applies_to: Vec<AppliesTo>,
    /// Those who can have a page about it, the ones that are asked for a new instruction first.
    whose: Vec<Audience>,
    pages: Loaded<Vec<WikiPage>>,
    standings: Entity<Standings>,
    new: Entity<InputState>,
    new_of: Audience,
    writing: Option<Writing>,
    is_busy: bool,
    trouble: Option<SharedString>,
    _typing: Subscription,
}

/// Everyone that this person can share something with, after the one that is asked for a new instruction.
pub fn everyone_after(first: Audience, cx: &App) -> Vec<Audience> {
    let mut whose = audiences(cx);
    whose.sort_by_key(|of| *of != first);
    whose
}

/// Somebody changes a line.
struct Writing {
    page: Uuid,
    line: u32,
    text: Entity<InputState>,
    _typing: Subscription,
}

impl Instructions {
    /// For something that only this person has, such as a mail account.
    pub fn own(applies_to: impl Into<AppliesTo>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::own_together([applies_to.into()], window, cx)
    }

    /// The same for several that belong together, such as all mail and the only mail account. A new instruction applies
    /// to the first.
    pub fn own_together(
        applies_to: impl IntoIterator<Item = AppliesTo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::of(applies_to.into_iter().collect(), vec![Audience::Private], window, cx)
    }

    /// For something that others may have as well. `whose` are the wikis that can say something about it.
    pub fn of(applies_to: Vec<AppliesTo>, whose: Vec<Audience>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new = cx.new(|cx| InputState::new(window, cx).placeholder("Add an instruction"));
        let typing = cx.subscribe_in(&new, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.add(window, cx),
            _ => cx.notify(),
        });
        let (about, all) = (applies_to.clone(), whose.clone());
        Loaded::follow(
            cx,
            &["wiki"],
            |this: &mut Self| &mut this.pages,
            move |session| {
                let (about, all) = (about.clone(), all.clone());
                async move {
                    let mut pages = Vec::new();
                    for of in all {
                        for about in &about {
                            pages.extend(session.wiki_instructions(of, about).await?);
                        }
                    }
                    Ok(pages)
                }
            },
        );
        let standings = Standings::of(cx);
        cx.observe(&standings, |_, _, cx| cx.notify()).detach();
        Self {
            applies_to,
            new_of: whose[0],
            whose,
            pages: Loaded::Loading,
            standings,
            new,
            writing: None,
            is_busy: false,
            trouble: None,
            _typing: typing,
        }
    }

    /// For automations. Everyone at home has most of them together, so new ones are for everyone at first.
    pub fn for_automations(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::of(vec![Topic::automations().into()], everyone_after(Audience::Home, cx), window, cx)
    }

    /// The pages with what is shown, once they are here.
    pub fn pages(&self) -> Option<&[WikiPage]> {
        self.pages.ready().map(Vec::as_slice)
    }

    pub fn has_any(&self) -> bool {
        let pages = self.pages().unwrap_or_default();
        pages.iter().any(|page| page.lines.iter().any(|line| !line.text.trim().is_empty()))
    }

    /// Asks the hub for a change. What is on the pages by then comes by itself.
    fn ask<T: Send + 'static, F: Future<Output = Result<T, Error>> + Send + 'static>(
        &mut self,
        call: impl FnOnce(Session) -> F,
        then: impl FnOnce(T, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        (self.is_busy, self.trouble) = (true, None);
        cx.ask(call(Account::session(cx)), |this, answer, cx| {
            this.is_busy = false;
            match answer {
                Ok(value) => {
                    this.writing = None;
                    then(value, cx);
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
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
        let new = NewInstruction { of: self.new_of, applies_to: self.applies_to[0].clone(), text };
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
        let words = writing.text.read(cx).value();
        self.change(page, line, Some(&words), cx);
    }

    /// Says something else in a line, or takes it away.
    fn change(&mut self, page: Uuid, number: u32, words: Option<&str>, cx: &mut Context<Self>) {
        let pages = self.pages.ready().map_or(&[][..], |pages| pages);
        let Some(page) = pages.iter().find(|other| other.card.id == page) else { return };
        let words = words.map(str::trim).filter(|words| !words.is_empty());
        if words.is_none() && is_last(page, number) {
            let (of, id, version) = (page.card.of, page.card.id, page.version);
            let call = async move |session: Session| session.remove_wiki_page(of, id).await;
            let then = move |(), cx: &mut App| {
                can_undo(async move |session: Session| session.go_back_in_wiki(of, id, version).await.map(drop), cx);
            };
            return self.ask(call, then, cx);
        }
        let Some(save) = said_anew(page, number, words) else { return };
        let before = page.unchanged();
        let call = async move |session: Session| session.save_wiki_page(&save).await;
        let then = |saved: SavedWikiPage, cx: &mut App| {
            let changed = vec![WikiChange { before, after: saved.page.unchanged() }];
            can_undo(async move |session: Session| session.undo_in_wiki(changed).await, cx);
        };
        self.ask(call, then, cx);
    }

    fn line(&self, page: &WikiPage, line: &WikiLine, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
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
        let seen = (self.whose.len() > 1).then(|| {
            let chip = AccessChip::new(("access", u64::from(number)), Named::wiki_page(id), page.card.of).plain();
            div().flex().text_caption(&style).child(chip)
        });
        let this_line = InstructionIn { of: page.card.of, at: Instruction { page: id, line: number } };
        let set_up = below(ThereFor::Instruction(this_line), self.standings.read(cx), cx);
        let edited = line.clone();
        let edit = Button::icon_only("edit", Icon::Edit, "Edit")
            .on_click(cx.listener(move |this, _, window, cx| this.write(id, &edited, window, cx)));
        let remove = Button::icon_only("remove", Icon::Delete, "Delete")
            .on_click(cx.listener(move |this, _, _, cx| this.change(id, number, None, cx)));
        let line = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(text).children(seen))
            .child(edit)
            .child(remove);
        div().id(key).pl(px(16.)).pr(px(8.)).py(px(7.)).child(line).child(set_up).into_any_element()
    }
}

impl Render for Instructions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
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
                let row = div().when(at > 0, |this| this.line_above(&style));
                (key, row.child(self.line(page, line, cx)).into_any_element())
            })
            .collect();
        let has_rows = !rows.is_empty();
        let is_writing = !self.new.read(cx).value().trim().is_empty();
        let this = cx.weak_entity();
        // It is there before somebody writes, so that they know who will see what they are about to say.
        let whom = (self.whose.len() > 1).then(|| {
            seen_by_button("new-instruction-for", self.new_of, cx, move |of, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.new_of = of;
                    cx.notify();
                });
            })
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
            .px(CARD_EDGE)
            .py(px(10.))
            .when(has_rows, |this| this.line_above(&style))
            .child(div().flex_1().min_w(px(220.)).child(Field::new(&self.new, "Add an instruction").bare()))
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
