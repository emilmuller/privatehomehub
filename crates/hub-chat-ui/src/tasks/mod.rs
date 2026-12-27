//! What the AI keeps doing for whoever is signed in: a field to write it down in their own words, and what came of it.

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, Focusable, SharedString, Subscription, Window, div, px,
};
use hub_app::{
    Account, AskHub, Loaded, ModelPicker, Standing, StandingKind, StandingState, ThereFor, can_restore, failure,
    go_to_part, half_written, keep_half_written, online, words::ago,
};
use hub_client::{
    Error,
    protocol::ai::{AiEvent, AiUse, ConversationState, NewTask, SCHEDULES, Schedule, ScheduleChange, TaskRun, Undone},
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Icon, Kind, Reachable as _, StyledText, badge, edges, go_on_with, region,
    row, smooth, switch,
};
use hub_views::{
    models::picker::{Own, Place},
    tasks as words,
};
use jiff::{SignedDuration, Timestamp, ZonedDateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{assistant::Assistant, page, saved::SavedList};

/// More of what a task did only shows on request.
const AT_FIRST: usize = 4;

/// Something to do once stays in the list for so long after it is done.
const STAYS: SignedDuration = SignedDuration::from_hours(24);

/// The tasks for the page of the wiki with everything that somebody told their assistant.
pub const STANDING: StandingKind = StandingKind {
    name: "Scheduled tasks",
    about: "Tasks that you added yourself or asked for in a chat.",
    none: "No scheduled tasks",
    topics: &[SCHEDULES],
    fetch: |session| {
        Box::pin(async move {
            let mut all = session.ai().schedules().await?;
            all.retain(|task| is_shown(task) || task.instruction.is_some());
            in_order(&mut all);
            Ok(all.iter().map(standing).collect())
        })
    },
    open: |id, cx| page::in_the_window(move |page, _, cx| page.show_task(id, cx), cx),
    open_all: |cx| page::in_the_window(|page, _, cx| page.show_tasks(cx), cx),
};

fn standing(task: &Schedule) -> Standing {
    let (state, about) = state(task);
    Standing {
        id: task.id,
        icon: icon(task),
        title: task.title.clone(),
        about,
        state,
        there_for: task.instruction.map(ThereFor::Instruction),
    }
}

/// Show this chat.
pub struct ShowChat(pub Uuid);

/// The tasks of one person, all of them or those about one kind of thing.
pub struct Tasks {
    /// Such as `mail`.
    about: Option<&'static str>,
    /// What a task can be, to choose from while there is none.
    examples: &'static [&'static str],
    /// What somebody is writing. It needs a window, so it is made when the tasks are shown.
    text: Option<Entity<TextareaState>>,
    is_adding: bool,
    all: Loaded<Vec<Schedule>>,
    /// The one that shows its details.
    opened: Option<Uuid>,
    /// Which model does that one.
    model: Option<Entity<ModelPicker>>,
    /// Whether all it did is shown, instead of only the latest.
    shows_all: bool,
    /// The one with other words for it.
    editing: Option<(Uuid, Entity<TextareaState>, Subscription)>,
    /// What could not be undone.
    stayed: HashMap<Uuid, SharedString>,
    trouble: Option<SharedString>,
    typing: Option<Subscription>,
}

impl EventEmitter<ShowChat> for Tasks {}

