//! What the AI asks in the middle of a conversation, each question on a card of its own. What there is to know and to
//! answer comes from [`asks`].

use std::{collections::HashMap, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, ElementId, Empty, Role, SharedString, Stateful, Window, div, px};
use hub_app::{changed_things, kept};
use hub_client::protocol::ai::{Answer, Call, RunsOn, SignIn, Viewers, WaitsFor};
use hub_connectors_ui::sign_in_again;
use hub_ui::{ActiveStyle, Button, Icon, Kind, Scrolls, Style, StyledText, paper, smooth};
use hub_views::conversation::{
    asks::{self, CONFIRMS, Details, Fact, Letter},
    code::Code,
};
use uuid::Uuid;

use super::{Fold, Transcript};
use crate::{assistant::Assistant, code, hands, look, take_over, watch, who_sees::who_sees};

/// What is under a question begins where its words do.
const INDENT: f32 = 28.;

impl Transcript {
    /// The AI needs an answer.
    pub(super) fn wait(&mut self, index: usize, call: Call, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = call.id;
        let note = call.waits_for.as_ref().and_then(asks::note).map(|note| quietly(note, cx));
        match call.waits_for {
            Some(WaitsFor::Preview { .. }) => self.planned(call, cx).into_any_element(),
            Some(WaitsFor::Approval { .. }) => self.approval(index, call, note, cx),
            Some(WaitsFor::Form { form }) => {
                card(id, cx).child(self.questions(id, form, window, cx)).into_any_element()
            }
            Some(WaitsFor::Question { question, details, choices }) => {
                self.with_choices(id, question, details, choices, cx)
            }
            Some(WaitsFor::WhoSees { question, details, choices }) => {
                self.who_may_see(id, question, details, &choices, cx)
            }
            Some(WaitsFor::Folder { question, computer }) => {
                let choices = self.folders_to_choose(id, computer.as_deref(), cx);
                card(id, cx)
                    .child(title(Icon::Folder, question, cx))
                    .child(div().flex().flex_col().gap(px(8.)).children(choices))
                    .child(div().flex().justify_end().child(self.no(id, "Skip", cx)))
                    .into_any_element()
            }
            Some(WaitsFor::TakeOver { what, .. }) => {
                let conversation = call.conversation;
                let open = Button::new("open", "Open page")
                    .on_click(move |_, window, cx| take_over::take_over(conversation, id, window, cx));
                card(id, cx)
                    .child(title(Icon::Globe, what, cx))
                    .children(note)
                    .child(self.open_or_not(id, open, cx))
                    .into_any_element()
            }
            Some(WaitsFor::Connect { connector, name, .. }) => {
                let question = format!("Sign in to {name}?");
                let open = Button::new("open", "Sign in")
                    .on_click(move |_, window, cx| sign_in_again(connector, name.clone(), window, cx));
                card(id, cx)
                    .child(title(Icon::Key, question, cx))
                    .children(note)
                    .child(self.open_or_not(id, open, cx))
                    .into_any_element()
            }
            Some(WaitsFor::SignIn(sign_in)) => self.sign_in(id, *sign_in, cx),
            Some(WaitsFor::Computer { .. }) | None => Empty.into_any_element(),
        }
    }

