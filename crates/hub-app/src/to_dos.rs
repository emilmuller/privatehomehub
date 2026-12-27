//! What somebody has to do because of a thing, wherever that thing is shown.
//!
//! [`add_to_do`] asks what to add to which list of To-do, and [`TasksOf`] shows next to an email, an event or a photo what
//! is on a list because of it. Both work for everything that is a [`Thing`].

use gpui_kit::component::{
    date_picker::DatePickerState,
    input::{InputEvent, InputState, TextareaState},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Hsla, SharedString, Window, div, px,
};
use hub_client::{
    Session,
    protocol::{
        Audience,
        notices::{Thing, ThingKind},
        to_dos::{ListKind, Listed, NewTask, Source, TaskList},
    },
};
use hub_ui::{
    ActiveStyle, Asked, Button, Choice, Colors, DateField, Field, FormGroup, Icon, Kind, Link, LongField, Notice,
    Picked, Reachable, StyledText, Tick, Tone, close_dialog, date_state, dialog_buttons, form_words, open_dialog,
};
use hub_views::kinds::source_in_words;
use hub_words::{Urgency, due};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    Account, AskHub, HomePeople, Loaded, can_undo, did_not_work, failure, go_to_screen_called, go_to_screen_called_and,
    gone, online, seen_by, seen_by_means,
};

const TOPICS: &[&str] = &["to_dos", "to_do_lists", "to_do_sources"];

/// The page with all of them, which the assistant can change like any other that it made.
pub const TO_DO: &str = "To-do";

/// Shows all of them.
pub fn go_to_to_do(cx: &mut App) {
    go_to_screen_called(TO_DO.into(), cx);
}

/// Shows all of them, and asks there for a new one.
pub fn new_task(cx: &mut App) {
    let ask = |window: &mut Window, cx: &mut App| ask_for(NewTask::default(), "New task", window, cx);
    go_to_screen_called_and(TO_DO.into(), ask, cx);
}

/// Everything about a new task. It belongs into a dialog or a card, which has the buttons.
pub struct TaskForm {
    task: NewTask,
    lists: Loaded<Vec<TaskList>>,
    name: Entity<InputState>,
    due: Entity<DatePickerState>,
    notes: Entity<TextareaState>,
}

/// Somebody has pressed Enter.
pub struct TaskEntered;

impl EventEmitter<TaskEntered> for TaskForm {}

impl Focusable for TaskForm {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl TaskForm {
    pub fn new(task: NewTask, window: &mut Window, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.lists, async |session| session.task_lists().await);
            let name = cx.new(|cx| InputState::new(window, cx).default_value(task.name.clone()));
            cx.subscribe(&name, |_, _, event, cx| match event {
                InputEvent::PressEnter { .. } => cx.emit(TaskEntered),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            let due = date_state(false, window, cx);
            if let Some(day) = task.due {
                due.update(cx, |due, cx| due.set_date(day, window, cx));
            }
            let notes = cx.new(|cx| TextareaState::new(window, cx).default_value(task.notes.clone()));
            Self { task, lists: Loaded::Loading, name, due, notes }
        })
    }

    /// What it is now. `None` as long as it has no name.
    pub fn value(&self, cx: &App) -> Option<NewTask> {
        let name = self.name.read(cx).value().trim().to_owned();
        (!name.is_empty()).then(|| NewTask {
            name,
            due: self.due.read(cx).date().start(),
            notes: self.notes.read(cx).value().trim().to_owned(),
            list: self.list().map(|list| list.id),
            ..self.task.clone()
        })
    }

    /// The one that was chosen, or the first one that nobody else sees.
    fn list(&self) -> Option<&TaskList> {
        let lists = self.lists.ready()?;
        let chosen = lists.iter().find(|list| Some(list.id) == self.task.list);
        chosen.or_else(|| lists.iter().find(|list| list.kind == ListKind::Tasks && list.audience == Audience::Private))
    }

    fn choice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lists = self.lists.ready()?;
        let now = self.list().map(|list| list.id);
        let options = lists.iter().map(|list| Picked::from(name_of(list, cx)));
        let ids: Vec<Uuid> = lists.iter().map(|list| list.id).collect();
        let selected = ids.iter().position(|id| Some(*id) == now);
        let pick = cx.listener(move |this, index: &usize, _, cx| {
            this.task.list = Some(ids[*index]);
            cx.notify();
        });
        let choice = Choice::new("list", options.collect(), selected).label("List");
        Some(choice.on_pick(move |index, window, cx| pick(&index, window, cx)).into_any_element())
    }

    /// Who does it, on a list that everyone at home sees.
    fn who(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.list()?.audience != Audience::Home {
            return None;
        }
        let people: Vec<(Uuid, String)> =
            HomePeople::all(cx).iter().map(|person| (person.id, person.name.clone())).collect();
        let options = people.iter().map(|(_, name)| Picked::from(name.clone()));
        let options = std::iter::once(Picked::from("Anyone")).chain(options).collect();
        let selected = people.iter().position(|(id, _)| Some(*id) == self.task.who).map_or(0, |index| index + 1);
        let pick = cx.listener(move |this, index: &usize, _, cx| {
            this.task.who = index.checked_sub(1).map(|index| people[index].0);
            cx.notify();
        });
        let choice = Choice::new("who", options, Some(selected)).label("Assigned to");
        Some(choice.on_pick(move |index, window, cx| pick(&index, window, cx)).into_any_element())
    }
}

