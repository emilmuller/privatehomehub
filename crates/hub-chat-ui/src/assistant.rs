//! Everything the app knows about the chats with the assistant: which there are, the projects they belong to, and what the
//! assistant said without being asked. There is one of it for as long as somebody is signed in, and all windows show what
//! is in it.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, SharedString, Task};
use hub_app::{
    Account, InTab, Loaded, can_restore, failure, follow, is_somebody_here, keep, online, run_with, set_badges,
};
use hub_client::{
    Error,
    protocol::{
        ai::{
            AiEvent, AiStatus, Conversation, ConversationChange, ConversationKind, ConversationState, Notification,
            computers::KnownComputer,
        },
        changes::DeletedBy,
        projects::{self, NewProject, Project, ProjectChange},
    },
};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{ASSISTANT, news::old_news, page::window_of, transcript::Transcript};

pub struct Assistant {
    status: Loaded<AiStatus>,
    /// Newest first.
    conversations: Loaded<Vec<Conversation>>,
    projects: Loaded<Vec<Project>>,
    /// All of this person that the assistant can work on, this one included.
    computers: Loaded<Vec<KnownComputer>>,
    /// What the assistant said by itself, newest first.
    pub(crate) news: Vec<Notification>,
    /// Until when that was there before the app started. `None` until somebody who has just signed in here has any.
    pub(crate) old_news: Option<Timestamp>,
    /// Those that have something to read since somebody looked at them the last time.
    unseen: HashSet<Uuid>,
    /// The helpers of the assistant. What they do is in view inside the chats that they work for.
    known: HashMap<Uuid, Entity<Transcript>>,
    pages: Vec<(InTab, Weak<Cell<InView>>)>,
    /// The chat that somebody has in front of them, as far as the hub knows.
    looked_at: Option<Uuid>,
    _looks: Task<()>,
}

/// How often the app checks which chat somebody has in front of them.
const LOOKS: Duration = Duration::from_secs(1);

/// What somebody can see on a page. Every page writes it down where the assistant can read it at any time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum InView {
    #[default]
    Nothing,
    /// What the assistant said by itself.
    News,
    Chat(Uuid),
}

/// Something that was changed here did not get to the hub, in words for the person.
pub(crate) struct Trouble(pub SharedString);

impl EventEmitter<AiEvent> for Assistant {}
impl EventEmitter<Trouble> for Assistant {}

