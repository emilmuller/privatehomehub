//! The harness's own database about one account. Whatever happens is written here first and shown afterwards, so
//! that the AI can go on exactly where it was when the hub is restarted.

use std::collections::{BTreeMap, HashMap};

use hub_ai::{Reply, ToolCall, ToolDefinition};
use hub_postgres::AccountDatabase;
use hub_protocol::{
    Era,
    access::Saved,
    activity::Sent,
    ai::{
        AiEffort, AiUse, Computer, Content, Conversation, ConversationKind, ConversationState, Effects, Made,
        Notification, RunsOn, WaitsFor,
        computer::{FileChange, Picture, Rules},
        handling::CameFrom,
        record::{Kept, Record},
    },
    screens::Keep,
    wiki::Topic,
};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sqlx::{AssertSqlSafe, FromRow, PgConnection, PgExecutor, PgPool, types::Json};
use uuid::Uuid;

use crate::{previews::Planned, secrecy::Secrecy, tools};

type Result<T> = sqlx::Result<T>;

#[derive(Clone)]
pub struct Books {
    pub pool: PgPool,
}

/// Who a piece of work is for. People get answers no matter what, everything else has a limit per day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Person,
    Schedule,
}

/// One step of a conversation, as it is stored.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    /// The instructions and tools from here on. Not shown to people.
    Setup { system: String, tools: Vec<ToolDefinition> },
    Person {
        content: Vec<Content>,
        /// What the hub adds for the AI, such as the time.
        note: String,
        /// See [`hub_protocol::ai::NewMessage::pressed`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pressed: Option<String>,
    },
    Notice {
        text: String,
        note: String,
        /// Of the helper that this is the report of.
        #[serde(default, skip_serializing_if = "Effects::is_empty")]
        effects: Effects,
        /// The conversation in which the AI wrote it. None if it is from the hub.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        written_by: Option<Uuid>,
    },
    /// What the AI should have in mind, by topic. A later one replaces the topics it contains. Not shown to people.
    Background { topics: Vec<(String, String)> },
    Ai {
        reply: Reply,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        made: Option<Made>,
    },
    Result {
        call: String,
        name: String,
        output: String,
        failed: bool,
        #[serde(flatten)]
        extras: Extras,
    },
    /// Replaces everything before `keeps_from` for the AI.
    Summary { text: String, keeps_from: Option<Uuid> },
    /// After a pause the provider remembers nothing and reads everything again. From here on the AI sees everything
    /// before `keeps_from` without the details of its steps, and what it thought before this entry is gone. Not shown
    /// to people.
    Pause { keeps_from: Uuid },
}

/// What a result can have besides its text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Extras {
    /// The AI sees them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
    /// Only people see these. The AI knows what it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<FileChange>,
    /// What a project wants for the file that it was about. They become a part of the conversation with the result, unless
    /// they are in there already.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rules>,
    /// Where those files are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_on: Option<Computer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_on: Option<RunsOn>,
    /// The letter it is about, which people see with what the hub would add because of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper: Option<Uuid>,
    /// What the call did on the way. The AI only gets the result.
    #[serde(default, skip_serializing_if = "Record::is_empty")]
    pub record: Record,
    /// What left the home with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<Sent>,
    /// What it changed, see [`hub_home::changes`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deed: Option<Uuid>,
    /// What it saved, changed or deleted in the hub, and who could see that right afterwards.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved: Vec<Saved>,
    /// What the person said yes to before it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed: Option<String>,
    /// The versions of elements that may save what this hands them, see [`hub_protocol::screens::Shares`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<Uuid>,
}

impl Body {
    /// What only the hub says.
    pub fn from_the_hub(text: String, note: String) -> Self {
        Self::Notice { text, note, effects: Effects::default(), written_by: None }
    }

    /// What search looks at.
    pub fn text(&self) -> String {
        match self {
            Self::Person { content, .. } => text_of(content),
            Self::Ai { reply, .. } => said(reply),
            // Results are often copies of data that lives elsewhere, and summaries repeat what was said.
            Self::Setup { .. }
            | Self::Background { .. }
            | Self::Notice { .. }
            | Self::Result { .. }
            | Self::Summary { .. }
            | Self::Pause { .. } => String::new(),
        }
    }
}

/// As JSON for PostgreSQL, which cannot keep a text with the NUL character in it. Code that has `\u0000` written out stays as
/// it is.
fn without_nul(what: &impl Serialize) -> Result<String> {
    fn clean(value: &mut Value) {
        match value {
            Value::String(text) => text.retain(|letter| letter != '\0'),
            Value::Array(all) => all.iter_mut().for_each(clean),
            Value::Object(all) => all.values_mut().for_each(clean),
            _ => {}
        }
    }
    let wrong = |error: serde_json::Error| sqlx::Error::Encode(error.into());
    let text = serde_json::to_string(what).map_err(wrong)?;
    if !text.contains("\\u0000") {
        return Ok(text);
    }
    let mut value = serde_json::to_value(what).map_err(wrong)?;
    clean(&mut value);
    Ok(value.to_string())
}

/// The words of an answer, with those and the titles of the pieces in it.
pub fn said(reply: &Reply) -> String {
    let shown = reply
        .calls()
        .flat_map(|call| [tools::shown_words(&call.name, &call.input), tools::shown_title(&call.name, &call.input)]);
    let shown = shown.flatten().map(str::to_owned);
    let all: Vec<_> = std::iter::once(reply.text()).chain(shown).filter(|text| !text.trim().is_empty()).collect();
    all.join("\n\n")
}

/// What somebody said, with the names of the files that came with it.
pub fn text_of(content: &[Content]) -> String {
    let texts = content.iter().filter_map(|content| match content {
        Content::Text { text } => Some(text.as_str()),
        Content::File { name, .. } => Some(name.as_str()),
        Content::Image { .. } => None,
    });
    texts.collect::<Vec<_>>().join("\n\n")
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: Uuid,
    pub created_at: Timestamp,
    pub body: Body,
}

#[derive(Debug, Clone)]
pub struct Talk {
    pub shown: Conversation,
    pub head: Option<Uuid>,
    /// Who may know everything that is in it.
    pub secrecy: Secrecy,
    /// Whether everything that its task sends to someone waits for a yes, also where that is allowed for good.
    pub asks_first: bool,
    /// The task that this is a part of. Unlike [`Conversation::task`], also for a helper.
    pub for_task: Option<Uuid>,
    /// The kinds of things that its task is about.
    pub about: Vec<String>,
    /// Its project is a folder on a computer, and this conversation is about what lies there. Others can also have a
    /// [`Computer`], for what they make on the way.
    pub is_in_a_folder: bool,
    /// The person has more than one computer that it can work on.
    pub has_choice: bool,
    /// The device that somebody last wrote on.
    pub written_on: Option<Uuid>,
    /// The tools that its task needed the last times.
    pub used: Vec<String>,
    /// Where something came in that it is about, see [`crate::handling`].
    pub source: Option<Topic>,
    /// Something from outside is the reason for it, such as a mail, also if it only goes on with what such a conversation
    /// began. Then the AI may do less without a yes, see [`crate::tools`].
    pub from_outside: bool,
    /// It is a helper that begins with everything of the conversation that it works for, until this entry of it.
    pub knows_until: Option<Uuid>,
}

impl Talk {
    /// One that is not written down here, because what is done happens somewhere else: in the app of somebody else, or with
    /// a press on a page. Tools expect a conversation.
    pub fn elsewhere(secrecy: Secrecy) -> Self {
        let now = Timestamp::now();
        let shown = Conversation {
            id: Uuid::nil(),
            title: String::new(),
            kind: ConversationKind::Chat,
            parent: None,
            state: ConversationState::Working,
            problem: None,
            asks: None,
            model: None,
            effort: None,
            project: None,
            computer: None,
            also_on: vec![],
            calls: vec![],
            task: None,
            archived: false,
            created_at: now,
            updated_at: now,
        };
        Self {
            source: None,
            from_outside: false,
            knows_until: None,
            shown,
            head: None,
            secrecy,
            asks_first: false,
            for_task: None,
            about: vec![],
            used: vec![],
            is_in_a_folder: false,
            has_choice: false,
            written_on: None,
        }
    }

