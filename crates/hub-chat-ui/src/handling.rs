//! What the assistant does by itself about what comes in, such as new mail: the switch for one place where something
//! comes in, what became of each thing there, and the same for one thing where that is open.
//!
//! Every decision is here, also that something was not worth a notification, with the reason, the model that decided it
//! and what it got to read. So nobody has to wonder why they did or did not hear of something.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, Context, Div, Entity, Focusable, Hsla, SharedString, Subscription, Task, Window, div, px,
};
use hub_app::{Account, HomeAssistant, Loaded, failure, gone, online, open_thing_from_afar, words::ago};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        ai::{
            AiEvent, ConversationState, Undone,
            handling::{Handled, Handling, Outcome, Reading},
        },
        notices::Thing,
        wiki::{NewInstruction, Topic},
    },
};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Card, DetailRows, Details, Icon, Kind, StyledText, go_on_with, on_off,
    progress_ring, row, smooth,
};
use hub_views::tasks::changes;
use uuid::Uuid;

use crate::{assistant::Assistant, jobs::edges, made::name_of, model_input, page};

/// More of it only shows on request.
const AT_FIRST: usize = 6;

/// What is shown.
#[derive(Clone)]
enum Of {
    /// All that came in at one place.
    Place(Topic),
    /// One thing that did.
    Thing(Thing),
}

/// What has to be different before the assistant can handle anything there, such as that it may read it.
pub struct Needs {
    /// For whoever is about to turn it on.
    pub words: SharedString,
    pub see_to: Rc<dyn Fn(&mut App) -> Task<Result<(), Error>>>,
}

/// Marks one of them as unread where it came in.
type MarksUnread = Rc<dyn Fn(Uuid, &mut App) -> Task<Result<(), Error>>>;

pub struct Arrivals {
    of: Of,
    /// What people call one thing that comes in there, such as `email`.
    noun: &'static str,
    all: Loaded<Handling>,
    needs: Option<Needs>,
    /// Where people write down how they want it.
    instructions: Option<AnyView>,
    marks_unread: Option<MarksUnread>,
    is_turning: bool,
    /// The one that shows its details.
    opened: Option<Uuid>,
    shows_all: bool,
    /// The one that somebody writes an instruction because of.
    instructing: Option<Instructing>,
    /// What could not be undone.
    stayed: HashMap<Uuid, SharedString>,
    trouble: Option<SharedString>,
}

struct Instructing {
    because_of: Uuid,
    text: Entity<TextareaState>,
    is_saving: bool,
    _typing: Subscription,
}

/// What happened to one of them, in words, with what stands in front of them.
struct Said {
    icon: AnyElement,
    words: String,
    /// It is nothing that anybody has to look at.
    is_quiet: bool,
}

impl Arrivals {
    pub fn at(topic: Topic, noun: &'static str, cx: &mut Context<Self>) -> Self {
        Self::new(Of::Place(topic), noun, cx)
    }

    pub fn about(thing: Thing, noun: &'static str, cx: &mut Context<Self>) -> Self {
        Self::new(Of::Thing(thing), noun, cx)
    }

