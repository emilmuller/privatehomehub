//! What is new in the wiki, and what only a person can answer.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, px};
use hub_app::{
    Account, Loaded, every_minute, failure, online, seen_by, seen_by_icon,
    words::{ago, capital, many},
};
use hub_client::protocol::{
    Audience,
    wiki::{NewWikiMemo, WikiCard, WikiEdit, WikiQuestion},
};
use hub_ui::{
    ActiveStyle, Button, Card, Field, Icon, Kind, Notice, PAGE_WIDTH, Scrolls, StyledText, Tone, Toolbar, badge, high,
    in_order, motion::Rise, row, screen, smooth, wide,
};
use uuid::Uuid;

use crate::{
    reading::Leads,
    sign::{sign, sign_that_travels},
};

/// As many as somebody can take in at a glance.
const PAGES: usize = 6;
const EDITS: usize = 8;

pub struct Overview {
    cards: Loaded<Vec<WikiCard>>,
    edits: Loaded<Vec<WikiEdit>>,
    questions: Loaded<Vec<WikiQuestion>>,
    all_edits: bool,
    answering: Option<Answering>,
    trouble: Option<SharedString>,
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
    pub fn new(cx: &mut Context<Self>) -> Self {
        const WIKI: &[&str] = &["wiki"];
        every_minute(cx);
        Loaded::follow(cx, WIKI, |this: &mut Self| &mut this.cards, |session| async move { session.wiki().await });
        Loaded::follow(
            cx,
            WIKI,
            |this: &mut Self| &mut this.edits,
            |session| async move { session.wiki_history().await },
        );
        Loaded::follow(
            cx,
            WIKI,
            |this: &mut Self| &mut this.questions,
            |session| async move { session.wiki_questions().await },
        );
        Self {
            cards: Loaded::Loading,
            edits: Loaded::Loading,
            questions: Loaded::Loading,
            all_edits: false,
            answering: None,
            trouble: None,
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
        let answer = online(cx, async move {
            if let Some(memo) = memo {
                session.add_wiki_memo(&memo).await?;
            }
            session.settle_wiki_question(of, id).await
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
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
            })
        })
        .detach();
        cx.notify();
    }

    fn restore(&mut self, edit: &WikiEdit, cx: &mut Context<Self>) {
        let (session, of, page) = (Account::session(cx), edit.of, edit.page);
        // The version before the one in which it was removed.
        let version = edit.version.saturating_sub(1);
        let answer = online(cx, async move { session.go_back_in_wiki(of, page, version).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(_) => cx.emit(Leads::To(of, page)),
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    /// Pages with facts that contradict each other.
    fn conflicts(&self, cards: &[WikiCard], cx: &mut Context<Self>) -> Option<AnyElement> {
        let open: Vec<&WikiCard> = cards.iter().filter(|card| card.open > 0).collect();
        if open.is_empty() {
            return None;
        }
        let style = cx.style();
        let rows: Vec<AnyElement> = open
            .into_iter()
            .enumerate()
            .map(|(at, card)| {
                let (of, id) = (card.of, card.id);
                let review = Button::new(("review", at), "Review")
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id))));
                row(
                    Icon::Warning.size(px(18.)).text_color(style.colors.waiting_text),
                    card.name.clone(),
                    many(card.open as usize, "conflict", "conflicts"),
                    vec![review.into_any_element()],
                    at == 0,
                    cx,
                )
                .into_any_element()
            })
            .collect();
        Some(part("Conflicting information", None, Card::new().flush().children(rows), cx))
    }

    fn questions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let questions = self.questions.ready().filter(|questions| !questions.is_empty())?;
        let style = cx.style();
        let rows: Vec<AnyElement> = questions
            .iter()
            .enumerate()
            .map(|(at, question)| {
                let (of, id) = (question.of, question.id);
                let answering = self.answering.as_ref().filter(|answering| answering.question == id);
                let about = match &question.page {
                    Some(page) => format!("{} · {page}", seen_by(of, cx)).into(),
                    None => seen_by(of, cx),
                };
                let dismiss = Button::new(("dismiss", at), "Dismiss")
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(move |this, _, _, cx| this.settle(of, id, None, cx)));
                let answer = Button::new(("answer", at), "Answer")
                    .on_click(cx.listener(move |this, _, window, cx| this.begin_to_answer(id, window, cx)));
                let actions = if answering.is_some() {
                    vec![]
                } else {
                    vec![dismiss.into_any_element(), answer.into_any_element()]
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
                let front = Icon::Named("help").size(px(18.)).text_color(style.colors.accent_text);
                div()
                    .child(row(front, question.question.clone(), about, actions, at == 0, cx))
                    .child(smooth(("answer-to", at)).children(field))
                    .into_any_element()
            })
            .collect();
        let about = "Your answers are added to the wiki.";
        Some(part("Open questions", Some(about), Card::new().flush().children(rows), cx))
    }

    fn pages(&self, cards: &[WikiCard], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let mut newest: Vec<&WikiCard> = cards.iter().collect();
        newest.sort_by_key(|card| std::cmp::Reverse(card.changed_at));
        let tiles: Vec<AnyElement> = newest
            .into_iter()
            .take(PAGES)
            .enumerate()
            .map(|(turn, card)| {
                let (of, id) = (card.of, card.id);
                div()
                    .id(id)
                    .role(gpui_kit::Role::Button)
                    .aria_label(card.name.clone())
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .min_w_0()
                    .h(high(148.))
                    .p(px(16.))
                    .rounded(style.metrics.card_radius)
                    .bg(c.card)
                    .border_1()
                    .border_color(c.card_border)
                    .hover(|this| this.bg(c.subtle_hover).border_color(c.selected_border))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id))))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .pb(px(5.))
                            .child(sign_that_travels(card, px(36.), cx))
                            .child(div().flex_1())
                            .child(match card.open {
                                0 => seen_by_icon(of).size(px(14.)).text_color(c.text_tertiary).into_any_element(),
                                open => badge(open as usize, &style).into_any_element(),
                            }),
                    )
                    .child(div().text_strong(&style).truncate().child(card.name.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .text_body(&style)
                            .text_color(c.text_secondary)
                            .line_clamp(2)
                            .child(card.about.clone()),
                    )
                    .rise(("tile", turn), turn)
                    .into_any_element()
            })
            .collect();
        // Three beside each other where there is room, and fewer in a narrow window.
        let grid = div()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .children(tiles.into_iter().map(|tile| div().flex_1().min_w(wide(240.)).child(tile)));
        part("Recently updated", None, grid, cx)
    }

    fn edits(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edits = self.edits.ready().filter(|edits| !edits.is_empty())?;
        let style = cx.style();
        let c = &style.colors;
        let most = if self.all_edits { edits.len() } else { EDITS };
        let rows: Vec<AnyElement> = edits
            .iter()
            .take(most)
            .enumerate()
            .map(|(at, edit)| {
                let (of, page) = (edit.of, edit.page);
                let who = edit.by.clone().unwrap_or_else(|| "Automatic".into());
                let mut about = vec![who, ago(edit.at)];
                if !edit.why.is_empty() {
                    about.insert(1, edit.why.clone());
                }
                // Only the last change of a removed page offers it.
                let is_last = !edits[..at].iter().any(|later| later.page == page);
                let actions = (edit.is_gone && is_last).then(|| {
                    let edit = edit.clone();
                    Button::new(("restore", at), "Restore")
                        .icon(Icon::Named("restore"))
                        .on_click(cx.listener(move |this, _, _, cx| this.restore(&edit, cx)))
                        .into_any_element()
                });
                let card = self.cards.ready().and_then(|cards| cards.iter().find(|card| card.id == page));
                let front = match card {
                    Some(card) => sign(card, px(20.), cx).into_any_element(),
                    None => Icon::Delete.size(px(18.)).text_color(c.text_tertiary).into_any_element(),
                };
                let line = row(front, edit.name.clone(), about.join(" · "), actions.into_iter().collect(), at == 0, cx);
                match edit.is_gone {
                    true => line.into_any_element(),
                    false => div()
                        .id(("edit", at))
                        .cursor_pointer()
                        .hover(|this| this.bg(c.subtle_hover))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, page))))
                        .child(line)
                        .into_any_element(),
                }
            })
            .collect();
        let more = (edits.len() > most).then(|| {
            let more =
                Button::new("all-edits", "Show more").kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                    this.all_edits = true;
                    cx.notify();
                }));
            div().flex().justify_center().py(px(6.)).border_t_1().border_color(c.divider).child(more)
        });
        let rows =
            in_order("edits", px(0.), edits.iter().map(|edit| format!("{} {}", edit.page, edit.version)).zip(rows));
        Some(part("Recent changes", None, Card::new().flush().child(rows).children(more), cx))
    }
}

