//! The chat with the assistant. People see one long chat, whatever topics the hub sorts it into, and can look at one of
//! the topics on its own. Messages shows it among the chats with people.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
};

use gpui_kit::base::motion::transition;
use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Entity, EventEmitter, Pixels, SharedString, Subscription, WeakEntity, Window, WindowId,
    div, px,
};
use hub_app::{Account, HomeAssistant, Loaded, Thing, failure, follow, keep, keep_in, now_showing, online, show};
use hub_client::protocol::ai::{
    AiEvent, AiStatus, Answer, Computer, Content, Conversation, ConversationChange, ConversationKind,
    ConversationState, Freedom, Notification, Placed,
};
use hub_ui::{
    ActiveStyle, AfterClick, Beside, Button, Icon, StyledText, Toolbar, list_folds, page_width, smooth as smooth_box,
    with_list,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    ASSISTANT,
    bubble::WIDTH,
    composer::{Composer, Said},
    hands,
    jobs::{self, Jobs, ShowTopic},
    look,
    model::ModelInUse,
    motion::{quick, smooth},
    news::beginning,
    preview::Preview,
    setup::Setup,
    timeline::{Timeline, Wish},
    topics::{ABOUT_WIDTH, Finder},
    transcript::{Transcript, message},
    workshop,
};

/// How many topics are loaded at a time.
const DEPTH: usize = 12;

/// What a chat needs before the topics stand beside it.
pub(crate) const LEAST: f32 = 528.;
/// About what the list of chats takes.
const LIST: f32 = 292.;

pub struct Assistant {
    /// Whether this is the one that hears from the hub and tells everybody else: the pages in the windows, the list of
    /// chats, and whoever is busy with something else.
    pub(crate) listens: bool,
    place: Place,
    status: Loaded<AiStatus>,
    pub(crate) conversations: Loaded<Vec<Conversation>>,
    /// The whole chat, once somebody looked at it here.
    chat: Option<Entity<Timeline>>,
    /// How many topics are loaded in it.
    depth: usize,
    /// Begun here, and the hub has not given them an id yet.
    fresh: Vec<Entity<Transcript>>,
    /// The topic somebody looks at on its own.
    pub(crate) open: Option<Entity<Transcript>>,
    /// Shows the open topic.
    timeline: Option<Entity<Timeline>>,
    /// Those that were opened since the app started, so that going back to one is instant.
    known: HashMap<Uuid, Entity<Transcript>>,
    composer: Option<Entity<Composer>>,
    jobs: Option<Entity<Jobs>>,
    /// In view instead of the chat.
    pub(crate) shows_jobs: bool,
    /// What the AI said by itself, newest first.
    pub(crate) news: Vec<Notification>,
    /// Open while the owner chooses the AI, or as long as there is none.
    setup: Option<Entity<Setup>>,
    model: Option<Entity<ModelInUse>>,
    /// The folder the next words are about.
    pub(crate) computer: Option<Computer>,
    /// The command in the background whose output is in view.
    pub(crate) watched: Option<SharedString>,
    /// The projects whose conversations are not listed, by their folders.
    pub(crate) folded: HashSet<String>,
    /// The page that the AI makes in the open conversation.
    pub(crate) preview: Option<Entity<Preview>>,
    /// The conversations whose pages the person wants to see, and an address to open there.
    pub(crate) previewed: HashMap<Uuid, Option<String>>,
    /// Those where they have closed it, so that it does not come back by itself.
    pub(crate) unwatched: HashSet<Uuid>,
    shows_about: bool,
    /// Whether they are over the chat, and so in the way once one was chosen.
    is_about_over: bool,
    pub(crate) finder: Finder,
    /// Whether it is what its window shows, and not one of the other chats.
    is_in_front: bool,
    /// Beside the list of chats, which has the top left corner of the window.
    is_inner: bool,
    /// Leads back to the list where there is only room for one of them.
    back: Option<Back>,
    /// The pages in the windows, for the one that listens.
    pages: Vec<(WindowId, WeakEntity<Self>)>,
    subscriptions: Vec<Subscription>,
}

/// What a page is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The one long chat, with all topics in it.
    Chat,
    /// Only this topic, in a window of its own.
    Topic(Uuid),
    /// Work in folders on the computers of the person, see [`workshop`](crate::workshop).
    Workshop,
}

pub type Back = Rc<dyn Fn(&mut Window, &mut App)>;

/// Somebody wants to see the assistant, from somewhere else in the app. Whoever shows it among other things brings it to
/// the front.
pub struct ComeForward;

impl EventEmitter<ComeForward> for Assistant {}
impl EventEmitter<AiEvent> for Assistant {}

