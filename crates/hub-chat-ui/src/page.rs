//! What a window shows of the assistant: a chat, or the page where something new begins. The assistant has a window with a
//! list of everything beside it, see [`list`](crate::list), and a chat can have a window of its own.

mod panel;

use std::{cell::Cell, collections::HashMap, path::PathBuf, rc::Rc, sync::Arc};

use gpui_kit::base::motion::transition;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, App, AsyncWindowContext, Context, Div, Entity, ExternalPaths, Pixels, SharedString, StyleRefinement,
    Subscription, Task, WeakEntity, Window, div, px,
};
use hub_app::{
    Account, AskHub, DraggedFiles, InTab, Loaded, ModelPicker, Section, Thing, failure, go_to_and, keep_in, own_window,
    show as show_thing,
};
use hub_client::protocol::{
    Audience,
    ai::{
        AboutToWrite, AiEvent, AiUse, Begun, Computer, Content, Conversation, ConversationChange, ConversationKind,
        ConversationState, NewConversation, NewMessage, Notification, computer::RunningCommand,
    },
    plan::WorkPlan,
    projects::{Project, ProjectChange},
};
use hub_ui::{
    ActiveStyle, AfterClick, AssistantLight, Button, Icon, Kind, Notice, ToField, ToMessages, Tone, Toolbar, Turn,
    floats_below, list_room,
    motion::{MOVES, Moves as _, USUAL},
    on_page, page_bounds, page_width, screen, smooth as smooth_box, stays_above, tools_height, wide, with_list,
};
use hub_views::{
    conversation::{Doing, Talk, conversation_of},
    models::picker::{self, Own},
};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::{
    ASSISTANT, access,
    assistant::{Assistant, InView, Trouble},
    composer::{self, Composer, Said, WIDEST},
    details::Details,
    hands::{self, Where},
    helpers::{self, Helpers},
    jobs::{self, Jobs},
    list::{self, List},
    plan::PlanView,
    project::{self, Folder},
    setup::{self, Setup},
    start::GREETING,
    tasks::ShowChat,
    this_computer::Previews,
    timeline::Timeline,
    transcript::{Edits, NotSent, ShowsHelper, Transcript, message},
};

pub use panel::{AtField, PANEL, PANEL_RADIUS, at_field, panel, when_at_field};

/// What a chat needs before anything stands beside it.
pub(crate) const LEAST: f32 = 528.;
/// Whoever opens the window later than this begins something new. The chat is still in the list.
const REST: SignedDuration = SignedDuration::from_mins(60);
/// The same for the small window, where people mostly ask something new.
const REST_IN_PANEL: SignedDuration = SignedDuration::from_mins(10);

pub struct Page {
    pub(crate) place: Place,
    /// The tab with this page.
    tab: InTab,
    pub(crate) assistant: Entity<Assistant>,
    pub(crate) shown: Shown,
    /// Those that were opened since the window is there, so that going back to one is instant.
    known: HashMap<Uuid, Entity<Transcript>>,
    pub(crate) composer: Option<Entity<Composer>>,
    /// Whether people want to write here as soon as there is a field.
    writes: bool,
    /// What the field was told last.
    told: Option<composer::Now>,
    jobs: Option<Entity<Jobs>>,
    /// Open while the owner chooses the AI, or as long as there is none.
    setup: Option<Entity<Setup>>,
    model: Option<Entity<ModelPicker>>,
    pub(crate) helpers: Helpers,
    pub(crate) plan: PlanView,
    pub(crate) list: List,
    /// About the project whose page is open.
    pub(crate) details: Option<Entity<Details>>,
    /// The command in the background whose output is in view.
    pub(crate) watched: Option<SharedString>,
    /// The pages that the AI makes on this computer.
    #[cfg_attr(target_family = "wasm", expect(dead_code, reason = "there are none in a browser"))]
    pub(crate) previews: Previews,
    /// Something did not work, in words for the person.
    trouble: Option<SharedString>,
    editing: Option<Editing>,
    /// The last message that was written again, for as long as nobody knows whether the hub has it.
    edited: Option<Editing>,
    /// What did not get to the hub, until the field has it.
    not_sent: Option<Vec<Content>>,
    /// The same as `shown`, for the assistant.
    in_view: Rc<Cell<InView>>,
    /// Another chat stands where this one was, and it may come back.
    is_hidden: bool,
    /// What somebody left here, while the chats are still on their way.
    left: Option<Left>,
    /// How many letters are in the field, for the icon of the assistant.
    pub(crate) written: usize,
    /// That icon goes from the greeting to the end of the chat with the first words.
    pub(crate) light: AssistantLight,
    subscriptions: Vec<Subscription>,
}

/// A message of the chat that is open, which somebody writes again.
struct Editing {
    entry: Uuid,
    /// How many things the assistant changed since then that can be undone.
    changes: usize,
    undo: bool,
    /// What it says so far, until the field has it.
    fills: Option<Vec<Content>>,
}

/// Where a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The window of the assistant, with the list.
    Window,
    /// Only this chat, in a window of its own.
    Alone(Uuid),
    /// Only this chat, beside something else that has its name above it.
    Beside(Uuid),
    /// In a small window, with nothing else around it.
    Panel,
}

impl Place {
    /// The chat that is all there is of it.
    fn only(self) -> Option<Uuid> {
        match self {
            Self::Alone(chat) | Self::Beside(chat) => Some(chat),
            Self::Window | Self::Panel => None,
        }
    }
}

pub(crate) enum Shown {
    /// Something new, in this project if there is one. Nothing was said yet.
    Start(Option<Uuid>),
    Chat(Open),
    Tasks,
    /// Everything that the assistant does right now.
    InProgress,
    /// Another section that is a part of this one, with its page.
    Part(&'static Section, AnyView),
}

/// What stands over the field.
#[derive(Clone, PartialEq)]
enum Top {
    Greeting,
    Project(Uuid),
    Chat(Entity<Timeline>),
}

pub(crate) struct Open {
    transcript: Entity<Transcript>,
    timeline: Entity<Timeline>,
    notes: Vec<Notification>,
    pub shows: Shows,
    /// What the assistant does in it, for its icon.
    doing: (Doing, usize),
    /// How high it is. The small window is as high as that.
    height: Option<Pixels>,
}

/// What there is to see of a chat around it.
///
/// With every word of an answer the chat is something else, and gpui draws whatever has read it again. So the page never
/// reads the chat while it is drawn. It goes by this, which only changes now and then, and next to an answer that grows
/// it stands still.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Shows {
    pub id: Option<Uuid>,
    title: Option<SharedString>,
    project: Option<Uuid>,
    computer: Option<Computer>,
    also_on: Vec<Computer>,
    /// For what it counts when somebody chooses another model above it.
    model: Model,
    pub is_working: bool,
    /// It waits for an answer from the person.
    pub asks: bool,
    pub in_background: Vec<Arc<RunningCommand>>,
    /// The steps of what it does now.
    pub plan: Option<Arc<WorkPlan>>,
}

