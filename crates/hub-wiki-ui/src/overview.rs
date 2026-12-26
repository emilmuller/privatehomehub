//! What changed in the wiki, and what only a person can answer.

use std::collections::HashSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, px};
use hub_app::{
    Account, Loaded, every_minute, failure, online, seen_by, seen_by_icon,
    words::{ago, many},
};
use hub_client::protocol::{
    Audience,
    wiki::{NewWikiMemo, WikiEdit, WikiQuestion},
};
use hub_ui::{
    ActiveStyle, Button, Card, Field, Icon, Kind, Notice, PAGE_EDGE, Region, Scrolls, StyledText, Tone, Toolbar,
    fold_arrow, in_order, page_column, region, row, screen, smooth,
};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    reading::Leads,
    sign::sign,
    subject::{Pages, Subject},
    words::{changed, in_full, who},
};

/// As many pages as somebody can take in at a glance.
const PAGES: usize = 12;
/// Before the last change of a page.
const EARLIER: usize = 10;

pub struct Overview {
    pages: Entity<Pages>,
    edits: Loaded<Vec<WikiEdit>>,
    questions: Loaded<Vec<WikiQuestion>>,
    /// Not only the pages that changed last.
    is_long: bool,
    /// The pages whose earlier changes are shown.
    unfolded: HashSet<Uuid>,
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

/// A page and what was done to it, the last change first.
struct Changed<'a> {
    /// Nothing for a page that is not there any more.
    subject: Option<&'a Subject>,
    edits: Vec<&'a WikiEdit>,
}

/// When something was, below the name of the day.
fn time(moment: Timestamp, now: &ZonedDateTime, region: &Region) -> String {
    let then = moment.to_zoned_datetime(now.time_zone().clone());
    match when(moment, now) {
        "Today" if now.timestamp().as_second() - moment.as_second() < 3600 => ago(moment),
        "Today" | "Yesterday" => region.time(then.time()),
        _ if then.year() == now.year() => then.strftime("%-d %B").to_string(),
        _ => then.strftime("%-d %B %Y").to_string(),
    }
}

/// One entry for each page. Whatever was done to any of its parts was done to the page.
fn by_page<'a>(edits: &'a [WikiEdit], subjects: &'a [Subject]) -> Vec<Changed<'a>> {
    let mut all: Vec<Changed<'_>> = Vec::new();
    for edit in edits {
        let subject = subjects.iter().find(|subject| subject.has(edit.of, edit.page));
        let is_it = |other: &&mut Changed<'_>| match subject {
            Some(subject) => other.subject == Some(subject),
            None => other.subject.is_none() && other.edits[0].page == edit.page,
        };
        match all.iter_mut().find(is_it) {
            Some(known) => known.edits.push(edit),
            None => all.push(Changed { subject, edits: vec![edit] }),
        }
    }
    all
}

/// Such as “Yesterday”, for a list of things by when they happened.
fn when(moment: Timestamp, now: &ZonedDateTime) -> &'static str {
    let day = moment.to_zoned_datetime(now.time_zone().clone()).date();
    match day.until(now.date()).map_or(0, |span| span.get_days()) {
        ..=0 => "Today",
        1 => "Yesterday",
        2..=7 => "Previous 7 days",
        8..=30 => "Previous 30 days",
        _ => "Earlier",
    }
}