impl Assistant {
    /// The one that hears from the hub, for as long as somebody is signed in.
    pub fn listening(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let mut events = follow(cx, Account::session(cx).ai().events());
            cx.spawn(async move |this, cx| {
                while let Some(event) = events.recv().await {
                    let heard = this.update(cx, |this: &mut Self, cx| {
                        this.apply(event.clone(), cx);
                        cx.emit(event);
                    });
                    if heard.is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self::new(true, Place::Chat, cx)
        })
    }

    /// The page in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| Self::shown(Place::Chat, window, cx))
    }

    pub(crate) fn shown(place: Place, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let listening = Self::listening(cx);
        let mut this = Self::new(false, place, cx);
        let hears = cx.subscribe(&listening, |this, _, event: &AiEvent, cx| this.apply(event.clone(), cx));
        this.subscriptions.push(hears);
        let page = (window.window_handle().window_id(), cx.weak_entity());
        listening.update(cx, |listening, _| {
            listening.pages.retain(|(_, page)| page.upgrade().is_some());
            listening.pages.push(page);
        });
        if let Place::Topic(only) = place {
            this.show(only, cx);
            // The AI names a topic once it knows what it is about.
            cx.observe_in(&listening, window, move |_, listening, window, cx| {
                if let Some(title) = listening.read(cx).title_of(only) {
                    now_showing(window_of(only), title, ASSISTANT.icon, window, cx);
                }
            })
            .detach();
        }
        this
    }