impl Render for TaskForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let who_sees = self.list().map(|list| {
            let who: SharedString = match list.audience {
                Audience::Private => return "Only you can see it.".into(),
                Audience::Home => "Everyone at home can see it.".into(),
                audience => seen_by_means(audience, cx),
            };
            // The hub keeps the way back to itself then.
            match self.task.source.as_ref().filter(|source| source.audience != list.audience) {
                Some(source) => {
                    format!("{who} Only you can see the link to {}.", source_in_words(source.thing.kind)).into()
                }
                None => who,
            }
        });
        let who_sees = who_sees.map(|words: SharedString| form_words(words, cx));
        FormGroup::new()
            .child(Field::new(&self.name, "Task"))
            .child(DateField::new(&self.due, "Due date").optional("None"))
            .children(self.choice(cx).map(|choice| div().child(choice).children(who_sees)))
            .children(self.who(cx))
            .child(LongField::new(&self.notes, "Notes").height(px(70.)))
    }
}

/// The name of a list, with who sees it: “Chores (Everyone at home)”.
fn name_of(list: &TaskList, cx: &App) -> String {
    format!("{} ({})", list.name, seen_by(list.audience, cx))
}

/// Asks what somebody has to do because of a thing, and puts it on a list. `name` is what they probably mean.
pub fn add_to_do(source: Source, name: impl Into<String>, window: &mut Window, cx: &mut App) {
    ask_for(NewTask { name: name.into(), source: Some(source), ..NewTask::default() }, "Add to To-do", window, cx);
}

fn ask_for(task: NewTask, title: &'static str, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        let adding = cx.new(|cx| Adding::new(task, window, cx));
        let name = adding.read(cx).form.focus_handle(cx);
        Asked::focused(adding, name)
    };
    open_dialog(title, px(420.), make, window, cx);
}

struct Adding {
    form: Entity<TaskForm>,
    is_busy: bool,
    trouble: Option<SharedString>,
}

impl Adding {
    fn new(task: NewTask, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let form = TaskForm::new(task, window, cx);
        // The words are a guess, so typing replaces them.
        form.read(cx).name.clone().update(cx, |name, cx| name.select_all(window, cx));
        cx.subscribe_in(&form, window, |this, _, _: &TaskEntered, window, cx| this.add(window, cx)).detach();
        cx.observe(&form, |_, _, cx| cx.notify()).detach();
        Self { form, is_busy: false, trouble: None }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.form.read(cx).value(cx).filter(|_| !self.is_busy) else { return };
        (self.is_busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        cx.ask_in(window, async move { session.add_task(&task).await }, |this, answer, window, cx| {
            this.is_busy = false;
            match answer {
                Ok(id) => {
                    can_undo(async move |session| session.take_back_task(id).await, cx);
                    close_dialog(window, cx);
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }
}

impl Render for Adding {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = self.form.read(cx).value(cx).is_none().then_some("Enter a task first");
        let add = Button::new("add", "Add")
            .primary()
            .needs(missing)
            .busy(self.is_busy)
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let trouble = self.trouble.clone().map(|why| Notice::new(Tone::Critical, "Couldn't add the task").text(why));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.form.clone())
            .children(trouble)
            .child(dialog_buttons(add, cancel, None, cx))
    }
}

/// The button for [`add_to_do`], beside the tasks that are there already.
pub fn add_to_do_button(source: Source, name: impl Into<String>) -> Button {
    let name = name.into();
    Button::new("add-to-do", "Add to To-do")
        .icon(Icon::Add)
        .kind(Kind::Subtle)
        .on_click(move |_, window, cx| add_to_do(source.clone(), name.clone(), window, cx))
}

/// What is on any list because of one thing, as it is now. Whatever shows the thing keeps this and draws its lines.
pub struct TasksOf {
    /// Nothing for those of many things.
    thing: Option<Thing>,
    tasks: Loaded<Vec<Listed>>,
}

impl TasksOf {
    /// `owner` is drawn again when something changes.
    pub fn new<V: 'static>(thing: Thing, owner: &mut Context<V>) -> Entity<Self> {
        let tasks = owner.new(|cx| {
            let of = thing.clone();
            let load = move |session: Session| {
                let thing = of.clone();
                async move { session.tasks_of(&thing).await }
            };
            Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.tasks, load);
            Self { thing: Some(thing), tasks: Loaded::Loading }
        });
        owner.observe(&tasks, |_, _, cx| cx.notify()).detach();
        tasks
    }

    /// The same for a page that shows many things of this kind.
    pub fn any<V: 'static>(kind: ThingKind, owner: &mut Context<V>) -> Entity<Self> {
        let tasks = owner.new(|cx| {
            let load = move |session: Session| async move { session.tasks_of_any(kind).await };
            Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.tasks, load);
            Self { thing: None, tasks: Loaded::Loading }
        });
        owner.observe(&tasks, |_, _, cx| cx.notify()).detach();
        tasks
    }

    /// The same for an owner that shows one thing after the other.
    pub fn turn_to<V: 'static>(tasks: &mut Option<Entity<Self>>, thing: Thing, owner: &mut Context<V>) {
        if tasks.as_ref().is_none_or(|tasks| !tasks.read(owner).is_about(&thing)) {
            *tasks = Some(Self::new(thing, owner));
        }
    }

    pub fn is_about(&self, thing: &Thing) -> bool {
        self.thing.as_ref() == Some(thing)
    }

    pub fn all(&self) -> &[Listed] {
        self.tasks.ready().map(Vec::as_slice).unwrap_or_default()
    }

    /// Those that `shows` lets through. In a conversation, that can be the ones of a single message.
    pub fn lines(tasks: &Entity<Self>, shows: impl Fn(&Listed) -> bool, cx: &App) -> Vec<AnyElement> {
        let all = tasks.read(cx).all().iter();
        let line = |one: &Listed| {
            let (this, id) = (tasks.downgrade(), one.id);
            let tick = move |is_done, _: &mut Window, cx: &mut App| {
                _ = this.update(cx, |this, cx| this.tick(id, is_done, cx));
            };
            let wrong = (one.is_found && !one.task.is_done).then(|| {
                let link = Link::new(("not-a-task", id.as_u64_pair().1), "Not a task", move |_, _, cx| no_task(id, cx));
                // Below the words, which are beside the box.
                div().pl(px(32.)).flex().child(link)
            });
            div().child(task_line(one, tick, cx)).children(wrong).into_any_element()
        };
        all.filter(|one| shows(one)).map(line).collect()
    }

    fn tick(&mut self, id: Uuid, is_done: bool, cx: &mut Context<Self>) {
        let mark = move |this: &mut Self, is_done, cx: &mut Context<Self>| {
            let Loaded::Ready(tasks) = &mut this.tasks else { return };
            tasks.iter_mut().filter(|one| one.id == id).for_each(|one| one.task.is_done = is_done);
            cx.notify();
        };
        // Shown right away. The hub has the last word.
        mark(self, is_done, cx);
        let worked = tick_task(id, is_done, cx);
        cx.spawn(async move |this, cx| {
            if !worked.await {
                _ = this.update(cx, |this, cx| mark(this, !is_done, cx));
            }
        })
        .detach();
    }
}

