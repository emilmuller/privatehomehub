//! What people say to each other, as far as the AI may read it, and how it passes something on.
//!
//! Chats are end-to-end encrypted. The AI can only read those that it is a member of, and it shows somebody only those
//! that they are in too, from when they came in. To somebody who shares no such chat, it speaks in their own conversation
//! with it.

use std::sync::{Arc, OnceLock, Weak};

use anyhow::Context;
use bytes::Bytes;
use futures::future::BoxFuture;
use hub_ai::{Part, Reply, Stop, ToolCall, Usage};
use hub_protocol::ai::{AiEvent, Effects};
use hub_words::shortened;
use jiff::Timestamp;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    Agents, FAMILY, Inner,
    account::{Account, WorksFor},
    books::{Body, Books},
    finds::CONVERSATIONS,
    happenings,
    secrecy::Secrecy,
    show, tools,
};

/// A chat that both the AI and the person it works for are in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedChat {
    pub id: Uuid,
    /// The name of the group, or of the other person.
    pub title: String,
    pub is_group: bool,
    /// Everybody else in it, except for the AI.
    pub others: Vec<String>,
    /// Somebody in it does not live here.
    pub has_guests: bool,
    /// The oldest first.
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub at: Timestamp,
    pub text: String,
}

/// Who a file from a chat is for. They only get what was sent since they came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listener {
    /// Somebody at home, in any chat that both they and the AI are in.
    Account(Uuid),
    /// Everybody who is in this chat.
    Everyone { chat: Uuid },
}

/// A file that somebody sent in a chat. The hub keeps it sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentFile {
    pub chat: Uuid,
    pub id: Uuid,
    pub key: hub_protocol::Bytes,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub by: String,
    /// Somebody from another home sent it.
    pub is_from_a_guest: bool,
    pub at: Timestamp,
    /// Where a small JPEG of it is, and its key.
    pub small: Option<(Uuid, hub_protocol::Bytes)>,
}

impl SentFile {
    pub fn preview(&self) -> Option<Self> {
        let (id, key) = self.small.clone()?;
        Some(Self { id, key, mime: "image/jpeg".into(), size: 0, small: None, ..self.clone() })
    }
}

/// Somebody who has an account here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
    pub account: Uuid,
    pub person: Uuid,
    pub name: String,
}

/// What somebody at home is asked, and where the answer goes.
pub struct Question {
    pub choices: Vec<String>,
    /// The conversation that waits for it.
    pub asked_from: Uuid,
    /// What wakes it up.
    pub schedule: Uuid,
}

/// The part of the hub that opens and seals letters for the AI.
pub trait Chats: Send + Sync {
    /// Without those that are locked for a child.
    fn shared_with(&self, account: Uuid) -> BoxFuture<'_, Vec<SharedChat>>;

    fn neighbours(&self) -> Vec<Neighbour>;

    /// Says something as the AI. It arrives as soon as everybody's devices can be reached.
    fn say(&self, chat: Uuid, text: String) -> anyhow::Result<()>;

    /// A file by its id, if it is for them.
    fn sent(&self, to: Listener, id: Uuid) -> BoxFuture<'_, Option<SentFile>>;

    /// What is in it. It has to fit into memory.
    fn fetch(&self, file: &SentFile) -> BoxFuture<'_, anyhow::Result<Bytes>>;
}

/// The way from one account to others. Empty until the hub has started.
#[derive(Default)]
pub struct Post {
    chats: OnceLock<Arc<dyn Chats>>,
    agents: OnceLock<Weak<Inner>>,
}

impl Post {
    pub fn chats(&self) -> Option<&dyn Chats> {
        self.chats.get().map(|chats| &**chats)
    }

    fn agents(&self) -> anyhow::Result<Agents> {
        Ok(Agents(self.agents.get().and_then(Weak::upgrade).context("The hub is being switched off")?))
    }