    fn new(listens: bool, place: Place, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            listens,
            place,
            status: Loaded::Loading,
            conversations: Loaded::Loading,
            chat: None,
            depth: DEPTH,
            fresh: Vec::new(),
            open: None,
            timeline: None,
            known: HashMap::new(),
            composer: None,
            jobs: None,
            shows_jobs: false,
            news: Vec::new(),
            setup: None,
            model: None,
            computer: None,
            watched: None,
            folded: HashSet::new(),
            preview: None,
            previewed: HashMap::new(),
            unwatched: HashSet::new(),
            shows_about: false,
            is_about_over: false,
            finder: Finder::default(),
            is_in_front: place != Place::Chat,
            is_inner: false,
            back: None,
            pages: Vec::new(),
            subscriptions: Vec::new(),
        };
        this.load(cx);
        this
    }

    pub(crate) fn status(&self) -> Option<&AiStatus> {
        self.status.ready()
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.load_news(cx);
        let ai = Account::session(cx).ai();
        let status = ai.clone();
        Loaded::fetch(cx, |this: &mut Self| &mut this.status, async move { status.status().await });
        let answer = online(cx, async move { ai.conversations().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(all) => {
                        // It may have been deleted while this app did not hear of it.
                        if this.topic(cx).is_some_and(|open| all.iter().all(|one| one.id != open)) {
                            this.leave_topic();
                        }
                        this.conversations = Loaded::Ready(all);
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.conversations.ready().is_none() {
                            this.conversations = Loaded::Failed(words);
                        }
                    }
                }
                this.fill(cx);
                cx.notify();
            })
        })
        .detach();
    }

    /// What people can find again, newest first. Work in a folder is in the Workshop.
    pub(crate) fn topics(&self) -> impl Iterator<Item = &Conversation> {
        self.all().filter(|one| one.computer.is_none())
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = &Conversation> {
        let all = self.conversations.ready().map(Vec::as_slice).unwrap_or_default();
        all.iter().filter(|one| one.kind == ConversationKind::Chat && !one.archived)
    }

    /// Whether the topics are only one part of what is here.
    fn is_chat(&self) -> bool {
        self.place == Place::Chat
    }

    /// Puts into the chat what belongs there: the newest topics, and what the AI said by itself.
    pub(crate) fn fill(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.clone() else {
            // Nobody looks yet, but the list of chats shows what was said last.
            let newest = self.topics().next().map(|topic| topic.id).filter(|_| self.is_chat());
            newest.map(|id| self.transcript(id, cx));
            return;
        };
        self.know(cx);
        let gaps_before = self.topics().nth(self.depth).map(|topic| topic.updated_at);
        let is_recent = |one: &&Conversation| gaps_before.is_none_or(|since| one.updated_at > since);
        let all = self.conversations.ready().map(Vec::as_slice).unwrap_or_default();
        let is_task = |one: &&Conversation| one.kind == ConversationKind::Task && !one.archived;
        let tasks = all.iter().filter(is_task).filter(is_recent);
        let shown: Vec<Uuid> = self.topics().take(self.depth).chain(tasks).map(|one| one.id).collect();
        let notes: Vec<Notification> = self.news.iter().filter(|news| !news.repeats).cloned().collect();

        let mut transcripts = self.fresh.clone();
        for id in shown {
            // One that was begun here may be this one. It says so in a moment.
            if self.fresh.is_empty() || self.known.contains_key(&id) {
                transcripts.push(self.transcript(id, cx));
            }
        }
        chat.update(cx, |chat, cx| chat.show(transcripts, notes, gaps_before, cx));
    }

    /// Whether somebody looks at the chat right now, in any window.
    pub(crate) fn is_seen(&self, cx: &App) -> bool {
        let Some(active) = cx.active_window() else { return false };
        let pages = self.pages.iter().filter(|(window, _)| *window == active.window_id());
        pages.filter_map(|(_, page)| page.upgrade()).any(|page| page.read(cx).shows_chat())
    }

    /// Whether the whole chat is in view.
    fn shows_chat(&self) -> bool {
        self.is_in_front && self.is_chat() && self.open.is_none() && !self.shows_jobs && self.setup.is_none()
    }

    fn apply(&mut self, event: AiEvent, cx: &mut Context<Self>) {
        let is_about_topics = matches!(event, AiEvent::Conversation { .. });
        let about = match &event {
            AiEvent::Reload => {
                self.load(cx);
                for transcript in self.known.values() {
                    transcript.update(cx, Transcript::load);
                }
                return;
            }
            AiEvent::ModelChosen { model } => {
                if let Loaded::Ready(status) = &mut self.status {
                    status.model = model.clone().or(status.models.first().map(|first| first.name.clone()));
                }
                cx.notify();
                return;
            }
            AiEvent::Notification { notification } => {
                self.hear(notification.clone(), cx);
                return;
            }
            AiEvent::NotificationsRead { ids } => {
                self.news_read(ids, cx);
                return;
            }
            AiEvent::Conversation { conversation } => {
                if let Loaded::Ready(all) = &mut self.conversations {
                    all.retain(|other| other.id != conversation.id);
                    let place = all.partition_point(|other| other.updated_at > conversation.updated_at);
                    all.insert(place, conversation.clone());
                }
                cx.notify();
                conversation.id
            }
            AiEvent::ConversationDeleted { conversation } => {
                if let Loaded::Ready(all) = &mut self.conversations {
                    all.retain(|other| other.id != *conversation);
                }
                let gone = self.known.remove(conversation);
                if gone.is_some() && gone == self.open {
                    self.leave_topic();
                }
                self.fill(cx);
                cx.notify();
                return;
            }
            AiEvent::Queued { conversation, .. }
            | AiEvent::Entry { conversation, .. }
            | AiEvent::Thinking { conversation, .. }
            | AiEvent::Text { conversation, .. }
            | AiEvent::DraftDropped { conversation }
            | AiEvent::CallDone { conversation, .. } => *conversation,
            AiEvent::Call { call } => call.conversation,
            AiEvent::Command { command } => command.conversation,
            _ => return,
        };
        self.know(cx);
        if let Some(transcript) = self.known.get(&about) {
            transcript.update(cx, |transcript, cx| transcript.apply(event, cx));
        }
        if is_about_topics {
            self.fill(cx);
        }
    }

    /// A topic that was begun here gets its id a moment later.
    fn know(&mut self, cx: &Context<Self>) {
        for one in std::mem::take(&mut self.fresh) {
            match one.read(cx).id {
                Some(id) => drop(self.known.insert(id, one)),
                None => self.fresh.push(one),
            }
        }
    }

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
        self.subscriptions.push(cx.observe(transcript, |this, transcript, cx| {
            if this.fresh.contains(&transcript) && transcript.read(cx).id.is_some() {
                this.fill(cx);
            }
            cx.notify();
        }));
    }

    /// Shows one topic on its own.
    pub fn show(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.know(cx);
        if self.is_chat() && self.all().any(|one| one.id == id && one.computer.is_some()) {
            return workshop::show(id, cx);
        }
        self.shows_jobs = false;
        self.shows_about &= !self.is_about_over;
        self.read_about(id, cx);
        let transcript = self.transcript(id, cx);
        self.timeline = Some(cx.new(|cx| Timeline::of(transcript.clone(), cx)));
        self.open = Some(transcript);
        self.watched = None;
        self.come_forward(cx);
    }

    /// Makes room for something new in the folder that is open.
    pub(crate) fn start_new(&mut self, computer: Option<Computer>, cx: &mut Context<Self>) {
        self.computer = computer.or_else(|| self.computer(cx).cloned());
        self.leave_topic();
        cx.notify();
    }

    /// A conversation to look at beside this one. It stays up to date like all the others.
    pub(crate) fn beside(&mut self, id: Uuid, cx: &mut Context<Self>) -> Entity<Transcript> {
        self.transcript(id, cx)
    }

    /// Shows a topic at the place that was found in it.
    pub(crate) fn show_place(&mut self, id: Uuid, entry: Uuid, cx: &mut Context<Self>) {
        self.show(id, cx);
        if let Some(open) = &self.open {
            open.update(cx, |open, cx| open.reveal(entry, cx));
        }
    }

    fn leave_topic(&mut self) {
        if !matches!(self.place, Place::Topic(_)) {
            (self.open, self.timeline, self.shows_jobs) = (None, None, false);
        }
    }

    /// The topic that is shown on its own.
    pub fn topic(&self, cx: &App) -> Option<Uuid> {
        self.open.as_ref()?.read(cx).id
    }

    /// Shows the whole chat.
    pub fn show_all(&mut self, cx: &mut Context<Self>) {
        self.leave_topic();
        self.come_forward(cx);
    }

    pub(crate) fn show_jobs(&mut self, cx: &mut Context<Self>) {
        self.jobs(cx).update(cx, |jobs, cx| jobs.come_back(cx));
        self.shows_jobs = true;
        cx.notify();
    }

    fn come_forward(&mut self, cx: &mut Context<Self>) {
        cx.emit(ComeForward);
        cx.notify();
    }

    /// Whoever shows it among other things says when it is in view, and what is around it.
    pub fn stand(&mut self, is_in_front: bool, is_inner: bool, back: Option<Back>) {
        (self.is_in_front, self.is_inner, self.back) = (is_in_front, is_inner, back);
    }

    pub(crate) fn jobs(&mut self, cx: &mut Context<Self>) -> Entity<Jobs> {
        if let Some(jobs) = &self.jobs {
            return jobs.clone();
        }
        let jobs = cx.new(Jobs::new);
        self.subscriptions.push(cx.subscribe(&jobs, |this, _, ShowTopic(topic), cx| this.show(*topic, cx)));
        self.subscriptions.push(cx.observe(&jobs, |_, _, cx| cx.notify()));
        self.jobs = Some(jobs.clone());
        jobs
    }

    pub fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = &self.composer {
            composer.update(cx, |composer, cx| composer.focus(window, cx));
        }
        cx.notify();
    }

    /// Loads the chat before somebody looks at it, so that it is there at once.
    pub fn get_ready(&mut self, cx: &mut Context<Self>) {
        self.chat(cx);
    }

    /// The whole chat. It is made when somebody looks at it for the first time.
    fn chat(&mut self, cx: &mut Context<Self>) -> Entity<Timeline> {
        if let Some(chat) = &self.chat {
            return chat.clone();
        }
        let chat = cx.new(Timeline::whole);
        self.subscriptions.push(cx.subscribe(&chat, |this, _, wish, cx| match wish {
            Wish::Topic(topic) => this.show(*topic, cx),
            Wish::Again(content) => this.say_anywhere(content.clone(), cx),
            Wish::Earlier => this.look_back(cx),
        }));
        self.subscriptions.push(cx.observe(&chat, |_, _, cx| cx.notify()));
        self.chat = Some(chat.clone());
        self.fill(cx);
        chat
    }

    /// Loads more of what was said before, unless some of it is still on its way.
    fn look_back(&mut self, cx: &mut Context<Self>) {
        let is_loading = |one: &Entity<Transcript>| matches!(one.read(cx).talk(), Loaded::Loading);
        if !self.known.values().any(is_loading) {
            self.depth += DEPTH;
            self.fill(cx);
        }
    }

    pub(crate) fn say(&mut self, content: Vec<Content>, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return match self.computer.clone() {
                Some(computer) => self.begin(content, computer, cx),
                None => self.say_anywhere(content, cx),
            };
        };
        let words = content.iter().find_map(|c| if let Content::Text { text } = c { Some(text.clone()) } else { None });
        open.update(cx, |open, cx| match (open.question(), words) {
            (Some(call), Some(text)) => open.answer(call, Answer::Text { text }, cx),
            _ => open.send(content, cx),
        });
        cx.notify();
    }

    fn begin(&mut self, content: Vec<Content>, computer: Computer, cx: &mut Context<Self>) {
        let transcript = cx.new(|cx| Transcript::begin(content, Some(computer), cx));
        self.watch(&transcript, cx);
        self.timeline = Some(cx.new(|cx| Timeline::of(transcript.clone(), cx)));
        self.open = Some(transcript.clone());
        self.fresh.push(transcript);
        cx.notify();
    }

    /// Says something, and lets the hub find out which topic it belongs to.
    fn say_anywhere(&mut self, content: Vec<Content>, cx: &mut Context<Self>) {
        let chat = self.chat(cx);
        let number = chat.update(cx, |chat, cx| chat.say(content.clone(), cx));
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.say_anywhere(&message(content)).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(Placed { conversation, queued }) => {
                    let (topic, was_answer) = (conversation.id, queued.is_none());
                    let is_known = this.known.contains_key(&topic);
                    this.apply(AiEvent::Conversation { conversation }, cx);
                    let topic = this.transcript(topic, cx);
                    // What is only being loaded now has these words in it already.
                    if is_known {
                        topic.update(cx, |topic, cx| topic.placed(queued, cx));
                    }
                    if was_answer {
                        chat.update(cx, |chat, cx| chat.done(number, None, cx));
                    }
                }
                Err(error) => {
                    let words = failure(&error, cx);
                    chat.update(cx, |chat, cx| chat.done(number, Some(words), cx));
                }
            })
        })
        .detach();
        cx.notify();
    }

    /// Where the AI is busy: in the open topic, or else in the newest of those it works on.
    fn at_work(&self, cx: &Context<Self>) -> Option<Entity<Transcript>> {
        if let Some(open) = &self.open {
            return Some(open.clone()).filter(|open| open.read(cx).is_working());
        }
        if !self.is_chat() {
            return None;
        }
        let known = self.topics().filter_map(|topic| self.known.get(&topic.id));
        self.fresh.iter().chain(known).find(|one| one.read(cx).is_working()).cloned()
    }

    fn set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let setup = cx.new(|cx| Setup::new(false, window, cx));
        cx.subscribe(&setup, |this, _, _, cx| {
            this.setup = None;
            this.load(cx);
            cx.notify();
        })
        .detach();
        self.setup = Some(setup);
        cx.notify();
    }

    /// Gives a conversation a window of its own.
    pub(crate) fn open_apart(&mut self, id: Uuid, cx: &mut Context<Self>) {
        // The same twice, side by side, would be of no use.
        if self.open.as_ref().is_some_and(|open| open.read(cx).id == Some(id)) {
            self.show_all(cx);
        }
        show(thing_of(id, self.title_of(id).unwrap_or_default()), cx);
    }

    fn title_of(&self, id: Uuid) -> Option<SharedString> {
        let conversation = self.conversations.ready()?.iter().find(|one| one.id == id)?;
        Some(conversation.title.clone().into()).filter(|title: &SharedString| !title.is_empty())
    }

    /// Where the open conversation works, or the next one.
    pub(crate) fn computer<'a>(&'a self, cx: &'a App) -> Option<&'a Computer> {
        match &self.open {
            Some(open) => open.read(cx).conversation().and_then(|conversation| conversation.computer.as_ref()),
            None => self.computer.as_ref(),
        }
    }

    /// Lets the AI work in a folder on this computer, or no longer. That is what the Workshop is for, so a topic moves
    /// there, and out of the whole chat something new begins.
    fn work_in(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        let chosen = folder.and_then(|folder| hands::choose(&folder, cx));
        let open = self.open.as_ref().and_then(|open| open.read(cx).id);
        match (open, chosen) {
            (Some(id), Some(computer)) => {
                self.set_computer(id, computer, cx);
                if self.is_chat() {
                    self.show_all(cx);
                    workshop::show(id, cx);
                }
            }
            (Some(id), None) => {
                let Some(now) = self.computer(cx).cloned() else { return };
                self.set_computer(id, Computer { folder: String::new(), ..now }, cx);
            }
            (None, Some(computer)) if self.is_chat() => workshop::begin_in(computer, cx),
            (None, chosen) => {
                self.computer = chosen;
                cx.notify();
            }
        }
    }

    /// Lets the AI do more or less there without a question.
    fn set_freedom(&mut self, freedom: Freedom, cx: &mut Context<Self>) {
        let Some(folder) = self.computer(cx).map(|computer| PathBuf::from(&computer.folder)) else { return };
        let Some(computer) = hands::set_freedom(&folder, freedom, cx) else { return };
        match self.open.as_ref().map(|open| open.read(cx).id) {
            None => self.computer = Some(computer),
            Some(Some(id)) => self.set_computer(id, computer, cx),
            Some(None) => {}
        }
        cx.notify();
    }

    fn set_computer(&self, id: Uuid, computer: Computer, cx: &mut Context<Self>) {
        self.change(id, ConversationChange { computer: Some(computer), ..Default::default() }, cx);
    }

    /// The hub tells every app about it, this one included.
    pub(crate) fn change(&self, id: Uuid, change: ConversationChange, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.change(id, &change).await });
        cx.spawn(async move |this, cx| {
            let Err(error) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                let words = failure(&error, cx);
                if let Some(open) = this.known.get(&id).or(this.open.as_ref()).cloned() {
                    open.update(cx, |open, cx| open.show_trouble(words, cx));
                }
            });
        })
        .detach();
    }

    /// Says these words in the chat, from somewhere else in the app.
    pub fn ask(&mut self, words: String, cx: &mut Context<Self>) {
        self.show_all(cx);
        self.say_anywhere(vec![Content::Text { text: words }], cx);
    }

    /// The newest topic with these words in its name.
    pub fn topic_called(&self, words: &str) -> Option<(Option<Uuid>, SharedString)> {
        let topic = self.topics().find(|topic| topic.title.to_lowercase().contains(words))?;
        Some((Some(topic.id), topic.title.clone().into()))
    }

    /// The last thing that was said or happened, for the list of chats, and when.
    pub fn last_words(&self, cx: &App) -> Option<(SharedString, jiff::Timestamp)> {
        let said = self.chat.as_ref().and_then(|chat| chat.read(cx).last_words(cx));
        if said.is_some() {
            return said;
        }
        let topic = self.topics().next().map(|topic| {
            let transcript = self.known.get(&topic.id).map(|known| known.read(cx));
            let words = transcript.map(|known| match known.talk() {
                Loaded::Loading => String::new(),
                _ => known.last_words().map_or(topic.title.clone(), |(words, _)| words.to_string()),
            });
            (words.unwrap_or_default(), topic.updated_at)
        });
        let news = self.news.first().map(|news| (beginning(&news.text).to_string(), news.created_at));
        let (words, at) = topic.into_iter().chain(news).max_by_key(|(_, at)| *at)?;
        Some((words.into(), at))
    }

    /// The conversation that most deserves a look: one with a question, or else one the AI is working on.
    pub fn at_hand(&self) -> Option<&Conversation> {
        let all = self.conversations.ready()?;
        let first = |state| {
            // What it noticed by itself stands between everything else that people may look at when they like.
            let is_quiet = |kind| matches!(kind, ConversationKind::Helper | ConversationKind::Idea);
            let mut shown = all.iter().filter(|other| !other.archived && !is_quiet(other.kind));
            shown.find(|conversation| conversation.state == state)
        };
        first(ConversationState::Waiting).or_else(|| first(ConversationState::Working))
    }

    /// What is there before anything was said.
    fn greeting(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let name = &cx.global::<Account>().me.person.name;
        let name = name.split_whitespace().next().unwrap_or(name).to_owned();
        let greeting = match ZonedDateTime::now().hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .pb(px(32.))
            .gap(px(22.))
            .child(HomeAssistant::face("greeting", px(78.), cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .child(div().text_title(&style).child(format!("{greeting}, {name}")))
                    .child(
                        div()
                            .text_size(look::text_size(&style))
                            .line_height(look::line_height(&style))
                            .text_color(style.colors.text_secondary)
                            .child("How can I help?"),
                    ),
            )
    }

    fn ideas(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        const IDEAS: [(Icon, &str, &str); 4] = [
            (Icon::Table, "Make a shopping list", "Make a shopping list that everyone at home can add to"),
            (Icon::Calendar, "Plan the weekend", "What should we do this weekend?"),
            (Icon::Bell, "Remind me of something", "I want you to remind me of something"),
            (Icon::Idea, "What can you do?", "What can you do for us?"),
        ];
        let style = cx.style();
        let c = &style.colors;
        div().flex().flex_wrap().justify_center().gap(px(8.)).children(IDEAS.into_iter().map(|(icon, name, words)| {
            div()
                .id(name)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(36.))
                .px(px(14.))
                .rounded_full()
                .border_1()
                .border_color(c.control_border)
                .bg(c.control)
                .text_body(&style)
                .text_color(c.text_secondary)
                .cursor_pointer()
                .hover(|this| this.bg(c.control_hover).text_color(c.text))
                .active(|this| this.bg(c.control_pressed))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.say(vec![Content::Text { text: words.into() }], cx);
                    this.write(window, cx);
                }))
                .child(icon.size(px(16.)).text_color(c.accent_text))
                .child(name)
        }))
    }
}