impl Assistant {
    pub fn listening(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let mut events = follow(cx, Account::session(cx).ai().events());
            let hears = cx.spawn(async move |this, cx| {
                while let Some(event) = events.recv().await {
                    let heard = this.update(cx, |this: &mut Self, cx| {
                        this.apply(event.clone(), cx);
                        cx.emit(event);
                    });
                    if heard.is_err() {
                        break;
                    }
                }
            });
            run_with(hears, cx);
            Loaded::follow(
                cx,
                projects::TOPICS,
                |this: &mut Self| &mut this.projects,
                |session| async move { session.ai().projects().await },
            );
            let looks = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LOOKS).await;
                    if this.update(cx, Self::look).is_err() {
                        return;
                    }
                }
            });
            let mut this = Self {
                status: Loaded::Loading,
                conversations: Loaded::Loading,
                projects: Loaded::Loading,
                computers: Loaded::Loading,
                news: Vec::new(),
                old_news: old_news(cx),
                unseen: HashSet::new(),
                known: HashMap::new(),
                pages: Vec::new(),
                looked_at: None,
                _looks: looks,
            };
            this.load(cx);
            this
        })
    }

    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        self.load_news(cx);
        let ai = Account::session(cx).ai();
        self.load_status(cx);
        let answer = online(cx, async move { ai.conversations().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(all) => this.conversations = Loaded::Ready(all),
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.conversations.ready().is_none() {
                            this.conversations = Loaded::Failed(words);
                        }
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn load_status(&self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.status, async move { ai.status().await });
    }

    fn load_projects(&self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.projects, async move { ai.projects().await });
    }

    fn load_computers(&self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.computers, async move { ai.computers().await });
    }

    fn apply(&mut self, event: AiEvent, cx: &mut Context<Self>) {
        let about = match &event {
            AiEvent::Reload => {
                // The hub has forgotten it together with the last connection.
                self.looked_at = None;
                self.load(cx);
                self.load_projects(cx);
                self.load_computers(cx);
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
                // Another one may run somewhere else.
                return self.load_status(cx);
            }
            AiEvent::ProjectsChanged => return self.load_projects(cx),
            AiEvent::ComputersChanged => return self.load_computers(cx),
            AiEvent::Notification { notification } => return self.hear(notification.clone(), cx),
            AiEvent::NotificationsRead { ids } => return self.news_read(ids, cx),
            AiEvent::Conversation { conversation } => {
                self.put(conversation.clone(), cx);
                conversation.id
            }
            AiEvent::ConversationDeleted { conversation } => {
                if let Loaded::Ready(all) = &mut self.conversations {
                    all.retain(|other| other.id != *conversation);
                }
                self.known.remove(conversation);
                self.unseen.remove(conversation);
                return cx.notify();
            }
            event => match conversation_of(event) {
                Some(id) => id,
                None => return,
            },
        };
        if let Some(transcript) = self.known.get(&about) {
            transcript.update(cx, |transcript, cx| transcript.apply(event, cx));
        }
    }

    /// Puts a conversation where it belongs by its time.
    pub(crate) fn put(&mut self, conversation: Conversation, cx: &mut Context<Self>) {
        let about = conversation.id;
        let is_seen = self.is_seen(InView::Chat(about), cx);
        let Loaded::Ready(all) = &mut self.conversations else { return };
        let before = all.iter().position(|other| other.id == conversation.id).map(|at| all.remove(at).state);
        let is_news = before == Some(ConversationState::Working)
            && conversation.state != ConversationState::Working
            && !is_seen
            && conversation.kind == ConversationKind::Chat;
        if is_news && conversation.state != ConversationState::Waiting {
            self.unseen.insert(conversation.id);
        }
        let place = all.partition_point(|other| other.updated_at > conversation.updated_at);
        all.insert(place, conversation);
        if let Some(chat) = self.looked_at.filter(|id| is_news && *id == about) {
            self.nudge_about_chat(chat, cx);
        }
        cx.notify();
    }

    /// A conversation to look at somewhere else than on a page of its own. It stays up to date.
    pub(crate) fn beside(&mut self, id: Uuid, cx: &mut Context<Self>) -> Entity<Transcript> {
        let make = |cx: &mut Context<Self>| {
            let transcript = cx.new(|cx| Transcript::open(id, cx));
            cx.observe(&transcript, |_, _, cx| cx.notify()).detach();
            transcript
        };
        self.known.entry(id).or_insert_with(|| make(cx)).clone()
    }

    // What there is

    pub(crate) fn status(&self) -> Option<&AiStatus> {
        self.status.ready()
    }

    pub(crate) fn status_now(&self) -> &Loaded<AiStatus> {
        &self.status
    }

    pub(crate) fn conversations(&self) -> &[Conversation] {
        self.conversations.ready().map(Vec::as_slice).unwrap_or_default()
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.conversations.ready().is_some() && !matches!(self.projects, Loaded::Loading)
    }

    pub(crate) fn conversation(&self, id: Uuid) -> Option<&Conversation> {
        self.conversations().iter().find(|one| one.id == id)
    }

    /// Whether this person has this chat. As long as nobody knows, it may be there.
    pub(crate) fn has(&self, id: Uuid) -> bool {
        self.conversations.ready().is_none_or(|all| all.iter().any(|one| one.id == id))
    }

    /// What people can find again, newest first: the chats, and the tasks that had something to say. What came in is with
    /// the other things of its kind, such as mail, so it is only here as long as it waits for an answer.
    pub(crate) fn chats(&self) -> impl Iterator<Item = &Conversation> + Clone {
        self.conversations().iter().filter(|one| !one.archived && self.is_chat(one))
    }

    pub(crate) fn archived_chats(&self) -> impl Iterator<Item = &Conversation> {
        self.conversations().iter().filter(|one| one.archived && self.is_chat(one))
    }

    fn is_chat(&self, one: &Conversation) -> bool {
        let has_spoken = || self.news.iter().any(|news| news.conversation == Some(one.id) && news.about.is_none());
        match one.kind {
            ConversationKind::Chat => true,
            ConversationKind::Task => one.asks.is_some() || has_spoken(),
            _ => false,
        }
    }

    /// All that are not put away, the newest first.
    pub(crate) fn projects(&self) -> impl Iterator<Item = &Project> {
        self.all_projects().iter().filter(|project| !project.archived)
    }

    pub(crate) fn all_projects(&self) -> &[Project] {
        self.projects.ready().map(Vec::as_slice).unwrap_or_default()
    }

    pub(crate) fn computers(&self) -> &Loaded<Vec<KnownComputer>> {
        &self.computers
    }

    pub(crate) fn computer(&self, device: Uuid) -> Option<&KnownComputer> {
        self.computers.ready()?.iter().find(|computer| computer.id == device)
    }

    pub(crate) fn project(&self, id: Uuid) -> Option<&Project> {
        self.all_projects().iter().find(|project| project.id == id)
    }

    /// The project of a chat, if it is in one that people can still open.
    pub(crate) fn project_of(&self, chat: &Conversation) -> Option<&Project> {
        self.project(chat.project?)
    }

    pub(crate) fn chats_of(&self, project: Uuid) -> impl Iterator<Item = &Conversation> {
        self.chats().filter(move |chat| chat.project == Some(project))
    }

    pub(crate) fn title_of(&self, id: Uuid) -> Option<SharedString> {
        let title = self.conversation(id)?.title.trim().to_owned();
        (!title.is_empty()).then(|| title.into())
    }

    /// Whether there is something in it that nobody has read, or a question.
    pub(crate) fn is_new(&self, chat: &Conversation) -> bool {
        let tells = |news: &Notification| !news.read && news.conversation == Some(chat.id);
        self.unseen.contains(&chat.id) || self.news.iter().any(tells)
    }

    /// The conversation that most deserves a look: one with a question, or else one the assistant is working on.
    pub fn at_hand(&self) -> Option<&Conversation> {
        // What it noticed by itself stands between everything else that people may look at when they like.
        let is_quiet = |kind| matches!(kind, ConversationKind::Helper | ConversationKind::Idea);
        let all = self.conversations().iter().filter(|other| !other.archived && !is_quiet(other.kind));
        let first = |state| all.clone().find(|one| one.state == state);
        first(ConversationState::Waiting).or_else(|| first(ConversationState::Working))
    }

    /// The chats with a question or an answer that nobody has seen, newest first.
    pub(crate) fn waiting(&self) -> impl Iterator<Item = &Conversation> {
        let waits = |chat: &&Conversation| {
            let asks = chat.state == ConversationState::Waiting;
            chat.kind == ConversationKind::Chat && !chat.archived && (asks || self.unseen.contains(&chat.id))
        };
        self.conversations().iter().filter(waits)
    }

    // Who looks

    /// A page in this tab. What it returns is where the page writes down what is in view.
    pub(crate) fn add_page(&mut self, tab: InTab) -> Rc<Cell<InView>> {
        let view = Rc::default();
        self.pages.retain(|(_, page)| page.strong_count() > 0);
        self.pages.push((tab, Rc::downgrade(&view)));
        view
    }

    /// What is in front of somebody right now.
    fn in_view(&self, cx: &App) -> InView {
        let mut pages = self.pages.iter().filter(|(tab, _)| tab.is_in_front(cx));
        let seen = pages.find_map(|(_, page)| page.upgrade()).map(|page| page.get());
        seen.filter(|_| is_somebody_here(cx)).unwrap_or_default()
    }

    pub(crate) fn is_seen(&self, what: InView, cx: &App) -> bool {
        self.in_view(cx) == what
    }

    /// Whoever comes back to a chat has seen what is new in it. And the hub sends nobody a notification about what they
    /// have in front of them, on no other device either.
    fn look(&mut self, cx: &mut Context<Self>) {
        let now = match self.in_view(cx) {
            InView::Chat(id) => Some(id),
            _ => None,
        };
        if let Some(id) = now {
            self.was_seen(id, cx);
        }
        if now != self.looked_at {
            self.looked_at = now;
            let ai = Account::session(cx).ai();
            // Without a connection, the hub knows that nobody looks.
            online(cx, async move { ai.looks_at(now).await }).detach();
        }
    }

    /// Somebody looks at it.
    pub(crate) fn was_seen(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.read_about(id, cx);
        if self.unseen.remove(&id) {
            cx.notify();
        }
    }

    pub(crate) fn count(&self, cx: &mut Context<Self>) {
        let new = self.news.iter().filter(|news| !news.read);
        set_badges(ASSISTANT.id, new.map(|news| (news.conversation.map(window_of), 1)), cx);
    }

    // What people do with it

    /// Says what went wrong where somebody looks.
    pub(crate) fn fails(&self, words: SharedString, cx: &mut Context<Self>) {
        cx.emit(Trouble(words));
    }

    /// Asks the hub to change something, and says so where somebody looks if it did not work. What is different then comes
    /// back as news from there.
    fn ask<T: Send + 'static>(
        &self,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Option<T>> {
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let error = match answer.await {
                Ok(done) => return Some(done),
                Err(error) => error,
            };
            let _ = this.update(cx, |this, cx| {
                let words = failure(&error, cx);
                cx.emit(Trouble(words));
                // What was shown ahead of the hub may not be true.
                this.load(cx);
                this.load_projects(cx);
            });
            None
        })
    }

    pub(crate) fn change(&mut self, id: Uuid, change: ConversationChange, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.conversations
            && let Some(known) = all.iter_mut().find(|one| one.id == id)
        {
            if let Some(title) = &change.title {
                known.title.clone_from(title);
            }
            if let Some(archived) = change.archived {
                known.archived = archived;
            }
            if let Some(project) = change.project {
                known.project = Some(project).filter(|project| !project.is_nil());
            }
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.change(id, &change).await }, cx).detach();
        cx.notify();
    }

    pub(crate) fn delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        // It leaves the list on all devices when the hub says that it is gone.
        let deleted = self.ask(async move { ai.delete(id).await }, cx);
        cx.spawn(async move |_, cx| {
            let DeletedBy { change } = deleted.await?;
            cx.update(|cx| can_restore("Chat deleted", change, cx));
            Some(())
        })
        .detach();
    }

    pub(crate) fn make_project(&self, new: NewProject, cx: &mut Context<Self>) -> Task<Option<Project>> {
        let ai = Account::session(cx).ai();
        let made = self.ask(async move { ai.make_project(&new).await }, cx);
        cx.spawn(async move |this, cx| {
            let project = made.await?;
            this.update(cx, |this, cx| {
                // The news of it can be later than whoever wants to see it.
                if let Loaded::Ready(all) = &mut this.projects
                    && all.iter().all(|other| other.id != project.id)
                {
                    all.insert(0, project.clone());
                }
                cx.notify();
            })
            .ok()?;
            Some(project)
        })
    }

    pub(crate) fn change_project(&mut self, id: Uuid, change: ProjectChange, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.projects
            && let Some(known) = all.iter_mut().find(|project| project.id == id)
        {
            let ProjectChange { name, icon, about, private, computer, archived } = change.clone();
            known.name = name.unwrap_or(std::mem::take(&mut known.name));
            known.icon = icon.unwrap_or(std::mem::take(&mut known.icon));
            known.about = about.unwrap_or(std::mem::take(&mut known.about));
            known.private = private.unwrap_or(known.private);
            known.archived = archived.unwrap_or(known.archived);
            if let Some(computer) = computer {
                known.computer = Some(computer).filter(|computer| !computer.folder.is_empty());
            }
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.change_project(id, &change).await }, cx).detach();
        cx.notify();
    }

    pub(crate) fn remove_project(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let deleted = self.ask(async move { ai.remove_project(id).await }, cx);
        cx.spawn(async move |_, cx| {
            let DeletedBy { change } = deleted.await?;
            cx.update(|cx| can_restore("Project deleted", change, cx));
            Some(())
        })
        .detach();
    }
}

/// The conversation that an event is about, if it is about what goes on in one.
pub(crate) fn conversation_of(event: &AiEvent) -> Option<Uuid> {
    match event {
        AiEvent::Conversation { conversation } => Some(conversation.id),
        AiEvent::Queued { conversation, .. }
        | AiEvent::Entry { conversation, .. }
        | AiEvent::Thinking { conversation, .. }
        | AiEvent::Text { conversation, .. }
        | AiEvent::DraftDropped { conversation }
        | AiEvent::CallDone { conversation, .. } => Some(*conversation),
        AiEvent::Call { call } => Some(call.conversation),
        AiEvent::Command { command } => Some(command.conversation),
        _ => None,
    }
}