impl Overview {
    pub fn new(pages: &Entity<Pages>, cx: &mut Context<Self>) -> Self {
        const WIKI: &[&str] = &["wiki"];
        every_minute(cx);
        cx.observe(pages, |_, _, cx| cx.notify()).detach();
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
            pages: pages.clone(),
            edits: Loaded::Loading,
            questions: Loaded::Loading,
            is_long: false,
            unfolded: HashSet::new(),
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

    /// Everything that waits for a person: facts that contradict each other, and what nobody has said yet.
    fn review(&self, subjects: &[Subject], cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut rows = self.conflicts(subjects, cx);
        rows.extend(self.questions(rows.is_empty(), cx));
        if rows.is_empty() {
            return None;
        }
        Some(part("Needs review", Some("Your answers are added to the wiki."), Card::new().flush().children(rows), cx))
    }

    fn conflicts(&self, subjects: &[Subject], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let open = subjects
            .iter()
            .flat_map(|subject| subject.parts().filter(|card| card.open > 0).map(move |card| (subject, card)));
        let rows = open.enumerate().map(|(at, (subject, card))| {
            let (of, id) = (card.of, card.id);
            let review = Button::new(("review", at), "Review")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id))));
            let front = Icon::Warning.size(px(18.)).text_color(style.colors.waiting_text);
            let about = place(of, Some(&subject.main().name), cx);
            row(front, "Conflicting information", about, vec![review.into_any_element()], at == 0, cx)
                .into_any_element()
        });
        rows.collect()
    }

    fn questions(&self, is_first: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
            let actions = match answering {
                Some(_) => vec![],
                None => vec![dismiss.into_any_element(), answer.into_any_element()],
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
            let about = place(of, question.page.as_deref(), cx);
            div()
                .child(row(front, question.question.clone(), about, actions, is_first && at == 0, cx))
                .child(smooth(("answer-to", at)).children(field))
                .into_any_element()
        });
        rows.collect()
    }

    /// Every page once, with its last change. Those before that unfold below it.
    fn changes(&self, subjects: &[Subject], cx: &mut Context<Self>) -> Option<AnyElement> {
        let edits = self.edits.ready().filter(|edits| !edits.is_empty())?;
        let style = cx.style();
        let all = by_page(edits, subjects);
        let most = if self.is_long { all.len() } else { PAGES };
        let now = ZonedDateTime::now();
        let mut days: Vec<(&'static str, Vec<(Uuid, AnyElement)>)> = Vec::new();
        for page in all.iter().take(most) {
            let last = page.edits[0];
            let day = when(last.at, &now);
            let entry = (last.page, self.entry(page, &now, cx));
            match days.last_mut().filter(|(known, _)| *known == day) {
                Some((_, entries)) => entries.push(entry),
                None => days.push((day, vec![entry])),
            }
        }
        let days = days.into_iter().map(|(day, entries)| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_caption(&style).child(day))
                .child(Card::new().flush().child(div().p(px(6.)).child(in_order(day, px(2.), entries))))
        });
        let more = (all.len() > most).then(|| {
            let more =
                Button::new("more-changes", "Show more").kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                    this.is_long = true;
                    cx.notify();
                }));
            div().flex().justify_center().child(more)
        });
        Some(part("Recent changes", None, div().flex().flex_col().gap(px(16.)).children(days).children(more), cx))
    }

    fn entry(&self, page: &Changed<'_>, now: &ZonedDateTime, cx: &mut Context<Self>) -> AnyElement {
        const SIGN: f32 = 34.;
        let style = cx.style();
        let c = &style.colors;
        let last = page.edits[0];
        let key = last.page.as_u64_pair().1;
        let (front, name, leads) = match page.subject {
            Some(subject) => {
                let front = sign(subject.main(), px(SIGN), cx).into_any_element();
                (front, subject.main().name.clone(), Some((last.of, last.page)))
            }
            None => {
                let front = Icon::Delete.size(px(20.)).text_color(c.text_tertiary);
                let front = div().size(px(SIGN)).flex().items_center().justify_center().child(front);
                (front.into_any_element(), last.name.clone(), None)
            }
        };
        let part = page.subject.and_then(|subject| subject.parts().find(|card| card.id == last.page));
        let is_part = page.subject.is_some_and(|subject| subject.main().id != last.page);
        // Everyone sees most pages, so only the others say who does.
        let seen = (last.of != Audience::Home).then(|| {
            let hint: SharedString = format!("Visible to: {}", seen_by(last.of, cx)).into();
            div()
                .id("visible-to")
                .flex_none()
                .child(seen_by_icon(last.of).size(px(13.)).text_color(c.text_tertiary))
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
        });
        let restore = (page.subject.is_none() && last.is_gone).then(|| {
            let edit = last.clone();
            Button::new(("restore", key), "Restore")
                .icon(Icon::Named("restore"))
                .on_click(cx.listener(move |this, _, _, cx| this.restore(&edit, cx)))
        });
        let earlier = &page.edits[1..];
        let is_open = self.unfolded.contains(&last.page);
        let id = last.page;
        let unfold = (!earlier.is_empty()).then(|| {
            div()
                .id(("earlier", key))
                .role(gpui_kit::Role::Button)
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .hover(|this| this.text_color(c.text))
                .child(fold_arrow(is_open, px(11.), cx))
                .child(many(earlier.len(), "earlier change", "earlier changes"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !this.unfolded.remove(&id) {
                        this.unfolded.insert(id);
                    }
                    cx.notify();
                }))
        });
        let about = part.filter(|_| last.version == 1).map(|card| card.about.clone());
        let what = about.filter(|about| !about.is_empty()).unwrap_or_else(|| changed(last));
        let line = div()
            .id(("change", key))
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(9.))
            .when_some(leads, |this, (of, page)| {
                this.cursor_pointer()
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, page))))
            })
            .child(div().flex_none().self_start().pt(px(2.)).child(front))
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
                            .gap(px(6.))
                            .child(div().text_strong(&style).truncate().child(name))
                            .children(seen)
                            .child(div().flex_1())
                            .child(div().flex_none().text_caption(&style).child(time(last.at, now, region()))),
                    )
                    .child(div().text_body(&style).line_clamp(2).text_ellipsis().child(what))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(12.))
                            .gap_y(px(2.))
                            .text_caption(&style)
                            .child(by(last, is_part, cx))
                            .children(unfold),
                    ),
            )
            .children(restore);
        let earlier = is_open.then(|| {
            let lines = earlier.iter().take(EARLIER).map(|edit| {
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_body(&style).child(in_full(edit)))
                    .child(div().text_caption(&style).child(format!("{} · {}", who(edit), ago(edit.at))))
            });
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .ml(px(12. + SIGN / 2.))
                .pl(px(SIGN / 2. + 13.))
                .pr(px(12.))
                .pt(px(4.))
                .pb(px(12.))
                .border_l_1()
                .border_color(c.divider)
                .children(lines)
        });
        div().child(line).child(smooth(("earlier-of", key)).children(earlier)).into_any_element()
    }
}