    /// Whether this is one time that a task does its work.
    pub fn is_run(&self) -> bool {
        self.shown.task.is_some() && self.shown.parent.is_some()
    }

    /// The conversation that what happens here belongs to. What a helper does belongs to the one it works for, because
    /// that is where people look for it.
    pub fn whole(&self) -> Uuid {
        let is_helper = self.shown.kind == ConversationKind::Helper;
        self.shown.parent.filter(|_| is_helper).unwrap_or(self.shown.id)
    }
}

#[derive(FromRow)]
struct TalkRow {
    id: Uuid,
    kind: String,
    parent_id: Option<Uuid>,
    task: Option<Uuid>,
    for_task: Option<Uuid>,
    calls: Vec<String>,
    title: String,
    model: Option<String>,
    effort: Option<String>,
    project_id: Option<Uuid>,
    /// Of the project.
    computer: Option<Json<Computer>>,
    also_in_project: Option<Json<Vec<Computer>>>,
    /// Its own.
    workspace: Option<Json<Computer>>,
    also_on: Json<Vec<Computer>>,
    mainly_on: Option<Uuid>,
    has_choice: bool,
    written_on: Option<Uuid>,
    state: String,
    problem: Option<String>,
    asks: Option<String>,
    head_id: Option<Uuid>,
    private: bool,
    groups: Vec<Uuid>,
    archived: bool,
    created_at: SqlTimestamp,
    updated_at: SqlTimestamp,
    asks_first: bool,
    about: Vec<String>,
    used: Vec<String>,
    source: Option<Json<Topic>>,
    from_outside: bool,
    knows_until: Option<Uuid>,
}

impl From<TalkRow> for Talk {
    fn from(row: TalkRow) -> Self {
        let is_in_a_folder = row.computer.is_some();
        // The project decides everything about where it works, or nothing. Only which place comes first is up to the
        // conversation.
        let (main, also_on) = if is_in_a_folder {
            (row.computer, row.also_in_project.unwrap_or_default())
        } else {
            (row.workspace, row.also_on)
        };
        let mut places: Vec<_> = main.into_iter().map(|main| main.0).chain(also_on.0).collect();
        if let Some(first) = places.iter().position(|place| Some(place.device_id) == row.mainly_on) {
            places[..=first].rotate_right(1);
        }
        let mut places = places.into_iter();
        Self {
            shown: Conversation {
                id: row.id,
                title: row.title,
                kind: from_word(&row.kind).unwrap_or(ConversationKind::Chat),
                parent: row.parent_id,
                task: row.task,
                calls: row.calls,
                state: from_word(&row.state).unwrap_or(ConversationState::Idle),
                problem: row.problem,
                asks: row.asks,
                model: row.model,
                effort: row.effort.as_deref().and_then(from_word),
                project: row.project_id,
                computer: places.next(),
                also_on: places.collect(),
                archived: row.archived,
                created_at: row.created_at.to_jiff(),
                updated_at: row.updated_at.to_jiff(),
            },
            head: row.head_id,
            secrecy: Secrecy::read(row.private, row.groups),
            asks_first: row.asks_first,
            for_task: row.for_task,
            about: row.about,
            is_in_a_folder,
            has_choice: row.has_choice,
            written_on: row.written_on,
            used: row.used,
            source: row.source.map(|source| source.0),
            from_outside: row.from_outside,
            knows_until: row.knows_until,
        }
    }
}

/// What a helper starts out with.
pub struct NewHelper<'a> {
    pub title: &'a str,
    pub model: &'a str,
    pub effort: AiEffort,
    pub project: Option<Uuid>,
    pub secrecy: &'a Secrecy,
    /// See [`Talk::knows_until`].
    pub knows_until: Option<Uuid>,
}

/// How much was done in a conversation.
#[derive(Debug, Clone, Default, FromRow)]
pub struct HelperWork {
    id: Uuid,
    pub steps: i64,
    pub milliseconds: i64,
    pub dollars: f64,
    pub was_stopped: bool,
}

#[derive(Debug, Clone, FromRow)]
pub struct Run {
    pub id: Uuid,
    origin: String,
    state: String,
    pub stop: bool,
    pub steps: i32,
    pub failures: i32,
    #[sqlx(try_from = "Option<SqlTimestamp>")]
    pub retry_at: RetryAt,
    #[sqlx(try_from = "SqlTimestamp")]
    pub started_at: Timestamp,
}

#[derive(Debug, Clone, Copy)]
pub struct RetryAt(pub Option<Timestamp>);

impl From<Option<SqlTimestamp>> for RetryAt {
    fn from(at: Option<SqlTimestamp>) -> Self {
        Self(at.map(|at| at.to_jiff()))
    }
}

impl Run {
    pub fn origin(&self) -> Origin {
        from_word(&self.origin).unwrap_or(Origin::Schedule)
    }