/// The place of its model, what the assistant does there, and what the chat has of its own.
#[derive(Clone, PartialEq)]
struct Model(picker::Place, AiUse, Own);

impl Default for Model {
    /// Something new is answered with what the person has chosen for all of them.
    fn default() -> Self {
        Self::new(AiUse::Assistant)
    }
}

impl Model {
    fn new(work: AiUse) -> Self {
        Self(picker::Place::Mine(work), work, Own::default())
    }

    fn of(chat: &Conversation) -> Self {
        let own = Own { model: chat.model.clone(), effort: chat.effort };
        let place = match chat.kind {
            ConversationKind::Task => chat.task.map(picker::Place::Task),
            // It has the one of the chat that it works for.
            ConversationKind::Helper => Some(picker::Place::Conversation(chat.id)),
            _ => (own != Own::default()).then_some(picker::Place::Conversation(chat.id)),
        };
        Self(place.unwrap_or(picker::Place::Mine(chat.work())), chat.work(), own)
    }
}

impl Shows {
    fn of(chat: &Transcript) -> Self {
        let conversation = chat.conversation();
        Self {
            id: chat.id,
            title: conversation.map(|it| it.title.trim()).filter(|title| !title.is_empty()).map(SharedString::new),
            project: conversation.and_then(|it| it.project),
            computer: conversation.and_then(|it| it.computer.clone()),
            also_on: conversation.map(|it| it.also_on.clone()).unwrap_or_default(),
            model: conversation.map(Model::of).unwrap_or_default(),
            is_working: chat.is_working(),
            asks: chat.question().is_some(),
            in_background: chat.talk().ready().map(Talk::in_background).unwrap_or_default(),
            plan: chat.talk().ready().and_then(Talk::plan).cloned(),
        }
    }
}

/// Where what somebody has begun to write in a chat waits for them.
fn place_of_chat(id: Uuid) -> SharedString {
    format!("assistant-chat-{id}").into()
}

/// Shows a chat, in its own window if it has one, and otherwise in that of the assistant.
pub fn show(id: Uuid, cx: &mut App) {
    if own_window(&window_of(id), cx).is_some() {
        return show_thing(thing_of(id, "".into()), cx);
    }
    in_the_window(move |page, _, cx| page.show(id, cx), cx);
}

/// Begins something new in the window of the assistant, in this project if there is one.
pub fn begin(project: Option<Uuid>, cx: &mut App) {
    in_the_window(move |page, _, cx| page.start(project, cx), cx);
}

pub(crate) fn in_the_window(does: impl FnOnce(&mut Page, &mut Window, &mut Context<Page>) + 'static, cx: &mut App) {
    let then = move |window: &mut Window, cx: &mut App| {
        Page::of(window, cx).update(cx, |page, cx| {
            does(page, window, cx);
            page.write(window, cx);
        });
    };
    go_to_and(ASSISTANT.id, then, cx);
}