    /// Something that somebody has to allow, with what would happen then.
    fn approval(&mut self, index: usize, call: Call, note: Option<Div>, cx: &mut Context<Self>) -> AnyElement {
        let id = call.id;
        // Each time that a task does its work is a chat of its own.
        let is_task = self.conversation().is_some_and(|chat| chat.task.is_some());
        let ways = call.waits_for.as_ref().map(|waits_for| asks::ways_to_allow(waits_for, is_task));
        let refusal = call.waits_for.as_ref().map_or("Cancel", asks::refusal);
        let Some(WaitsFor::Approval { question, details, preview, code, look, .. }) = call.waits_for else {
            return Empty.into_any_element();
        };
        let style = cx.style();
        // They should know before they say yes where it runs. The question often says it already.
        let question = call.runs_on.as_ref().map_or(question.clone(), |on| {
            let now = hands::name_in_words(on, cx);
            question.replacen(&format!("on {}?", on.name), &format!("on {now}?"), 1)
        });
        let is_said = |on: &&RunsOn| question.contains(&*hands::name_in_words(on, cx));
        let runs_on = call.runs_on.as_ref().filter(|on| !is_said(on));
        let place = hands::where_it_ran(runs_on, cx).map(|place| div().flex().pl(px(INDENT)).mt(px(-8.)).child(place));
        // What would be different is there in words. What makes it so is for those who want to know.
        let things =
            preview.map(|preview| changed_things(&preview.things, preview.more, preview.audience, cx).pl(px(INDENT)));
        let sample = look.map(|look| {
            div()
                .id("sample")
                .max_h(px(420.))
                .p(px(16.))
                .rounded(style.metrics.card_radius)
                .bg(style.colors.subtle_hover)
                .child(self.sample(id, *look, cx))
                .scrolls()
        });
        let details = Details::of(&call.name, &details).map(|details| self.details_of(&call.name, details, cx));
        let has_code = !code.is_empty();
        let is_open = has_code && self.opened.contains(&Fold::Asked(id));
        let exactly = is_open.then(|| {
            let code = code::draw(&Code::asked(&call.name, &code), "exact-code", cx);
            look::exact(&style).id("exactly").max_h(px(220.)).child(code).scrolls()
        });
        let ways = ways.into_iter().flatten().enumerate().map(|(place, (words, answer))| {
            Button::new(("allow", place), words)
                .on_click(cx.listener(move |this, _, _, cx| this.answer(id, answer.clone(), cx)))
                .when(place == 0, Button::primary)
        });
        let ways: Vec<_> = ways.collect();
        let more = has_code.then(|| {
            let toggle = cx.listener(move |this, _, _, cx| this.toggle(Fold::Asked(id), index, cx));
            Button::new("more", "Details").unfolds(is_open).kind(Kind::Subtle).on_click(toggle)
        });
        card(id, cx)
            .child(title(Icon::Shield, question, cx))
            .children(place)
            .children(things)
            .children(sample)
            .children(details)
            .children(note)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(ways)
                    .child(div().flex_1())
                    .children(more)
                    .child(self.no(id, refusal, cx)),
            )
            .child(smooth("asked").in_gap(px(14.)).children(exactly))
            .into_any_element()
    }

    /// What would happen after a yes. A step on a web page stands beside that page.
    fn details_of(&self, tool: &str, details: Details, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let details = match details {
            Details::Letter(letter) if tool == CONFIRMS => {
                let watch = self.watch.clone().filter(|watch| watch.read(cx).is_there());
                let page = watch.map(|watch| watch::beside_question(&watch, cx));
                let words = in_letter(letter, &style).id("details").flex_1().min_w(px(240.)).max_h(px(320.));
                let both = div().flex().flex_wrap().items_start().gap(px(12.));
                return both.child(words.scrolls()).children(page).into_any_element();
            }
            Details::Letter(letter) => in_letter(letter, &style).id("details").max_h(px(320.)),
            Details::Words(words) => plain(words, &style).id("details").max_h(px(240.)),
            Details::Code(code) => {
                look::exact(&style).id("details").max_h(px(180.)).child(code::draw(&code, "details-code", cx))
            }
        };
        details.scrolls().into_any_element()
    }

    /// Any text is an answer, the choices are only suggestions.
    fn with_choices(
        &self,
        call: Uuid,
        question: String,
        details: String,
        choices: Vec<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let hint = if choices.is_empty() { "Type your reply below" } else { "Or type a reply below" };
        let choices = choices.into_iter().enumerate().map(|(place, choice)| {
            let words = SharedString::from(choice.clone());
            choice_row(("choice", place), words.clone(), &style)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.answer(call, Answer::Text { text: choice.clone() }, cx);
                }))
                .child(div().flex_1().text_body(&style).child(words))
        });
        let choices: Vec<_> = choices.collect();
        card(call, cx)
            .child(title(Icon::Assistant, question, cx))
            .when(!details.is_empty(), |this| this.child(div().text_note(&style).child(details)))
            .when(!choices.is_empty(), |this| this.child(div().flex().flex_col().gap(px(8.)).children(choices)))
            .child(div().text_caption(&style).child(hint))
            .into_any_element()
    }

    fn who_may_see(
        &self,
        call: Uuid,
        question: String,
        details: String,
        choices: &[Viewers],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this = cx.weak_entity();
        let on_pick = Rc::new(move |viewers: Viewers, _: &mut Window, cx: &mut App| {
            _ = this.update(cx, |this, cx| this.answer(call, Answer::SeenBy { viewers }, cx));
        });
        card(call, cx)
            .child(title(Icon::Eye, question, cx))
            .children((!details.is_empty()).then(|| quietly(details, cx)))
            .child(who_sees(choices, on_pick, cx))
            .child(div().text_caption(&cx.style()).child("Or type a reply below"))
            .into_any_element()
    }

    /// Asks somebody to sign in to a website for the AI.
    fn sign_in(&self, call: Uuid, sign_in: SignIn, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let status = Assistant::listening(cx).read(cx).status();
        let has_home = status.is_some_and(|status| status.models.iter().any(|one| one.at_home));
        let facts = asks::before_sign_in(&sign_in, has_home).into_iter().map(|(fact, words)| {
            let icon = match fact {
                Fact::Address => Icon::Info,
                Fact::Secrets => Icon::Lock,
                Fact::Passkey => Icon::Key,
                Fact::Approval => Icon::Repeat,
                Fact::Checks => Icon::Shield,
                Fact::ReadOutside => Icon::Eye,
                Fact::ReadAtHome => Icon::Home,
            };
            div()
                .flex()
                .gap(px(10.))
                .child(icon.size(px(14.)).mt(px(2.)).flex_none().text_color(style.colors.text_secondary))
                .child(quietly(words, cx).flex_1().min_w_0())
        });
        let facts: Vec<_> = facts.collect();
        let question = sign_in.question();
        let SignIn { address, why, about, .. } = sign_in;
        let open = Button::new("open", "Sign in").on_click(move |_, window, cx| match address.is_empty() {
            true => take_over::ask_where(call, window, cx),
            false => take_over::sign_in(&address, Some(call), window, cx),
        });
        card(call, cx)
            .child(title(Icon::Globe, question, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_body(&style).child(why))
                    .children((!about.is_empty()).then(|| quietly(about, cx))),
            )
            .child(div().flex().flex_col().gap(px(8.)).children(facts))
            .child(self.open_or_not(call, open, cx))
            .into_any_element()
    }

    /// The buttons where somebody goes on in another place.
    fn open_or_not(&self, call: Uuid, open: Button, cx: &mut Context<Self>) -> Div {
        let not_now = self.no(call, "Not now", cx);
        div().flex().items_center().gap(px(8.)).child(open.primary()).child(div().flex_1()).child(not_now)
    }

    fn no(&self, call: Uuid, words: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new("no", words)
            .kind(Kind::Subtle)
            .on_click(cx.listener(move |this, _, _, cx| this.answer(call, Answer::Deny { text: String::new() }, cx)))
    }

    /// The folders that the person may mean, those on the computer first that the AI has in mind.
    fn folders_to_choose(&self, call: Uuid, wanted: Option<&str>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        const MOST_PROJECTS: usize = 3;
        let style = cx.style();
        let c = &style.colors;
        let (ready, others) = hands::computers(cx);
        let wanted = wanted.map(str::to_lowercase);
        let is_wanted = |name: &str| wanted.as_ref().is_some_and(|wanted| *wanted == name.to_lowercase());
        let names: HashMap<_, _> = ready.iter().map(|(id, _)| (*id, hands::own_name(*id, cx))).collect();
        let rank = |id: &Uuid| !names.get(id).is_some_and(|name| is_wanted(name));
        let row = |number: usize, icon: Icon, name: SharedString, note: SharedString| {
            choice_row(("folder", number), format!("{name}, {note}"), &style)
                .child(icon.size(px(16.)).flex_none().text_color(c.text_secondary))
                .child(div().min_w_0().truncate().text_body(&style).child(name))
                .child(div().flex_1())
                .child(div().flex_none().text_caption(&style).text_color(c.text_secondary).child(note))
        };
        let known = kept::<Assistant>(cx).map(|assistant| {
            let projects = assistant.read(cx).projects().filter(|project| !project.archived);
            let mut known: Vec<_> = projects.filter_map(|project| project.computer.clone()).collect();
            known.retain(|computer| names.contains_key(&computer.device_id));
            known.sort_by_key(|computer| rank(&computer.device_id));
            known.truncate(MOST_PROJECTS);
            known
        });
        let mut rows = Vec::new();
        for computer in known.unwrap_or_default() {
            let (name, note) = (hands::name(&computer.folder), hands::on_which(&computer, cx));
            let folder = computer.folder.clone();
            rows.push(row(rows.len(), Icon::Folder, name, note).on_click(cx.listener(move |this, _, _, cx| {
                this.use_folder(call, computer.device_id, folder.clone(), cx);
            })));
        }
        let mut ready = ready;
        ready.sort_by_key(|(id, _)| rank(id));
        for (computer, name) in ready {
            let icon = if computer == hands::here(cx) { Icon::Search } else { Icon::Laptop };
            rows.push(row(rows.len(), icon, "Select a folder".into(), name).on_click(cx.listener(
                move |_, _, window, cx| {
                    let chosen = hands::pick_folder(computer, window, cx);
                    cx.spawn(async move |this, cx| {
                        let Some(folder) = chosen.await else { return };
                        let _ = this.update(cx, |this, cx| this.use_folder(call, computer, folder, cx));
                    })
                    .detach();
                },
            )));
        }
        for (name, why) in others.into_iter().filter(|(name, _)| is_wanted(name)) {
            let row = row(rows.len(), Icon::Laptop, name, why.into());
            rows.push(row.on_click(|_, _, cx| hands::show_computers(cx)));
        }
        rows.into_iter().map(IntoElement::into_any_element).collect()
    }

    /// Answers with a folder as soon as its computer has it ready.
    fn use_folder(&mut self, call: Uuid, computer: Uuid, folder: String, cx: &mut Context<Self>) {
        let chosen = hands::choose(computer, folder, cx);
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            this.update(cx, |this, cx| match chosen {
                Ok(computer) => this.answer(call, Answer::Folder { computer }, cx),
                Err(why) => Assistant::listening(cx).update(cx, |assistant, cx| assistant.fails(why, cx)),
            })
        })
        .detach();
    }
}