    pub fn is_waiting(&self) -> bool {
        self.state == "waiting"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Working,
    Waiting,
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallState {
    New,
    Started,
    Waiting,
    Done,
}

#[derive(Debug, Clone)]
pub struct StoredCall {
    pub id: Uuid,
    pub conversation: Uuid,
    pub call: ToolCall,
    pub state: CallState,
    pub waits_for: Option<WaitsFor>,
    pub answer: Option<Value>,
    pub output: String,
    pub failed: bool,
    pub extras: Extras,
    /// Since when it runs. None while it waits for a person.
    pub began_at: Option<Timestamp>,
    /// Since when it waits for a person, and for how many milliseconds it did before.
    pub waits_since: Option<Timestamp>,
    pub waited: u64,
    /// How often it was started. More than once if the hub stopped in the middle.
    pub starts: i16,
}

/// A call that needs the person to sign in to a website.
#[derive(Debug, FromRow)]
pub struct WaitingSignIn {
    pub id: Uuid,
    /// The website as people read it. Empty if only they can say which one it is.
    pub site: String,
    /// What the AI called it.
    pub wanted: Option<String>,
    /// Whether something from outside is the reason, such as an email.
    pub from_outside: bool,
}

#[derive(FromRow)]
struct CallRow {
    id: Uuid,
    conversation_id: Uuid,
    call_id: String,
    name: String,
    input: Json<Value>,
    state: String,
    waits_for: Option<Json<WaitsFor>>,
    answer: Option<Json<Value>>,
    output: Option<String>,
    failed: bool,
    extras: Option<Json<Extras>>,
    began_at: Option<SqlTimestamp>,
    waits_since: Option<SqlTimestamp>,
    waited: i64,
    starts: i16,
}

impl From<CallRow> for StoredCall {
    fn from(row: CallRow) -> Self {
        Self {
            id: row.id,
            conversation: row.conversation_id,
            call: ToolCall { id: row.call_id, name: row.name, input: row.input.0 },
            state: from_word(&row.state).unwrap_or(CallState::Done),
            waits_for: row.waits_for.map(|waits| waits.0),
            answer: row.answer.map(|answer| answer.0),
            output: row.output.unwrap_or_default(),
            failed: row.failed,
            extras: row.extras.map(|extras| extras.0).unwrap_or_default(),
            began_at: row.began_at.map(|began| began.to_jiff()),
            waits_since: row.waits_since.map(|since| since.to_jiff()),
            waited: row.waited.max(0) as u64,
            starts: row.starts,
        }
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct Letter {
    pub id: Uuid,
    origin: String,
    /// Written by the hub and not by a person.
    pub notice: bool,
    #[sqlx(json)]
    pub content: Vec<Content>,
    pub later: bool,
    /// The AI hears it when it goes on, but does not begin to work because of it.
    pub quiet: bool,
    pub replaces: Option<Uuid>,
    /// What the AI has changed since then is undone.
    pub undo: bool,
    /// It says something that only the person may know.
    pub private: bool,
    pub pressed: Option<String>,
    effects: Option<Json<Effects>>,
    /// The device of the person.
    pub written_on: Option<Uuid>,
    /// The conversation in which the AI wrote it.
    pub written_by: Option<Uuid>,
}

impl Letter {
    pub fn origin(&self) -> Origin {
        from_word(&self.origin).unwrap_or(Origin::Schedule)
    }

    /// What the helper did whose report this is.
    pub fn effects(&self) -> Effects {
        self.effects.as_ref().map(|effects| effects.0.clone()).unwrap_or_default()
    }

    /// Whether the AI hears it as soon as it has a moment.
    pub fn is_for_now(&self) -> bool {
        !self.later && !self.quiet
    }

    /// Somebody wants to be heard right now.
    pub fn interrupts(&self) -> bool {
        !self.notice && !self.later
    }
}

/// Something to put into a conversation.
pub struct NewLetter {
    pub origin: Origin,
    pub notice: bool,
    pub content: Vec<Content>,
    pub later: bool,
    pub quiet: bool,
    pub replaces: Option<Uuid>,
    /// See [`hub_protocol::ai::NewMessage::undo`].
    pub undo: bool,
    pub schedule: Option<Uuid>,
    /// It says something that only the person may know.
    pub private: bool,
    /// See [`hub_protocol::ai::NewMessage::pressed`].
    pub pressed: Option<String>,
    /// What a helper did, with its report.
    pub effects: Effects,
    /// The device of the person, if they wrote it.
    pub written_on: Option<Uuid>,
    /// The conversation in which the AI wrote it, if the AI did.
    pub written_by: Option<Uuid>,
}

impl NewLetter {
    pub fn notice(origin: Origin, text: String, private: bool) -> Self {
        let content = vec![Content::Text { text }];
        Self {
            origin,
            notice: true,
            content,
            later: false,
            quiet: false,
            replaces: None,
            undo: false,
            schedule: None,
            private,
            pressed: None,
            effects: Effects::default(),
            written_on: None,
            written_by: None,
        }
    }

    /// The AI wrote it in this conversation.
    pub fn written_by(self, talk: Uuid) -> Self {
        Self { written_by: Some(talk), ..self }
    }
}

#[derive(FromRow)]
struct NotificationRow {
    id: Uuid,
    conversation_id: Option<Uuid>,
    title: String,
    text: String,
    urgent: bool,
    repeats: bool,
    about: Option<Json<CameFrom>>,
    read: bool,
    created_at: SqlTimestamp,
}

impl From<NotificationRow> for Notification {
    fn from(row: NotificationRow) -> Self {
        Self {
            id: row.id,
            title: row.title,
            text: row.text,
            urgent: row.urgent,
            repeats: row.repeats,
            about: row.about.map(|about| about.0),
            conversation: row.conversation_id,
            created_at: row.created_at.to_jiff(),
            read: row.read,
        }
    }
}

/// A conversation at one moment.
pub struct Look {
    pub talk: Talk,
    pub path: Vec<Entry>,
    pub calls: Vec<StoredCall>,
    pub letters: Vec<Letter>,
}

/// See [`Books::mark`]. It adds to what is there, because helpers and letters do the same at any time.
pub async fn mark(connection: &mut PgConnection, id: Uuid, secrecy: &Secrecy) -> Result<()> {
    let groups = match secrecy {
        Secrecy::Open => return Ok(()),
        Secrecy::Groups(_) => Some(secrecy.groups()),
        Secrecy::Own => None,
    };
    sqlx::query(
        "update conversations set private = true, groups = case
             when $2::uuid[] is null or private and groups = '{}' then '{}'
             else array(select distinct one from unnest(groups || $2) one) end
         where id = $1",
    )
    .bind(id)
    .bind(groups)
    .execute(connection)
    .await?;
    Ok(())
}

/// Conversations as [`TalkRow`]s, with the folder of their project. What is done by itself has the whole hub instead of
/// a folder.
const TALKS: &str = "select c.*, p.computer, p.also_on as also_in_project,
        (select count(*) from computers) > 1 as has_choice, s.id as task, coalesce(s.id, above.id) as for_task,
        coalesce(s.asks_first, above.asks_first, false) as asks_first,
        coalesce(s.about, '{}') as about, s.source,
        case when c.state = 'waiting' then (
            select coalesce(
                a.waits_for->>'question', a.waits_for->>'summary', a.waits_for->>'what', a.waits_for->>'why'
            )
            from calls a where a.conversation_id = c.id and a.state = 'waiting' and a.answer is null
                and a.waits_for->>'device_id' is null
            order by a.position, a.id limit 1
        ) end as asks
    from conversations c left join projects p on p.id = c.project_id and c.kind in ('chat', 'helper')
        left join lateral (
            select * from schedules s
            where case when c.schedule_id is null then s.conversation_id = c.id and s.own else s.id = c.schedule_id end
            limit 1
        ) s on true
        left join lateral (
            select its.id, its.asks_first from conversations parent join schedules its
                on case when parent.schedule_id is null then its.conversation_id = parent.id and its.own
                    else its.id = parent.schedule_id end
            where c.kind = 'helper' and parent.id = c.parent_id
            limit 1
        ) above on true";

/// This conversation, and those that it does a part of the work for: the one that a helper works for, and the one of the
/// task.
const WHOLE: &str = "with recursive whole as (
        select id, parent_id, kind = 'helper' or schedule_id is not null as is_part,
            schedule_id is not null and from_outside as came_in, false as is_beyond, 0 as depth
        from conversations where id = $1
        union all
        select c.id, c.parent_id, c.kind = 'helper' or c.schedule_id is not null,
            c.schedule_id is not null and c.from_outside, whole.is_beyond or whole.came_in, depth + 1
        from whole join conversations c on c.id = whole.parent_id where is_part
    )";

/// A call doesn't wait for a person any more.
const HAS_WAITED: &str = "waits_since = null,
    waited = waited + coalesce(extract(epoch from now() - waits_since) * 1000, 0)::bigint";

pub async fn talk(from: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Talk>> {
    let row: Option<TalkRow> =
        sqlx::query_as(AssertSqlSafe(format!("{TALKS} where c.id = $1"))).bind(id).fetch_optional(from).await?;
    Ok(row.map(Talk::from))
}

async fn path(from: impl PgExecutor<'_>, head: Option<Uuid>) -> Result<Vec<Entry>> {
    let rows: Vec<(Uuid, SqlTimestamp, Json<Body>)> = sqlx::query_as(
        "with recursive path as (
             select id, parent_id, created_at, body, 0 as depth from entries where id = $1
             union all
             select e.id, e.parent_id, e.created_at, e.body, p.depth + 1 from entries e join path p on e.id = p.parent_id
         ) select id, created_at, body from path order by depth desc",
    )
    .bind(head)
    .fetch_all(from)
    .await?;
    Ok(rows.into_iter().map(|(id, at, body)| Entry { id, created_at: at.to_jiff(), body: body.0 }).collect())
}

pub async fn calls(from: impl PgExecutor<'_>, talk: Uuid) -> Result<Vec<StoredCall>> {
    let rows: Vec<CallRow> = sqlx::query_as("select * from calls where conversation_id = $1 order by position, id")
        .bind(talk)
        .fetch_all(from)
        .await?;
    Ok(rows.into_iter().map(StoredCall::from).collect())
}

async fn letters(from: impl PgExecutor<'_>, talk: Uuid) -> Result<Vec<Letter>> {
    sqlx::query_as("select * from inbox where conversation_id = $1 order by id").bind(talk).fetch_all(from).await
}

impl Books {
    pub async fn open(database: &AccountDatabase<'_>) -> anyhow::Result<Self> {
        let pool = database.pool();
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        sqlx::raw_sql(hub_postgres::trash::TABLES).execute(&pool).await?;
        Ok(Self { pool })
    }

    // Conversations

    /// The latest ones. Of all the times that a task did its work, only those that have something to say.
    pub async fn talks(&self) -> Result<Vec<Talk>> {
        let query = format!(
            "{TALKS} where c.schedule_id is null and s.source is null or c.state <> 'idle'
                 or exists (select from notifications n where n.conversation_id = c.id)
             order by c.updated_at desc limit 2000"
        );
        let rows: Vec<TalkRow> = sqlx::query_as(AssertSqlSafe(query)).fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(Talk::from).collect())
    }

    /// All that somebody may want to keep, the oldest first: not what the assistant does for itself, and not each time
    /// that a task did its work.
    pub async fn all_talks(&self) -> Result<Vec<Talk>> {
        let query = format!(
            "{TALKS} where c.parent_id is null and c.kind in ('chat', 'task', 'idea') and c.head_id is not null
             order by c.created_at, c.id"
        );
        let rows: Vec<TalkRow> = sqlx::query_as(AssertSqlSafe(query)).fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(Talk::from).collect())
    }

    pub async fn talk(&self, id: Uuid) -> Result<Option<Talk>> {
        talk(&self.pool, id).await
    }

    /// Whether what the AI does there now is an answer to a person, and not to something else that happened.
    pub async fn was_asked_by_a_person(&self, talk: Uuid) -> Result<bool> {
        let query = "select kind = 'person' and body->>'pressed' is null from entries
                     where conversation_id = $1 and kind in ('person', 'notice') order by id desc limit 1";
        Ok(sqlx::query_scalar(query).bind(talk).fetch_optional(&self.pool).await?.unwrap_or(false))
    }

    /// Everything about a conversation as it was at one moment. Reading one part after the other could catch it
    /// between two steps, looking finished when it has not even started.
    pub async fn look_at(&self, id: Uuid) -> Result<Option<Look>> {
        let mut tx = self.pool.begin_with("begin isolation level repeatable read read only").await?;
        let Some(talk) = talk(&mut *tx, id).await? else { return Ok(None) };
        let path = path(&mut *tx, talk.head).await?;
        let calls = calls(&mut *tx, id).await?;
        let letters = letters(&mut *tx, id).await?;
        Ok(Some(Look { talk, path, calls, letters }))
    }

    pub async fn new_talk(
        &self,
        kind: ConversationKind,
        title: &str,
        model: Option<&str>,
        project: Option<Uuid>,
        secrecy: &Secrecy,
    ) -> Result<Talk> {
        let id = sqlx::query_scalar(
            "insert into conversations (kind, title, model, project_id, private, groups)
             values ($1, $2, $3, $4, $5, $6) returning id",
        )
        .bind(word(kind))
        .bind(title)
        .bind(model)
        .bind(project)
        .bind(!secrecy.is_open())
        .bind(secrecy.groups())
        .fetch_one(&self.pool)
        .await?;
        self.talk(id).await?.ok_or(sqlx::Error::RowNotFound)
    }

    /// What a chat will be like that someone begins next. There is no trace of it.
    pub async fn next_talk(&self, project: Option<Uuid>) -> Result<Talk> {
        let mut tx = self.pool.begin().await?;
        let id = sqlx::query_scalar("insert into conversations (kind, project_id) values ($1, $2) returning id")
            .bind(word(ConversationKind::Chat))
            .bind(project)
            .fetch_one(&mut *tx)
            .await?;
        let talk = talk(&mut *tx, id).await?;
        tx.rollback().await?;
        talk.ok_or(sqlx::Error::RowNotFound)
    }

    /// A conversation gets to know what was said in another one. If that used a website for which an AI was chosen, it is
    /// this AI that goes on here as well, see [`Account::chosen_for_websites`](crate::account::Account).
    pub async fn knows_from(&self, id: Uuid, other: Uuid) -> Result<()> {
        let visits = "insert into website_visits (conversation_id, website_id)
             select $1, website_id from website_visits where conversation_id = $2 on conflict do nothing";
        sqlx::query(visits).bind(id).bind(other).execute(&self.pool).await.map(drop)
    }

    /// No conversation works on this computer any more.
    pub async fn leave(&self, device: Uuid) -> Result<()> {
        let query = "update conversations set
                workspace = case when workspace->>'device_id' = $1 then also_on->0 else workspace end,
                also_on = case when workspace->>'device_id' = $1 then also_on - 0
                    else coalesce((select jsonb_agg(place order by at)
                        from jsonb_array_elements(also_on) with ordinality as places (place, at)
                        where place->>'device_id' <> $1), '[]') end
            where workspace->>'device_id' = $1
                or exists (select from jsonb_array_elements(also_on) as place where place->>'device_id' = $1)";
        sqlx::query(query).bind(device.to_string()).execute(&self.pool).await.map(drop)
    }

    /// Where a conversation works from now on, unless its project decides that.
    pub async fn set_places(&self, id: Uuid, main: Option<&Computer>, also_on: &[Computer]) -> Result<Talk> {
        sqlx::query("update conversations set workspace = $2, also_on = $3 where id = $1")
            .bind(id)
            .bind(main.map(Json))
            .bind(Json(also_on))
            .execute(&self.pool)
            .await?;
        self.talk(id).await?.ok_or(sqlx::Error::RowNotFound)
    }

    /// In a project with several places, a conversation can begin with another one than the others do.
    pub async fn work_mainly_on(&self, id: Uuid, device: Uuid) -> Result<Talk> {
        let query = "update conversations set mainly_on = $2 where id = $1";
        sqlx::query(query).bind(id).bind(device).execute(&self.pool).await?;
        self.talk(id).await?.ok_or(sqlx::Error::RowNotFound)
    }

    /// What a computer has not done yet is for the one that takes over, in one conversation or in all of a project.
    pub async fn move_work(&self, whose: Uuid, from: Uuid, to: Uuid) -> Result<()> {
        sqlx::query(
            "update calls set waits_for = jsonb_set(waits_for::jsonb, '{device_id}', to_jsonb($3::text))::json
             where conversation_id in (select id from conversations where $1 in (id, parent_id, project_id))
                 and state = 'waiting' and answer is null and waits_for->>'device_id' = $2",
        )
        .bind(whose)
        .bind(from.to_string())
        .bind(to.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// A computer goes by another name now, wherever it is mentioned. False if that name was known everywhere.
    pub async fn call_computer(&self, device: Uuid, name: &str) -> Result<bool> {
        let mut is_new = false;
        for (table, main) in [("conversations", "workspace"), ("projects", "computer")] {
            let query = format!(
                "update {table} set
                     {main} = case when {main}->>'device_id' = $1
                         then jsonb_set({main}, '{{name}}', to_jsonb($2::text)) else {main} end,
                     also_on = coalesce((select jsonb_agg(case when place->>'device_id' = $1
                         then jsonb_set(place, '{{name}}', to_jsonb($2::text)) else place end order by at)
                         from jsonb_array_elements(also_on) with ordinality as places (place, at)), '[]')
                 where {main}->>'device_id' = $1 and {main}->>'name' <> $2 or exists (
                     select from jsonb_array_elements(also_on) as place
                     where place->>'device_id' = $1 and place->>'name' <> $2)"
            );
            let changed = sqlx::query(sqlx::AssertSqlSafe(query));
            is_new |= changed.bind(device.to_string()).bind(name).execute(&self.pool).await?.rows_affected() > 0;
        }
        Ok(is_new)
    }

    /// Somebody writes in a conversation on this device.
    pub async fn write_on(&self, id: Uuid, device: Uuid) -> Result<()> {
        let query = "update conversations set written_on = $2 where id = $1";
        sqlx::query(query).bind(id).bind(device).execute(&self.pool).await?;
        Ok(())
    }

    /// Every conversation that works somewhere on its own, with its main place and the others.
    pub async fn workspaces(&self) -> Result<Vec<(Uuid, Computer, Vec<Computer>)>> {
        let query = "select id, workspace, also_on from conversations where workspace is not null";
        let rows: Vec<(Uuid, Json<Computer>, Json<Vec<Computer>>)> =
            sqlx::query_as(query).fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(|(id, main, also_on)| (id, main.0, also_on.0)).collect())
    }

    // Helpers

    pub async fn new_helper(&self, parent: Uuid, new: &NewHelper<'_>) -> Result<Talk> {
        let id = sqlx::query_scalar(
            "insert into conversations
                 (kind, parent_id, title, model, effort, project_id, private, groups, head_id, knows_until, from_outside,
                     mainly_on)
             values ('helper', $1, $2, $3, $4, $5, $6, $7, $8, $8,
                 exists (select from conversations where id = $1 and from_outside),
                 (select mainly_on from conversations where id = $1)) returning id",
        )
        .bind(parent)
        .bind(new.title)
        .bind(new.model)
        .bind(word(new.effort))
        .bind(new.project)
        .bind(!new.secrecy.is_open())
        .bind(new.secrecy.groups())
        .bind(new.knows_until)
        .fetch_one(&self.pool)
        .await?;
        self.knows_from(id, parent).await?;
        self.talk(id).await?.ok_or(sqlx::Error::RowNotFound)
    }

    /// The conversation whose instructions and tools this one has. For a helper that knows everything from the beginning,
    /// that is the one that it works for: the provider still remembers what both read then, for a part of the price.
    pub async fn made_like(&self, talk: &Talk) -> Result<Talk> {
        let mut like = talk.clone();
        let Some(lead) = talk.shown.parent.filter(|_| talk.knows_until.is_some()) else { return Ok(like) };
        if let Some(lead) = self.talk(lead).await? {
            let Conversation { kind, parent, task, calls, .. } = lead.shown;
            like.shown = Conversation { kind, parent, task, calls, ..like.shown };
            (like.used, like.about, like.source) = (lead.used, lead.about, lead.source);
        }
        Ok(like)
    }

    /// The helper of this conversation that has this title, and works in the same project.
    pub async fn helper(&self, parent: Uuid, title: &str, project: Option<Uuid>) -> Result<Option<Talk>> {
        let query = format!(
            "{TALKS} where c.kind = 'helper' and c.parent_id = $1 and lower(c.title) = lower($2)
                 and c.project_id is not distinct from $3
             order by c.id desc limit 1"
        );
        let row: Option<TalkRow> = sqlx::query_as(AssertSqlSafe(query))
            .bind(parent)
            .bind(title)
            .bind(project)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(Talk::from))
    }

    /// The conversation that this work belongs to, see [`Talk::whole`].
    pub async fn talk_of_run(&self, run: Uuid) -> Result<Option<Uuid>> {
        let query = "select case c.kind when 'helper' then c.parent_id else c.id end from runs r
                         join conversations c on c.id = r.conversation_id where r.id = $1";
        Ok(sqlx::query_scalar::<_, Option<Uuid>>(query).bind(run).fetch_optional(&self.pool).await?.flatten())
    }

    /// All that work for this conversation, the first one first.
    pub async fn helpers(&self, parent: Uuid) -> Result<Vec<Talk>> {
        let query = format!("{TALKS} where c.kind = 'helper' and c.parent_id = $1 order by c.id");
        let rows: Vec<TalkRow> = sqlx::query_as(AssertSqlSafe(query)).bind(parent).fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(Talk::from).collect())
    }