impl Assistant {
    fn composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Composer> {
        let composer = match &self.composer {
            Some(composer) => composer.clone(),
            None => {
                let is_workshop = self.place == Place::Workshop;
                let composer = cx.new(|cx| Composer::new(is_workshop, window, cx));
                self.subscriptions.push(cx.subscribe(&composer, |this, _, said, cx| match said {
                    Said::Send(content) => this.say(content.clone(), cx),
                    Said::WorkIn(folder) => this.work_in(folder.clone(), cx),
                    Said::Freely(freedom) => this.set_freedom(*freedom, cx),
                    Said::Stop => {
                        if let Some(busy) = this.at_work(cx) {
                            busy.update(cx, Transcript::stop);
                        }
                    }
                }));
                self.composer = Some(composer.clone());
                composer.update(cx, |composer, cx| composer.focus(window, cx));
                composer
            }
        };
        let is_working = self.at_work(cx).is_some();
        let is_answering = self.open.as_ref().is_some_and(|open| open.read(cx).question().is_some());
        let computer = self.computer(cx).cloned();
        composer.update(cx, |composer, cx| {
            if composer.computer != computer {
                composer.computer = computer;
                cx.notify();
            }
            if (composer.is_working, composer.is_answering) != (is_working, is_answering) {
                (composer.is_working, composer.is_answering) = (is_working, is_answering);
                cx.notify();
            }
        });
        composer
    }

