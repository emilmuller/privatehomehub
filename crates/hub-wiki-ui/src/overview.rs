//! What changed in the wiki, and what only a person can answer.

use gpui_kit::component::{
    Selectable,
    input::{InputEvent, InputState},
};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, px};
use hub_activity_ui::Activity;
use hub_app::{Account, AskHub, Loaded, ModelPicker, every_minute, failure, seen_by};
use hub_client::protocol::{
    Audience,
    activity::Area,
    ai::AiUse,
    wiki::{NewWikiMemo, WikiQuestion},
};
use hub_ui::{
    ActiveStyle, Button, Card, Field, Icon, Kind, Notice, PAGE_EDGE, Scrolls, Tone, Toolbar, empty_page, in_order,
    intro, page_column, row, row_icon, screen, section, smooth,
};
use hub_views::{models::picker::Place, wiki::subjects::Subject};
use uuid::Uuid;

use crate::{pages::Pages, reading::Leads};

pub struct Overview {
    pages: Entity<Pages>,
    /// What was done to the pages lately.
    activity: Entity<Activity>,
    questions: Loaded<Vec<WikiQuestion>>,
    /// The suggested instruction that is on its way to the hub.
    adding: Option<Uuid>,
    answering: Option<Answering>,
    trouble: Option<SharedString>,
    /// Which models write the pages that people share and the private ones.
    models: [Entity<ModelPicker>; 2],
    /// Somebody looks at them. Most come for what needs a review, or for what is new.
    shows_models: bool,
}

/// Somebody answers a question.
struct Answering {
    question: Uuid,
    text: Entity<InputState>,
    is_busy: bool,
    _typing: Subscription,
}

impl EventEmitter<Leads> for Overview {}

impl Overview {
    pub fn new(pages: &Entity<Pages>, cx: &mut Context<Self>) -> Self {
        const WIKI: &[&str] = &["wiki"];
        every_minute(cx);
        cx.observe(pages, |_, _, cx| cx.notify()).detach();
        Loaded::follow(
            cx,
            WIKI,
            |this: &mut Self| &mut this.questions,
            |session| async move { session.wiki_questions().await },
        );
        Self {
            pages: pages.clone(),
            activity: cx.new(|cx| Activity::of(Area::Wiki, cx)),
            questions: Loaded::Loading,
            adding: None,
            answering: None,
            trouble: None,
            models: [Place::Home(AiUse::Wiki), Place::Mine(AiUse::Wiki)]
                .map(|place| cx.new(|cx| ModelPicker::new(place, cx).in_row())),
            shows_models: false,
        }
    }

    fn begin_to_answer(&mut self, question: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("Your answer"));
        text.update(cx, |text, cx| text.focus(window, cx));
        let typing = cx.subscribe(&text, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.answer(cx),
            _ => cx.notify(),
        });
        self.answering = Some(Answering { question, text, is_busy: false, _typing: typing });
        cx.notify();
    }

    /// The answer is kept like anything else that somebody says, and the keeper puts it on the page.
    fn answer(&mut self, cx: &mut Context<Self>) {
        let Some(answering) = &mut self.answering else { return };
        let answer = answering.text.read(cx).value().trim().to_owned();
        let questions = self.questions.ready().map_or(&[][..], |questions| questions);
        let Some(question) = questions.iter().find(|question| question.id == answering.question) else { return };
        if answer.is_empty() || std::mem::replace(&mut answering.is_busy, true) {
            return;
        }
        let memo = NewWikiMemo { of: question.of, text: format!("{} {answer}", question.question) };
        self.settle(question.of, question.id, Some(memo), cx);
    }

    fn settle(&mut self, of: Audience, id: Uuid, memo: Option<NewWikiMemo>, cx: &mut Context<Self>) {
        self.trouble = None;
        let session = Account::session(cx);
        cx.ask(
            async move {
                if let Some(memo) = memo {
                    session.add_wiki_memo(&memo).await?;
                }
                session.settle_wiki_question(of, id).await
            },
            move |this, answer, cx| {
                match answer {
                    Ok(()) => {
                        this.answering = None;
                        if let Loaded::Ready(questions) = &mut this.questions {
                            questions.retain(|question| question.id != id);
                        }
                    }
                    Err(error) => {
                        if let Some(answering) = &mut this.answering {
                            answering.is_busy = false;
                        }
                        this.trouble = Some(failure(&error, cx));
                    }
                }
                cx.notify();
            },
        )
        .detach();
        cx.notify();
    }

    /// Makes the instruction that the hub suggests one of theirs.
    fn accept(&mut self, of: Audience, id: Uuid, cx: &mut Context<Self>) {
        if self.adding.replace(id).is_some() {
            return;
        }
        self.trouble = None;
        let session = Account::session(cx);
        cx.ask(async move { session.accept_wiki_suggestion(of, id).await }, move |this, answer, cx| {
            this.adding = None;
            match answer {
                Ok(_) => {
                    if let Loaded::Ready(questions) = &mut this.questions {
                        questions.retain(|question| question.id != id);
                    }
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn review(&self, subjects: &[Subject], cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut rows = self.conflicts(subjects, cx);
        rows.extend(self.questions(rows.is_empty(), cx));
        if rows.is_empty() {
            return None;
        }
        Some(
            section("Needs review", "Your answers are added to the wiki.", cx)
                .child(Card::new().flush().child(in_order("to-review", px(0.), rows)))
                .into_any_element(),
        )
    }

    fn conflicts(&self, subjects: &[Subject], cx: &mut Context<Self>) -> Vec<(Uuid, AnyElement)> {
        let style = cx.style();
        let open = subjects
            .iter()
            .flat_map(|subject| subject.parts().filter(|card| card.open > 0).map(move |card| (subject, card)));
        let rows = open.enumerate().map(|(at, (subject, card))| {
            let (of, id) = (card.of, card.id);
            let review = Button::new(("review", at), "Review")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id))));
            let front = row_icon(Icon::Warning, cx).text_color(style.colors.waiting_text);
            let about = place(of, Some(&subject.main().name), cx);
            let row = row(front, "Conflicting information", about, vec![review.into_any_element()], at == 0, cx);
            (id, row.into_any_element())
        });
        rows.collect()
    }

    fn questions(&self, is_first: bool, cx: &mut Context<Self>) -> Vec<(Uuid, AnyElement)> {
        let style = cx.style();
        let questions = self.questions.ready().map_or(&[][..], |questions| questions);
        let rows = questions.iter().enumerate().map(|(at, question)| {
            let (of, id) = (question.of, question.id);
            let answering = self.answering.as_ref().filter(|answering| answering.question == id);
            let dismiss = Button::new(("dismiss", at), "Dismiss")
                .kind(Kind::Subtle)
                .on_click(cx.listener(move |this, _, _, cx| this.settle(of, id, None, cx)));
            let answer = Button::new(("answer", at), "Answer")
                .on_click(cx.listener(move |this, _, window, cx| this.begin_to_answer(id, window, cx)));
            let add = Button::new(("add-instruction", at), "Add instruction")
                .busy(self.adding == Some(id))
                .on_click(cx.listener(move |this, _, _, cx| this.accept(of, id, cx)));
            let actions = match (answering, &question.instruction) {
                (Some(_), _) => vec![],
                (None, Some(_)) => vec![dismiss.into_any_element(), add.into_any_element()],
                (None, None) => vec![dismiss.into_any_element(), answer.into_any_element()],
            };
            let field = answering.map(|answering| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(50.))
                    .pr(px(16.))
                    .pb(px(12.))
                    .child(div().flex_1().child(Field::new(&answering.text, "Answer").bare()))
                    .child(Button::cancel("cancel-answer").kind(Kind::Subtle).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.answering = None;
                            cx.notify();
                        },
                    )))
                    .child(
                        Button::new("save-answer", "Save")
                            .primary()
                            .busy(answering.is_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.answer(cx))),
                    )
            });
            let front = row_icon(Icon::Named("help"), cx).text_color(style.colors.accent_text);
            // What is suggested as an instruction goes to those who see it now, and their assistants follow it.
            let about = match &question.instruction {
                Some(instruction) => place(of, Some(&instruction.text), cx),
                None => place(of, question.page.as_deref(), cx),
            };
            let row = div()
                .child(row(front, question.question.clone(), about, actions, is_first && at == 0, cx))
                .child(smooth("answer-to").children(field));
            (id, row.into_any_element())
        });
        rows.collect()
    }
}