impl Page {
    /// The one in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| Self::new(Place::Window, window, cx))
    }

    pub(crate) fn new(place: Place, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let assistant = Assistant::listening(cx);
        let tab = InTab::here(window, cx);
        let in_view = assistant.update(cx, |assistant, _| assistant.add_page(tab));
        let mut this = Self {
            place,
            tab,
            shown: Shown::Start(None),
            known: HashMap::new(),
            composer: None,
            // Beside another chat, people may be writing in that one.
            writes: !matches!(place, Place::Beside(_)),
            told: None,
            jobs: None,
            setup: None,
            model: None,
            helpers: Helpers::default(),
            plan: PlanView::default(),
            list: List::new(cx),
            details: None,
            watched: None,
            previews: Previews::default(),
            trouble: None,
            editing: None,
            edited: None,
            not_sent: None,
            in_view,
            is_hidden: false,
            left: None,
            written: 0,
            light: AssistantLight::new(cx),
            subscriptions: vec![
                cx.subscribe(&assistant, |this, _, event: &AiEvent, cx| this.apply(event.clone(), cx)),
                cx.subscribe(&assistant, |this, _, Trouble(words), cx| {
                    this.trouble = Some(words.clone());
                    cx.notify();
                }),
                cx.observe(&assistant, |this, _, cx| this.hear(cx)),
                cx.observe_self(|this, _| this.write_down()),
            ],
            assistant,
        };
        if !matches!(place, Place::Beside(_)) {
            this.follow_the_ai(cx);
        }
        if let Some(only) = place.only() {
            this.show(only, cx);
        }
        cx.observe_in(&cx.entity(), window, |this, _, window, cx| this.tell(window, cx)).detach();
        this
    }

    /// Tells the window what is in view, for its title and to come back to it.
    fn tell(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.left.is_some() {
            return;
        }
        match self.place {
            Place::Panel => return self.remember_last(cx),
            // The window is about what stands around it.
            Place::Beside(_) => return,
            Place::Window | Place::Alone(_) => {}
        }
        let assistant = self.assistant.read(cx);
        let (key, title) = match (self.place, &self.shown) {
            (Place::Alone(only), _) => (window_of(only), assistant.title_of(only)),
            (_, Shown::Chat(_)) => {
                // It has no name of its own before the hub has made it.
                let Some(id) = self.open_id() else { return };
                (Left::Chat(id).key(), assistant.title_of(id))
            }
            (_, Shown::Start(Some(project))) => {
                (Left::Project(*project).key(), assistant.project(*project).map(|project| project.name.clone().into()))
            }
            (_, Shown::Start(None)) => (ASSISTANT.id.into(), None),
            (_, Shown::Tasks) => (ASSISTANT.id.into(), Some(jobs::NAME.into())),
            (_, Shown::InProgress) => (ASSISTANT.id.into(), Some(helpers::EVERYTHING.into())),
            (_, Shown::Part(section, _)) => (ASSISTANT.id.into(), Some(section.name.into())),
        };
        self.tab.shows(key, title.unwrap_or(ASSISTANT.name.into()), ASSISTANT.icon, window, cx);
    }

    /// Shows what somebody left here. A chat goes on for a while, and later there is room for a new one.
    pub fn come_back_to(&mut self, left: Left, cx: &mut Context<Self>) {
        self.left = Some(left);
        self.come_back(cx);
    }

    fn come_back(&mut self, cx: &mut Context<Self>) {
        if !self.assistant.read(cx).is_loaded() {
            return;
        }
        // Whoever has begun something else by now stays with that.
        let Some(left) = self.left.take().filter(|_| matches!(self.shown, Shown::Start(None))) else { return };
        match left {
            Left::Chat(id) if self.goes_on(id, cx) => self.show(id, cx),
            Left::Project(id) if self.assistant.read(cx).project(id).is_some() => self.start(Some(id), cx),
            _ => {}
        }
    }

    /// Whether somebody who comes back wants to go on with this chat, and not begin a new one.
    fn goes_on(&self, id: Uuid, cx: &App) -> bool {
        let rest = if self.place == Place::Panel { REST_IN_PANEL } else { REST };
        let is_fresh = |at: Timestamp| at > Timestamp::now() - rest;
        let chat = self.assistant.read(cx).conversation(id);
        chat.is_some_and(|chat| chat.state != ConversationState::Idle || is_fresh(chat.updated_at))
    }

    // What is in view

    pub(crate) fn open(&self) -> Option<&Entity<Transcript>> {
        match &self.shown {
            Shown::Chat(open) => Some(&open.transcript),
            _ => None,
        }
    }

    /// What there is to see of the open chat around it.
    pub(crate) fn shows(&self) -> Option<&Shows> {
        match &self.shown {
            Shown::Chat(open) => Some(&open.shows),
            _ => None,
        }
    }

    pub(crate) fn open_id(&self) -> Option<Uuid> {
        self.shows()?.id
    }

    pub(crate) fn in_view(&self) -> InView {
        self.in_view.get()
    }

    /// Writes down what is in view, so that nobody is told about what they are looking at.
    fn write_down(&self) {
        self.in_view.set(match &self.shown {
            _ if self.is_hidden => InView::Nothing,
            Shown::Start(None) => InView::News,
            Shown::Chat(open) => open.shows.id.map_or(InView::Nothing, InView::Chat),
            _ => InView::Nothing,
        });
    }

    /// The project that what is in view belongs to.
    pub(crate) fn project(&self, cx: &App) -> Option<Project> {
        let id = match &self.shown {
            Shown::Start(project) => *project,
            Shown::Chat(open) => open.shows.project,
            Shown::Tasks | Shown::InProgress | Shown::Part(..) => None,
        }?;
        self.assistant.read(cx).project(id).cloned()
    }

    /// Where the AI works in the open chat, or in one that begins here.
    pub(crate) fn computer(&self, cx: &App) -> Option<Computer> {
        match &self.shown {
            Shown::Chat(open) => open.shows.computer.clone(),
            _ => self.project(cx)?.computer,
        }
    }

    /// The other computers that it uses there.
    pub(crate) fn also_on(&self, cx: &App) -> Vec<Computer> {
        match &self.shown {
            Shown::Chat(open) => open.shows.also_on.clone(),
            _ => self.project(cx).map(|project| project.also_on).unwrap_or_default(),
        }
    }

    pub(crate) fn set_hidden(&mut self, is_hidden: bool, cx: &mut Context<Self>) {
        if self.is_hidden != is_hidden {
            self.is_hidden = is_hidden;
            cx.notify();
        }
    }

    /// The chat that this one helps. Beside that is where people see it.
    fn helped_by(&self, id: Uuid, cx: &App) -> Option<Uuid> {
        let assistant = self.assistant.read(cx);
        let helper = assistant.conversation(id).filter(|one| one.kind == ConversationKind::Helper)?;
        helper.parent.filter(|chat| self.place == Place::Window && assistant.conversation(*chat).is_some())
    }

    pub fn show(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(chat) = self.helped_by(id, cx) {
            self.show(chat, cx);
            return self.show_helpers(Some((id, None)), cx);
        }
        let assistant = self.assistant.read(cx);
        let project = assistant.conversation(id).and_then(|chat| chat.project);
        if let Some(project) = project.filter(|_| self.open_id() != Some(id)) {
            self.list.unfolded.insert(project);
        }
        self.assistant.update(cx, |assistant, cx| assistant.was_seen(id, cx));
        let transcript = self.transcript(id, cx);
        if self.open() != Some(&transcript) {
            self.turn_to(transcript, cx);
        }
        cx.notify();
    }

    fn turn_to(&mut self, transcript: Entity<Transcript>, cx: &mut Context<Self>) {
        let notes = self.notes_of(transcript.read(cx).id, cx);
        // The small window has the icon of the assistant in its field.
        let light = (self.place != Place::Panel).then(|| self.light.clone());
        let timeline = cx.new(|cx| Timeline::of(transcript.clone(), notes.clone(), light, cx));
        if self.place == Place::Panel {
            cx.observe(&timeline, Self::follow_height).detach();
        }
        let chat = transcript.read(cx);
        let (shows, doing, height) = (Shows::of(chat), chat.doing(), timeline.read(cx).height());
        self.shown = Shown::Chat(Open { transcript, timeline, notes, shows, doing, height });
        self.watched = None;
        self.trouble = None;
        self.editing = None;
    }

    /// Makes room for something new.
    pub fn start(&mut self, project: Option<Uuid>, cx: &mut Context<Self>) {
        self.shown = Shown::Start(project);
        self.watched = None;
        self.trouble = None;
        self.editing = None;
        self.list.unfolded.extend(project);
        cx.notify();
    }

    /// Shows a chat at the place that was found in it.
    pub(crate) fn show_place(&mut self, id: Uuid, entry: Uuid, cx: &mut Context<Self>) {
        if let Some(chat) = self.helped_by(id, cx) {
            self.show(chat, cx);
            return self.show_helpers(Some((id, Some(entry))), cx);
        }
        self.show(id, cx);
        if let Some(open) = self.open().cloned() {
            open.update(cx, |open, cx| open.reveal(entry, cx));
        }
    }

    pub(crate) fn show_task(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.show_tasks(cx);
        self.jobs(cx).update(cx, |jobs, cx| jobs.show(id, cx));
    }

    pub(crate) fn show_tasks(&mut self, cx: &mut Context<Self>) {
        self.jobs(cx).update(cx, |jobs, cx| jobs.come_back(cx));
        self.shown = Shown::Tasks;
        cx.notify();
    }

    pub(crate) fn show_in_progress(&mut self, cx: &mut Context<Self>) {
        self.shown = Shown::InProgress;
        cx.notify();
    }

    /// Shows the page of a section that is within this one.
    pub(crate) fn show_part(&mut self, section: &'static Section, page: AnyView, cx: &mut Context<Self>) {
        self.shown = Shown::Part(section, page);
        cx.notify();
    }

    pub(crate) fn jobs(&mut self, cx: &mut Context<Self>) -> Entity<Jobs> {
        if let Some(jobs) = &self.jobs {
            return jobs.clone();
        }
        let jobs = cx.new(Jobs::new);
        self.subscriptions.push(cx.subscribe(&jobs, |this, _, ShowChat(chat), cx| this.show(*chat, cx)));
        self.subscriptions.push(cx.observe(&jobs, |_, _, cx| cx.notify()));
        self.jobs = Some(jobs.clone());
        jobs
    }

    pub fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.composer {
            Some(composer) => composer.update(cx, |composer, cx| composer.focus(window, cx)),
            None => self.writes = true,
        }
        cx.notify();
    }

    // What the hub says

    fn transcript(&mut self, id: Uuid, cx: &mut Context<Self>) -> Entity<Transcript> {
        if let Some(known) = self.known.get(&id) {
            return known.clone();
        }
        let transcript = cx.new(|cx| Transcript::open(id, cx));
        self.known.insert(id, transcript.clone());
        self.watch(&transcript, cx);
        transcript
    }

    fn watch(&mut self, transcript: &Entity<Transcript>, cx: &mut Context<Self>) {
        self.subscriptions.push(cx.observe(transcript, Self::follow));
        self.subscriptions.push(cx.subscribe(transcript, |this, transcript, edits: &Edits, cx| {
            if this.open() == Some(&transcript) {
                this.edit(edits, cx);
            }
        }));
        self.subscriptions.push(cx.subscribe(transcript, |this, transcript, not_sent: &NotSent, cx| {
            this.get_back(&transcript, not_sent, cx);
        }));
        self.subscriptions.push(cx.subscribe(transcript, |this, transcript, ShowsHelper(id), cx| {
            if this.open() != Some(&transcript) {
                return;
            }
            match this.place {
                Place::Window | Place::Alone(_) => this.show_helpers(Some((*id, None)), cx),
                Place::Panel | Place::Beside(_) => {
                    let id = *id;
                    cx.defer(move |cx| show(id, cx));
                }
            }
        }));
    }

    /// The chat is something else now, mostly by a word.
    fn follow(&mut self, transcript: Entity<Transcript>, cx: &mut Context<Self>) {
        let Shown::Chat(open) = &mut self.shown else { return };
        if open.transcript != transcript {
            return;
        }
        let chat = transcript.read(cx);
        let shows = Shows::of(chat);
        open.doing = chat.doing();
        if open.shows != shows {
            open.shows = shows;
            cx.notify();
        }
        if self.place == Place::Panel
            && let Some(composer) = &self.composer
        {
            let doing = open.doing;
            composer.update(cx, |composer, cx| composer.show_icon(doing, cx));
        }
    }

    /// The small window is as high as what is in the chat.
    fn follow_height(&mut self, timeline: Entity<Timeline>, cx: &mut Context<Self>) {
        let Shown::Chat(open) = &mut self.shown else { return };
        let height = timeline.read(cx).height();
        if open.timeline == timeline && open.height != height {
            open.height = height;
            cx.notify();
        }
    }

    /// What the AI told somebody about a conversation by itself.
    fn notes_of(&self, id: Option<Uuid>, cx: &App) -> Vec<Notification> {
        let news = self.assistant.read(cx).news.iter();
        news.filter(|news| !news.repeats && id.is_some() && news.conversation == id).cloned().collect()
    }

    /// The assistant knows something new.
    fn hear(&mut self, cx: &mut Context<Self>) {
        self.come_back(cx);
        let notes = self.notes_of(self.open_id(), cx);
        if let Shown::Chat(open) = &mut self.shown
            && open.notes != notes
        {
            open.notes.clone_from(&notes);
            open.timeline.update(cx, |timeline, cx| timeline.set_notes(notes, cx));
        }
        // It may have been deleted while this app did not hear of it.
        let assistant = self.assistant.read(cx);
        let is_gone = match &self.shown {
            _ if !assistant.is_loaded() || self.place.only().is_some() => false,
            Shown::Start(Some(project)) => assistant.project(*project).is_none(),
            Shown::Chat(_) => self.open_id().is_some_and(|id| assistant.conversation(id).is_none()),
            _ => false,
        };
        if is_gone {
            self.shown = Shown::Start(None);
        }
        cx.notify();
    }

    fn apply(&mut self, event: AiEvent, cx: &mut Context<Self>) {
        match &event {
            AiEvent::Reload => {
                for transcript in self.known.values() {
                    transcript.update(cx, Transcript::load);
                }
            }
            AiEvent::ConversationDeleted { conversation } => {
                if self.open_id() == Some(*conversation) && self.place.only().is_none() {
                    let project = self.project(cx).map(|project| project.id);
                    self.shown = Shown::Start(project);
                }
                self.known.remove(conversation);
                cx.notify();
            }
            event => {
                if let Some(transcript) = conversation_of(event).and_then(|id| self.known.get(&id)) {
                    transcript.update(cx, |transcript, cx| transcript.apply(event.clone(), cx));
                }
            }
        }
    }

    // What people say

    pub(crate) fn say(&mut self, content: Vec<Content>, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        let Some(open) = self.open().cloned() else {
            return self.begin(message(content), window, cx);
        };
        if let Some(editing) = self.editing.take() {
            open.update(cx, |open, cx| open.replace(editing.entry, content, editing.undo, cx));
            self.edited = Some(editing);
            return cx.notify();
        }
        open.update(cx, |open, cx| match (open.question(), &content[..]) {
            // An answer has no room for files. With one, it is a message, which the assistant reads as well.
            (Some(call), [Content::Text { text }]) => open.answer_in_words(call, text.clone(), cx),
            _ => open.send(content, cx),
        });
        cx.notify();
    }

    /// What somebody wrote in a chat did not get to the hub, so it is in the field again.
    fn get_back(&mut self, chat: &Entity<Transcript>, NotSent { content, replaces }: &NotSent, cx: &mut Context<Self>) {
        let edited = self.edited.take_if(|edited| Some(edited.entry) == *replaces);
        if self.open() == Some(chat) && self.editing.is_none() {
            match edited {
                Some(edited) => self.editing = Some(Editing { fills: Some(content.clone()), ..edited }),
                None => self.not_sent.get_or_insert_default().extend(content.iter().cloned()),
            }
            return cx.notify();
        }
        // They look at something else by now, and find it when they are back.
        if let (Some(id), Some(composer)) = (chat.read(cx).id, &self.composer) {
            composer.update(cx, |composer, cx| composer.give_back_at(&place_of_chat(id), content.clone(), cx));
        }
    }

    /// Puts an earlier message into the field, to write it again.
    fn edit(&mut self, Edits { entry, said }: &Edits, cx: &mut Context<Self>) {
        let Some(open) = self.open() else { return };
        let (entry, since) = (*entry, open.read(cx).since(*entry));
        self.editing = Some(Editing { entry, changes: since.files, undo: true, fills: Some(said.content()) });
        cx.notify();
        if since.deeds.is_empty() {
            return;
        }
        let session = Account::session(cx);
        cx.ask(async move { session.changes_among(&since.deeds).await }, move |this, answer, cx| {
            let Some(editing) = this.editing.as_mut().filter(|editing| editing.entry == entry) else { return };
            let changes = answer.unwrap_or_default();
            let there = changes.iter().filter(|change| change.can_undo && change.undone.is_none());
            editing.changes += there.map(|change| change.things.len() + change.more).sum::<usize>();
            cx.notify();
        })
        .detach();
    }

    /// The message stays as it is, and what was half written before is in the field again.
    fn leave_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_none() {
            return;
        }
        if let Some(composer) = &self.composer {
            composer.update(cx, |composer, cx| composer.clear(window, cx));
        }
        self.editing = None;
        cx.notify();
    }

    /// Says these words in a chat of their own, from somewhere else in the app.
    pub fn ask(&mut self, words: String, pressed: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.start(None, cx);
        self.begin(NewMessage { pressed, ..message(vec![Content::Text { text: words }]) }, window, cx);
    }

    /// Begins a chat with files of this computer, which wait for a question about them.
    pub fn ask_about(&mut self, files: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        self.start(None, cx);
        self.composer(window, cx).update(cx, |composer, cx| composer.drop_in(files, window, cx));
    }

    /// Begins a chat with words that the person goes on with before anything is said.
    pub fn write_about(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.start(None, cx);
        self.composer(window, cx).update(cx, |composer, cx| composer.begin_with(words, window, cx));
    }

    /// The first words of a chat, in the project whose page is open if there is one.
    fn begin(&mut self, words: NewMessage, window: &mut Window, cx: &mut Context<Self>) {
        let project = match self.shown {
            Shown::Start(project) => project,
            _ => None,
        };
        let about = project.and_then(|id| self.assistant.read(cx).project(id).cloned());
        let begun = cx.new(|cx| Transcript::begin(&words.content, about.as_ref(), cx));
        self.watch(&begun, cx);
        self.turn_to(begun.clone(), cx);
        cx.notify();
        let ai = Account::session(cx).ai();
        let content = words.content.clone();
        let new = NewConversation { project, ..Default::default() };
        cx.ask_in(window, async move { ai.begin(new, words).await }, move |this, answer, window, cx| match answer {
            Ok(new) => this.began(&begun, new, cx),
            Err(error) => {
                let words = failure(&error, cx);
                if this.open() == Some(&begun) {
                    this.shown = Shown::Start(project);
                    this.trouble = Some(words);
                    // The field is still that of the chat, and gets the words with the next picture.
                    let place = this.writing_place();
                    if let Some(composer) = &this.composer {
                        composer.update(cx, |composer, cx| {
                            composer.stand_at(place, window, cx);
                            composer.give_back(content, window, cx);
                        });
                    }
                }
                cx.notify();
            }
        })
        .detach();
    }

    fn began(&mut self, begun: &Entity<Transcript>, new: Begun, cx: &mut Context<Self>) {
        let id = new.conversation.id;
        let conversation = new.conversation.clone();
        begun.update(cx, |begun, cx| begun.began(new, cx));
        self.follow(begun.clone(), cx);
        self.write_down();
        self.assistant.update(cx, |assistant, cx| assistant.put(conversation, cx));
        // Whoever was quick has opened it from the list already.
        let is_open_twice = self.open_id() == Some(id) && self.open() != Some(begun);
        self.known.insert(id, begun.clone());
        if is_open_twice {
            self.turn_to(begun.clone(), cx);
        }
        self.hear(cx);
    }

    /// Lets the AI work in a folder. That is what a project can have, so a chat without one gets one.
    pub(crate) fn work_in(&mut self, at: Where, window: &mut Window, cx: &mut Context<Self>) {
        let (chat, project) = (self.open_id(), self.project(cx));
        match at {
            Where::Other => hands::show_computers(cx),
            Where::Existing(computer) => {
                let chosen = hands::pick_folder(computer, window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    let Some(folder) = chosen.await else { return };
                    let at = Where::Folder(computer, folder);
                    let _ = this.update_in(cx, |this, window, cx| this.work_in(at, window, cx));
                })
                .detach();
            }
            Where::New(computer) => match project {
                Some(project) => {
                    let made = hands::new_folder(computer, &project.name, cx);
                    self.set_folder(project.id, made, cx);
                }
                None => {
                    let name = chat.and_then(|chat| self.assistant.read(cx).title_of(chat)).unwrap_or_default();
                    self.ask_new_project(name, Folder::New(computer), chat, window, cx);
                }
            },
            Where::Folder(computer, folder) => match project {
                Some(project) => {
                    let chosen = hands::choose(computer, folder, cx);
                    self.set_folder(project.id, chosen, cx);
                }
                None => self.enter(computer, folder, chat, window, cx),
            },
        }
    }

    /// Opens the project of a folder, and makes one if there is none. A chat goes along.
    pub(crate) fn enter(
        &mut self,
        computer: Uuid,
        folder: String,
        chat: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = hands::choose(computer, folder, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(computer) = Self::or_say(&this, chosen.await, cx) else { return };
            let _ = this.update_in(cx, |this, window, cx| this.enter_chosen(computer, chat, window, cx));
        })
        .detach();
    }

    fn enter_chosen(&mut self, computer: Computer, chat: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let is_it = |project: &&Project| project.computer.as_ref().is_some_and(|other| other.is_same_place(&computer));
        let known = self.assistant.read(cx).projects().find(is_it).map(|project| project.id);
        if let Some(project) = known {
            return self.go_on_in(project, chat, window, cx);
        }
        let new = project::of_folder(computer);
        let made = self.assistant.update(cx, |assistant, cx| assistant.make_project(new, cx));
        cx.spawn_in(window, async move |this, cx| {
            if let Some(project) = made.await {
                let _ = this.update_in(cx, |this, window, cx| this.go_on_in(project.id, chat, window, cx));
            }
        })
        .detach();
    }

    /// What a computer answered, or nothing after saying what went wrong.
    fn or_say<T>(this: &WeakEntity<Self>, answer: hands::Told<T>, cx: &mut AsyncWindowContext) -> Option<T> {
        let say = |why| this.update(cx, |this, cx| this.assistant.update(cx, |assistant, cx| assistant.fails(why, cx)));
        answer.map_err(say).ok()
    }

    /// Shows a project that somebody has just made or opened, with the chat that they made it for.
    pub(crate) fn go_on_in(&mut self, project: Uuid, chat: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = chat {
            self.move_chat(chat, Some(project), cx);
        }
        match chat {
            Some(chat) => self.show(chat, cx),
            None => self.start(Some(project), cx),
        }
        self.write(window, cx);
    }

    /// Lets a project use a folder as soon as its computer has it ready.
    fn set_folder(&self, project: Uuid, ready: Task<hands::Told<Computer>>, cx: &mut Context<Self>) {
        let assistant = self.assistant.clone();
        cx.spawn(async move |_, cx| {
            let ready = ready.await;
            assistant.update(cx, |assistant, cx| match ready {
                Ok(computer) => {
                    let change = ProjectChange { computer: Some(computer), ..Default::default() };
                    assistant.change_project(project, change, cx);
                }
                Err(why) => assistant.fails(why, cx),
            });
        })
        .detach();
    }

    /// Changes the place where the AI works on one computer, as soon as that computer has it ready. It is one of the
    /// project, or else of the chat itself. Without a folder it isn't used any more.
    fn set_place(&self, ready: Task<hands::Told<Computer>>, cx: &mut Context<Self>) {
        let project = self.project(cx).filter(|project| project.computer.is_some());
        let (chat, main) = (self.open_id(), project.as_ref().map_or(self.computer(cx), |it| it.computer.clone()));
        let assistant = self.assistant.clone();
        cx.spawn(async move |_, cx| {
            let ready = ready.await;
            assistant.update(cx, |assistant, cx| {
                let place = match ready {
                    Ok(place) => place,
                    Err(why) => return assistant.fails(why, cx),
                };
                let is_main = main.is_none_or(|main| main.device_id == place.device_id);
                let (computer, also_on) = if is_main { (Some(place), None) } else { (None, Some(place)) };
                if let Some(project) = project {
                    assistant.change_project(project.id, ProjectChange { computer, also_on, ..Default::default() }, cx);
                } else if let Some(chat) = chat {
                    assistant.change(chat, ConversationChange { computer, also_on, ..Default::default() }, cx);
                }
            });
        })
        .detach();
    }

    /// Lets the AI use a folder on another computer as well.
    pub(crate) fn also_work_in(&mut self, place: Where, window: &mut Window, cx: &mut Context<Self>) {
        match place {
            Where::Other => hands::show_computers(cx),
            Where::Folder(computer, folder) => {
                let chosen = hands::choose(computer, folder, cx);
                self.set_place(chosen, cx);
            }
            Where::New(computer) => {
                let project = self.project(cx).map(|project| project.name);
                let name = project.or(self.shows().and_then(|chat| chat.title.as_ref().map(ToString::to_string)));
                let made = hands::new_folder(computer, &name.unwrap_or_else(|| "New chat".into()), cx);
                self.set_place(made, cx);
            }
            Where::Existing(computer) => {
                let chosen = hands::pick_folder(computer, window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    let Some(folder) = chosen.await else { return };
                    let at = Where::Folder(computer, folder);
                    let _ = this.update_in(cx, |this, window, cx| this.also_work_in(at, window, cx));
                })
                .detach();
            }
        }
    }

    // Drawing

    /// Where what somebody writes here belongs.
    fn writing_place(&self) -> composer::Place {
        if let Some(editing) = &self.editing {
            return composer::Place { is: None, name: format!("assistant-message-{}", editing.entry).into() };
        }
        let name = match &self.shown {
            Shown::Chat(open) => match open.shows.id {
                Some(id) => place_of_chat(id),
                None => "assistant-first-words".into(),
            },
            Shown::Start(Some(project)) => format!("assistant-project-{project}").into(),
            _ => "assistant".into(),
        };
        composer::Place { is: self.open().map(Entity::entity_id), name }
    }

    fn composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Composer> {
        let now = self.for_composer(cx);
        let (composer, is_told) = match &self.composer {
            Some(composer) => (composer.clone(), self.told.as_ref() == Some(&now)),
            None => {
                let lines = if self.place == Place::Panel { 5 } else { 10 };
                let composer = cx.new(|cx| Composer::new(now.clone(), lines, window, cx));
                self.subscriptions.push(cx.subscribe_in(&composer, window, |this, _, said, window, cx| match said {
                    Said::Send(content) => this.say(content.clone(), window, cx),
                    Said::WorkIn(place) => this.work_in(place.clone(), window, cx),
                    Said::AlsoWorkIn(place) => this.also_work_in(place.clone(), window, cx),
                    Said::Leave(computer) => {
                        let none = Computer { folder: String::new(), ..computer.clone() };
                        this.set_place(Task::ready(Ok(none)), cx);
                    }
                    Said::Freely(computer, freedom) => {
                        let set = hands::set_freedom(computer, *freedom, cx);
                        this.set_place(set, cx);
                    }
                    Said::LeaveMessage => this.leave_message(window, cx),
                    Said::UndoSince(undo) => {
                        if let Some(editing) = &mut this.editing {
                            editing.undo = *undo;
                            cx.notify();
                        }
                    }
                    Said::Stop => {
                        if let Some(open) = this.open().cloned() {
                            open.update(cx, Transcript::stop);
                        }
                    }
                }));
                self.subscriptions.push(cx.observe(&composer, Self::listen_to));
                self.composer = Some(composer.clone());
                if std::mem::take(&mut self.writes) {
                    composer.update(cx, |composer, cx| composer.focus(window, cx));
                }
                (composer, false)
            }
        };
        // Whoever changes something while it is drawn has read it too, and would be drawn again with every letter there.
        if !is_told {
            let doing = (self.place == Place::Panel).then(|| self.doing());
            composer.update(cx, |composer, cx| {
                composer.set(now.clone(), window, cx);
                if let Some(doing) = doing {
                    composer.show_icon(doing, cx);
                }
            });
            self.told = Some(now);
        }
        if let Some(content) = self.editing.as_mut().and_then(|editing| editing.fills.take()) {
            composer.update(cx, |composer, cx| {
                composer.clear(window, cx);
                composer.give_back(content, window, cx);
                composer.focus(window, cx);
            });
        }
        if let Some(content) = self.not_sent.take() {
            composer.update(cx, |composer, cx| composer.give_back(content, window, cx));
        }
        composer
    }

    fn for_composer(&self, cx: &App) -> composer::Now {
        let project = self.project(cx);
        let is_start = matches!(self.shown, Shown::Start(_));
        let invites = match (&self.shown, &project) {
            (Shown::Start(_), Some(project)) if project.computer.is_some() => "Describe what you want to make".into(),
            (Shown::Start(_), Some(project)) => format!("New chat in {}", project.name).into(),
            (Shown::Chat(_), _) => "Write a message".into(),
            _ => "Ask anything".into(),
        };
        let of_helper = |id: Uuid| {
            let chat = self.assistant.read(cx).conversation(id)?;
            (chat.kind == ConversationKind::Helper).then(|| chat.title.clone().into())
        };
        let has_nothing_else = is_start && self.assistant.read(cx).lists().waiting().next().is_none();
        composer::Now {
            place: self.writing_place(),
            computer: self.computer(cx),
            also_on: self.also_on(cx),
            is_working: self.shows().is_some_and(|chat| chat.is_working),
            is_answering: self.shows().is_some_and(|chat| chat.asks),
            invites,
            helper: self.open_id().and_then(of_helper),
            is_bare: self.place == Place::Panel && has_nothing_else,
            editing: self
                .editing
                .as_ref()
                .map(|editing| composer::Editing { changes: editing.changes, undo: editing.undo }),
        }
    }

    /// What the assistant does in the chat that is open, for its icon.
    pub(crate) fn doing(&self) -> (Doing, usize) {
        match &self.shown {
            Shown::Chat(open) => open.doing,
            _ => Default::default(),
        }
    }

    /// The assistant listens to what somebody writes, so its icon hears every letter.
    fn listen_to(&mut self, composer: Entity<Composer>, cx: &mut Context<Self>) {
        let written = composer.read(cx).written(cx);
        if let Shown::Chat(open) = &self.shown {
            open.timeline.update(cx, |timeline, cx| timeline.hear(written, cx));
        }
        if self.written != written {
            if self.written == 0 {
                self.get_ready(cx);
            }
            self.written = written;
            // The icon that hears it stands over the field then.
            if matches!(self.shown, Shown::Start(_)) {
                cx.notify();
            }
        }
    }

    /// Nobody notices if this fails, because the answer only begins a little later then.
    fn get_ready(&self, cx: &mut Context<Self>) {
        let about = match &self.shown {
            Shown::Chat(open) if open.shows.id.is_some() => AboutToWrite { conversation: open.shows.id, project: None },
            Shown::Start(project) => AboutToWrite { conversation: None, project: *project },
            _ => return,
        };
        let ai = Account::session(cx).ai();
        cx.ask(async move { ai.get_ready(about).await }, |_, _, _| {}).detach();
    }

    fn set_up(&mut self, cx: &mut Context<Self>) {
        let setup = cx.new(|cx| Setup::new(setup::Place::Welcome, cx));
        cx.subscribe(&setup, |this, _, _, cx| {
            this.setup = None;
            this.assistant.update(cx, |assistant, cx| assistant.load(cx));
            cx.notify();
        })
        .detach();
        self.setup = Some(setup);
        cx.notify();
    }

    /// How wide this is, without the list.
    pub(crate) fn room(&self, window: &Window, cx: &App) -> Pixels {
        let list = match self.place {
            Place::Window => list_room(list::NAME, list::WIDTH, window, cx),
            _ => 0.,
        };
        page_width(window, cx) - px(list)
    }

    /// Which model answers in the chat that is in view, or in a new one.
    fn model(&mut self, is_small: bool, cx: &mut Context<Self>) -> Entity<ModelPicker> {
        let works_in = self.computer(cx).is_some_and(|computer| !computer.is_own);
        let Model(place, work, own) = match self.shows() {
            Some(chat) if chat.id.is_some() => chat.model.clone(),
            _ if works_in => Model::new(AiUse::Coding),
            _ => Model::default(),
        };
        let is_panel = self.place == Place::Panel;
        let make = |cx: &mut Context<ModelPicker>| match ModelPicker::new(place, cx) {
            picker if is_panel => picker.alone(),
            picker => picker,
        };
        let picker = self.model.get_or_insert_with(|| cx.new(make)).clone();
        picker.update(cx, |picker, _| {
            picker.turn_to(place, work, own);
            picker.show_small(is_small);
        });
        picker
    }

    fn toolbar(&mut self, window: &Window, cx: &mut Context<Self>) -> Toolbar {
        let room = self.room(window, cx);
        let title: SharedString = match &self.shown {
            Shown::Tasks => jobs::NAME.into(),
            Shown::InProgress => helpers::EVERYTHING.into(),
            Shown::Part(section, _) => section.name.into(),
            Shown::Start(_) => "".into(),
            Shown::Chat(open) => open.shows.title.clone().unwrap_or("New chat".into()),
        };
        let is_narrow = room < wide(NARROW);
        let is_start = matches!(self.shown, Shown::Start(_));
        // Where something new begins there is nothing to say yet, and the project has its name in the middle.
        let mut toolbar = match is_start {
            true => Toolbar::new("").places("Chats"),
            false => Toolbar::new(title),
        };
        if self.place == Place::Window {
            toolbar = toolbar.inner();
        }
        let project = self.project(cx).filter(|_| !is_start && !is_narrow);
        if let Some(project) = project {
            let id = project.id;
            let is_alone = self.place != Place::Window;
            let name = Button::new("project-of-chat", project.name.clone()).kind(Kind::Subtle).on_click(cx.listener(
                move |this, _, window, cx| {
                    if is_alone {
                        return cx.defer(move |cx| begin(Some(id), cx));
                    }
                    this.start(Some(id), cx);
                    this.write(window, cx);
                },
            ));
            let way = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .ml(px(-4.))
                .occlude()
                .child(project::sign(&project, px(18.)))
                .child(name)
                .child(Icon::ChevronRight.size(px(11.)).text_color(cx.style().colors.text_tertiary));
            toolbar = toolbar.lead(way);
        }
        // Of a shared project, only the chats are private, so the sign is above those.
        let is_shared = is_start && self.project(cx).is_some_and(|project| project.audience != Audience::Private);
        if !is_shared {
            toolbar = toolbar.right(match self.shown {
                Shown::Tasks => access::of_tasks(cx),
                _ => access::of_chat(self.open_id(), cx),
            });
        }
        // The page with the tasks has one for each kind.
        if !matches!(self.shown, Shown::Tasks | Shown::InProgress) {
            toolbar = toolbar.right(self.model(is_narrow && !is_start, cx));
        }
        let buttons = [self.helpers_button(cx), self.preview_button(cx), self.folder_button(cx).filter(|_| !is_start)];
        toolbar = buttons.into_iter().flatten().fold(toolbar, Toolbar::right);
        if let Some(id) = self.open_id() {
            let more = Button::icon_only("chat-menu", Icon::More, "More").on_click(cx.listener(
                move |this, event: &gpui_kit::ClickEvent, window, cx| this.chat_menu(id, event.position(), window, cx),
            ));
            toolbar = toolbar.right(more);
        }
        toolbar
    }
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.place {
            Place::Panel => return self.in_panel(window, cx),
            Place::Beside(_) => return div().size_full().child(self.talk(window, cx)),
            Place::Window | Place::Alone(_) => {}
        }
        let pane = div().relative().size_full().flex().flex_col();
        let status = self.assistant.read(cx).status_now().clone();
        match &status {
            // Somebody else may have connected one while this was open.
            Loaded::Ready(status) if status.ready => self.setup = None,
            Loaded::Ready(_) if self.setup.is_none() => self.set_up(cx),
            Loaded::Ready(_) => {}
            other => {
                let waiting = other.show(cx, |_| div().into_any_element());
                return on_page(pane.child(self.toolbar(window, cx)).child(div().p(px(40.)).child(waiting)));
            }
        }
        // What it goes by is there without any AI as well.
        if let Some(setup) = self.setup.as_ref().filter(|_| !matches!(self.shown, Shown::Part(..))) {
            let setup = div().flex_1().min_h_0().child(setup.clone());
            return on_page(pane.child(Toolbar::new(ASSISTANT.name)).child(setup));
        }
        let room = self.room(window, cx);
        if !matches!(self.shown, Shown::InProgress) {
            self.forget_everything();
        }
        if let Shown::Part(_, page) = &self.shown {
            let page = page.clone();
            return self.beside_list(on_page(page), window, cx);
        }
        let main = match &self.shown {
            Shown::Tasks => self.jobs(cx).into_any_element(),
            Shown::InProgress => self.everything(room, cx).into_any_element(),
            _ => self.talk(window, cx).into_any_element(),
        };
        let main = self.with_preview(main, room, window, cx).into_any_element();
        let main = self.with_helpers(main, room, window, cx);
        let pane = screen(self.toolbar(window, cx), main, cx);
        match self.place {
            Place::Window => self.beside_list(pane, window, cx),
            _ => pane,
        }
    }
}