    /// Whether nobody has said anything yet.
    fn is_new(&self, cx: &Context<Self>) -> bool {
        if self.place == Place::Workshop {
            return self.open.is_none();
        }
        let is_known = self.conversations.ready().is_some();
        let is_empty = self.chat.as_ref().is_some_and(|chat| chat.read(cx).is_empty());
        self.open.is_none() && is_known && is_empty && self.topics().next().is_none() && self.fresh.is_empty()
    }

    /// About how wide this is.
    fn room(&self, window: &Window, cx: &App) -> Pixels {
        let list = match self.place {
            Place::Workshop => workshop::list_room(window, cx),
            _ if self.is_inner => LIST,
            _ => 0.,
        };
        page_width(window, cx) - px(list)
    }

    fn toolbar(&mut self, window: &Window, cx: &mut Context<Self>) -> Toolbar {
        let model = self.model.get_or_insert_with(|| cx.new(ModelInUse::new)).clone();
        let topic = self.open.as_ref().and_then(|open| open.read(cx).conversation());
        let title = match (self.shows_jobs, topic) {
            (true, _) => jobs::NAME.into(),
            (_, Some(topic)) if !topic.title.is_empty() => SharedString::from(topic.title.clone()),
            (_, Some(_)) => "New topic".into(),
            _ if self.open.is_some() => SharedString::default(),
            _ if self.place == Place::Workshop => self.project_name(cx),
            _ => HomeAssistant::name(cx),
        };
        let mut toolbar = Toolbar::new(title);
        // The chats with people say here who can read them.
        toolbar = match (self.shows_jobs, &self.open) {
            (true, _) => toolbar,
            _ if self.place == Place::Workshop => match self.computer(cx) {
                Some(computer) => toolbar.detail(computer.folder.clone()),
                None => toolbar,
            },
            (_, Some(_)) => toolbar.detail(format!("Chat with {}", HomeAssistant::called(cx))),
            _ => toolbar.detail("Only you and your assistant can see this chat"),
        };
        if self.is_inner || (self.place == Place::Workshop && !list_folds(window, cx)) {
            toolbar = toolbar.inner();
        }
        if self.is_chat() {
            let back = |name| Button::icon_only("back", Icon::Back, name);
            toolbar = match (self.shows_jobs || self.open.is_some(), self.back.clone()) {
                (true, _) => toolbar.lead(div().ml(px(-6.)).occlude().child(back("Back to all messages").on_click(
                    cx.listener(|this, _, window, cx| {
                        this.show_all(cx);
                        this.write(window, cx);
                    }),
                ))),
                (_, Some(leave)) => toolbar.lead(
                    div()
                        .ml(px(-6.))
                        .occlude()
                        .child(back("All chats").on_click(move |_, window, cx| leave(window, cx))),
                ),
                _ => toolbar.sign(div().pr(px(4.)).child(HomeAssistant::face("assistant-face", px(28.), cx))),
            };
        }
        // The name of the model is the first to go when there is little room. It is in Settings, too.
        if !self.shows_jobs && self.room(window, cx) >= px(480.) {
            toolbar = toolbar.right(model);
        }
        if self.place == Place::Workshop {
            let buttons = [self.preview_button(cx), self.folder_button(cx)].into_iter().flatten();
            return buttons.fold(toolbar, Toolbar::right);
        }
        if !self.is_chat() || self.shows_jobs {
            return toolbar;
        }
        if let Some(id) = topic.map(|topic| topic.id) {
            toolbar = toolbar.right(
                Button::icon_only("apart", Icon::Apart, "Open in new window")
                    .on_click(cx.listener(move |this, _, _, cx| this.open_apart(id, cx))),
            );
        }
        let name = if self.shows_about { "Hide topics" } else { "Topics and tasks" };
        let about = Button::icon_only("about", Icon::Named("properties"), name).selected(self.shows_about);
        toolbar.right(about.on_click(cx.listener(|this, _, _, cx| {
            this.shows_about = !this.shows_about;
            cx.notify();
        })))
    }
}