fn part(title: &'static str, about: Option<&'static str>, content: impl IntoElement, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .child(div().text_subtitle(&style).child(title))
                .children(about.map(|about| div().text_caption(&style).child(about))),
        )
        .child(content)
        .into_any_element()
}

fn empty(cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .py(px(70.))
        .child(Icon::Book.size(px(44.)).text_color(style.colors.accent_text))
        .child(div().pt(px(6.)).text_title(&style).child("No pages yet"))
        .child(div().max_w(px(420.)).text_center().text_body(&style).text_color(style.colors.text_secondary).child(
            "Your assistant writes pages about what comes up in chats, mail and files, and links every fact to its \
                 source. You can also write pages yourself.",
        ))
        .into_any_element()
}

impl Render for Overview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Something went wrong").text(words));
        let body = match &self.cards {
            Loaded::Ready(cards) => {
                let mut parts = Vec::new();
                parts.extend(self.conflicts(cards, cx));
                parts.extend(self.questions(cx));
                parts.push(if cards.is_empty() { empty(cx) } else { self.pages(cards, cx) });
                parts.extend(self.edits(cx));
                div().flex().flex_col().gap(px(30.)).children(parts).into_any_element()
            }
            other => other.show(cx, |_| div().into_any_element()),
        };
        let style = cx.style();
        let pages = self.cards.ready().map_or(0, Vec::len);
        let about = (pages > 0).then(|| {
            div().text_body(&style).text_color(style.colors.text_secondary).child(capital(&format!(
                "{} that your assistant keeps up to date. What comes from your own chats and files \
                 stays private until you share it.",
                many(pages, "page", "pages")
            )))
        });
        let content = div().id("wiki-overview").size_full().scrolls().px(px(28.)).pt(px(18.)).pb(px(48.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(20.))
                .max_w(PAGE_WIDTH)
                .children(about)
                .child(smooth("trouble").children(trouble))
                .child(body),
        );
        screen(Toolbar::new("Overview").inner(), content, cx)
    }
}