impl Overview {
    /// Which model writes the pages that people share, and which one the private ones.
    fn models(&self, cx: &App) -> AnyElement {
        let whose = [
            (Icon::Home, "Shared pages", "For everyone at home and for groups"),
            (Icon::Lock, "Your private pages", "Only you can see them"),
        ];
        let rows = whose.into_iter().zip(&self.models).enumerate().map(|(index, ((icon, title, words), model))| {
            row(row_icon(icon, cx), title, words, vec![model.clone().into_any_element()], index == 0, cx)
        });
        let words = "The AI models that collect the facts and write the pages.";
        section("Models", words, cx).child(Card::new().flush().children(rows.collect::<Vec<_>>())).into_any_element()
    }
}

/// Who can see something, and the page that it is on.
fn place(of: Audience, page: Option<&str>, cx: &App) -> SharedString {
    match page {
        Some(page) => format!("{page} · {}", seen_by(of, cx)).into(),
        None => seen_by(of, cx),
    }
}

fn empty(cx: &App) -> AnyElement {
    let words = "Your assistant writes pages about what comes up in chats, mail and files, and links every fact to its \
                 source. You can also write pages yourself.";
    empty_page(Icon::Book, "No pages yet", words, cx).into_any_element()
}

impl Render for Overview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Something went wrong").text(words));
        let subjects = self.pages.read(cx).subjects();
        let is_there = self.pages.read(cx).loaded().ready().is_some();
        let body = if is_there {
            let review = self.review(&subjects, cx);
            if subjects.is_empty() && review.is_none() && trouble.is_none() {
                return screen(Toolbar::new("Overview").inner(), empty(cx), cx).into_any_element();
            }
            let mut parts = vec![smooth("review").in_gap(px(16.)).children(review).into_any_element()];
            if !subjects.is_empty() {
                parts.push(section("Activity", "", cx).child(self.activity.clone()).into_any_element());
            }
            div().flex().flex_col().gap(px(16.)).children(parts).into_any_element()
        } else {
            self.pages.read(cx).loaded().show(cx, |_| div().into_any_element())
        };
        let about = "Facts about your family and home that your assistant collects from chats, mail and files. What \
                     comes from your own chats and files stays private until you share it.";
        let about = (!subjects.is_empty()).then(|| intro(about, cx));
        let models = self.shows_models.then(|| self.models(cx));
        let ask = Button::new("models", "AI models").icon(Icon::Chip).selected(self.shows_models);
        let ask = ask.on_click(cx.listener(|this, _, _, cx| {
            this.shows_models = !this.shows_models;
            cx.notify();
        }));
        let content = div().id("wiki-overview").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(48.)).child(
            page_column()
                .gap(px(20.))
                .children(about)
                .child(smooth("models").in_gap(px(20.)).children(models))
                .child(smooth("trouble").in_gap(px(20.)).children(trouble))
                .child(body),
        );
        screen(Toolbar::new("Overview").inner().right(ask), content, cx).into_any_element()
    }
}
