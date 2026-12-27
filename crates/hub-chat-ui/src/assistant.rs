//! Everything the app knows about the chats with the assistant: which there are, the projects they belong to, and what the
//! assistant said without being asked. There is one of it for as long as somebody is signed in, and all windows show what
//! is in it.

use std::{
    cell::Cell,
    collections::HashSet,
    rc::{Rc, Weak},
    time::Duration,
};

use gpui_kit::{App, Context, Entity, EventEmitter, SharedString, Task, Window};
use hub_app::{
    Account, AskHub, InTab, Loaded, can_restore, failure, is_somebody_here, keep, on_ai_news, on_change, online,
    set_badges,
};
use hub_client::{
    Error,
    protocol::{
        Audience,
        ai::{
            AiEvent, AiStatus, Conversation, ConversationChange, ConversationState, Notification,
            computers::KnownComputer,
        },
        changes::DeletedBy,
        projects::{self, NewProject, Project, ProjectChange},
    },
};
use hub_views::conversations::{self, Conversations};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{ASSISTANT, deleting, news::old_news, page::window_of};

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
    pages: Vec<(InTab, Weak<Cell<InView>>)>,
    /// The chats that somebody has in front of them, as far as the hub knows.
    looked_at: Vec<Uuid>,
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
            on_ai_news(cx, |this: &mut Self, event, cx| {
                this.apply(event.clone(), cx);
                cx.emit(event.clone());
            });
            Loaded::follow(
                cx,
                projects::TOPICS,
                |this: &mut Self| &mut this.projects,
                |session| async move { session.ai().projects().await },
            );
            // One of them may have another name now.
            on_change(cx, &["devices"], |this: &mut Self, cx| this.load_computers(cx));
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
                pages: Vec::new(),
                looked_at: Vec::new(),
                _looks: looks,
            };
            this.load(cx);
            this
        })
    }

    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        self.load_news(cx);
        self.load_status(cx);
        let ai = Account::session(cx).ai();
        cx.ask(async move { ai.conversations().await }, |this, answer, cx| {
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
        match &event {
            AiEvent::Reload => {
                // The hub has forgotten it together with the last connection.
                self.looked_at.clear();
                self.load(cx);
                self.load_projects(cx);
                self.load_computers(cx);
                return;
            }
            AiEvent::ModelChosen { model } => {
                if let Loaded::Ready(status) = &mut self.status {
                    status.model = model.clone().or(status.models.first().map(|first| first.name.clone()));
                }
                cx.notify();
                // Another one may run somewhere else, and each has a usual effort of its own.
                return self.load_status(cx);
            }
            AiEvent::EffortChosen => return self.load_status(cx),
            AiEvent::ProjectsChanged => return self.load_projects(cx),
            AiEvent::ComputersChanged => return self.load_computers(cx),
            AiEvent::Notification { notification } => return self.hear(notification.clone(), cx),
            AiEvent::NotificationsRead { ids } => return self.news_read(ids, cx),
            AiEvent::Conversation { conversation } => {
                // The hub says of each computer what it is used for.
                if self.begins_or_ends(conversation) {
                    self.load_computers(cx);
                }
                self.put(conversation.clone(), cx);
            }
            AiEvent::ConversationDeleted { conversation } => {
                if let Loaded::Ready(all) = &mut self.conversations {
                    all.retain(|other| other.id != *conversation);
                }
                self.unseen.remove(conversation);
                return cx.notify();
            }
            _ => {}
        }
    }

    /// Puts a conversation where it belongs by its time.
    /// Whether something on a computer begins or ends with this.
    fn begins_or_ends(&self, now: &Conversation) -> bool {
        let works = |talk: &Conversation| talk.state == ConversationState::Working;
        let known = self.conversations.ready().and_then(|all| all.iter().find(|known| known.id == now.id));
        now.places().next().is_some()
            && known.is_none_or(|known| works(known) != works(now) || !known.places().eq(now.places()))
    }

    /// Shows who can use a computer before the hub says it too.
    pub(crate) fn computer_is_open_to(&mut self, id: Uuid, to: Audience, cx: &mut Context<Self>) {
        if let Some(known) = self.computers.ready_mut().and_then(|all| all.iter_mut().find(|known| known.id == id)) {
            known.open_to = to;
        }
        cx.notify();
    }

    pub(crate) fn put(&mut self, conversation: Conversation, cx: &mut Context<Self>) {
        let about = conversation.id;
        let is_seen = self.is_seen(InView::Chat(about), cx);
        let Loaded::Ready(all) = &mut self.conversations else { return };
        let is_waiting = conversation.state == ConversationState::Waiting;
        let is_news = conversations::put(all, conversation) && !is_seen;
        if is_news && !is_waiting {
            self.unseen.insert(about);
        }
        if is_news && self.looked_at.contains(&about) {
            self.nudge_about_chat(about, cx);
        }
        cx.notify();
    }

    // What there is

    pub(crate) fn status(&self) -> Option<&AiStatus> {
        self.status.ready()
    }

    pub(crate) fn status_now(&self) -> &Loaded<AiStatus> {
        &self.status
    }

    /// All chats and projects, with what is new in them.
    pub(crate) fn lists(&self) -> Conversations<'_> {
        Conversations {
            all: self.conversations(),
            projects: self.all_projects(),
            news: &self.news,
            unseen: &self.unseen,
        }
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

    pub(crate) fn title_of(&self, id: Uuid) -> Option<SharedString> {
        self.lists().title_of(id).map(|title| title.to_owned().into())
    }

    // Who looks

    /// A page in this tab. What it returns is where the page writes down what is in view.
    pub(crate) fn add_page(&mut self, tab: InTab) -> Rc<Cell<InView>> {
        let view = Rc::default();
        self.pages.retain(|(_, page)| page.strong_count() > 0);
        self.pages.push((tab, Rc::downgrade(&view)));
        view
    }

    /// What is in front of somebody right now: a chat, and what is open next to it.
    fn in_view(&self, cx: &App) -> Vec<InView> {
        if !is_somebody_here(cx) {
            return Vec::new();
        }
        let pages = self.pages.iter().filter(|(tab, _)| tab.is_in_front(cx));
        pages.filter_map(|(_, page)| page.upgrade()).map(|page| page.get()).collect()
    }

    pub(crate) fn is_seen(&self, what: InView, cx: &App) -> bool {
        self.in_view(cx).contains(&what)
    }

    /// Whoever comes back to a chat has seen what is new in it. And the hub sends nobody a notification about what they
    /// have in front of them, on no other device either.
    fn look(&mut self, cx: &mut Context<Self>) {
        let chats = self.in_view(cx).into_iter().filter_map(|seen| match seen {
            InView::Chat(id) => Some(id),
            _ => None,
        });
        let now: Vec<Uuid> = chats.collect();
        for id in &now {
            self.was_seen(*id, cx);
        }
        if now != self.looked_at {
            self.looked_at.clone_from(&now);
            let ai = Account::session(cx).ai();
            // Without a connection, the hub knows that nobody looks.
            online(cx, async move { ai.looks_at(&now).await }).detach();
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
            change.apply_to(known);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.change(id, &change).await }, cx).detach();
        cx.notify();
    }

    /// Deletes a chat, after a question if the assistant remembers something from it.
    pub(crate) fn ask_to_delete(&self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let memories = self.ask(async move { ai.memories(id).await }, cx);
        cx.spawn_in(window, async move |this, cx| {
            let memories = memories.await?;
            this.update_in(cx, |this, window, cx| match memories.is_empty() {
                true => this.delete(id, false, cx),
                false => {
                    let title = this.conversation(id).map(|chat| chat.title.clone()).filter(|title| !title.is_empty());
                    let title = title.unwrap_or_else(|| "New chat".into());
                    deleting::ask(id, title.into(), memories, window, cx);
                }
            })
            .ok()
        })
        .detach();
    }

    /// Undo restores the memories as well.
    pub(crate) fn delete(&mut self, id: Uuid, with_memories: bool, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        // It leaves the list on all devices when the hub says that it is gone.
        let deleted = self.ask(async move { ai.delete(id, with_memories).await }, cx);
        cx.spawn(async move |_, cx| {
            let DeletedBy { change } = deleted.await?;
            let words = if with_memories { "Chat deleted with its memories" } else { "Chat deleted" };
            cx.update(|cx| can_restore(words, change, cx));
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
            change.apply_to(known);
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