    /// The AI of the household. None as long as there is no AI, or the hub has not started.
    pub async fn keeper(&self) -> Option<Arc<Account>> {
        let agents = self.agents().ok().filter(Agents::is_ready)?;
        agents.keeper().await.inspect_err(|error| tracing::warn!("The AI of the household is missing: {error:#}")).ok()
    }

    /// Everyone at home whose apps may listen.
    pub fn emit_to_everyone(&self, event: &AiEvent) {
        self.people().iter().for_each(|account| account.emit(event.clone()));
    }

    /// Everyone at home whose AI is in use.
    pub fn people(&self) -> Vec<Arc<Account>> {
        let mut accounts = self.agents().map(|agents| agents.opened()).unwrap_or_default();
        accounts.retain(|account| matches!(account.works_for, WorksFor::Person { .. }));
        accounts
    }

    /// Those at home who are called on, or everyone if nobody is.
    pub async fn accounts_of(&self, who: &[Uuid]) -> anyhow::Result<Vec<Arc<Account>>> {
        let agents = self.agents()?;
        let everyone = self.chats().context("The chats aren't open yet")?.neighbours();
        let mut accounts = Vec::new();
        for one in everyone.into_iter().filter(|one| who.is_empty() || who.contains(&one.person)) {
            accounts.push(agents.account(one.account, one.person).await?);
        }
        Ok(accounts)
    }

    /// Tells somebody at home something in their own conversation with the AI, or asks them.
    ///
    /// The answer to a question goes to whoever asked as it is, without a model that knows what else there is about the
    /// person who answers.
    pub async fn pass_on(
        &self,
        asker: &Account,
        from: &str,
        to: &Neighbour,
        text: &str,
        question: Option<Question>,
    ) -> anyhow::Result<()> {
        let user = match asker.works_for {
            WorksFor::Person { user, .. } => user,
            WorksFor::Home => FAMILY,
            WorksFor::Chat(_) => anyhow::bail!("A chat asks the people who are in it"),
            WorksFor::Group(_) => anyhow::bail!("Whoever keeps a wiki asks nobody"),
        };
        let account = self.agents()?.account(to.account, to.person).await?;
        let notice = match &question {
            Some(_) if user == FAMILY => "The assistant needs to know this for the household".into(),
            None if user == FAMILY => "The assistant noticed this for the household".into(),
            Some(_) => format!("{from} would like to know something. What you answer goes to {from}"),
            None => format!("{from} asked the assistant to tell you this"),
        };
        let reply = |part| Body::Ai {
            reply: Reply { parts: vec![part], stop: Stop::Done, usage: Usage::default(), original: None },
            made: None,
        };
        let title = format!("From {from}");
        let mut tx = account.books.pool.begin().await?;
        let before = match &question {
            Some(question) => asked_before(&mut tx, user, question.asked_from).await?,
            None => None,
        };
        let (talk, head) = match before {
            Some(before) => before,
            None => {
                let id: Uuid =
                    sqlx::query_scalar("insert into conversations (title, private) values ($1, true) returning id")
                        .bind(&title)
                        .fetch_one(&mut *tx)
                        .await?;
                (id, None)
            }
        };
        let mut bodies = vec![Body::Notice { text: notice, note: String::new(), effects: Effects::default() }];
        if let Some(Question { choices, asked_from, schedule }) = question {
            let id = Uuid::now_v7();
            let input = json!({ "question": text, "choices": choices });
            let call = ToolCall { id: format!("call_{}", id.simple()), name: tools::ANSWER_FOR.into(), input };
            bodies.push(reply(Part::Call(call.clone())));
            sqlx::query(
                "insert into asked (conversation_id, account, asked_from, schedule, name) values ($1, $2, $3, $4, $5)
                 on conflict (conversation_id) do update set schedule = excluded.schedule, name = excluded.name",
            )
            .bind(talk)
            .bind(user)
            .bind(asked_from)
            .bind(schedule)
            .bind(from)
            .execute(&mut *tx)
            .await?;
            Books::add_call(&mut tx, talk, 0, &call).await?;
            sqlx::query("insert into runs (conversation_id, origin) values ($1, 'schedule')")
                .bind(talk)
                .execute(&mut *tx)
                .await?;
            sqlx::query("update conversations set state = 'working' where id = $1")
                .bind(talk)
                .execute(&mut *tx)
                .await?;
        } else {
            bodies.push(reply(Part::Text { text: text.into() }));
        }
        let has_question = matches!(bodies.last(), Some(Body::Ai { reply, .. }) if reply.calls().next().is_some());
        let entries = Books::append(&mut tx, talk, head, bodies).await?;
        tx.commit().await?;

        if let Some(talk) = account.books.talk(talk).await? {
            account.show(talk.shown);
        }
        for entry in entries.iter().filter_map(show::entry) {
            account.emit(AiEvent::Entry { conversation: talk, entry });
        }
        account.changed(CONVERSATIONS, talk);
        if has_question {
            // Whoever works on it finds the question, and asks it.
            account.nudge(talk);
        } else {
            account.point_to(talk, &title, &shortened(text, 240), true).await?;
        }
        Ok(())
    }