    fn new(of: Of, noun: &'static str, cx: &mut Context<Self>) -> Self {
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::HandlingChanged) {
                this.load(cx);
            }
        })
        .detach();
        let this = Self {
            of,
            noun,
            all: Loaded::Loading,
            needs: None,
            instructions: None,
            marks_unread: None,
            is_turning: false,
            opened: None,
            shows_all: false,
            instructing: None,
            stayed: HashMap::new(),
            trouble: None,
        };
        this.load(cx);
        this
    }

    /// Puts what the person wants between the switch and what came of it.
    pub fn set_instructions(&mut self, instructions: impl Into<AnyView>, cx: &mut Context<Self>) {
        self.instructions = Some(instructions.into());
        cx.notify();
    }

    /// Lets people mark what the assistant has marked as read as unread again.
    pub fn marks_unread(mut self, how: impl Fn(Uuid, &mut App) -> Task<Result<(), Error>> + 'static) -> Self {
        self.marks_unread = Some(Rc::new(how));
        self
    }

    pub fn set_needs(&mut self, needs: Option<Needs>, cx: &mut Context<Self>) {
        self.needs = needs;
        cx.notify();
    }

    pub fn is_on(&self) -> bool {
        self.all.ready().is_some_and(|all| all.is_on)
    }

    /// How many answers it waits for.
    pub fn questions(&self) -> usize {
        let asks = |one: &&Handled| one.run.as_ref().is_some_and(|run| run.question.is_some());
        self.all.ready().map_or(0, |all| all.handled.iter().filter(asks).count())
    }

    fn load(&self, cx: &mut Context<Self>) {
        let (ai, of) = (Account::session(cx).ai(), self.of.clone());
        Loaded::fetch(cx, |this: &mut Self| &mut this.all, async move {
            match of {
                Of::Place(topic) => ai.handling(&topic).await,
                Of::Thing(thing) => Ok(Handling { handled: ai.handled(&thing).await?, ..Handling::default() }),
            }
        });
    }

    fn turn(&mut self, is_on: bool, cx: &mut Context<Self>) {
        let Of::Place(topic) = self.of.clone() else { return };
        // It moves at once, and back if the hub could not do it.
        if let Some(all) = self.all.ready_mut() {
            (all.is_on, all.problem) = (is_on, None);
        }
        (self.is_turning, self.trouble) = (true, None);
        let first = self.needs.as_ref().filter(|_| is_on).map(|needs| needs.see_to.clone()).map(|see_to| see_to(cx));
        let ai = Account::session(cx).ai();
        let turned = online(cx, async move {
            if let Some(first) = first {
                first.await?;
            }
            ai.turn_handling(&topic, is_on).await
        });
        cx.spawn(async move |this, cx| {
            let answer = turned.await;
            this.update(cx, |this, cx| {
                this.is_turning = false;
                match answer {
                    Ok(all) => this.all = Loaded::Ready(all),
                    Err(error) => {
                        this.trouble = Some(failure(&error, cx));
                        this.load(cx);
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn undo(&mut self, chat: Uuid, cx: &mut Context<Self>) {
        let runs = self.all.ready_mut().into_iter().flat_map(|all| &mut all.handled).filter_map(|one| one.run.as_mut());
        if let Some(run) = runs.into_iter().find(|run| run.conversation == chat) {
            (run.undone, run.can_undo) = (true, false);
        }
        self.trouble = None;
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.undo_run(chat).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(Undone { stayed: 0, out_of_reach: 0 }) => {}
                    Ok(undone) => drop(this.stayed.insert(chat, undone.in_words().into())),
                    Err(error) => {
                        this.trouble = Some(failure(&error, cx));
                        this.load(cx);
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Somebody would rather have read it themselves. The assistant learns from that.
    fn mark_unread(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(mark) = self.marks_unread.clone() else { return };
        let one = self.all.ready_mut().and_then(|all| all.handled.iter_mut().find(|one| one.id == id));
        one.into_iter().for_each(|one| one.reading = Reading::UnreadAgain);
        self.trouble = None;
        let answer = mark(id, cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    this.load(cx);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Somebody wants it differently from now on. A sentence that fits is there already, for them to change.
    fn instruct(&mut self, one: &Handled, window: &mut Window, cx: &mut Context<Self>) {
        let (noun, from) = (self.noun, &one.from);
        let words = match (one.outcome, &one.told) {
            (Outcome::Nothing, _) => format!("Notify me about {noun}s from {from}."),
            (_, Some(_)) => format!("Don't notify me about {noun}s from {from}."),
            _ => format!("When a new {noun} from {from} arrives, "),
        };
        let text = cx.new(|cx| {
            let mut text = TextareaState::new(window, cx).auto_grow(2, 8);
            go_on_with(SharedString::from(words), &mut text, window, cx);
            text
        });
        text.focus_handle(cx).focus(window, cx);
        let typing = cx.subscribe(&text, |_, _, _: &InputEvent, cx| cx.notify());
        self.instructing = Some(Instructing { because_of: one.id, text, is_saving: false, _typing: typing });
        cx.notify();
    }

    /// Writes it down in the wiki, where all of what they want is. It is for everything of this kind and not only for one
    /// mailbox, because nobody wants to say the same thing twice.
    fn save_instruction(&mut self, cx: &mut Context<Self>) {
        let (Of::Place(topic), Some(instructing)) = (&self.of, &mut self.instructing) else { return };
        let text = instructing.text.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        instructing.is_saving = true;
        self.trouble = None;
        let whole = Topic { part: topic.part.clone(), thing: None };
        let new = NewInstruction { of: Audience::Private, applies_to: whole.into(), text };
        let session = Account::session(cx);
        let answer = online(cx, async move { session.instruct(&new).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(line) => {
                        this.instructing = None;
                        let back = move |session: Session| async move {
                            session.withdraw_instruction(Audience::Private, line).await
                        };
                        gone("Added to your instructions", back, cx);
                    }
                    Err(error) => {
                        this.trouble = Some(failure(&error, cx));
                        this.instructing.iter_mut().for_each(|instructing| instructing.is_saving = false);
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn said(&self, one: &Handled, cx: &App) -> Said {
        let c = &cx.style().colors;
        let number = one.id.as_u64_pair().1;
        let icon = |icon: Icon, color: Hsla| icon.size(px(20.)).text_color(color).into_any_element();
        let ring = || progress_ring(("reading", number), px(20.), cx).into_any_element();
        let said = |icon, words: String, is_quiet| Said { icon, words, is_quiet };
        let told = || one.told.as_ref().map(|told| told.title.clone()).unwrap_or_else(|| one.why.clone());
        match (one.outcome, &one.run) {
            (_, Some(run)) if run.question.is_some() => {
                said(icon(Icon::Named("help"), c.waiting_text), run.question.clone().unwrap_or_default(), false)
            }
            (_, Some(run)) => match run.state {
                ConversationState::Working | ConversationState::Waiting => said(ring(), "Working…".into(), false),
                ConversationState::Failed => said(icon(Icon::Warning, c.waiting_text), "Couldn't finish".into(), false),
                ConversationState::Idle => {
                    let did_something = !run.did.is_empty() && !run.undone;
                    let color = if did_something { c.accent_text } else { c.text_tertiary };
                    let words = if run.summary.is_empty() { "Nothing to do".into() } else { run.summary.clone() };
                    said(icon(Icon::Success, color), words, !did_something)
                }
            },
            (Outcome::Waiting, None) if one.is_announced => {
                let words = format!("The assistant isn't available, so you were notified about this {}", self.noun);
                said(icon(Icon::Warning, c.waiting_text), words, false)
            }
            (Outcome::Waiting, None) => said(ring(), "Reading…".into(), true),
            // It has not begun yet, or what it did was deleted.
            (Outcome::Work, None) => said(ring(), "Starts soon".into(), true),
            (Outcome::Told, None) => said(icon(Icon::Bell, c.accent_text), told(), false),
            (Outcome::Nothing, None) => {
                let words = match one.why.is_empty() {
                    true => "No notification".into(),
                    false => format!("No notification · {}", one.why),
                };
                said(icon(Icon::Named("bell-off"), c.text_tertiary), words, true)
            }
        }
    }

    /// What can be done about it right away.
    fn deed(&self, one: &Handled, cx: &Context<Self>) -> Option<AnyElement> {
        let Some(run) = &one.run else {
            return self.unread_button("unread", one, cx).map(|button| button.small().into_any_element());
        };
        let (chat, number) = (run.conversation, run.conversation.as_u64_pair().1);
        if run.question.is_some() {
            let answer = Button::new(("answer", number), "Answer").small().on_click(move |_, _, cx| {
                cx.stop_propagation();
                page::show(chat, cx);
            });
            return Some(answer.into_any_element());
        }
        let undo = Button::new(("undo", number), "Undo").icon(Icon::Undo).small().on_click(cx.listener(
            move |this, _, _, cx| {
                cx.stop_propagation();
                this.undo(chat, cx);
            },
        ));
        run.can_undo.then(|| undo.into_any_element())
    }

    fn unread_button(&self, name: &'static str, one: &Handled, cx: &Context<Self>) -> Option<Button> {
        let id = one.id;
        let button = || {
            Button::new((name, id.as_u64_pair().1), "Mark as unread").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.mark_unread(id, cx);
            }))
        };
        (one.reading == Reading::Marked && self.marks_unread.is_some()).then(button)
    }

    /// The words for one of them, and below them what else there is to know at a glance.
    fn words(&self, one: &Handled, said: String, is_quiet: bool, cx: &App) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let run = one.run.as_ref();
        let is_undone = run.is_some_and(|run| run.undone);
        let told = one.told.is_some() && run.is_some();
        let reading = match one.reading {
            Reading::Untouched => None,
            Reading::Marked => Some("Marked as read".to_owned()),
            Reading::UnreadAgain => Some(format!("Marked as unread. Similar {}s will stay unread.", self.noun)),
        };
        let told = told.then(|| "Notified you".to_owned());
        let undone = is_undone.then(|| "Undone".to_owned());
        let more: Vec<String> = [run.and_then(changes), told, undone, reading].into_iter().flatten().collect();
        let stayed = run.and_then(|run| self.stayed.get(&run.conversation)).cloned();
        div()
            .child(
                div()
                    .text_body(&style)
                    .line_clamp(2)
                    .when(is_quiet, |this| this.text_color(c.text_secondary))
                    .when(is_undone, |this| this.text_color(c.text_tertiary).line_through())
                    .child(said),
            )
            .children((!more.is_empty()).then(|| div().text_caption(&style).child(more.join(" · "))))
            .children(stayed.map(|words| div().text_caption(&style).text_color(c.waiting_text).child(words)))
    }

    fn one(&self, one: &Handled, is_first: bool, is_last: bool, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, number) = (one.id, one.id.as_u64_pair().1);
        let is_open = self.opened == Some(id);
        let Said { icon, words, is_quiet } = self.said(one, cx);
        let head = div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(div().flex_none().max_w(px(180.)).truncate().text_strong(&style).child(one.from.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_body(&style)
                    .text_color(c.text_secondary)
                    .child(one.title.clone()),
            )
            .child(div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(ago(one.at)));
        let line = div()
            .id(("arrival", number))
            .flex()
            .items_start()
            .gap(px(14.))
            .px(px(16.))
            .py(px(10.))
            .map(|this| edges(this, is_first, is_last && !is_open, &style))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.opened = (this.opened != Some(id)).then_some(id);
                cx.notify();
            }))
            .child(div().flex_none().w(px(20.)).pt(px(2.)).child(icon))
            .child(div().flex_1().min_w_0().child(head).child(self.words(one, words, is_quiet, cx)))
            .children(self.deed(one, cx).map(|deed| div().flex_none().self_center().child(deed)));
        div()
            .when(!is_first, |this| this.border_t_1().border_color(c.divider))
            .child(line)
            .child(smooth(("arrival-details", number)).children(is_open.then(|| self.details(one, cx))))
            .into_any_element()
    }

    /// The field for an instruction, below what somebody wants to have differently.
    fn instruction(&self, number: u64, instructing: &Instructing, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_empty = instructing.text.read(cx).value().trim().is_empty();
        let field = Textarea::new(&instructing.text)
            .appearance(false)
            .bordered(false)
            .px(px(12.))
            .py(px(8.))
            .letters(style.metrics.body)
            .aria_label("Instruction");
        let save = Button::new(("save-instruction", number), "Save")
            .primary()
            .busy(instructing.is_saving)
            .disabled(is_empty || instructing.is_saving)
            .on_click(cx.listener(|this, _, _, cx| this.save_instruction(cx)));
        let cancel = Button::cancel(("cancel-instruction", number)).on_click(cx.listener(|this, _, _, cx| {
            this.instructing = None;
            cx.notify();
        }));
        let hint = format!("Applies to all {}s. Saved in your wiki.", self.noun);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .rounded(style.metrics.control_radius)
                    .border_1()
                    .border_color(c.accent)
                    .bg(c.field_focused)
                    .child(field),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(save)
                    .child(cancel)
                    .child(div().text_caption(&style).text_color(c.text_tertiary).child(hint)),
            )
            .into_any_element()
    }

    fn details(&self, one: &Handled, cx: &Context<Self>) -> AnyElement {
        let number = one.id.as_u64_pair().1;
        let told = one.told.as_ref().map(|told| [told.title.clone(), told.text.clone()]);
        let told = told.into_iter().flatten().filter(|words| !words.trim().is_empty());
        let did = one.run.iter().flat_map(|run| &run.did).cloned();
        let rows = DetailRows::new()
            .reason((!one.why.is_empty()).then(|| one.why.clone()))
            .lines("Notification", told)
            .lines("Changes", did)
            .model(one.model.as_ref().map(name_of));
        let thing = one.thing.clone();
        let open = Button::new(("open", number), format!("Open {}", self.noun)).on_click(move |_, _, cx| {
            open_thing_from_afar(&thing, cx);
        });
        let chat = one.run.as_ref().map(|run| {
            let chat = run.conversation;
            Button::new(("chat", number), "Open chat").on_click(move |_, _, cx| page::show(chat, cx))
        });
        let input = one.request.map(|request| {
            Button::new(("input", number), "Show model input")
                .icon(Icon::Chip)
                .kind(Kind::Subtle)
                .on_click(move |_, window, cx| model_input::open_request(request, window, cx))
        });
        let instructing = self.instructing.as_ref().filter(|instructing| instructing.because_of == one.id);
        let wants = match (one.outcome, &one.told) {
            (Outcome::Nothing, _) => "Notify me about these",
            (_, Some(_)) => "Don't notify me about these",
            _ => "Add instruction",
        };
        let instruct = (instructing.is_none() && one.outcome != Outcome::Waiting).then(|| {
            let one = one.clone();
            Button::new(("instruct", number), wants)
                .on_click(cx.listener(move |this, _, window, cx| this.instruct(&one, window, cx)))
        });
        let instruction = instructing.map(|instructing| self.instruction(number, instructing, cx));
        // Where it is not in the line already.
        let unread = one.run.as_ref().and_then(|_| self.unread_button("unread-details", one, cx));
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(open)
            .children(chat)
            .children(unread)
            .children(instruct)
            .children(input);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .pt(px(8.))
            .pl(px(50.))
            .pr(px(16.))
            .pb(px(16.))
            .child(rows)
            .child(buttons)
            .child(smooth(("instruction", number)).children(instruction))
            .into_any_element()
    }

    /// The switch for the place, with what it means.
    fn head(&self, all: &Handling, cx: &Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let noun = self.noun;
        let words = match (&all.problem, all.is_on) {
            (Some(problem), _) => problem.clone(),
            (None, true) => {
                format!("{} reads each new {noun} and notifies you only when it matters.", HomeAssistant::begins(cx))
            }
            (None, false) => {
                let does = format!(
                    "{} reads each new {noun}, does what needs to be done and notifies you only when it matters. It always \
                     asks before it sends or shares something.",
                    HomeAssistant::begins(cx)
                );
                [Some(does), self.needs.as_ref().map(|needs| needs.words.to_string())]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        };
        let icon = match all.problem {
            Some(_) => Icon::Warning.size(px(20.)).text_color(c.waiting_text).into_any_element(),
            None => AssistantIcon::new("handling", px(20.)).working(self.is_turning).into_any_element(),
        };
        let name = format!("Handle new {noun}s automatically");
        let this = cx.weak_entity();
        let turn = on_off("handle", name.clone(), all.is_on, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| this.turn(on, cx));
        });
        row(icon, name, words, vec![turn.into_any_element()], true, cx)
    }

    /// Who gets to read what comes in, where it goes for that and what it costs. None without an AI.
    fn about_it(&self, all: &Handling) -> Option<Details> {
        let noun = self.noun;
        let (decides, works) = (all.models.first()?, all.models.last()?);
        let models = match decides == works {
            true => vec![name_of(decides)],
            false => {
                vec![format!("{} decides what to do", name_of(decides)), format!("{} does the work", name_of(works))]
            }
        };
        let mut sent = vec![(decides, format!("each new {noun} and your instructions"))];
        if works.provider != decides.provider {
            sent.push((works, format!("each {noun} with something to do")));
        }
        let sent = sent.into_iter().filter(|(to, _)| !to.at_home).map(|(to, what)| format!("{}: {what}", to.provider));
        let mut sent: Vec<_> = sent.collect();
        if sent.is_empty() {
            sent.push("Nothing leaves your home".into());
        }
        let cost = match all.dollars {
            ..=0. => None,
            ..0.01 => Some("Less than $0.01 in the last 30 days".to_owned()),
            dollars => Some(format!("${dollars:.2} in the last 30 days")),
        };
        let rows = DetailRows::new()
            .model(models)
            .cost(cost)
            .sent(sent)
            .lines("Not read", [format!("Spam and suspicious {noun}s")])
            .lines("Asks before", ["Sending, sharing or deleting something"]);
        Some(Details::new("handling-details", rows))
    }

    fn place(&self, all: &Handling, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        // Each part of it is a card with its name above, so that nobody has to look for where one ends.
        let part = |name: &'static str, card: AnyElement| {
            div().pt(px(20.)).child(div().pb(px(8.)).text_strong(&style).child(name)).child(card).into_any_element()
        };
        let instructions = self
            .instructions
            .clone()
            .filter(|_| all.is_on)
            .map(|instructions| part("Instructions", instructions.into_any_element()));
        let trouble = self.trouble.clone().map(|words| {
            div().px(px(16.)).pb(px(12.)).text_caption(&style).text_color(c.critical).child(words).into_any_element()
        });
        let shown = if self.shows_all { all.handled.len() } else { AT_FIRST };
        let has_more = all.handled.len() > shown;
        let rows = all.handled.iter().take(shown).enumerate();
        let last = all.handled.len().min(shown) - usize::from(!all.handled.is_empty());
        let rows: Vec<_> = rows.map(|(index, one)| self.one(one, index == 0, index == last && !has_more, cx)).collect();
        let more = has_more.then(|| {
            let more = Button::new("more", "Show more").small().on_click(cx.listener(|this, _, _, cx| {
                this.shows_all = true;
                cx.notify();
            }));
            div().flex().px(px(16.)).py(px(12.)).border_t_1().border_color(c.divider).child(more)
        });
        let nothing = (all.is_on && all.handled.is_empty()).then(|| {
            let words = format!("New {}s and what the assistant did with them appear here.", self.noun);
            div().px(px(16.)).py(px(16.)).text_note(&style).child(words)
        });
        let activity = (all.is_on || !all.handled.is_empty()).then(|| {
            let card = Card::new().flush().children(nothing).child(smooth("arrivals").children(rows)).children(more);
            part("Activity", card.into_any_element())
        });
        div()
            .child(
                Card::new()
                    .flush()
                    .child(self.head(all, cx))
                    .child(smooth("handling-trouble").children(trouble))
                    .children(self.about_it(all)),
            )
            .child(smooth("handling-instructions").children(instructions))
            .children(activity)
            .into_any_element()
    }

    /// The same without what people see anyway, because it is open.
    fn thing(&self, all: &Handling, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let rows = all.handled.iter().map(|one| {
            let number = one.id.as_u64_pair().1;
            let Said { icon, words, is_quiet } = self.said(one, cx);
            let chat = one.run.as_ref().map(|run| run.conversation);
            div()
                .id(("handled", number))
                .flex()
                .items_start()
                .gap(px(12.))
                .px(px(16.))
                .py(px(10.))
                .rounded(px(14.))
                .when(!is_quiet, |this| this.bg(c.subtle_hover))
                .when_some(chat, |this, chat| this.cursor_pointer().on_click(move |_, _, cx| page::show(chat, cx)))
                .child(div().flex_none().w(px(20.)).pt(px(2.)).child(icon))
                .child(self.words(one, words, is_quiet, cx).flex_1().min_w_0())
                .children(self.deed(one, cx).map(|deed| div().flex_none().self_center().child(deed)))
                .into_any_element()
        });
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().px(px(16.)).text_caption(&style).text_color(c.critical).child(words).into_any_element());
        div().child(smooth("handled").children(rows.chain(trouble).collect::<Vec<_>>())).into_any_element()
    }
}

impl Render for Arrivals {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match (&self.of, &self.all) {
            (Of::Place(_), all) => all.show(cx, |all| self.place(all, cx)),
            (Of::Thing(_), Loaded::Ready(all)) => self.thing(all, cx),
            // It is not what somebody opened the thing for.
            (Of::Thing(_), _) => div().into_any_element(),
        }
    }
}