impl Tasks {
    /// `about` leaves only the tasks about this kind of thing, and says so to the AI when somebody adds one.
    pub fn new(about: Option<&'static str>, examples: &'static [&'static str], cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            about,
            examples,
            text: None,
            is_adding: false,
            all: Loaded::Loading,
            opened: None,
            model: None,
            shows_all: false,
            editing: None,
            stayed: HashMap::new(),
            trouble: None,
            typing: None,
        };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::SchedulesChanged) {
                this.load(cx);
            }
        })
        .detach();
        this
    }

    /// Somebody comes back to the list. What needs them stands at the top, and then the newest.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.all {
            in_order(all);
            cx.notify();
        }
    }

    /// Shows the details of this one, above all others, also if it is over.
    pub fn show(&mut self, id: Uuid, cx: &mut Context<Self>) {
        (self.opened, self.shows_all) = (Some(id), false);
        match &mut self.all {
            Loaded::Ready(all) if all.iter().any(|task| task.id == id) => all.sort_by_key(|task| task.id != id),
            _ => self.load(cx),
        }
        cx.notify();
    }

    /// How many are not paused.
    pub fn running(&self) -> usize {
        self.all.ready().map_or(0, |all| all.iter().filter(|task| task.enabled).count())
    }

    /// How many answers they wait for.
    pub fn questions(&self) -> usize {
        self.all.ready().map_or(0, |all| all.iter().map(Schedule::questions).sum())
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        // While somebody looks at the list, everything stays where it is, so that no press hits what has just moved there.
        let places: Option<Vec<Uuid>> = self.all.ready().map(|all| all.iter().map(|task| task.id).collect());
        let (about, opened) = (self.about, self.opened);
        let all = async move {
            let mut all = ai.schedules().await?;
            all.retain(|task| {
                opened == Some(task.id)
                    || is_shown(task) && about.is_none_or(|kind| task.about.iter().any(|one| one == kind))
            });
            in_order(&mut all);
            if let Some(places) = places {
                // What somebody has just written down begins right below the field, and so does what they came for.
                let is_wanted = |task: &Schedule| !task.is_ready || opened == Some(task.id);
                let place = |task: &Schedule| if is_wanted(task) { 0 } else { places.len() + 1 };
                all.sort_by_key(|task| {
                    places.iter().position(|id| *id == task.id).map_or_else(|| place(task), |place| place + 1)
                });
            }
            Ok(all)
        };
        Loaded::fetch(cx, |this: &mut Self| &mut this.all, all);
    }

    /// Does something on the hub. What changes comes back as news from there.
    fn ask(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.ask(call, |this, answer, cx| {
            this.trouble = answer.err().map(|error| failure(&error, cx));
            if this.trouble.is_some() {
                // What was shown ahead of the hub may not be true.
                this.load(cx);
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Where somebody has begun to write a task. Whoever comes back later finds it there.
    fn place(&self) -> SharedString {
        format!("new-task-{}", self.about.unwrap_or_default()).into()
    }

    fn field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        if let Some(text) = &self.text {
            return text.clone();
        }
        let begun = half_written(self.place(), cx).unwrap_or_default();
        let asks = match self.examples.first() {
            Some(example) => format!("Describe a task, such as “{example}”"),
            None => "Describe a task".into(),
        };
        let text = cx.new(|cx| {
            let mut text = TextareaState::new(window, cx).auto_grow(1, 8).submit_on_enter(true).placeholder(asks);
            go_on_with(begun, &mut text, window, cx);
            text
        });
        self.typing = Some(cx.subscribe_in(&text, window, |this, text, event, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.add(window, cx),
            InputEvent::Change => {
                let text = text.read(cx).value();
                keep_half_written(this.place(), text, cx);
                this.trouble = None;
                cx.notify();
            }
            _ => cx.notify(),
        }));
        self.text = Some(text.clone());
        text
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.text.clone() else { return };
        let words = text.read(cx).value().trim().to_owned();
        if words.is_empty() || self.is_adding {
            return;
        }
        (self.is_adding, self.trouble) = (true, None);
        let new = NewTask {
            words,
            about: self.about.iter().map(|kind| (*kind).to_owned()).collect(),
            time_zone: TimeZone::system().iana_name().map(str::to_owned),
        };
        let ai = Account::session(cx).ai();
        cx.ask_in(window, async move { ai.add_task(&new).await }, move |this, answer, window, cx| {
            this.is_adding = false;
            match answer {
                Ok(task) => {
                    text.update(cx, |text, cx| text.set_value("", window, cx));
                    keep_half_written(this.place(), "", cx);
                    // Right below the field where somebody has just written it.
                    if let Some(all) = this.all.ready_mut() {
                        all.retain(|one| one.id != task.id);
                        all.insert(0, task);
                    }
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Puts an example into the field, where people can make it theirs.
    fn begin_with(&mut self, words: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.field(window, cx);
        text.update(cx, |text, cx| {
            go_on_with(SharedString::new_static(words), text, window, cx);
            text.focus(window, cx);
        });
        keep_half_written(self.place(), words, cx);
        cx.notify();
    }

    fn change(&mut self, id: Uuid, change: ScheduleChange, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.change_schedule(id, &change).await.map(drop) }, cx);
    }

    fn task(&mut self, id: Uuid) -> Option<&mut Schedule> {
        self.all.ready_mut()?.iter_mut().find(|task| task.id == id)
    }

    fn turn(&mut self, id: Uuid, enabled: bool, cx: &mut Context<Self>) {
        if let Some(task) = self.task(id) {
            (task.enabled, task.problem) = (enabled, None);
        }
        self.change(id, ScheduleChange { enabled: Some(enabled), ..ScheduleChange::default() }, cx);
    }

    fn ask_first(&mut self, id: Uuid, asks_first: bool, cx: &mut Context<Self>) {
        if let Some(task) = self.task(id) {
            task.asks_first = asks_first;
        }
        self.change(id, ScheduleChange { asks_first: Some(asks_first), ..ScheduleChange::default() }, cx);
    }

    fn remove(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let is_instruction = self.task(id).is_some_and(|task| task.instruction.is_some());
        if let Some(all) = self.all.ready_mut() {
            all.retain(|task| task.id != id);
        }
        self.trouble = None;
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.remove_schedule(id).await });
        let words = if is_instruction { "Task and instruction deleted" } else { "Task deleted" };
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(deleted) => can_restore(words, deleted.change, cx),
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    this.load(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn edit(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(words) = self.task(id).map(|task| said(task).to_owned()) else { return };
        let text = cx.new(|cx| {
            let mut text = TextareaState::new(window, cx).auto_grow(2, 12);
            go_on_with(SharedString::from(words), &mut text, window, cx);
            text
        });
        text.focus_handle(cx).focus(window, cx);
        let typing = cx.subscribe(&text, |_, _, _: &InputEvent, cx| cx.notify());
        self.editing = Some((id, text, typing));
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some((id, text, _)) = self.editing.take() else { return };
        let words = text.read(cx).value().trim().to_owned();
        if let Some(task) = self.task(id).filter(|task| !words.is_empty() && words != said(task)) {
            let has_words = !task.words.is_empty();
            if has_words {
                task.words.clone_from(&words);
            }
            task.is_ready = !has_words;
            self.change(id, ScheduleChange { words: Some(words), ..ScheduleChange::default() }, cx);
        }
        cx.notify();
    }

    fn undo(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let runs = self.all.ready_mut().into_iter().flatten().flat_map(|task| &mut task.runs);
        if let Some(run) = runs.into_iter().find(|run| run.conversation == id) {
            (run.undone, run.can_undo) = (true, false);
        }
        let ai = Account::session(cx).ai();
        cx.ask(async move { ai.undo_run(id).await }, move |this, answer, cx| {
            match answer {
                Ok(Undone { stayed: 0, out_of_reach: 0 }) => {}
                Ok(undone) => drop(this.stayed.insert(id, undone.in_words().into())),
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    this.load(cx);
                }
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn open(&self, conversation: Uuid, cx: &mut Context<Self>) {
        cx.emit(ShowChat(conversation));
    }

    /// Where people write what they want.
    fn new_one(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let text = self.field(window, cx);
        let style = cx.style();
        let c = &style.colors;
        let is_empty = text.read(cx).value().trim().is_empty();
        let add = Button::new("add-task", "Add")
            .primary()
            .busy(self.is_adding)
            .needs(is_empty.then_some("Describe the task"))
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let field = Textarea::new(&text)
            .appearance(false)
            .bordered(false)
            .px(px(0.))
            .py(px(0.))
            .letters(style.metrics.body)
            .aria_label("New task");
        // It is laid out like the rows below it, and grows with what is in it.
        let line = |this: Div| this.flex().items_center().min_h(px(32.));
        let line = div()
            .flex()
            .items_end()
            .min_h(px(56.))
            .px(CARD_EDGE)
            .py(px(12.))
            .id("new-task")
            .cursor_text()
            .on_click(move |_, window, cx| text.update(cx, |text, cx| text.focus(window, cx)))
            .child(line(div()).self_start().flex_none().child(Icon::Add.size(px(20.)).text_color(c.accent_text)))
            .child(line(div()).flex_1().min_w_0().ml(px(6.)).child(field))
            .child(div().flex_none().ml(px(12.)).cursor_default().child(add));
        let trouble = self.trouble.clone().map(|words| {
            div().px(CARD_EDGE).pb(px(12.)).text_caption(&style).text_color(c.critical).child(words).into_any_element()
        });
        div().child(line).child(smooth("task-trouble").children(trouble))
    }

    /// What a task can be, for whoever has none.
    fn ideas(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let is_empty = self.all.ready().is_some_and(Vec::is_empty);
        if !is_empty || self.examples.is_empty() {
            return None;
        }
        let examples = self.examples.iter().enumerate().map(|(index, words)| {
            Button::new(("example", index), *words)
                .on_click(cx.listener(move |this, _, window, cx| this.begin_with(words, window, cx)))
        });
        let examples = div().flex().flex_wrap().gap(px(8.)).px(CARD_EDGE).pt(px(4.)).pb(px(12.)).children(examples);
        Some(examples.into_any_element())
    }

    fn one(&self, task: &Schedule, is_last: bool, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, number) = (task.id, task.id.as_u64_pair().1);
        let is_open = self.opened == Some(id);
        let questions = task.questions();
        let (state, about) = state(task);
        let sign = state.sign(icon(task), ("setting-up", number), px(20.), cx);
        let this = cx.weak_entity();
        // It is on as soon as it is set up, and there is nothing to turn off when it is done.
        let can_turn = task.is_ready && !task.is_over();
        let turn = can_turn.then(|| {
            let turn = switch(("turn", number), "", task.enabled, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| this.turn(id, on, cx));
            });
            // Turning it on and off does not open it.
            div().id(("around", number)).on_click(|_, _, cx| cx.stop_propagation()).child(turn).into_any_element()
        });
        let count = (questions > 0).then(|| badge(questions, &style).into_any_element());
        let actions = count.into_iter().chain(turn).collect();
        let line = row(sign, task.title.clone(), about, actions, false, cx);
        let waiting = task.runs.iter().filter_map(|run| self.question(run, cx));
        let is_edge = is_last && questions == 0;
        div()
            .child(
                div()
                    .id(("task", number))
                    .map(|this| edges(this, false, is_edge && !is_open, &style))
                    .hover(|this| this.bg(c.subtle_hover))
                    .as_button(task.title.clone(), cx)
                    .aria_expanded(is_open)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        (this.opened, this.shows_all) = ((this.opened != Some(id)).then_some(id), false);
                        cx.notify();
                    }))
                    .child(line),
            )
            .child(smooth(("questions", number)).children(waiting.collect::<Vec<_>>()))
            .child(smooth(("details", number)).children(is_open.then(|| self.details(task, cx))))
            .into_any_element()
    }

    /// What the AI wants to know before it goes on.
    fn question(&self, run: &TaskRun, cx: &Context<Self>) -> Option<AnyElement> {
        let question = run.question.clone()?;
        let style = cx.style();
        let conversation = run.conversation;
        let answer = Button::new(("answer", conversation.as_u64_pair().1), "Answer")
            .on_click(cx.listener(move |this, _, _, cx| this.open(conversation, cx)));
        let line = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(CARD_EDGE + px(34.))
            .pr(CARD_EDGE)
            .pb(px(12.))
            .child(div().flex_1().min_w_0().text_body(&style).line_clamp(3).child(question))
            .child(answer);
        Some(line.into_any_element())
    }

    /// The picker turns to the one that is open.
    fn show_model(&mut self, cx: &mut Context<Self>) {
        let opened = self.all.ready().and_then(|all| all.iter().find(|task| self.opened == Some(task.id)));
        let Some((place, model)) = opened.map(|task| (Place::Task(task.id), task.model.clone())) else { return };
        let picker = self.model.get_or_insert_with(|| cx.new(|cx| ModelPicker::new(place, cx).first_in_line()));
        picker.update(cx, |picker, _| picker.turn_to(place, AiUse::Tasks, Own { model, effort: None }));
    }

    fn details(&self, task: &Schedule, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, conversation) = (task.id, task.conversation);
        let number = id.as_u64_pair().1;
        let heading = |words: &'static str| div().text_caption(&style).text_color(c.text_tertiary).child(words);
        let text = |words: &str| div().text_note(&style).child(words.to_owned());
        let editing = self.editing.as_ref().filter(|(edited, ..)| *edited == id).map(|(_, text, _)| text);
        let what = match editing {
            Some(text) => div()
                .rounded(style.metrics.control_radius)
                .border_1()
                .border_color(c.accent)
                .bg(c.field_focused)
                .child(
                    Textarea::new(text)
                        .appearance(false)
                        .bordered(false)
                        .px(px(12.))
                        .py(px(8.))
                        .letters(style.metrics.body)
                        .aria_label("Task"),
                )
                .into_any_element(),
            None => text(said(task)).text_color(c.text).into_any_element(),
        };
        let instruction = task.instruction.map(|_| {
            let words = "This task is from your instructions. Editing or deleting it changes the instruction too.";
            let open = Button::new(("instruction", number), "Open instructions")
                .small()
                .on_click(|_, _, cx| go_to_part("wiki", "Instructions", cx));
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.))
                .child(div().text_caption(&style).child(words))
                .child(open)
        });
        let has_notes = !task.words.is_empty() && !task.instructions.trim().is_empty() && editing.is_none();
        let notes = has_notes.then(|| {
            let words = div().flex().flex_col().gap(px(2.)).child(heading("Assistant's notes"));
            words.child(text(task.instructions.trim()).text_caption(&style))
        });
        let can_send = task.about.iter().any(|kind| kind == "mail" || kind == "message");
        let asks = (task.asks_first || can_send).then(|| {
            let this = cx.weak_entity();
            let turn = move |on, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.ask_first(id, on, cx));
            };
            div().flex().child(switch(("ask-first", number), "Ask before sending", task.asks_first, cx, turn))
        });
        let is_new = |run: &&TaskRun| !run.summary.is_empty() || run.state == ConversationState::Working;
        let runs: Vec<_> = task.runs.iter().filter(is_new).collect();
        let most = if self.shows_all { runs.len() } else { AT_FIRST };
        let more = (runs.len() > most).then(|| {
            div().flex().child(Button::new(("more", number), "Show more").small().on_click(cx.listener(
                |this, _, _, cx| {
                    this.shows_all = true;
                    cx.notify();
                },
            )))
        });
        let activity = (!runs.is_empty()).then(|| {
            let runs = runs.iter().take(most).map(|run| self.run(run, cx));
            div().flex().flex_col().gap(px(2.)).child(heading("Activity")).children(runs).children(more)
        });
        let buttons = match editing {
            Some(text) => {
                let is_empty = text.read(cx).value().trim().is_empty();
                vec![
                    Button::new(("save", number), "Save")
                        .primary()
                        .needs(is_empty.then_some("Describe the task"))
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    Button::cancel(("cancel", number)).on_click(cx.listener(|this, _, _, cx| {
                        this.editing = None;
                        cx.notify();
                    })),
                ]
            }
            None => vec![
                Button::new(("edit", number), "Edit")
                    .on_click(cx.listener(move |this, _, window, cx| this.edit(id, window, cx))),
                Button::new(("chat", number), "Open chat")
                    .on_click(cx.listener(move |this, _, _, cx| this.open(conversation, cx))),
                Button::new(("remove", number), "Delete")
                    .kind(Kind::Danger)
                    .on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx))),
            ],
        };
        // The words of the button begin where the others do.
        let model = self.model.clone().map(|model| {
            div().flex().flex_col().gap(px(2.)).child(heading("Model")).child(div().flex().ml(px(-11.)).child(model))
        });
        let costs = div().flex_1().text_right().text_caption(&style).text_color(c.text_tertiary);
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .pt(px(8.))
            .pl(CARD_EDGE + px(34.))
            .pr(CARD_EDGE)
            .pb(px(18.))
            .child(what)
            .children(instruction)
            .children(notes)
            .children(asks)
            .children(model)
            .children(activity)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(buttons)
                    .child(costs.child(words::worked(task, &ZonedDateTime::now(), region()))),
            )
            .into_any_element()
    }

    /// One time that a task did its work.
    fn run(&self, run: &TaskRun, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, number) = (run.conversation, run.conversation.as_u64_pair().1);
        let is_working = run.state == ConversationState::Working;
        let summary = if is_working { "Working…" } else { run.summary.as_str() };
        let changes = words::changes(run).map(|changes| format!(" · {changes}")).unwrap_or_default();
        let undone = if run.undone { " · Undone" } else { "" };
        let undo = run.can_undo.then(|| {
            let undo = Button::new(("undo", number), "Undo").icon(Icon::Undo).small();
            let undo = undo.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.undo(id, cx);
            }));
            div().flex_none().child(undo)
        });
        let stayed = self.stayed.get(&id).cloned();
        let saved = (!run.saved.is_empty())
            .then(|| div().mt(px(3.)).child(SavedList::new(("run-saved", number), &run.saved).short()));
        let words = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_body(&style)
                    .line_clamp(2)
                    .when(run.undone, |this| this.text_color(c.text_tertiary).line_through())
                    .child(summary.to_owned()),
            )
            .child(div().text_caption(&style).child(format!("{}{changes}{undone}", ago(run.at))))
            .children(saved)
            .children(stayed.map(|words| div().text_caption(&style).text_color(c.waiting_text).child(words)));
        div()
            .id(("run", number))
            .flex()
            .items_center()
            .gap(px(12.))
            .mx(px(-10.))
            .px(px(10.))
            .py(px(6.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .as_button(format!("Open the chat, {}", ago(run.at)), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open(id, cx)))
            .child(words)
            .children(undo)
            .into_any_element()
    }
}