/// Who made a change, and why. `is_part` says that the page is shown as a part of one that more people can see.
fn by(edit: &WikiEdit, is_part: bool, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let icon = if edit.by.is_some() { Icon::Person } else { Icon::Assistant };
    let why = match (edit.version, is_part) {
        (1, true) => "New section",
        (1, false) => "New page",
        _ => edit.why.as_str(),
    };
    let words = if why.is_empty() { who(edit) } else { format!("{} · {why}", who(edit)) };
    div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(px(5.))
        .child(icon.size(px(12.)).flex_none().text_color(style.colors.text_tertiary))
        .child(div().min_w_0().truncate().child(words))
}

/// Who can see something, and the page that it is on.
fn place(of: Audience, page: Option<&str>, cx: &App) -> SharedString {
    match page {
        Some(page) => format!("{page} · {}", seen_by(of, cx)).into(),
        None => seen_by(of, cx),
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
        let subjects = self.pages.read(cx).subjects();
        let is_there = self.pages.read(cx).loaded().ready().is_some();
        let body = if is_there {
            let mut parts = Vec::new();
            parts.extend(self.review(&subjects, cx));
            if subjects.is_empty() {
                parts.push(empty(cx));
            }
            parts.extend(self.changes(&subjects, cx));
            div().flex().flex_col().gap(px(30.)).children(parts).into_any_element()
        } else {
            self.pages.read(cx).loaded().show(cx, |_| div().into_any_element())
        };
        let style = cx.style();
        let about = (!subjects.is_empty()).then(|| {
            div().text_body(&style).text_color(style.colors.text_secondary).child(
                "Facts about your family and home that your assistant collects from chats, mail and files. What comes from \
                 your own chats and files stays private until you share it.",
            )
        });
        let content =
            div().id("wiki-overview").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(48.)).child(
                page_column().gap(px(20.)).children(about).child(smooth("trouble").children(trouble)).child(body),
            );
        screen(Toolbar::new("Overview").inner(), content, cx)
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;
    use crate::subject::tests::card;

    fn edit(of: Audience, page: Uuid, version: u32) -> WikiEdit {
        WikiEdit {
            of,
            page,
            name: "Leo".into(),
            version,
            by: None,
            why: String::new(),
            at: Timestamp::UNIX_EPOCH,
            is_gone: false,
            former_name: None,
            former_folder: None,
            changes: vec![],
            more: 0,
        }
    }

    #[test]
    fn every_page_is_there_once() {
        let (leo, boiler) = (card(Audience::Home, "People", "Leo"), card(Audience::Home, "House", "Boiler"));
        let gone = Uuid::from_u128(1);
        let edits = [
            edit(leo.of, leo.id, 3),
            edit(boiler.of, boiler.id, 1),
            edit(leo.of, gone, 2),
            edit(leo.of, leo.id, 2),
            edit(leo.of, gone, 1),
        ];
        let subjects = [Subject::alone(leo), Subject::alone(boiler)];
        let all = by_page(&edits, &subjects);
        let versions: Vec<Vec<u32>> =
            all.iter().map(|page| page.edits.iter().map(|edit| edit.version).collect()).collect();
        assert_eq!(versions, [vec![3, 2], vec![1], vec![2, 1]]);
        assert!(all[2].subject.is_none());
    }

    #[test]
    fn days_have_names() {
        let now = "2026-12-26T09:00:00Z".parse::<Timestamp>().unwrap().to_zoned_datetime(TimeZone::UTC);
        let day = |text: &str| when(text.parse().unwrap(), &now);
        assert_eq!(day("2026-12-26T00:10:00Z"), "Today");
        assert_eq!(day("2026-12-25T23:50:00Z"), "Yesterday");
        assert_eq!(day("2026-12-19T12:00:00Z"), "Previous 7 days");
        assert_eq!(day("2026-11-27T12:00:00Z"), "Previous 30 days");
        assert_eq!(day("2026-10-01T12:00:00Z"), "Earlier");
        let time = |text: &str| time(text.parse().unwrap(), &now, &Region::from_locale("nb-NO"));
        assert_eq!([time("2026-12-26T01:10:00Z"), time("2026-12-25T13:50:00Z")], ["01:10", "13:50"]);
        assert_eq!([time("2026-12-19T12:00:00Z"), time("2025-12-19T12:00:00Z")], ["19 December", "19 December 2025"]);
    }
}