/// Takes away what the hub found by mistake. It learns from that.
fn no_task(id: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.judge_task(id, true).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(()) => gone("Deleted from To-do", async move |session| session.judge_task(id, false).await, cx),
            Err(error) => did_not_work("Couldn't delete the task.", &error, cx),
        });
    })
    .detach();
}

/// Marks a task as done, or not any more, in a way that can be undone. Says whether that worked, once the hub knows.
pub fn tick_task(id: Uuid, is_done: bool, cx: &mut App) -> gpui_kit::Task<bool> {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.tick_task(id, is_done).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        let worked = answer.is_ok();
        cx.update(|cx| match answer {
            Ok(()) => can_undo(async move |session| session.tick_task(id, !is_done).await, cx),
            Err(error) => did_not_work("Couldn't change the task.", &error, cx),
        });
        worked
    })
}

/// One task with its box, the list it is on and until when. The words lead to To-do.
pub fn task_line(listed: &Listed, on_tick: impl Fn(bool, &mut Window, &mut App) + 'static, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let is_done = listed.task.is_done;
    let today = ZonedDateTime::now().date();
    let until = listed.task.due.filter(|_| !is_done);
    let mut place = format!("{} · {}", listed.list, seen_by(listed.audience, cx));
    if listed.is_found {
        place = format!("Added automatically · {place}");
    }
    if until.is_some() {
        place += " ·";
    }
    let below = div().flex().flex_wrap().gap_x(px(4.)).text_caption(&style).child(place).children(until.map(|day| {
        let (words, urgency) = due(day, today);
        div().text_color(color_of_due(urgency, c)).child(words)
    }));
    let id = SharedString::from(format!("task-{}", listed.id));
    let words = div()
        .id(id.clone())
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .cursor_pointer()
        .as_button(format!("{}. Show in To-do", listed.task.name), cx)
        .on_click(|_, _, cx| go_to_to_do(cx))
        .child(
            div()
                .text_body(&style)
                .when(is_done, |this| this.line_through().text_color(c.text_tertiary))
                .child(listed.task.name.clone()),
        )
        .child(below);
    let tick =
        Tick::new(SharedString::from(format!("{id} tick")), format!("Mark “{}” as done", listed.task.name), is_done);
    div().flex().items_center().gap(px(12.)).child(tick.on_change(on_tick)).child(words)
}

/// The color of the words that say by when something is due.
pub fn color_of_due(urgency: Urgency, colors: &Colors) -> Hsla {
    match urgency {
        Urgency::Late => colors.critical,
        Urgency::Soon => colors.waiting_text,
        Urgency::Later => colors.text_secondary,
    }
}