/// What they asked for. The AI wrote it down if that was in a chat.
fn said(task: &Schedule) -> &str {
    if task.words.is_empty() { &task.instructions } else { &task.words }
}

fn icon(task: &Schedule) -> Icon {
    if task.watches.is_some() { Icon::Eye } else { Icon::Clock }
}

/// How it is, and the same in words.
fn state(task: &Schedule) -> (StandingState, String) {
    let when = || words::when(task, &ZonedDateTime::now(), region());
    match &task.problem {
        Some(problem) => (StandingState::Failed, problem.clone()),
        None if task.questions() > 0 => (StandingState::Asks, "Waiting for your reply".into()),
        None if !task.is_ready => (StandingState::SettingUp, "Setting up…".into()),
        None if task.is_over() => (StandingState::Done, format!("Done {}", task.last_at.map(ago).unwrap_or_default())),
        None if task.enabled => (StandingState::On, when()),
        None => (StandingState::Paused, when()),
    }
}

/// A reminder is over when it has been, and what somebody wanted done once is there for a while longer.
fn is_shown(task: &Schedule) -> bool {
    let is_fresh = task.last_at.is_some_and(|at| Timestamp::now().duration_since(at) < STAYS);
    !task.is_over() || is_fresh && !task.words.is_empty() || task.questions() > 0
}