/// The card of one question. Several can wait at the same time, so whatever is in it has its id from the card.
fn card(call: Uuid, cx: &App) -> Stateful<Div> {
    let radius = cx.style().metrics.card_radius;
    div()
        .id(("asks", call.as_u128() as u64))
        .relative()
        .rounded(radius)
        .child(paper(radius))
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.))
        .p(px(18.))
}

fn title(icon: Icon, question: String, cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex()
        .gap(px(12.))
        .child(icon.size(px(16.)).mt(px(2.)).text_color(style.colors.accent_text))
        .child(div().flex_1().min_w_0().text_strong(&style).child(question))
}

fn quietly(words: String, cx: &App) -> Div {
    let style = cx.style();
    div().text_note(&style).text_color(style.colors.text_secondary).child(words)
}

/// One of several answers to choose from.
pub(crate) fn choice_row(id: impl Into<ElementId>, name: impl Into<SharedString>, style: &Style) -> Stateful<Div> {
    let c = &style.colors;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(14.))
        .min_h(px(42.))
        .rounded(px(12.))
        .border_1()
        .border_color(c.control_border)
        .bg(c.control)
        .hover(|this| this.bg(c.control_hover).border_color(c.accent_text.opacity(0.5)))
        .active(|this| this.bg(c.control_pressed))
}

/// What somebody is asked about, in sentences and lists.
fn plain(words: String, style: &Style) -> Div {
    let c = &style.colors;
    div()
        .w_full()
        .px(px(14.))
        .py(px(10.))
        .rounded(px(10.))
        .bg(c.subtle_hover)
        .text_body(style)
        .text_color(c.text)
        .child(words)
}

/// Words that belong to somebody else or go out to them, the way a mail program shows an email: who and what about on top,
/// then what it says.
fn in_letter(letter: Letter, style: &Style) -> Div {
    let c = &style.colors;
    let lines = letter.head.into_iter().map(|(name, what)| {
        div()
            .flex()
            .gap(px(8.))
            .child(div().flex_none().w(px(56.)).text_color(c.text_tertiary).child(name))
            .child(div().flex_1().min_w_0().text_color(c.text).child(what))
    });
    div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(c.subtle_hover)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .px(px(14.))
                .py(px(10.))
                .border_b_1()
                .border_color(c.divider)
                .text_caption(style)
                .children(lines.collect::<Vec<_>>()),
        )
        .child(div().px(px(14.)).py(px(12.)).text_reading(style).child(letter.text))
}