impl Render for Assistant {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let pane = div().relative().size_full().flex().flex_col().bg(style.colors.pane);
        match &self.status {
            Loaded::Ready(status) if !status.ready && self.setup.is_none() => self.set_up(window, cx),
            Loaded::Ready(_) => {}
            other => {
                let waiting = other.show(cx, |_| div().into_any_element());
                return pane.child(self.toolbar(window, cx)).child(div().p(px(40.)).child(waiting));
            }
        }
        if let Some(setup) = &self.setup {
            let setup = div().flex_1().min_h_0().child(setup.clone());
            return pane.child(self.toolbar(window, cx)).child(setup);
        }
        let composer = self.composer(window, cx);
        let chat = self.is_chat().then(|| self.chat(cx));
        if let Some(chat) = &chat {
            let is_resting = !self.shows_chat();
            chat.update(cx, |chat, _| chat.is_resting = is_resting);
            let has_news = self.unread() > 0;
            if has_news && !is_resting && window.is_window_active() && !chat.read(cx).is_scrolled_up(cx) {
                let this = cx.weak_entity();
                cx.defer(move |cx| drop(this.update(cx, Self::read_all)));
            }
        }

        // Before anything was said the field is in the middle. It glides down with the first words.
        let is_new = self.is_new(cx);
        let rise = transition("rise", if is_new { 1.0_f32 } else { 0. }, smooth(), window, cx);
        let calm = transition("calm", if is_new { 1.0_f32 } else { 0. }, quick(), window, cx);
        let middle = match (is_new, self.timeline.clone().or(chat)) {
            (false, Some(timeline)) => timeline.into_any_element(),
            _ if self.place == Place::Workshop => self.begin_here(cx),
            _ => self.greeting(cx).into_any_element(),
        };
        let ideas = (calm > 0.).then(|| match self.place {
            Place::Workshop => self.things_to_make(cx),
            _ => self.ideas(cx).into_any_element(),
        });
        let background = self.background(cx);
        let talk = div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(middle))
            .child(
                div().flex().flex_none().justify_center().px(px(24.)).child(
                    div()
                        .w_full()
                        .max_w(px(WIDTH))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(smooth_box("background").children(background))
                        .child(composer),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(16. + 240. * rise))
                    .pt(px(20.))
                    .px(px(24.))
                    .overflow_hidden()
                    .children(ideas.map(|ideas| div().opacity(calm).child(ideas))),
            );
        let main = match self.shows_jobs {
            true => self.jobs(cx).into_any_element(),
            false => talk.into_any_element(),
        };
        let room = self.room(window, cx);
        if self.place == Place::Workshop {
            let main = self.with_preview(main, room, window, cx);
            let pane = pane.child(self.toolbar(window, cx)).child(div().flex_1().min_h_0().w_full().child(main));
            return with_list(self.projects(window, cx), pane, AfterClick::Goes, window, cx);
        }
        let shows_about = self.shows_about && self.is_chat() && !self.shows_jobs;
        let beside = Beside::new("about", shows_about, ABOUT_WIDTH, LEAST, room, window, cx);
        self.is_about_over = beside.is_over();
        let this = cx.weak_entity();
        let away = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.shows_about = false;
                cx.notify();
            });
        };
        let about = beside.is_there().then(|| self.about(window, cx).into_any_element());
        let body = beside.lay(main, about, away, cx);
        pane.child(self.toolbar(window, cx)).child(div().flex_1().min_h_0().w_full().child(body))
    }
}

/// The key of the window that shows only this topic.
pub(crate) fn window_of(topic: Uuid) -> SharedString {
    format!("{}:{topic}", ASSISTANT.id).into()
}

/// One topic, for a window or a tab.
pub fn thing(topic: &str, cx: &mut App) -> Option<Thing> {
    let id = topic.parse().ok()?;
    let title = Assistant::listening(cx).read(cx).title_of(id);
    Some(thing_of(id, title.unwrap_or_default()))
}

pub(crate) fn thing_of(topic: Uuid, title: SharedString) -> Thing {
    let title = if title.is_empty() { ASSISTANT.name.into() } else { title };
    Thing::new(window_of(topic), title, ASSISTANT.icon, (760., 820.), move |window, cx| {
        keep_in(window, cx, |window, cx| Assistant::shown(Place::Topic(topic), window, cx))
    })
}