/// What needs somebody first, then what is on, and the newest of them first.
fn in_order(all: &mut [Schedule]) {
    all.sort_by_key(|task| {
        let needs_somebody = task.questions() > 0 || task.problem.is_some();
        (!needs_somebody, !task.enabled && task.is_ready, std::cmp::Reverse(task.id))
    });
}

impl Render for Tasks {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.show_model(cx);
        let new = self.new_one(window, cx);
        let examples = self.ideas(cx);
        let rows = self.all.show(cx, |all| {
            let rows = all.iter().enumerate().map(|(index, task)| self.one(task, index + 1 == all.len(), cx));
            smooth("tasks").children(rows.collect::<Vec<_>>()).into_any_element()
        });
        Card::new().flush().child(new).child(smooth("examples").children(examples)).child(rows)
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::ai::When;

    use super::*;

    fn task(id: u128, when: When) -> Schedule {
        Schedule {
            id: Uuid::from_u128(id),
            title: String::new(),
            instructions: "Water them".into(),
            when,
            time_zone: "UTC".into(),
            watches: None,
            conversation: Uuid::nil(),
            enabled: true,
            next_at: None,
            last_at: None,
            problem: None,
            model: None,
            dollars: None,
            words: String::new(),
            about: Vec::new(),
            is_ready: true,
            asks_first: false,
            runs: Vec::new(),
            instruction: None,
        }
    }

    #[test]
    fn what_was_for_once_stays_for_a_day_if_somebody_wrote_it_down() {
        let now = Timestamp::now();
        let over = |words: &str, hours: i64| Schedule {
            enabled: false,
            last_at: Some(now - SignedDuration::from_hours(hours)),
            words: words.into(),
            ..task(1, When::Once(now))
        };
        assert!(is_shown(&over("Sort my mail", 2)) && !is_shown(&over("Sort my mail", 30)));
        assert!(!is_shown(&over("", 2)), "a reminder");
        assert_eq!((said(&over("", 2)), said(&over("Sort my mail", 2))), ("Water them", "Sort my mail"));
    }

    #[test]
    fn what_needs_somebody_stands_at_the_top() {
        let every = || When::EveryMinutes(60);
        let paused = Schedule { enabled: false, ..task(4, every()) };
        let broken = Schedule { problem: Some("Paused".into()), ..task(1, every()) };
        let mut all = [task(2, every()), paused, task(3, every()), broken];
        in_order(&mut all);
        assert_eq!(all.map(|task| task.id.as_u128()), [1, 3, 2, 4]);
    }
}
