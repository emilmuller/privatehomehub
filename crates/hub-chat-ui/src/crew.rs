//! Who works on something together right now, as the hub says it: a chat with its helpers, or all chats in which the
//! assistant does something. Everything that shows them shares one of these.

use std::time::Duration;

use gpui_kit::{Context, SharedString};
use hub_app::{Account, Loaded, failure, online};
use hub_client::protocol::ai::{
    AiEvent, Conversation, ConversationKind,
    team::{Member, Team},
};
use hub_tasks::Instant;
use hub_views::{conversation::conversation_of, team};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::assistant::{Assistant, Trouble};

/// Several things mostly happen at once, and then it is enough to ask the hub about them once.
const PAUSE: Duration = Duration::from_millis(250);
/// Times are in whole seconds. What is drawn on a line of time can be finer.
const SECOND: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    /// A chat, with those that help it.
    Chat(Uuid),
    /// All chats with work that goes on or has just ended.
    Everything,
}

pub struct Crew {
    pub about: About,
    teams: Loaded<Vec<Team>>,
    /// When the hub said so. What goes on has done that for longer since then.
    at: Instant,
    is_asking: bool,
    /// Something has happened since the hub was asked.
    is_due: bool,
    is_ticking: bool,
    /// How often those who show it want to draw it again.
    pace: Duration,
}

/// Whether this one works for that chat.
pub fn helps(one: &Conversation, chat: Uuid) -> bool {
    one.kind == ConversationKind::Helper && one.parent == Some(chat)
}

impl Crew {
    pub fn new(about: About, cx: &mut Context<Self>) -> Self {
        let assistant = Assistant::listening(cx);
        cx.subscribe(&assistant, |this, _, event: &AiEvent, cx| {
            if this.is_about(event) {
                this.load(cx);
            }
        })
        .detach();
        let mut this = Self {
            about,
            teams: Loaded::Loading,
            at: Instant::now(),
            is_asking: false,
            is_due: false,
            is_ticking: false,
            pace: SECOND,
        };
        this.load(cx);
        this
    }

    pub fn teams(&self) -> &Loaded<Vec<Team>> {
        &self.teams
    }

    pub fn all(&self) -> &[Team] {
        self.teams.ready().map(Vec::as_slice).unwrap_or_default()
    }

    /// The chat and those that help it, or wrote to it.
    pub fn team(&self) -> Option<&Team> {
        self.all().first().filter(|team| team.members.len() > 1)
    }

    pub fn member(&self, id: Uuid) -> Option<&Member> {
        self.all().iter().flat_map(|team| &team.members).find(|member| member.is.conversation.id == id)
    }

    pub fn is_busy(&self) -> bool {
        self.all().iter().any(team::is_busy)
    }

    /// The time on the clock of the hub, which all times here are from.
    pub fn now(&self) -> Timestamp {
        let said = self.all().iter().map(|team| team.now).max();
        said.map_or_else(Timestamp::now, |said| said + self.since())
    }

    fn since(&self) -> SignedDuration {
        SignedDuration::try_from(self.at.elapsed()).unwrap_or_default()
    }

    /// How long one of them has worked until now, in milliseconds.
    pub fn worked(&self, member: &Member) -> u64 {
        let is_working = member.is.is_busy() && member.spans.last().is_some_and(|span| span.until.is_none());
        member.is.milliseconds + if is_working { self.at.elapsed().as_millis() as u64 } else { 0 }
    }

    /// Whoever draws it finer than in seconds says how often, each time.
    pub fn keep_pace(&mut self, pace: Duration) {
        self.pace = self.pace.min(pace);
    }

    fn is_about(&self, event: &AiEvent) -> bool {
        let is_there = |id: Uuid| match self.about {
            About::Chat(chat) => chat == id || self.member(id).is_some(),
            About::Everything => true,
        };
        match event {
            AiEvent::Reload => true,
            AiEvent::Conversation { conversation } => {
                is_there(conversation.id) || matches!(self.about, About::Chat(chat) if helps(conversation, chat))
            }
            AiEvent::ConversationDeleted { conversation } => is_there(*conversation),
            // Nothing of it changes with the words of an answer.
            AiEvent::Replaced { .. } | AiEvent::Call { .. } | AiEvent::CallDone { .. } | AiEvent::Entry { .. } => {
                conversation_of(event).is_some_and(is_there)
            }
            _ => false,
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.is_due = true;
        if std::mem::replace(&mut self.is_asking, true) {
            return;
        }
        let about = self.about;
        cx.spawn(async move |this, cx| {
            loop {
                let asked = this.update(cx, |this, cx| {
                    this.is_due = false;
                    let ai = Account::session(cx).ai();
                    online(cx, async move {
                        match about {
                            About::Chat(chat) => ai.team(chat).await.map(|team| vec![team]),
                            About::Everything => ai.at_work().await,
                        }
                    })
                });
                let Ok(answer) = asked else { return };
                let answer = answer.await;
                let told = this.update(cx, |this, cx| {
                    match answer {
                        Ok(teams) => {
                            this.teams = Loaded::Ready(teams);
                            this.at = Instant::now();
                            this.tick(cx);
                        }
                        // What is there stays when the hub is away for a moment. It says so elsewhere.
                        Err(error) if this.teams.ready().is_none() => {
                            this.teams = Loaded::Failed(failure(&error, cx));
                        }
                        Err(_) => {}
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
                cx.background_executor().timer(PAUSE).await;
                let goes_on = this.update(cx, |this, _| {
                    this.is_asking = this.is_due;
                    this.is_due
                });
                if !matches!(goes_on, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Draws it again and again for as long as something goes on.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if !self.is_busy() || std::mem::replace(&mut self.is_ticking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(pace) = this.read_with(cx, |this, _| this.pace) else { return };
                cx.background_executor().timer(pace).await;
                let goes_on = this.update(cx, |this, cx| {
                    this.pace = SECOND;
                    this.is_ticking = this.is_busy();
                    cx.notify();
                    this.is_ticking
                });
                if !matches!(goes_on, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn stop(&self, id: Uuid, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.stop(id).await });
        let assistant = Assistant::listening(cx);
        cx.spawn(async move |_, cx| {
            if let Err(error) = answer.await {
                assistant.update(cx, |_, cx| {
                    let words: SharedString = failure(&error, cx);
                    cx.emit(Trouble(words));
                });
            }
        })
        .detach();
    }
}