    /// How many messages that begin like this one came in within the last hour, with those that nobody has read yet.
    pub async fn messages_from(&self, id: Uuid, beginning: &str) -> Result<i64> {
        let query = "select (select count(*) from entries where conversation_id = $1 and kind = 'notice'
                     and created_at > now() - interval '1 hour' and starts_with(body->>'text', $2))
                 + (select count(*) from inbox where conversation_id = $1 and notice
                     and starts_with(content->0->>'text', $2))";
        sqlx::query_scalar(query).bind(id).bind(beginning).fetch_one(&self.pool).await
    }

    /// How much was done in each of these conversations until now.
    pub async fn work_of(&self, ids: &[Uuid]) -> Result<HashMap<Uuid, HelperWork>> {
        let rows: Vec<HelperWork> = sqlx::query_as(
            "select c.id, r.steps, r.milliseconds, r.was_stopped, e.dollars from conversations c
                 cross join lateral (
                     select coalesce(sum(steps), 0)::bigint as steps,
                         coalesce(sum(extract(epoch from coalesce(ended_at, now()) - started_at) * 1000), 0)::bigint
                             as milliseconds,
                         coalesce((array_agg(state order by id desc))[1] = 'stopped', false) as was_stopped
                     from runs where conversation_id = c.id
                 ) r
                 cross join lateral (
                     select coalesce(sum((body->'made'->>'dollars')::float8), 0) as dollars
                     from entries where conversation_id = c.id and kind = 'ai'
                 ) e
             where c.id = any($1)",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|row| (row.id, row)).collect())
    }

    /// Remembers which call gave this helper something to do.
    pub async fn add_helper_call(&self, id: Uuid, call: &str) -> Result<()> {
        let query = "update conversations set calls = array_append(calls, $2) where id = $1";
        sqlx::query(query).bind(id).bind(call).execute(&self.pool).await?;
        Ok(())
    }

    /// Whether the last work on this conversation ended because somebody stopped it.
    pub async fn was_stopped(&self, id: Uuid) -> Result<bool> {
        let query = "select state = 'stopped' from runs where conversation_id = $1 order by id desc limit 1";
        Ok(sqlx::query_scalar(query).bind(id).fetch_optional(&self.pool).await?.unwrap_or(false))
    }

    // States

    pub async fn set_state(&self, id: Uuid, state: ConversationState, problem: Option<&str>) -> Result<Talk> {
        sqlx::query("update conversations set state = $2, problem = $3, updated_at = now() where id = $1")
            .bind(id)
            .bind(word(state))
            .bind(problem)
            .execute(&self.pool)
            .await?;
        self.talk(id).await?.ok_or(sqlx::Error::RowNotFound)
    }

    /// From now on the conversation contains something with this secrecy, too.
    pub async fn mark(&self, id: Uuid, secrecy: &Secrecy) -> Result<()> {
        mark(&mut *self.pool.acquire().await?, id, secrecy).await
    }

    // Entries

    /// Everything that leads to this entry, oldest first.
    pub async fn path(&self, head: Option<Uuid>) -> Result<Vec<Entry>> {
        path(&self.pool, head).await
    }

    /// What happened in this conversation after `known`, oldest first, without what is only between the hub and the AI. False
    /// with all of it if `known` is no longer a part of the conversation.
    pub async fn path_after(&self, talk: &Talk, known: Option<Uuid>) -> Result<(bool, Vec<Entry>)> {
        let rows: Vec<(Uuid, SqlTimestamp, Option<Json<Body>>, Option<Uuid>)> = sqlx::query_as(
            "with recursive path as (
                 select id, parent_id, 0 as depth from entries where id = $1 and id is distinct from $3
                 union all
                 select e.id, e.parent_id, p.depth + 1 from entries e join path p on e.id = p.parent_id
                 where e.id is distinct from $2 and e.id is distinct from $3
             )
             select id, e.created_at, case when e.kind in ('person', 'notice', 'ai', 'result') then e.body end, path.parent_id
             from path join entries e using (id) order by depth desc",
        )
        .bind(talk.head)
        .bind(known)
        .bind(talk.knows_until)
        .fetch_all(&self.pool)
        .await?;
        let goes_on = rows.first().is_some_and(|(.., before)| *before == known);
        let entries = rows
            .into_iter()
            .filter_map(|(id, at, body, _)| Some(Entry { id, created_at: at.to_jiff(), body: body?.0 }));
        Ok((goes_on, entries.collect()))
    }

    /// Adds entries at the end of a conversation.
    pub async fn append(
        connection: &mut PgConnection,
        talk: Uuid,
        mut parent: Option<Uuid>,
        bodies: Vec<Body>,
    ) -> Result<Vec<Entry>> {
        let mut entries = Vec::new();
        for body in bodies {
            let (id, at) = Self::write_down(connection, talk, parent, &body, None).await?;
            parent = Some(id);
            entries.push(Entry { id, created_at: at, body });
        }
        sqlx::query("update conversations set head_id = $2, updated_at = now() where id = $1")
            .bind(talk)
            .bind(parent)
            .execute(connection)
            .await?;
        Ok(entries)
    }

    /// Adds one entry after `parent`. `known` is its id and its time, if it is older than this hub.
    pub async fn write_down(
        connection: &mut PgConnection,
        talk: Uuid,
        parent: Option<Uuid>,
        body: &Body,
        known: Option<(Uuid, Timestamp)>,
    ) -> Result<(Uuid, Timestamp)> {
        let kind = serde_json::to_value(body).ok().and_then(|value| Some(value["kind"].as_str()?.to_owned()));
        // PostgreSQL cannot store this character, and binary files and broken web pages contain it.
        let text = body.text().replace('\0', "");
        let json = without_nul(body)?;
        let (id, at): (Uuid, SqlTimestamp) = sqlx::query_as(
            "insert into entries (conversation_id, parent_id, kind, body, text, id, created_at)
             values ($1, $2, $3, $4::json, $5, coalesce($6, uuidv7()), coalesce($7, now())) returning id, created_at",
        )
        .bind(talk)
        .bind(parent)
        .bind(kind.unwrap_or_default())
        .bind(json)
        .bind(text)
        .bind(known.map(|(id, _)| id))
        .bind(known.map(|(_, at)| at.to_sqlx()))
        .fetch_one(connection)
        .await?;
        Ok((id, at.to_jiff()))
    }

    /// The input of a call that is part of a conversation, and what came with its result.
    pub async fn call_and_extras(&self, talk: Uuid, tool: &str, call: &str) -> Result<Option<(Value, Extras)>> {
        let query = "select body from entries where conversation_id = $1 and kind in ('ai', 'result')
                     and strpos(body::text, $2) > 0 order by id desc";
        let bodies: Vec<Json<Body>> = sqlx::query_as(query)
            .bind(talk)
            .bind(call)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|(body,)| body)
            .collect();
        let mut came = Extras::default();
        for Json(body) in bodies {
            match body {
                Body::Result { call: of, extras, .. } if of == call => came = extras,
                Body::Ai { reply, .. } => {
                    if let Some(one) = reply.calls().find(|one| one.id == call && one.name == tool) {
                        return Ok(Some((one.input.clone(), came)));
                    }
                }
                _ => {}
            }
        }
        Ok(None)
    }

    // Runs

    pub async fn run(&self, talk: Uuid) -> Result<Option<Run>> {
        sqlx::query_as("select * from runs where conversation_id = $1 and state in ('working', 'waiting')")
            .bind(talk)
            .fetch_optional(&self.pool)
            .await
    }

    /// How the latest work on it ended, if it is over.
    pub async fn last_run(&self, talk: Uuid) -> Result<Option<RunState>> {
        let state: Option<String> =
            sqlx::query_scalar("select state from runs where conversation_id = $1 order by id desc limit 1")
                .bind(talk)
                .fetch_optional(&self.pool)
                .await?;
        Ok(state.and_then(|state| from_word(&state)))
    }

    /// Whether some work on it was finished since then.
    pub async fn was_done_since(&self, talk: Uuid, since: Timestamp) -> Result<bool> {
        let query = "select exists (select from runs where conversation_id = $1 and state = 'done' and ended_at > $2)";
        sqlx::query_scalar(query).bind(talk).bind(since.to_sqlx()).fetch_one(&self.pool).await
    }

    pub async fn start_run(&self, talk: Uuid, origin: Origin) -> Result<Run> {
        sqlx::query_as("insert into runs (conversation_id, origin) values ($1, $2) returning *")
            .bind(talk)
            .bind(word(origin))
            .fetch_one(&self.pool)
            .await
    }

    /// What was unfinished in the backup from which this hub was restored went on until the old hub was lost, and nobody
    /// knows how far it got. The AI hears of it once, before it goes on.
    pub async fn note_restore(&self, era: &Era) -> Result<()> {
        let Some(last) = era.before.last() else { return Ok(()) };
        let mut tx = self.pool.begin().await?;
        let open: Vec<(Uuid, String)> = sqlx::query_as(
            "select r.conversation_id, r.origin from runs r
             where r.state in ('working', 'waiting') and r.started_at < $1
               and not exists (select from inbox i where i.conversation_id = r.conversation_id and i.created_at >= $1)
               and not exists (select from entries e where e.conversation_id = r.conversation_id and e.created_at >= $1)",
        )
        .bind(era.since.to_sqlx())
        .fetch_all(&mut *tx)
        .await?;
        for (talk, origin) in open {
            sqlx::query("update calls set state = 'started' where conversation_id = $1 and state = 'new'")
                .bind(talk)
                .execute(&mut *tx)
                .await?;
            let origin = if origin == word(Origin::Schedule) { Origin::Schedule } else { Origin::Person };
            let text = format!(
                "The hub was restored from a backup made at {}. What you did here after that isn't in this \
                 conversation any more, but it did happen. Check how things are before you do something that shouldn't \
                 happen twice, such as sending a message.",
                last.until
            );
            Self::post(&mut tx, talk, &NewLetter::notice(origin, text, false)).await?;
        }
        tx.commit().await
    }

    pub async fn set_run_state(&self, run: Uuid, state: RunState) -> Result<()> {
        let ended = !matches!(state, RunState::Working | RunState::Waiting);
        sqlx::query("update runs set state = $2, ended_at = case when $3 then now() end where id = $1")
            .bind(run)
            .bind(word(state))
            .bind(ended)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Asks the work on a conversation to stop. Returns whether there was any.
    pub async fn ask_to_stop(&self, talk: Uuid) -> Result<bool> {
        // Nobody wants to hear any more what comes of it.
        sqlx::query("delete from left_behind where conversation_id = $1").bind(talk).execute(&self.pool).await?;
        let done =
            sqlx::query("update runs set stop = true where conversation_id = $1 and state in ('working', 'waiting')")
                .bind(talk)
                .execute(&self.pool)
                .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn try_again_at(&self, run: Uuid, at: Timestamp, failed: bool) -> Result<()> {
        sqlx::query("update runs set retry_at = $2, failures = failures + $3 where id = $1")
            .bind(run)
            .bind(at.to_sqlx())
            .bind(i32::from(failed))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Everything that waits for a model tries again now. Returns the conversations.
    pub async fn stop_waiting(&self) -> Result<Vec<Uuid>> {
        sqlx::query_scalar(
            "update runs set retry_at = null, failures = 0 where state = 'working' and retry_at is not null
             returning conversation_id",
        )
        .fetch_all(&self.pool)
        .await
    }

    /// How many tokens the AI used on its own during the last day.
    pub async fn tokens_today(&self) -> Result<u64> {
        let tokens: i64 = sqlx::query_scalar(
            "select coalesce(sum(tokens), 0)::bigint from runs
             where origin <> 'person' and coalesce(ended_at, now()) > now() - interval '1 day'",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(tokens.max(0) as u64)
    }

    // Calls

    pub async fn calls(&self, talk: Uuid) -> Result<Vec<StoredCall>> {
        calls(&self.pool, talk).await
    }

    pub async fn call(&self, id: Uuid) -> Result<Option<StoredCall>> {
        let row: Option<CallRow> =
            sqlx::query_as("select * from calls where id = $1").bind(id).fetch_optional(&self.pool).await?;
        Ok(row.map(StoredCall::from))
    }

    pub async fn add_call(connection: &mut PgConnection, talk: Uuid, position: usize, call: &ToolCall) -> Result<()> {
        sqlx::query(
            "insert into calls (conversation_id, position, call_id, name, input) values ($1, $2, $3, $4, $5::json)",
        )
        .bind(talk)
        .bind(position as i32)
        .bind(&call.id)
        .bind(&call.name)
        .bind(without_nul(&call.input)?)
        .execute(connection)
        .await?;
        Ok(())
    }

    pub async fn call_started(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "update calls set state = 'started', waits_for = null, began_at = now(), starts = starts + 1 where id = $1",
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn call_waits(&self, id: Uuid, waits_for: &WaitsFor) -> Result<()> {
        sqlx::query(
            "update calls set state = 'waiting', waits_for = $2, answer = null, starts = 0,
                 began_at = case when $3 then now() end, waits_since = case when not $3 then now() end where id = $1",
        )
        .bind(id)
        .bind(Json(waits_for))
        // A computer begins at once, and people don't.
        .bind(matches!(waits_for, WaitsFor::Computer { .. }))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Shows somebody what this call would do, and keeps the changes until they have decided.
    pub async fn call_shows(&self, id: Uuid, preview: &WaitsFor, planned: &Planned) -> Result<()> {
        sqlx::query(
            "update calls set state = 'waiting', waits_for = $2, planned = $3, answer = null, began_at = null,
                 waits_since = now()
             where id = $1",
        )
        .bind(id)
        .bind(Json(preview))
        .bind(Json(planned))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The changes that somebody sees in a preview, or saw a moment ago.
    pub async fn planned(&self, id: Uuid) -> Result<Option<Planned>> {
        let planned: Option<Option<Json<Planned>>> =
            sqlx::query_scalar("select planned from calls where id = $1").bind(id).fetch_optional(&self.pool).await?;
        Ok(planned.flatten().map(|planned| planned.0))
    }

    /// A call has stopped in the middle, because a connector needs something from somebody. `kept` is how it goes on.
    pub async fn call_stops(&self, id: Uuid, waits_for: &WaitsFor, kept: Option<&hub_connectors::Kept>) -> Result<()> {
        sqlx::query(
            "update calls set state = 'waiting', waits_for = $2, planned = $3, answer = null, began_at = null,
                 waits_since = now()
             where id = $1",
        )
        .bind(id)
        .bind(Json(waits_for))
        .bind(kept.map(Json))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// How a call goes on that has stopped in the middle.
    pub async fn goes_on_with(&self, id: Uuid) -> Result<Option<hub_connectors::Kept>> {
        let kept: Option<Option<Json<hub_connectors::Kept>>> =
            sqlx::query_scalar("select planned from calls where id = $1").bind(id).fetch_optional(&self.pool).await?;
        Ok(kept.flatten().map(|kept| kept.0))
    }

    pub async fn call_done(&self, id: Uuid, output: &str, failed: bool, extras: &Extras) -> Result<()> {
        let query = format!(
            "update calls set state = 'done', waits_for = null, output = $2, failed = $3, extras = $4, {HAS_WAITED}
             where id = $1"
        );
        sqlx::query(AssertSqlSafe(query))
            .bind(id)
            .bind(output.replace('\0', ""))
            .bind(failed)
            .bind(Json(extras))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Puts something aside that is too large for an entry, as long as the conversation is there.
    pub async fn keep(&self, talk: Uuid, media_type: &str, content: &[u8]) -> Result<Kept> {
        let id = Uuid::now_v7();
        sqlx::query("insert into kept (id, conversation_id, media_type, content) values ($1, $2, $3, $4)")
            .bind(id)
            .bind(talk)
            .bind(media_type)
            .bind(content)
            .execute(&self.pool)
            .await?;
        Ok(Kept { id, media_type: media_type.into(), size: content.len() as u64 })
    }

    /// The type and the content of what was put aside.
    pub async fn kept(&self, talk: Uuid, id: Uuid) -> Result<Option<(String, Vec<u8>)>> {
        sqlx::query_as("select media_type, content from kept where conversation_id = $1 and id = $2")
            .bind(talk)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Only the first answer counts, for example when a question was open on two devices.
    pub async fn answer_call(&self, id: Uuid, answer: &Value) -> Result<Option<Uuid>> {
        let query = format!(
            "update calls set answer = $2, {HAS_WAITED} where id = $1 and state = 'waiting' and answer is null
             returning conversation_id"
        );
        sqlx::query_scalar(AssertSqlSafe(query)).bind(id).bind(Json(answer)).fetch_optional(&self.pool).await
    }

    /// What waits until the person has signed in to a website, the oldest first.
    pub async fn waiting_sign_ins(&self) -> Result<Vec<WaitingSignIn>> {
        sqlx::query_as(
            "select a.id, a.waits_for->>'site' as site, a.input->>'site' as wanted, c.from_outside
             from calls a join conversations c on c.id = a.conversation_id
             where a.state = 'waiting' and a.answer is null and a.waits_for->>'type' = 'sign_in' order by a.id",
        )
        .fetch_all(&self.pool)
        .await
    }

    /// The calls that whoever manages a child has to allow.
    pub async fn waiting_for_carers(&self) -> Result<Vec<Uuid>> {
        let calls = "select id from calls where state = 'waiting' and answer is null
                         and json_array_length(coalesce(waits_for->'decided_by', '[]')) > 0 order by id";
        sqlx::query_scalar(calls).fetch_all(&self.pool).await
    }

    /// Lets a call begin once more that waits for an answer, because there is something else to ask now, or nothing.
    /// Returns its conversation.
    pub async fn ask_anew(&self, id: Uuid) -> Result<Option<Uuid>> {
        let query = format!(
            "update calls set state = 'new', waits_for = null, {HAS_WAITED}
             where id = $1 and state = 'waiting' and answer is null returning conversation_id"
        );
        sqlx::query_scalar(AssertSqlSafe(query)).bind(id).fetch_optional(&self.pool).await
    }

    /// Conversations that go on when this computer has done something.
    pub async fn waiting_for(&self, device: Uuid) -> Result<Vec<Uuid>> {
        sqlx::query_scalar(
            "select distinct conversation_id from calls where state = 'waiting' and waits_for->>'device_id' = $1",
        )
        .bind(device.to_string())
        .fetch_all(&self.pool)
        .await
    }

    /// The conversation goes on without what this computer should do.
    pub async fn leave_behind(&self, call: &StoredCall, device: Uuid, title: &str) -> Result<()> {
        sqlx::query("insert into left_behind (call_id, conversation_id, device_id, title) values ($1, $2, $3, $4)")
            .bind(call.id)
            .bind(call.conversation)
            .bind(device)
            .bind(title)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// What conversations have left behind on a computer that doesn't work on it either, by conversation. Only says so once.
    pub async fn not_done_by(&self, device: Uuid, running: &[Uuid]) -> Result<Vec<(Uuid, Vec<String>)>> {
        sqlx::query_as(
            "with gone as (
                 delete from left_behind where device_id = $1 and call_id <> all($2) returning *
             ) select conversation_id, array_agg(title order by call_id) from gone group by conversation_id",
        )
        .bind(device)
        .bind(running)
        .fetch_all(&self.pool)
        .await
    }

    /// The conversation that has left this behind, and what it was.
    pub async fn done_late(&self, call: Uuid, device: Uuid) -> Result<Option<(Uuid, String)>> {
        let query = "delete from left_behind where call_id = $1 and device_id = $2 returning conversation_id, title";
        sqlx::query_as(query).bind(call).bind(device).fetch_optional(&self.pool).await
    }

    // Inbox

    pub async fn letters(&self, talk: Uuid) -> Result<Vec<Letter>> {
        letters(&self.pool, talk).await
    }

    pub async fn post(connection: &mut PgConnection, talk: Uuid, letter: &NewLetter) -> Result<Uuid> {
        let content = without_nul(&letter.content)?;
        sqlx::query_scalar(
            "insert into inbox (conversation_id, origin, content, later, replaces, schedule_id, private, notice,
                 quiet, pressed, effects, written_on, undo, written_by)
             values ($1, $2, $3::json, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) returning id",
        )
        .bind(talk)
        .bind(word(letter.origin))
        .bind(content)
        .bind(letter.later)
        .bind(letter.replaces)
        .bind(letter.schedule)
        .bind(letter.private)
        .bind(letter.notice)
        .bind(letter.quiet)
        .bind(&letter.pressed)
        .bind(Some(&letter.effects).filter(|effects| !effects.is_empty()).map(Json))
        .bind(letter.written_on)
        .bind(letter.undo)
        .bind(letter.written_by)
        .fetch_one(connection)
        .await
    }

    // Permissions

    /// What was allowed for a task counts each time that it does its work. `for_good` says whether it also counts when it
    /// was allowed for every conversation.
    pub async fn is_allowed(&self, talk: Uuid, key: &str, for_good: bool) -> Result<bool> {
        let query = format!(
            "{WHOLE} select exists (select from permissions
             where key = $2 and ($3 and conversation_id is null or conversation_id in (select id from whole)))"
        );
        sqlx::query_scalar(AssertSqlSafe(query)).bind(talk).bind(key).bind(for_good).fetch_one(&self.pool).await
    }

    /// The keys of everything that is allowed in a conversation, also for good, and begins like this.
    pub async fn allowed_in(&self, talk: Uuid, start: &str) -> Result<Vec<String>> {
        let query = format!(
            "{WHOLE} select distinct key from permissions
             where starts_with(key, $2) and (conversation_id is null or conversation_id in (select id from whole))
             order by key"
        );
        sqlx::query_scalar(AssertSqlSafe(query)).bind(talk).bind(start).fetch_all(&self.pool).await
    }

    /// The conversation that people mean when they say something about this one: for a helper the one that it works for,
    /// and for each time of a task that of the task. When something from outside is the reason, it is only that one time,
    /// because what comes in next can be from somebody else.
    pub async fn whole(&self, talk: Uuid) -> Result<Uuid> {
        let query = format!("{WHOLE} select id from whole where not is_beyond order by depth desc limit 1");
        sqlx::query_scalar(AssertSqlSafe(query)).bind(talk).fetch_one(&self.pool).await
    }

    pub async fn is_allowed_for_good(&self, key: &str) -> Result<bool> {
        sqlx::query_scalar("select exists (select from permissions where key = $1 and conversation_id is null)")
            .bind(key)
            .fetch_one(&self.pool)
            .await
    }

    pub async fn allow(&self, key: &str, talk: Option<Uuid>) -> Result<()> {
        sqlx::query("insert into permissions (key, conversation_id) values ($1, $2) on conflict do nothing")
            .bind(key)
            .bind(talk)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Takes back what was allowed for good.
    pub async fn disallow(&self, key: &str) -> Result<()> {
        sqlx::query("delete from permissions where conversation_id is null and key = $1")
            .bind(key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The keys of everything that is allowed for good and begins like this.
    pub async fn allowed_beginning_with(&self, start: &str) -> Result<Vec<String>> {
        sqlx::query_scalar("select key from permissions where conversation_id is null and starts_with(key, $1)")
            .bind(start)
            .fetch_all(&self.pool)
            .await
    }

    // Programs on the devices of the person

    /// What the programs in this place want to find again, by their names.
    pub async fn kept_by_programs(&self, place: &str) -> Result<HashMap<String, String>> {
        let kept: Vec<(String, String)> = sqlx::query_as("select program, value from programs_keep where place = $1")
            .bind(place)
            .fetch_all(&self.pool)
            .await?;
        Ok(kept.into_iter().collect())
    }

    /// What this program keeps in each of these places, if it does.
    pub async fn kept_in(&self, places: &[&str], program: &str) -> Result<HashMap<String, String>> {
        let kept: Vec<(String, String)> =
            sqlx::query_as("select place, value from programs_keep where place = any($1) and program = $2")
                .bind(places)
                .bind(program)
                .fetch_all(&self.pool)
                .await?;
        Ok(kept.into_iter().collect())
    }

    pub async fn keep_for_program(&self, place: &str, keep: &Keep) -> Result<()> {
        sqlx::query(
            "insert into programs_keep (place, program, value) values ($1, $2, $3)
             on conflict (place, program) do update set value = excluded.value, changed_at = now()",
        )
        .bind(place)
        .bind(&keep.program)
        .bind(&keep.value)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    // Notifications

    pub async fn notifications(&self) -> Result<Vec<Notification>> {
        let rows: Vec<NotificationRow> = sqlx::query_as(
            "select *, read_at is not null as read from notifications order by created_at desc limit 200",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Notification::from).collect())
    }

    pub async fn notify(
        &self,
        talk: Option<Uuid>,
        about: Option<CameFrom>,
        title: &str,
        text: &str,
        urgent: bool,
        repeats: bool,
    ) -> Result<Notification> {
        let row: NotificationRow = sqlx::query_as(
            "insert into notifications (conversation_id, title, text, urgent, repeats, about) values ($1, $2, $3, $4, $5, $6)
             returning *, false as read",
        )
        .bind(talk)
        .bind(title)
        .bind(text)
        .bind(urgent)
        .bind(repeats)
        .bind(about.map(Json))
        .fetch_one(&self.pool)
        .await?;
        Ok(row.into())
    }

    // Settings

    /// The time zone that a device of this person has reported, if any has.
    pub async fn time_zone(&self) -> Result<Option<String>> {
        sqlx::query_scalar("select nullif(time_zone, 'UTC') from settings").fetch_one(&self.pool).await
    }

    /// The models this person has chosen.
    pub async fn wishes(&self) -> Result<(Option<String>, BTreeMap<AiUse, String>, Option<AiEffort>)> {
        let (model, Json(uses), effort): (_, Json<BTreeMap<AiUse, String>>, Option<String>) =
            sqlx::query_as("select model, uses, effort from settings").fetch_one(&self.pool).await?;
        Ok((model, uses, effort.as_deref().and_then(from_word)))
    }

    /// Chooses how hard the AI thinks, also in the conversations that there are. A helper keeps what it was started with.
    pub async fn set_effort(&self, effort: Option<AiEffort>) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("update settings set effort = $1").bind(effort.map(word)).execute(&mut *tx).await?;
        sqlx::query("update conversations set effort = null where effort is not null and kind <> 'helper'")
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }

    /// Chooses a model for one kind of work, or leaves it to the home again.
    pub async fn set_model_for(&self, what: AiUse, name: Option<&str>) -> Result<()> {
        sqlx::query("update settings set uses = jsonb_strip_nulls(uses || jsonb_build_object($1::text, $2::text))")
            .bind(word(&what))
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Chooses the model for everything that has none of its own, among it what somebody says in a chat right now. Goes for
    /// conversations that began with another one, too.
    pub async fn set_model(&self, name: Option<&str>) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("update settings set model = $1, uses = uses - array['assistant', 'coding']")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query("update conversations set model = null where model is not null and kind <> 'helper'")
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }

    pub async fn set_time_zone(&self, name: &str) -> Result<()> {
        sqlx::query("update settings set time_zone = $1 where time_zone <> $1").bind(name).execute(&self.pool).await?;
        Ok(())
    }
}

/// The name an enum has in JSON, which is also what the database stores.
pub fn word(value: impl Serialize) -> String {
    serde_json::to_value(value).ok().and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default()
}

pub fn from_word<T: DeserializeOwned>(word: &str) -> Option<T> {
    serde_json::from_value(Value::String(word.into())).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::without_nul;

    #[test]
    fn only_the_nul_character_itself_goes_away() {
        let code = json!({ "text": "let end = \"\\u0000\";", "all": ["a\0b"] });
        let kept: serde_json::Value = serde_json::from_str(&without_nul(&code).unwrap()).unwrap();
        assert_eq!(kept, json!({ "text": "let end = \"\\u0000\";", "all": ["ab"] }));
    }
}