impl Page {
    fn beside_list(&mut self, pane: Div, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let list = self.list(window, cx);
        let (rows, here, keys) = (self.list.rows.take(), self.selected(), self.list.keys.clone());
        let rows = rows.into_iter().map(|(row, _)| row).collect();
        let select = cx.listener(|this, row: &list::Row, window, cx| {
            this.select(row, cx);
            this.write(window, cx);
        });
        let whole = with_list(list, pane, AfterClick::Goes, window, cx);
        keys.from_anywhere(whole, rows, here.as_ref(), move |row, window, cx| select(&row, window, cx))
    }

    /// The chat with the field under it. Where nothing was said yet, the field is in the middle, and it glides down with
    /// the first words.
    fn talk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let composer = self.composer(window, cx);
        let project = self.project(cx).filter(|_| matches!(self.shown, Shown::Start(_)));
        let is_start = matches!(self.shown, Shown::Start(_));
        let rise = transition("rise", if is_start { 1.0_f32 } else { 0. }, MOVES.transition(), window, cx);
        let calm = transition("calm", if is_start { 1.0_f32 } else { 0. }, USUAL.transition(), window, cx);
        let height = page_bounds(window, cx).size.height.as_f32() - tools_height(window, cx).as_f32();
        // What stands over the field needs so much. A project has its chats under it, and they need more. A field that
        // says in which folder the AI works is higher.
        let below = match &project {
            Some(project) => (height - if project.computer.is_some() { 200. } else { 150. }).max(120.),
            None => (height * 0.52).min(height - 290.).max(90.),
        };
        let top = match (&self.shown, &project) {
            (Shown::Chat(open), _) => Top::Chat(open.timeline.clone()),
            (_, Some(project)) => Top::Project(project.id),
            (_, None) => Top::Greeting,
        };
        let top = Turn::to("top", top, window, cx);
        let place = match top.shown() {
            Top::Chat(timeline) => Some(Timeline::icon_of(timeline.entity_id())),
            Top::Greeting => Some(GREETING.into()),
            Top::Project(_) => None,
        };
        self.light.stand_at(place, cx);
        let top = top.draw(|top| match top {
            // Then the page isn't laid out again for what moves in it.
            Top::Chat(timeline) => timeline.clone().cached(StyleRefinement::default().size_full()).into_any_element(),
            Top::Project(id) => match self.assistant.read(cx).project(*id).cloned() {
                Some(project) => stays_above(self.project_head(&project, window, cx)).into_any_element(),
                None => div().into_any_element(),
            },
            Top::Greeting => stays_above(self.greeting(calm, (below - 16.) * (1. - rise), cx)).into_any_element(),
        });
        let bottom = (calm > 0.).then(|| match &project {
            Some(project) => self.project_chats(project, window, cx),
            None => self.first_steps(window, cx),
        });
        let trouble = self.trouble.clone().map(|words| {
            div().w_full().pb(px(10.)).child(Notice::new(Tone::Critical, "Something went wrong").text(words))
        });
        let background = self.background(cx);
        let helpers = self.helpers_now(window, cx);
        let plan = self.plan_now(helpers.is_some() || background.is_some(), cx);
        // A letter can be dropped anywhere, and nobody has to aim for the field.
        let (paths_to, files_to) = (composer.clone(), composer.clone());
        let dropped = cx.style().colors.subtle_hover;
        let front = div()
            .w_full()
            .child(
                div().flex().justify_center().px(px(24.)).child(
                    div()
                        .w_full()
                        .max_w(px(WIDEST))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            // Messages go by behind it, and a click is not for them.
                            div()
                                .w_full()
                                .block_mouse_except_scroll()
                                .child(smooth_box("trouble").children(trouble))
                                .child(smooth_box("plan").children(plan))
                                .child(smooth_box("helpers").children(helpers))
                                .child(smooth_box("background").children(background)),
                        )
                        .child(composer),
                ),
            )
            .child(
                div()
                    .h(px(16. + (below - 16.) * rise))
                    .overflow_hidden()
                    .children(bottom.map(|bottom| div().h(px(below)).opacity(calm).child(bottom))),
            );
        let talk = div()
            .id("talk")
            .on_action(cx.listener(|this, _: &ToMessages, window, cx| {
                if let Shown::Chat(open) = &this.shown {
                    open.timeline.update(cx, |timeline, cx| timeline.focus_messages(window, cx));
                }
            }))
            .on_action(cx.listener(|this, ToField(typed): &ToField, window, cx| {
                if let Some(composer) = &this.composer {
                    composer.update(cx, |composer, cx| composer.type_in(typed.clone(), window, cx));
                }
            }))
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(dropped))
            .on_drop(move |paths: &ExternalPaths, window, cx| {
                paths_to.update(cx, |composer, cx| composer.drop_in(paths.paths(), window, cx));
            })
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(dropped))
            .on_drop(move |files: &DraggedFiles, window, cx| {
                files_to.update(cx, |composer, cx| composer.add_known(files, window, cx));
            })
            .size_full()
            .child(floats_below(top, front));
        match &project {
            Some(project) if self.has_room_beside(window, cx) => {
                let details = self.details_of(project, window, cx);
                let side = div().flex_none().w(px(DETAILS)).h_full().pr(px(12.)).child(details);
                div()
                    .size_full()
                    .flex()
                    .child(div().flex_1().min_w_0().h_full().child(talk))
                    .child(side)
                    .into_any_element()
            }
            _ => talk.into_any_element(),
        }
    }

    /// Whether what belongs to a project stands beside its chats, and not above them.
    pub(crate) fn has_room_beside(&self, window: &Window, cx: &App) -> bool {
        self.room(window, cx) >= px(LEAST + DETAILS)
    }
}