    /// Somebody has answered a question that came from another person at home. Returns the name of that person, and whether
    /// they still wait for it.
    pub async fn answer(&self, account: &Account, talk: Uuid, text: &str) -> anyhow::Result<(String, bool)> {
        let asked: Option<(Uuid, Uuid, String)> =
            sqlx::query_as("select account, schedule, name from asked where conversation_id = $1")
                .bind(talk)
                .fetch_optional(&account.books.pool)
                .await?;
        let (user, schedule, name) = asked.context("Nobody else has asked this")?;
        let agents = self.agents()?;
        let asker = if user == FAMILY {
            agents.keeper().await?
        } else {
            let all = agents.0.shared.post.chats().context("The chats aren't open yet")?.neighbours();
            let Some(to) = all.into_iter().find(|neighbour| neighbour.account == user) else {
                return Ok((name, false));
            };
            agents.account(to.account, to.person).await?
        };
        let me = screen_name(account).await?;
        // What people say to each other is private to them.
        let still_waits = happenings::tell(&asker, schedule, &format!("{me}: {text}"), &Secrecy::Own).await?;
        Ok((name, still_waits))
    }
}

async fn screen_name(account: &Account) -> anyhow::Result<String> {
    Ok(match account.works_for {
        WorksFor::Person { person, .. } => {
            account.home.home.person(person).await?.map(|person| person.name).unwrap_or_default()
        }
        WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => String::new(),
    })
}

/// The conversation in which the same one asked before, unless something else goes on there. So a question and what
/// somebody asks because of the answer stand together.
async fn asked_before(
    connection: &mut PgConnection,
    user: Uuid,
    asked_from: Uuid,
) -> sqlx::Result<Option<(Uuid, Option<Uuid>)>> {
    sqlx::query_as(
        "select c.id, c.head_id from asked a join conversations c on c.id = a.conversation_id
         where a.account = $1 and a.asked_from = $2 and c.state = 'idle' and not c.archived
         order by c.updated_at desc limit 1",
    )
    .bind(user)
    .bind(asked_from)
    .fetch_optional(connection)
    .await
}

impl Agents {
    /// What is said in a voice message. `None` if the hub does not transcribe.
    pub async fn words_in(&self, name: &str, mime: &str, content: Bytes) -> anyhow::Result<Option<String>> {
        Ok(self.0.shared.files.words_in(name, mime, content).await?)
    }

    /// Lets the AI take part in what people say to each other. For when the hub starts.
    pub fn join(&self, chats: Arc<dyn Chats>) {
        let post = &self.0.shared.post;
        let is_first = post.chats.set(chats).is_ok() && post.agents.set(Arc::downgrade(&self.0)).is_ok();
        debug_assert!(is_first, "there is only one post");
    }
}