/// With less than this, the name of the chat needs all the room that there is over it.
const NARROW: f32 = 600.;

/// How wide the instructions and the files of a project are.
const DETAILS: f32 = 320.;

/// What was next to the list when somebody closed the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    Chat(Uuid),
    Project(Uuid),
}

impl Left {
    /// Stand in the keys of windows that have the list. A chat without them has the window for itself.
    const CHAT: &str = "chat:";
    const PROJECT: &str = "project:";

    fn key(self) -> SharedString {
        match self {
            Self::Chat(id) => format!("{}:{}{id}", ASSISTANT.id, Self::CHAT).into(),
            Self::Project(id) => format!("{}:{}{id}", ASSISTANT.id, Self::PROJECT).into(),
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key.strip_prefix(Self::CHAT) {
            Some(id) => Some(Self::Chat(id.parse().ok()?)),
            None => Some(Self::Project(key.strip_prefix(Self::PROJECT)?.parse().ok()?)),
        }
    }
}

/// The key of the window that shows only this chat.
pub(crate) fn window_of(chat: Uuid) -> SharedString {
    format!("{}:{chat}", ASSISTANT.id).into()
}

/// One chat, for a window or a tab, or the whole page with something next to the list.
pub fn thing(key: &str, cx: &mut App) -> Option<Thing> {
    if let Some(left) = Left::from_key(key) {
        let page = move |window: &mut Window, cx: &mut App| {
            let page = Page::of(window, cx);
            page.update(cx, |page, cx| page.come_back_to(left, cx));
            page
        };
        return Some(ASSISTANT.thing_at(left.key(), page));
    }
    let id = key.parse().ok()?;
    let title = Assistant::listening(cx).read(cx).title_of(id);
    Some(thing_of(id, title.unwrap_or_default()))
}

pub(crate) fn thing_of(chat: Uuid, title: SharedString) -> Thing {
    let title = if title.is_empty() { ASSISTANT.name.into() } else { title };
    Thing::new(window_of(chat), title, ASSISTANT.icon, (760., 820.), move |window, cx| {
        keep_in(window, cx, |window, cx| Page::new(Place::Alone(chat), window, cx))
    })
}
