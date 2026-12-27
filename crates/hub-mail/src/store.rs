//! The mail of one person, in a database of their own.

use std::collections::{BTreeMap, HashMap, HashSet};

use hub_home::HomeError;
use hub_protocol::{
    calendar::EventDetails,
    mail::{
        AboutAddress, Author, Away, Change, Counts, Did, Doubt, Draft, DraftContent, DraftState, Erase, FindNews,
        FindThreads, Folder, FolderRole, Kind, Mail, MailFile, MailNews, MailboxDetails, NewMail, Original, Party,
        Place, Reminder, Tells, Thread, ThreadLine, Threads, ToDo,
    },
};
use hub_search::Folded;
use jiff::Timestamp;
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp, ToSqlx};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sqlx::{FromRow, PgConnection, PgPool, types::Json};
use uuid::Uuid;

use crate::{
    MailError, Reader, Result,
    asked::{Asked, Wanted},
    awaiting,
    care::{labels_of_service, put_label},
    codes::code_in,
    content::{Content, READING, Stop, bare_subject},
    digest::{Digest, Idea},
    doubts::is_scam,
    handing::is_handled,
    history::{By, note, note_changes, note_elsewhere, note_since, states},
    invitations::{keep_invite, set_aside, waits},
    inviting::keep_said,
    logos::TRUSTED,
    looks::wants_looks,
    pictures::keep_page,
    to_dos,
};

/// How many conversations come at once.
const PAGE: i64 = 60;
/// Mails from one address that somebody marks as unread again. Once or twice can be chance.
const OFTEN: i64 = 3;
/// How many new mails are told about at once.
const MOST_NEWS: i64 = 20;
/// A promise that the service did not keep by then is forgotten, in minutes.
const PROMISE: i32 = 10;

/// Mails that are in no folder.
const LOST: &str = "select id from mails m where mailbox = $1 and not exists (select from copies where mail = m.id)";

/// The name something has in the protocol, to keep it in a column.
pub fn word<T: Serialize>(value: T) -> String {
    serde_json::to_value(value).ok().and_then(|word| word.as_str().map(str::to_owned)).unwrap_or_default()
}

pub fn from_word<T: DeserializeOwned>(word: &str) -> Option<T> {
    serde_json::from_value(word.into()).ok()
}

/// What the service still has to be told. A mail is found by its message id if its number is not known yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Errand {
    Mark {
        folder: String,
        uid: Option<i64>,
        message_id: String,
        /// `\Seen` or `\Flagged`.
        flag: String,
        on: bool,
    },
    Move {
        from: String,
        uid: Option<i64>,
        message_id: String,
        /// The id of a folder here, because the service may not have it yet.
        to: Uuid,
        /// Leaves it where it is, too.
        keep: bool,
    },
    /// Puts a mail that was sent into a folder.
    Keep { folder: String },
    /// Gives a folder its new name, by its id here.
    Rename { folder: String, name: String },
    /// Removes a folder that is only a label. The mails in it stay.
    RemoveLabel { folder: String },
    /// Deletes mails permanently.
    Erase {
        folder: String,
        /// What the numbers belong to. If the folder has another one by now, they mean other mails.
        validity: Option<i64>,
        mails: Vec<(Option<i64>, String)>,
    },
}

#[derive(FromRow)]
pub struct ErrandRow {
    pub id: i64,
    pub what: Json<Errand>,
    pub raw: Option<Vec<u8>>,
    pub tries: i32,
}

#[derive(Debug, Clone, FromRow)]
pub struct MailboxRow {
    pub id: Uuid,
    pub address: String,
    pub name: String,
    pub signature: String,
    pub assistant: bool,
    pub away: Option<Json<Away>>,
    pub loads_pictures: bool,
    pub syncs_drafts: bool,
    pub follows_up: bool,
}

const MAILBOX: &str = "id, address, name, signature, assistant, away, loads_pictures, syncs_drafts, follows_up";

impl MailboxRow {
    /// Fails unless the assistant gets to see this mailbox.
    pub fn allow(&self) -> Result<()> {
        if self.assistant { Ok(()) } else { Err(MailError::NotAllowed { address: self.address.clone() }) }
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct FolderRow {
    pub id: Uuid,
    pub path: Option<String>,
    pub name: String,
    pub role: Option<String>,
    pub has_all: bool,
    pub validity: Option<i64>,
    pub next_uid: Option<i64>,
    pub state: Option<i64>,
    pub there: i32,
    pub label: Option<Uuid>,
}

const FOLDER: &str = "id, path, name, role, has_all, validity, next_uid, state, there, label";

impl FolderRow {
    pub fn role(&self) -> Option<FolderRole> {
        from_word(self.role.as_deref()?)
    }
}

/// A folder as the service describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderThere {
    pub path: String,
    pub name: String,
    pub role: Option<FolderRole>,
    pub has_all: bool,
}

#[derive(Debug, Clone, Copy, FromRow)]
pub struct CopyRow {
    pub uid: i64,
    pub seen: bool,
    pub flagged: bool,
}

/// A mail that is in a folder and was not known to be there.
pub struct Arrived {
    pub uid: i64,
    pub seen: bool,
    pub flagged: bool,
    pub is: Is,
}

pub enum Is {
    /// Here already, from another folder, by its message id.
    Known(String),
    New(Box<Content>),
}

#[derive(FromRow)]
struct ThreadRow {
    id: Uuid,
    mailbox: Uuid,
    subject: String,
    at: SqlTimestamp,
    kind: String,
    gist: Option<String>,
    to_answer: bool,
    to_remember: bool,
    mails: i32,
    unread: bool,
    is_read_by_ai: bool,
    flagged: bool,
    has_files: bool,
    folders: Vec<Uuid>,
    labels: Vec<Uuid>,
    snoozed_until: Option<SqlTimestamp>,
    is_back: bool,
    muted: bool,
    is_doubtful: bool,
    rule: Option<Uuid>,
    to_do: Option<String>,
    due: Option<SqlDate>,
    is_done: bool,
    task: Option<Uuid>,
    remind_at: Option<SqlTimestamp>,
    is_overdue: bool,
    awaits: Option<String>,
}

/// Whether somebody waits to hear whether the person comes to something.
macro_rules! is_invited {
    () => {
        concat!(
            "exists (select from invitations i join mails m on m.id = i.mail where m.thread = t.id and ",
            waits!(),
            ")"
        )
    };
}

const THREAD: &str = concat!(
    "t.id, t.mailbox, t.subject, t.shown_at as at, t.kind, t.gist, t.to_remember, t.mails, t.unread, t.is_read_by_ai,
     t.flagged, t.has_files, t.folders, t.labels, t.snoozed_until, t.back_at is not null as is_back, t.muted, t.is_doubtful,
     (select id from rules where id = t.rule) as rule, case when t.dropped is null then t.to_do end as to_do, t.due,
     t.done_at is not null as is_done, case when t.told is not null then t.task end as task, t.remind_at, t.is_overdue, t.awaits,
     (t.to_answer or ",
    is_invited!(),
    ") as to_answer"
);

/// Those that somebody has to answer.
const WAITS: &str = concat!("(t.to_answer or ", is_invited!(), ")");
/// Those that somebody still has to do something about, which can be to ask again.
const HAS_TO_DO: &str = concat!(
    "(t.to_do is not null and t.done_at is null and t.dropped is null or t.is_overdue or ",
    is_invited!(),
    ") and not t.is_doubtful"
);
/// What is in the inbox: what the service has there, and what came back, without what somebody has put off.
const IN_INBOX: &str = "((t.roles @> '{inbox}' or t.back_at is not null) and t.snoozed_until is null)";
/// Those that somebody wants an answer to. Whoever puts one away after the reminder has dealt with it.
const AWAITING: &str = "t.remind_at is not null and not t.muted and not t.is_gone and (not t.is_overdue
    or (t.roles @> '{inbox}' or t.back_at is not null) and t.snoozed_until is null)";

#[derive(Clone, FromRow)]
pub struct MailRow {
    pub id: Uuid,
    pub mailbox: Uuid,
    pub message_id: String,
    pub refs: Vec<String>,
    pub sender: Json<Party>,
    pub receivers: Json<Vec<Party>>,
    pub copied: Json<Vec<Party>>,
    pub reply_to: Json<Vec<Party>>,
    pub subject: String,
    pub at: SqlTimestamp,
    pub body: String,
    pub quoted: String,
    pub files: Json<Vec<MailFile>>,
    pub has_page: bool,
    pub is_designed: bool,
    pub unsubscribe: Option<Json<Stop>>,
    pub is_automatic: bool,
    pub is_mine: bool,
    pub seen: bool,
    pub flagged: bool,
    pub thread: Uuid,
    pub doubts: Json<Vec<Doubt>>,
    pub is_vouched: bool,
    pub is_proven: Option<bool>,
}

pub const MAIL: &str = "m.id, m.mailbox, m.message_id, m.refs, m.sender, m.receivers, m.copied, m.reply_to, \
                        m.subject, m.at, m.body, m.quoted, m.files, m.has_page, m.is_designed, m.unsubscribe, m.is_automatic, \
                        m.is_mine, m.seen, m.flagged, m.thread, m.doubts, m.is_vouched, m.is_proven";

/// Nobody looks for spam, or for what they threw away.
pub const FINDABLE: &str = "exists (select from copies c join folders f on f.id = c.folder
                                where c.mail = m.id and coalesce(f.role, '') not in ('trash', 'spam'))";

impl MailRow {
    fn show(self) -> Mail {
        Mail {
            id: self.id,
            from: self.sender.0,
            to: self.receivers.0,
            cc: self.copied.0,
            at: self.at.to_jiff(),
            text: self.body,
            quoted: self.quoted,
            files: self.files.0,
            unread: !self.seen,
            flagged: self.flagged,
            is_mine: self.is_mine,
            has_page: self.has_page,
            is_designed: self.is_designed,
            doubts: if self.is_vouched { vec![] } else { self.doubts.0 },
            is_proven: self.is_proven,
            invitation: None,
            guest_answer: None,
        }
    }
}

#[derive(FromRow)]
pub struct DraftRow {
    pub id: Uuid,
    pub mailbox: Uuid,
    pub receivers: Json<Vec<Party>>,
    pub copied: Json<Vec<Party>>,
    pub hidden: Json<Vec<Party>>,
    pub subject: String,
    pub body: String,
    pub answers: Option<Uuid>,
    pub passes_on: Option<Uuid>,
    pub state: String,
    pub until: Option<SqlTimestamp>,
    pub problem: Option<String>,
    pub by_ai: bool,
    pub remind_at: Option<SqlTimestamp>,
    pub event: Option<Json<EventDetails>>,
    /// Who sent it with that event or answer.
    pub event_for: Option<Uuid>,
    pub answer: Option<String>,
    /// The event that it tells the guests of, and what.
    pub tells: Option<Uuid>,
    pub news: Option<String>,
    pub sent_by_assistant: bool,
    /// Whether somebody chose when it goes out.
    pub scheduled: bool,
    /// Since when it cannot be sent.
    pub failing_since: Option<SqlTimestamp>,
    pub changed_at: SqlTimestamp,
    /// Whether another program gave it a look that is lost once somebody changes the text.
    pub styled: bool,
    /// Whether the signature and what it answers go below the text.
    pub signs: bool,
    pub quotes: bool,
    /// The conversation of the mail it answers or passes on, who sent that and when.
    pub thread: Option<Uuid>,
    pub from: Option<Json<Party>>,
    pub from_at: Option<SqlTimestamp>,
    pub from_designed: bool,
    /// Whether what goes out below it is here already.
    pub has_original: bool,
    /// Whether the service has it like this.
    pub is_synced: bool,
}

/// Without the page of another program, which only counts when it goes out.
const DRAFT: &str =
    "select d.id, d.mailbox, d.receivers, d.copied, d.hidden, d.subject, d.body, d.answers, d.passes_on, d.state,
         d.until, d.problem, d.by_ai, d.remind_at, d.event, d.event_for, d.answer, d.tells, d.news, d.sent_by_assistant, d.scheduled,
         d.failing_since, d.changed_at, d.styled, d.signs, d.quotes, m.thread, m.sender as from, m.at as from_at,
         coalesce(m.is_designed, false) as from_designed,
         exists (select from draft_originals o where o.draft = d.id) as has_original,
         exists (select from draft_copies c where c.draft = d.id and c.mailbox = d.mailbox and c.version = d.changed_at)
             as is_synced
     from drafts d left join mails m on m.id = coalesce(d.answers, d.passes_on)
     where d.gone_at is null";

/// A file of a draft: its number, name, type, and how large it is.
type DraftFile = (i64, String, String, i32);

fn draft(row: DraftRow, files: Vec<DraftFile>) -> Draft {
    let files = files.into_iter().map(|(index, name, mime, size)| MailFile {
        index: index as u32,
        name,
        mime,
        size: size as u64,
    });
    Draft {
        id: row.id,
        content: row.content(),
        files: files.collect(),
        thread: row.thread.filter(|_| row.answers.is_some()),
        state: row.state(),
        original: row.original(),
        by_ai: row.by_ai,
        is_styled: row.styled,
        is_synced: row.is_synced,
        remind_at: row.remind_at.map(|at| at.to_jiff()),
        changed_at: row.changed_at.to_jiff(),
    }
}

impl DraftRow {
    fn original(&self) -> Option<Original> {
        let mail = self.answers.or(self.passes_on);
        (self.has_original || mail.is_some()).then(|| Original {
            // The mail of an answer stays known for as long as that has a place in a conversation.
            is_passed_on: self.answers.is_none(),
            is_designed: self.from_designed,
            mail,
            from: self.from.as_ref().map(|from| from.0.clone()),
            at: self.from_at.map(|at| at.to_jiff()),
        })
    }

    pub fn state(&self) -> DraftState {
        match self.state.as_str() {
            "waiting" => DraftState::Waiting {
                until: self.until.map_or(Timestamp::UNIX_EPOCH, |until| until.to_jiff()),
                problem: self.problem.clone(),
            },
            "sending" => DraftState::Sending,
            "failed" => DraftState::Failed { reason: self.problem.clone().unwrap_or_default() },
            _ => DraftState::Writing,
        }
    }

    pub fn content(&self) -> DraftContent {
        DraftContent {
            mailbox: self.mailbox,
            to: self.receivers.0.clone(),
            cc: self.copied.0.clone(),
            bcc: self.hidden.0.clone(),
            subject: self.subject.clone(),
            text: self.body.clone(),
            signs: self.signs,
            quotes: self.quotes,
            event: self.event.as_ref().map(|event| event.0.clone()),
            answer: self.answer.as_deref().and_then(from_word),
            tells: self.tells(),
        }
    }

    pub fn tells(&self) -> Option<Tells> {
        Some(Tells { event: self.tells?, news: from_word(self.news.as_deref()?)? })
    }
}

/// What the AI says about a conversation.
#[derive(Debug, Clone)]
pub struct Sorted {
    pub thread: Uuid,
    pub kind: Kind,
    pub gist: String,
    pub to_answer: bool,
    pub to_remember: bool,
    /// Whether they have to do anything about it.
    pub to_do: bool,
    /// Whether it wants to trick them.
    pub is_scam: bool,
}

/// From so many mails or characters on, somebody is glad about the points of a conversation.
pub const LONG: (i32, i64) = (4, 2500);

/// PostgreSQL keeps at most a megabyte of words for one mail.
const MOST_WORDS: usize = 300_000;

/// Which mails an [`Asked`] is about, with its parts from the sixteenth on.
const FITTING: &str = "where ($16::text is null or m.words @@ to_tsquery('simple', $16))
    -- What is wanted begins with a plus, and what is not with a minus.
    and not exists (select from jsonb_array_elements($17::jsonb) as wanted where (wanted ->> 'is')::boolean
        <> (concat_ws(' ', m.sender ->> 'name', m.sender ->> 'address') ilike wanted ->> 'like'
            or wanted -> 'addresses' ? lower(m.sender ->> 'address')))
    and not exists (select from jsonb_array_elements($18::jsonb) as wanted where (wanted ->> 'is')::boolean
        <> ((m.receivers || m.copied)::text ilike wanted ->> 'like'
            or exists (select from jsonb_array_elements(m.receivers || m.copied) as party
                where wanted -> 'addresses' ? lower(party ->> 'address'))))
    and not exists (select from unnest($19::text[]) as wanted where starts_with(wanted, '+')
        <> (m.subject ilike substr(wanted, 2)))
    and not exists (select from unnest($20::text[]) as wanted where starts_with(wanted, '+')
        <> exists (select from jsonb_array_elements(m.files) as file where file ->> 'name' ilike substr(wanted, 2)))
    and ($21::boolean is null or (m.files <> '[]') = $21)
    and ($22::timestamptz is null or m.at >= $22) and ($23::timestamptz is null or m.at < $23)
    and not exists (select from jsonb_array_elements($28::jsonb) as wanted where (wanted ->> 'is')::boolean
        <> exists (select from jsonb_array_elements(m.sender || m.receivers || m.copied) as party
            where concat_ws(' ', party ->> 'name', party ->> 'address') ilike wanted ->> 'like'
                or wanted -> 'addresses' ? lower(party ->> 'address')))";

fn people(all: &[Wanted]) -> Json<Vec<Value>> {
    Json(all.iter().map(Wanted::as_party).collect())
}

fn parts(all: &[Wanted]) -> Vec<String> {
    all.iter().map(Wanted::as_part).collect()
}

fn everybody(content: &Content) -> Vec<&Party> {
    [&content.from].into_iter().chain(&content.to).chain(&content.cc).collect()
}

/// What a search looks at, in the same letters as the question. Names of files count as well.
fn searchable(content: &Content) -> String {
    let everybody = everybody(content);
    let people = everybody.iter().flat_map(|party| [&party.name, &party.address]);
    let files = content.files.iter().map(|file| &file.name);
    let all: Vec<&str> =
        [&content.subject].into_iter().chain(people).chain(files).chain([&content.text]).map(String::as_str).collect();
    let mut words = Folded::new(&all.join(" ")).text;
    words.truncate(words.floor_char_boundary(MOST_WORDS));
    words
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Store {
    pub pool: PgPool,
    /// Only the mail in these mailboxes. Nothing says that there is more.
    pub only: Option<Vec<Uuid>>,
}

impl Store {
    pub async fn open(pool: PgPool) -> Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &pool).await.map_err(HomeError::from)?;
        sqlx::raw_sql(hub_postgres::trash::TABLES).execute(&pool).await?;
        Ok(Self { pool, only: None })
    }

    /// The same without the mail that the assistant must not see.
    pub async fn for_the_assistant(self) -> Result<Self> {
        let only = sqlx::query_scalar("select id from mailboxes where assistant").fetch_all(&self.pool).await?;
        Ok(Self { only: Some(only), ..self })
    }

    /// Whoever finds something by its id asks this before anybody sees it.
    pub fn has(&self, mailbox: Uuid) -> bool {
        self.only.as_ref().is_none_or(|only| only.contains(&mailbox))
    }

    // Mailboxes

    pub async fn mailboxes(&self) -> Result<Vec<MailboxRow>> {
        let query = format!("select {MAILBOX} from mailboxes order by added_at");
        let mut rows: Vec<MailboxRow> = sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?;
        rows.retain(|row| self.has(row.id));
        Ok(rows)
    }

    pub async fn mailbox(&self, id: Uuid) -> Result<MailboxRow> {
        let query = format!("select {MAILBOX} from mailboxes where id = $1");
        let row = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(id).fetch_optional(&self.pool).await?;
        row.filter(|row: &MailboxRow| self.has(row.id)).ok_or(MailError::NotFound)
    }

    pub async fn add_mailbox(&self, id: Uuid, address: &str, name: &str) -> Result<()> {
        sqlx::query("insert into mailboxes (id, address, name) values ($1, $2, $3) on conflict do nothing")
            .bind(id)
            .bind(address)
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn change_mailbox(&self, id: Uuid, details: &MailboxDetails) -> Result<()> {
        sqlx::query(
            "update mailboxes set name = $2, signature = $3, assistant = $4, loads_pictures = $5, syncs_drafts = $6,
                 follows_up = $7
             where id = $1",
        )
        .bind(id)
        .bind(details.name.trim())
        .bind(details.signature.trim_end())
        .bind(details.assistant)
        .bind(details.loads_pictures)
        .bind(details.syncs_drafts)
        .bind(details.follows_up)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Everybody can hear it again after it was off.
    pub async fn set_away(&self, id: Uuid, away: Option<&Away>) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("update mailboxes set away = $2 where id = $1")
            .bind(id)
            .bind(away.map(Json))
            .execute(&mut *tx)
            .await?;
        if away.is_none() {
            sqlx::query("delete from told_away where mailbox = $1").bind(id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn remove_mailbox(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from mailboxes where id = $1").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    // Folders

    pub async fn folders(&self, mailbox: Uuid) -> Result<Vec<FolderRow>> {
        let query = format!("select {FOLDER} from folders where mailbox = $1 order by role is null, name");
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(mailbox).fetch_all(&self.pool).await?)
    }

    pub async fn show_folders(&self, mailbox: Uuid) -> Result<Vec<Folder>> {
        let unread: Vec<(Uuid, i64)> = sqlx::query_as(
            "select folder, count(*) from threads, unnest(folders) as folder where unread and mailbox = $1 group by 1",
        )
        .bind(mailbox)
        .fetch_all(&self.pool)
        .await?;
        let unread: HashMap<_, _> = unread.into_iter().collect();
        let folders = self.folders(mailbox).await?.into_iter();
        Ok(folders
            .map(|folder| Folder {
                id: folder.id,
                role: folder.role(),
                name: folder.name,
                unread: unread.get(&folder.id).map_or(0, |count| *count as u32),
                label: folder.label,
            })
            .collect())
    }

    /// Writes down which folders there are now.
    pub async fn set_folders(&self, mailbox: Uuid, there: &[FolderThere]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let paths: Vec<_> = there.iter().map(|folder| folder.path.as_str()).collect();
        let gone: Vec<Uuid> =
            sqlx::query_scalar("select id from folders where mailbox = $1 and path is not null and not path = any($2)")
                .bind(mailbox)
                .bind(&paths)
                .fetch_all(&mut *tx)
                .await?;
        for folder in gone {
            let mails: Vec<Uuid> = sqlx::query_scalar("delete from copies where folder = $1 returning mail")
                .bind(folder)
                .fetch_all(&mut *tx)
                .await?;
            sqlx::query("delete from folders where id = $1").bind(folder).execute(&mut *tx).await?;
            tidy_up(&mut tx, &mails).await?;
        }
        for folder in there {
            let role = folder.role.map(word);
            // One that the hub wanted to have is there now.
            sqlx::query(
                "update folders f set path = $2 where mailbox = $1 and path is null
                     and (role = $3 or (role is null and $3::text is null and name = $4))
                     and not exists (select from folders where mailbox = $1 and path = $2)",
            )
            .bind(mailbox)
            .bind(&folder.path)
            .bind(&role)
            .bind(&folder.name)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "insert into folders (mailbox, path, name, role, has_all) values ($1, $2, $3, $4, $5)
                 on conflict (mailbox, path) do update
                 set name = excluded.name, role = excluded.role, has_all = excluded.has_all",
            )
            .bind(mailbox)
            .bind(&folder.path)
            .bind(&folder.name)
            .bind(role)
            .bind(folder.has_all)
            .execute(&mut *tx)
            .await?;
        }
        if there.iter().any(|folder| folder.has_all) {
            labels_of_service(&mut tx, mailbox).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// A folder has another name at the service now. What still has to be done in it goes there.
    pub async fn folder_moved(&self, mailbox: Uuid, from: &str, to: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("update folders set path = $3 where mailbox = $1 and path = $2")
            .bind(mailbox)
            .bind(from)
            .bind(to)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "update errands set what = what || case what ->> 'do'
                 when 'move' then jsonb_build_object('from', $3::text)
                 else jsonb_build_object('folder', $3::text) end
             where mailbox = $1 and coalesce(what ->> 'from', what ->> 'folder') = $2",
        )
        .bind(mailbox)
        .bind(from)
        .bind(to)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Remembers what the service said about a folder that is the same here now.
    pub async fn folder_is_current(&self, folder: &FolderRow) -> Result<()> {
        sqlx::query("update folders set validity = $2, next_uid = $3, state = $4, there = $5 where id = $1")
            .bind(folder.id)
            .bind(folder.validity)
            .bind(folder.next_uid)
            .bind(folder.state)
            .bind(folder.there)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Looks at everything again the next time.
    pub async fn doubt(&self, mailbox: Uuid) -> Result<()> {
        sqlx::query("update folders set next_uid = null, state = null where mailbox = $1")
            .bind(mailbox)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The service counts from the beginning again, so the numbers mean nothing any more. The mails stay.
    pub async fn forget_numbers(&self, folder: Uuid) -> Result<()> {
        sqlx::query("update copies set uid = null, since = now() where folder = $1")
            .bind(folder)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn copies(&self, folder: Uuid) -> Result<Vec<CopyRow>> {
        Ok(sqlx::query_as("select uid, seen, flagged from copies where folder = $1 and uid is not null")
            .bind(folder)
            .fetch_all(&self.pool)
            .await?)
    }

    /// Which of these mails in a folder are here already, so that nobody has to fetch them. What is among the sent ones
    /// counts only once it is known to be from the person, see [`add_mail`].
    pub async fn known(&self, mailbox: Uuid, folder: &FolderRow, message_ids: &[String]) -> Result<HashSet<String>> {
        let known: Vec<String> = sqlx::query_scalar(
            "select message_id from mails where mailbox = $1 and message_id = any($2) and (is_mine or not $3)",
        )
        .bind(mailbox)
        .bind(message_ids)
        .bind(folder.role() == Some(FolderRole::Sent))
        .fetch_all(&self.pool)
        .await?;
        Ok(known.into_iter().collect())
    }

    // What the service says

    /// Takes in mails that are in a folder. Answers whether it did, or whether somebody changed something meanwhile and
    /// what the service said is old.
    pub async fn take_in(&self, mailbox: &MailboxRow, folder: &FolderRow, arrived: Vec<Arrived>) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        if has_errands(&mut tx, mailbox.id).await? {
            return Ok(false);
        }
        let known: Vec<&String> =
            arrived.iter().filter_map(|one| if let Is::Known(id) = &one.is { Some(id) } else { None }).collect();
        let known: Vec<Uuid> =
            sqlx::query_scalar("select distinct thread from mails where mailbox = $1 and message_id = any($2)")
                .bind(mailbox.id)
                .bind(known)
                .fetch_all(&mut *tx)
                .await?;
        let mut before = states(&mut tx, &known).await?;
        let (mut threads, mut new) = (vec![], vec![]);
        for Arrived { uid, seen, flagged, is } in arrived {
            let mail = match is {
                Is::Known(message_id) => {
                    let known: Option<(Uuid, Uuid)> =
                        sqlx::query_as("select id, thread from mails where mailbox = $1 and message_id = $2")
                            .bind(mailbox.id)
                            .bind(message_id)
                            .fetch_optional(&mut *tx)
                            .await?;
                    // It went in this moment. The next look finds it again.
                    let Some((mail, thread)) = known else { continue };
                    threads.push(thread);
                    mail
                }
                Is::New(content) => {
                    let is_by_service = folder.role() == Some(FolderRole::Spam) && is_new(content.at);
                    let (mail, thread) = add_mail(&mut tx, mailbox, folder, *content, seen, flagged).await?;
                    if is_by_service {
                        let spam = Did::Moved { role: folder.role(), name: folder.name.clone() };
                        note(&mut tx, &[thread], &By::new(Author::Service).did(vec![spam])).await?;
                    }
                    threads.push(thread);
                    new.push(thread);
                    mail
                }
            };
            // The hub may have known that it would come.
            let promised = sqlx::query(
                "update copies set uid = $3, seen = $4, flagged = $5
                 where id = (select id from copies where folder = $1 and mail = $2 and uid is null limit 1)
                     and not exists (select from copies where folder = $1 and uid = $3)",
            )
            .bind(folder.id)
            .bind(mail)
            .bind(uid)
            .bind(seen)
            .bind(flagged)
            .execute(&mut *tx)
            .await?;
            if promised.rows_affected() == 0 {
                sqlx::query(
                    "insert into copies (folder, mail, uid, seen, flagged) values ($1, $2, $3, $4, $5)
                     on conflict do nothing",
                )
                .bind(folder.id)
                .bind(mail)
                .bind(uid)
                .bind(seen)
                .bind(flagged)
                .execute(&mut *tx)
                .await?;
            }
        }
        refresh(&mut tx, &threads).await?;
        // Where something new comes in, nobody has moved the rest.
        before.retain(|state| !new.contains(&state.id));
        note_elsewhere(&mut tx, &before).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Mails that the hub read when it did not see as much in them, the newest first: the folder, the number, the id and
    /// whether the person wrote it. Older ones wait until somebody opens them.
    pub async fn outdated(&self, mailbox: Uuid, most: i64) -> Result<Vec<(Uuid, i64, Uuid, bool)>> {
        // What came back may say something else than what somebody sent. See `add_mail`.
        Ok(sqlx::query_as(
            "select c.folder, c.uid, m.id, m.is_mine from mails m join copies c on c.mail = m.id join folders f on f.id = c.folder
             where m.mailbox = $1 and m.reading < $2 and m.at > now() - interval '1 year'
                 and c.uid is not null and f.path is not null
                 and (not m.is_mine or f.role is not distinct from 'sent' or not exists (
                     select from copies s join folders g on g.id = s.folder where s.mail = m.id and g.role = 'sent'))
             order by m.at desc limit $3",
        )
        .bind(mailbox)
        .bind(READING)
        .bind(most)
        .fetch_all(&self.pool)
        .await?)
    }

    /// The same in one conversation, without what the person wrote.
    pub async fn outdated_in(&self, thread: Uuid, most: i64) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select id from mails where thread = $1 and reading < $2 and not is_mine order by at desc limit $3",
        )
        .bind(thread)
        .bind(READING)
        .bind(most)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Takes over what the hub now sees in a mail that it has. Nothing means that there is no more to see. Answers whether
    /// somebody would notice.
    pub async fn read_again(&self, mail: Uuid, content: Option<Content>) -> Result<bool> {
        let row = self.mail(mail).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("update mails set reading = $2 where id = $1").bind(mail).bind(READING).execute(&mut *tx).await?;
        let content = content.filter(|content| content.message_id == row.message_id);
        let Some(content) = content else {
            tx.commit().await?;
            return Ok(false);
        };
        let is_other = row.files.0 != content.files
            || row.is_designed != content.is_designed
            || (row.body.as_str(), row.quoted.as_str()) != (content.text.as_str(), content.quoted.as_str());
        sqlx::query(
            "update mails set body = $2, quoted = $3, files = $4, has_page = $5, is_designed = $6, unsubscribe = $7,
                 is_automatic = $8, words = to_tsvector('simple', $9), is_proven = $10, checked_by = $11 where id = $1",
        )
        .bind(mail)
        .bind(&content.text)
        .bind(&content.quoted)
        .bind(Json(&content.files))
        .bind(content.has_page)
        .bind(content.is_designed)
        .bind(content.unsubscribe.as_ref().map(Json))
        .bind(content.is_automatic)
        .bind(searchable(&content))
        .bind(is_proven(&mut tx, row.mailbox, &content).await?)
        .bind(&content.checked_by)
        .execute(&mut *tx)
        .await?;
        keep_invite(&mut tx, row.mailbox, mail, content.invite.as_ref()).await?;
        keep_said(&mut tx, row.mailbox, mail, content.said.as_ref()).await?;
        sqlx::query("delete from pages where mail = $1").bind(mail).execute(&mut *tx).await?;
        if let Some(page) = content.page {
            keep_page(&mut tx, mail, &page, true).await?;
        }
        if is_other {
            sqlx::query("insert into to_index values ($1) on conflict do nothing").bind(mail).execute(&mut *tx).await?;
            refresh(&mut tx, &[row.thread]).await?;
        }
        tx.commit().await?;
        Ok(is_other)
    }

    /// Takes over what was read, flagged, moved or deleted elsewhere. `Ok(false)` as in [`Self::take_in`].
    pub async fn take_over(
        &self,
        mailbox: Uuid,
        folder: Uuid,
        marks: &[(i64, bool, bool)],
        gone: &[i64],
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        if has_errands(&mut tx, mailbox).await? {
            return Ok(false);
        }
        let touched: Vec<Uuid> = sqlx::query_scalar(
            "select distinct m.thread from copies c join mails m on m.id = c.mail where c.folder = $1 and c.uid = any($2)",
        )
        .bind(folder)
        .bind(marks.iter().map(|(uid, ..)| *uid).chain(gone.iter().copied()).collect::<Vec<_>>())
        .fetch_all(&mut *tx)
        .await?;
        let before = states(&mut tx, &touched).await?;
        let mut mails: Vec<Uuid> = vec![];
        for (uid, seen, flagged) in marks {
            let changed: Option<Uuid> = sqlx::query_scalar(
                "update copies set seen = $3, flagged = $4 where folder = $1 and uid = $2 returning mail",
            )
            .bind(folder)
            .bind(uid)
            .bind(seen)
            .bind(flagged)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(mail) = changed else { continue };
            sqlx::query("update mails set seen = $2, flagged = $3 where id = $1")
                .bind(mail)
                .bind(seen)
                .bind(flagged)
                .execute(&mut *tx)
                .await?;
            mails.push(mail);
        }
        mails.extend(
            sqlx::query_scalar::<_, Uuid>("delete from copies where folder = $1 and uid = any($2) returning mail")
                .bind(folder)
                .bind(gone)
                .fetch_all(&mut *tx)
                .await?,
        );
        mails.extend(
            sqlx::query_scalar::<_, Uuid>(
                "delete from copies where folder = $1 and uid is null and since < now() - make_interval(mins => $2)
                 returning mail",
            )
            .bind(folder)
            .bind(PROMISE)
            .fetch_all(&mut *tx)
            .await?,
        );
        // What is not in this folder any more can turn up in another one. See [`Self::let_go`].
        let threads = threads_with(&mut tx, &mails).await?;
        refresh(&mut tx, &threads).await?;
        note_elsewhere(&mut tx, &before).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Whether there are mails that another program took out of a folder, and that did not turn up in another one yet.
    pub async fn has_lost(&self, mailbox: Uuid) -> Result<bool> {
        let query = format!("select exists ({LOST})");
        Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(query)).bind(mailbox).fetch_one(&self.pool).await?)
    }

    /// All folders were looked at, so these mails are nowhere any more.
    pub async fn let_go(&self, mailbox: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let lost: Vec<Uuid> = sqlx::query_scalar(LOST).bind(mailbox).fetch_all(&mut *tx).await?;
        tidy_up(&mut tx, &lost).await?;
        tx.commit().await?;
        Ok(())
    }

    // What the service has to be told

    pub async fn next_errand(&self, mailbox: Uuid) -> Result<Option<ErrandRow>> {
        Ok(sqlx::query_as("select id, what, raw, tries from errands where mailbox = $1 order by id limit 1")
            .bind(mailbox)
            .fetch_optional(&self.pool)
            .await?)
    }

    pub async fn errand_done(&self, id: i64) -> Result<()> {
        sqlx::query("delete from errands where id = $1").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn errand_failed(&self, id: i64) -> Result<()> {
        sqlx::query("update errands set tries = tries + 1 where id = $1").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    // Conversations

    pub async fn counts(&self) -> Result<Counts> {
        let query = format!(
            "select count(*) filter (where unread and kind = 'for_you'),
                 count(*) filter (where unread and kind = 'updates'), count(*) filter (where unread and kind = 'news'),
                 count(*) filter (where {WAITS}),
                 (select count(*) from threads t where {AWAITING} and ($1::uuid[] is null or mailbox = any($1)))
             from threads t where {IN_INBOX} and ($1::uuid[] is null or mailbox = any($1))"
        );
        let rows: (i64, i64, i64, i64, i64) =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&self.only).fetch_one(&self.pool).await?;
        let all = [rows.0, rows.1, rows.2, rows.3, rows.4].map(|count| count as u32);
        let [for_you, updates, news, to_answer, awaiting] = all;
        Ok(Counts { for_you, updates, news, to_answer, awaiting })
    }

    pub async fn find(&self, find: &FindThreads, asked: &Asked) -> Result<Threads> {
        let (mut folders, mut labels, mut roles): (Vec<Uuid>, Vec<Uuid>, Vec<String>) = Default::default();
        let (mut not, mut kind, mut to_answer, mut flagged, mut is_gone) = (None, None, false, false, None);
        let mut is = "true";
        let in_inbox_to_do = format!("{IN_INBOX} and {HAS_TO_DO}");
        let place = asked.place_in(find.place);
        match place {
            Place::Inbox(part) => (is, kind) = (IN_INBOX, part.map(word)),
            Place::ToAnswer => (is, to_answer) = (IN_INBOX, true),
            Place::ToDo => is = &in_inbox_to_do,
            Place::Snoozed => is = "t.snoozed_until is not null",
            Place::Awaiting => is = AWAITING,
            Place::Label(label) => {
                labels.push(label);
                is_gone = Some(false);
            }
            Place::Flagged => (flagged, is_gone) = (true, Some(false)),
            Place::Sent => roles.push("sent".into()),
            Place::Archive => {
                roles.push("archive".into());
                not = Some("inbox");
            }
            Place::Spam => roles.push("spam".into()),
            Place::Trash => roles.push("trash".into()),
            Place::Folder(folder) => folders.push(folder),
            Place::Everywhere => is_gone = Some(false),
        }
        let query = format!(
            "select {THREAD} from threads t
             where {is} and t.labels @> $15 and t.folders @> $1 and t.roles @> $2 and ($3::text is null or not $3 = any(t.roles))
                 and ($4::text is null or t.kind = $4) and (not $5 or {WAITS}) and (not $6 or t.flagged)
                 and ($7::boolean is null or t.is_gone = $7) and ($8::uuid is null or t.mailbox = $8)
                 and ($14::uuid[] is null or t.mailbox = any($14))
                 and (not $9 or t.unread) and ($10::timestamptz is null or (t.shown_at, t.id) < ($10, $13))
                 and (not $11 or t.id in (select m.thread from mails m {FITTING}))
                 and ($24::boolean is null or t.unread = $24) and ($25::boolean is null or t.flagged = $25)
                 and ($26::boolean is null or t.muted = $26)
                 and not exists (select from unnest($27::text[]) as wanted where starts_with(wanted, '+') <> exists (
                     select from labels l where t.labels @> array[l.id] and lower(l.name) = substr(wanted, 2)))
             order by t.shown_at desc, t.id desc limit $12",
        );
        let mut rows: Vec<ThreadRow> = sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(folders)
            .bind(roles)
            .bind(not)
            .bind(kind)
            .bind(to_answer)
            .bind(flagged)
            .bind(is_gone)
            .bind(find.mailbox)
            .bind(find.unread)
            .bind(find.after.map(|last| last.at.to_sqlx()))
            .bind(asked.is_about_mails())
            .bind(PAGE + 1)
            .bind(find.after.map(|last| last.id))
            .bind(&self.only)
            .bind(labels)
            .bind(&asked.words)
            .bind(people(&asked.from))
            .bind(people(&asked.to))
            .bind(parts(&asked.subject))
            .bind(parts(&asked.files))
            .bind(asked.has_files)
            .bind(asked.since.map(|at| at.to_sqlx()))
            .bind(asked.until.map(|at| at.to_sqlx()))
            .bind(asked.unread)
            .bind(asked.flagged)
            .bind(asked.muted)
            .bind(asked.labels.iter().map(Wanted::as_name).collect::<Vec<_>>())
            .bind(people(&asked.with))
            .fetch_all(&self.pool)
            .await?;
        let has_more = rows.len() as i64 > PAGE;
        rows.truncate(PAGE as usize);
        if place == Place::Snoozed && !has_more {
            // What comes back first.
            rows.sort_by_key(|row| row.snoozed_until.map(|until| until.to_jiff()));
        }
        if place == Place::Awaiting && !has_more {
            rows.sort_by_key(|row| row.remind_at.map(|at| at.to_jiff()));
        }
        Ok(Threads { threads: self.lines(rows).await?, has_more })
    }

    /// Mail that came after a certain one. A mailbox that is new here brings many old ones, which are no news.
    /// `handled` says since when the assistant handles what comes into a mailbox.
    pub async fn news(&self, find: &FindNews, handled: &HashMap<Uuid, Timestamp>) -> Result<MailNews> {
        #[derive(FromRow)]
        struct News {
            id: Uuid,
            thread: Uuid,
            mailbox: Uuid,
            sender: Json<Party>,
            is_automatic: bool,
            is_trusted: bool,
            subject: String,
            body: String,
            kind: String,
            seen: bool,
            is_doubtful: bool,
            is_from_now: bool,
        }
        let Some(after) = find.after else {
            // Ids go by the time, so everything that comes from now on is after this one.
            return Ok(MailNews { newest: Uuid::now_v7(), mails: vec![] });
        };
        let query = format!(
            "select m.id, m.thread, m.mailbox, m.sender, m.is_automatic, {TRUSTED} as is_trusted, m.subject, left(m.body, 4000) as body, t.kind, m.seen,
                 m.doubts <> '[]' and not m.is_vouched as is_doubtful, m.at > now() - interval '10 minutes' as is_from_now
             from mails m join threads t on t.id = m.thread
             where m.id > $1 and not m.is_mine and m.at > now() - interval '2 days' and t.roles @> '{{inbox}}'
                 -- A rule can still put it somewhere else.
                 and not exists (select from mails f where f.is_fresh and f.id <= m.id)
                 and ($3::uuid[] is null or m.mailbox = any($3))
                 -- What people send to themselves is no news, and what only says so even less.
                 and m.sender ->> 'address' <> (select address from mailboxes where id = m.mailbox)
                 and exists (select from copies c join folders f on f.id = c.folder
                     where c.mail = m.id and coalesce(f.role, '') not in ('spam', 'trash'))
             order by m.id desc limit $2"
        );
        let mut news: Vec<News> = sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(after)
            .bind(MOST_NEWS)
            .bind(&self.only)
            .fetch_all(&self.pool)
            .await?;
        news.reverse();
        let logos = self.logos().await?;
        for news in &mut news {
            logos.show_sender(&mut news.sender, news.is_automatic, news.is_trusted);
        }
        let newest = news.last().map_or(after, |news| news.id);
        let mails = news.into_iter().map(|news| NewMail {
            thread: news.thread,
            from: news.sender.0,
            is_doubtful: news.is_doubtful,
            // Codes are over soon, and a mail that pretends to be from somebody else does not get people to use one.
            code: (news.is_from_now && !news.is_doubtful).then(|| code_in(&news.subject, &news.body)).flatten(),
            subject: news.subject,
            beginning: crate::text::beginning(&news.body, 200),
            kind: from_word(&news.kind).unwrap_or(Kind::ForYou),
            unread: !news.seen,
            is_handled: is_handled(handled, news.mailbox, news.id),
        });
        Ok(MailNews { newest, mails: mails.collect() })
    }

    async fn lines(&self, rows: Vec<ThreadRow>) -> Result<Vec<ThreadLine>> {
        #[derive(FromRow)]
        struct Who {
            thread: Uuid,
            sender: Json<Party>,
            receivers: Json<Vec<Party>>,
            is_mine: bool,
            is_automatic: bool,
            is_trusted: bool,
            at: SqlTimestamp,
            beginning: String,
        }
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let query = format!(
            "select m.thread, m.sender, m.receivers, m.is_mine, m.is_automatic, {TRUSTED} as is_trusted, m.at,
                 left(m.body, 300) as beginning
             from mails m where m.thread = any($1) order by m.at"
        );
        let who: Vec<Who> = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&ids).fetch_all(&self.pool).await?;
        let logos = self.logos().await?;
        let mut by_thread: HashMap<Uuid, Vec<Who>> = HashMap::new();
        for mut one in who {
            match one.is_mine {
                true => logos.show_all(one.receivers.iter_mut()),
                false => logos.show_sender(&mut one.sender, one.is_automatic, one.is_trusted),
            }
            by_thread.entry(one.thread).or_default().push(one);
        }
        let lines = rows.into_iter().map(|row| {
            let mails = by_thread.remove(&row.id).unwrap_or_default();
            let beginning = mails.last().map(|mail| crate::text::beginning(&mail.beginning, 200)).unwrap_or_default();
            let is_answered = mails.last().is_some_and(|mail| mail.is_mine);
            let sent_at = mails.iter().rfind(|mail| mail.is_mine).map(|mail| mail.at.to_jiff());
            let mut people: Vec<Party> = vec![];
            for mail in mails.iter().filter(|mail| !mail.is_mine) {
                people.retain(|party| party.address != mail.sender.address);
                people.push(mail.sender.0.clone());
            }
            if people.is_empty() {
                people = mails.into_iter().next().map(|mail| mail.receivers.0).unwrap_or_default();
            }
            ThreadLine {
                id: row.id,
                mailbox: row.mailbox,
                subject: row.subject,
                people,
                beginning,
                gist: row.gist,
                at: row.at.to_jiff(),
                mails: row.mails as u32,
                unread: row.unread,
                read_by_assistant: row.is_read_by_ai && !row.unread,
                flagged: row.flagged,
                has_files: row.has_files,
                kind: from_word(&row.kind).unwrap_or(Kind::ForYou),
                to_answer: row.to_answer,
                to_remember: row.to_remember,
                labels: row.labels,
                snoozed_until: row.snoozed_until.map(|until| until.to_jiff()),
                is_back: row.is_back,
                is_answered,
                muted: row.muted,
                is_doubtful: row.is_doubtful,
                to_do: row.to_do.map(|text| ToDo {
                    text,
                    due: row.due.map(|due| due.to_jiff()),
                    is_done: row.is_done,
                    task: row.task,
                }),
                reminder: row.remind_at.zip(sent_at).map(|(at, sent_at)| Reminder {
                    at: at.to_jiff(),
                    is_due: row.is_overdue,
                    sent_at,
                    why: row.awaits,
                }),
            }
        });
        Ok(lines.collect())
    }

    /// A conversation, by its own id or that of a mail in it.
    pub async fn thread(&self, id: Uuid) -> Result<Thread> {
        let query = format!(
            "select {THREAD} from threads t where t.id = $1 or t.id = (select m.thread from mails m where m.id = $1)",
        );
        let row: Option<ThreadRow> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(id).fetch_optional(&self.pool).await?;
        let row = row.filter(|row| self.has(row.mailbox)).ok_or(MailError::NotFound)?;
        let (id, folders, rule) = (row.id, row.folders.clone(), row.rule);
        let (mut mails, logos) = (self.mails_of(id).await?, self.logos().await?);
        mails.iter_mut().for_each(|mail| mail.show_logos(&logos));
        let unsubscribe = mails.iter().rev().find_map(|mail| mail.unsubscribe.as_ref().map(|stop| stop.for_people()));
        let line = self.lines(vec![row]).await?.pop().ok_or(MailError::NotFound)?;
        // What somebody threw away does not come back with an answer to it.
        let thrown_away: HashSet<Uuid> = sqlx::query_scalar(
            "select m.id from mails m where m.thread = $1 and not exists (
                 select from copies c join folders f on f.id = c.folder
                 where c.mail = m.id and coalesce(f.role, '') not in ('trash', 'spam'))",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .collect();
        let shows_all = thrown_away.len() == mails.len();
        let mails = mails.into_iter().filter(|mail| shows_all || !thrown_away.contains(&mail.id));
        let points: Option<Json<Vec<String>>> = sqlx::query_scalar("select points from digests where thread = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        let (moved, read_by) = self.last_deeds(id).await?;
        Ok(Thread {
            line,
            mails: mails.map(MailRow::show).collect(),
            folders,
            unsubscribe,
            rule,
            moved,
            read_by,
            points: points.map(|points| points.0).unwrap_or_default(),
            replies: vec![],
        })
    }

    pub async fn mails_of(&self, thread: Uuid) -> Result<Vec<MailRow>> {
        let query = format!("select {MAIL} from mails m where m.thread = $1 order by m.at");
        let mut rows: Vec<MailRow> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(thread).fetch_all(&self.pool).await?;
        rows.retain(|row| self.has(row.mailbox));
        Ok(rows)
    }

    pub async fn mail(&self, id: Uuid) -> Result<MailRow> {
        let query = format!("select {MAIL} from mails m where m.id = $1");
        let mail = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(id).fetch_optional(&self.pool).await?;
        mail.filter(|mail: &MailRow| self.has(mail.mailbox)).ok_or(MailError::NotFound)
    }

    // For the index

    /// Every mail that a search may show, the newest first, whether the person wrote it, and whether it is hidden from the
    /// assistant.
    pub async fn findable(&self) -> Result<Vec<(Uuid, bool, bool)>> {
        let query = format!(
            "select m.id, m.is_mine, not b.assistant from mails m join mailboxes b on b.id = m.mailbox
             where {FINDABLE} order by m.at desc"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?)
    }

    /// Which of these the assistant must not see.
    pub async fn hidden(&self, ids: &[Uuid]) -> Result<HashSet<Uuid>> {
        let hidden: Vec<Uuid> = sqlx::query_scalar(
            "select m.id from mails m join mailboxes b on b.id = m.mailbox where m.id = any($1) and not b.assistant",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        Ok(hidden.into_iter().collect())
    }

    pub async fn still_findable(&self, ids: &[Uuid]) -> Result<Vec<Uuid>> {
        let query = format!("select m.id from mails m where m.id = any($1) and {FINDABLE}");
        Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(query)).bind(ids).fetch_all(&self.pool).await?)
    }

    pub async fn findable_mails(&self, ids: &[Uuid]) -> Result<Vec<MailRow>> {
        let query = format!("select {MAIL} from mails m where m.id = any($1) and {FINDABLE}");
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(ids).fetch_all(&self.pool).await?)
    }

    /// The mails that came, went or moved since somebody asked the last time, and whether that is any news. A mailbox that
    /// is new here brings many old ones.
    pub async fn take_changes(&self) -> Result<Vec<(Uuid, bool)>> {
        Ok(sqlx::query_as(
            "with changed as (delete from to_index returning mail)
             select c.mail, coalesce(m.at > now() - interval '2 days', true)
             from changed c left join mails m on m.id = c.mail",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// Where the service has a mail: folder and number. What the person sent comes first, because another mail can say
    /// that it is the same.
    pub async fn whereabouts(&self, mail: Uuid) -> Result<Vec<(String, Option<i64>)>> {
        Ok(sqlx::query_as(
            "select f.path, c.uid from copies c join folders f on f.id = c.folder
             where c.mail = $1 and f.path is not null order by c.uid is null, f.role is distinct from 'sent'",
        )
        .bind(mail)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Changes conversations here at once, one change after the other, and writes down what the services have to be told and
    /// who did it. What a rule cannot do any more, because the folder or the label is gone, it leaves out.
    pub async fn change(&self, threads: &[Uuid], changes: &[Change], by: &By) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        change_all(&mut tx, threads, changes, by).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Marks conversations as read or as unread, by their ids. With the id of a mail it is only that mail, and the others in
    /// its conversation stay as they are. Returns the mails that were different before.
    pub async fn mark_read(&self, ids: &[Uuid], on: bool, by: &By) -> Result<Vec<Uuid>> {
        let mut tx = self.pool.begin().await?;
        let mut mails: Vec<Uuid> =
            sqlx::query_scalar("select id from mails where id = any($1)").bind(ids).fetch_all(&mut *tx).await?;
        let threads = threads_with(&mut tx, &mails).await?.into_iter().chain(ids.iter().copied()).collect::<Vec<_>>();
        lock_mailboxes(&mut tx, &threads).await?;
        let before = states(&mut tx, &threads).await?;
        mails.extend(to_mark(&mut tx, ids, "seen", on).await?);
        let changed = mark_read(&mut tx, &mails, on, by).await?;
        if on && !by.is_assistant() {
            sqlx::query(
                "update mails set is_looked_at = true where is_read_by_ai and (id = any($1) or thread = any($1))",
            )
            .bind(ids)
            .execute(&mut *tx)
            .await?;
        }
        refresh(&mut tx, &threads).await?;
        note_changes(&mut tx, &before, &[Change::Read(on)], by).await?;
        tx.commit().await?;
        Ok(changed)
    }

    /// The mails that the assistant had marked as read, and that somebody wants to have unread after all, here or in another
    /// program.
    pub async fn unread_again(&self) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar("select id from mails where is_read_by_ai and not seen").fetch_all(&self.pool).await?)
    }

    /// Notes that somebody wants to have these unread. Returns the mailboxes and addresses for which they have wanted that
    /// [`OFTEN`] by now, and more often than not.
    pub async fn is_unread_again(&self, mails: &[Uuid]) -> Result<Vec<(Uuid, String)>> {
        let query = "update mails set is_read_by_ai = false, unread_again_at = now() where id = any($1) and not seen";
        sqlx::query(query).bind(mails).execute(&self.pool).await?;
        Ok(sqlx::query_as(
            "select m.mailbox, lower(m.sender ->> 'address') as address from mails m
             where (m.mailbox, lower(m.sender ->> 'address')) in (
                 select mailbox, lower(sender ->> 'address') from mails where id = any($1))
             group by 1, 2
             having count(m.unread_again_at) >= greatest($2, count(*) filter (where m.is_read_by_ai))",
        )
        .bind(mails)
        .bind(OFTEN)
        .fetch_all(&self.pool)
        .await?)
    }

    /// The mailboxes that have mail to delete permanently.
    pub async fn mailboxes_to_erase(&self, erase: &Erase) -> Result<Vec<Uuid>> {
        let (threads, roles, mailbox) = erased(erase)?;
        Ok(sqlx::query_scalar(
            "select distinct f.mailbox from copies c join folders f on f.id = c.folder join mails m on m.id = c.mail
             where f.role = any($2) and ($1::uuid[] is null or m.thread = any($1)) and ($3::uuid is null or f.mailbox = $3)
                 and ($4::uuid[] is null or f.mailbox = any($4))",
        )
        .bind(threads)
        .bind(roles)
        .bind(mailbox)
        .bind(&self.only)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Deletes what is in the trash or among the spam permanently, and writes down that the services have to as well.
    /// Answers how many mails are gone.
    pub async fn erase(&self, erase: &Erase) -> Result<u32> {
        /// The service gets this many at once.
        const AT_ONCE: usize = 200;
        type Copy = (Uuid, Uuid, Uuid, Option<String>, Option<i64>, Option<i64>, String);
        let mailboxes = self.mailboxes_to_erase(erase).await?;
        let (threads, roles, _) = erased(erase)?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("select from mailboxes where id = any($1) order by id for update")
            .bind(&mailboxes)
            .execute(&mut *tx)
            .await?;
        let gone: Vec<Copy> = sqlx::query_as(
            "delete from copies c using folders f, mails m
             where f.id = c.folder and m.id = c.mail and f.role = any($2) and f.mailbox = any($3)
                 and ($1::uuid[] is null or m.thread = any($1))
             returning f.mailbox, f.id, m.id, f.path, f.validity, c.uid, m.message_id",
        )
        .bind(threads)
        .bind(roles)
        .bind(&mailboxes)
        .fetch_all(&mut *tx)
        .await?;
        let mut folders: BTreeMap<(Uuid, Uuid), Vec<&Copy>> = BTreeMap::new();
        for copy in &gone {
            folders.entry((copy.0, copy.1)).or_default().push(copy);
        }
        for ((mailbox, _), copies) in folders {
            // The service has never heard of a folder without a path.
            let Some(folder) = copies[0].3.clone() else { continue };
            for some in copies.chunks(AT_ONCE) {
                let mails = some.iter().map(|copy| (copy.5, copy.6.clone())).collect();
                let errand = Errand::Erase { folder: folder.clone(), validity: copies[0].4, mails };
                add_errand(&mut tx, mailbox, &errand, None).await?;
            }
        }
        let mut mails: Vec<Uuid> = gone.iter().map(|copy| copy.2).collect();
        mails.sort_unstable();
        mails.dedup();
        tidy_up(&mut tx, &mails).await?;
        tx.commit().await?;
        Ok(mails.len() as u32)
    }

    /// The conversations with these ids. Somebody who has found a mail only knows the id of that one.
    pub async fn threads_of(&self, ids: &[Uuid]) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select id from threads where id = any($1) union select thread from mails where id = any($1)",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?)
    }

    /// The mailboxes of these conversations.
    pub async fn mailboxes_of(&self, threads: &[Uuid]) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar("select distinct mailbox from threads where id = any($1)")
            .bind(threads)
            .fetch_all(&self.pool)
            .await?)
    }

    pub async fn people(&self, beginning: &str) -> Result<Vec<Party>> {
        // Written so that nothing in it means something to `like`.
        let like = format!("%{}%", beginning.trim().replace(['%', '_', '\\'], ""));
        let found: Vec<(String, String)> = sqlx::query_as(
            "select (array_agg(name order by name <> '' desc, last_at desc))[1], address from acquaintances
             where (address ilike $1 or name ilike $1) and address !~ '^(no|do.?not).?reply'
                 and ($2::uuid[] is null or mailbox = any($2))
             group by address
             order by sum(written) > 0 desc, bool_or(address ilike substr($1, 2) or name ilike substr($1, 2)) desc,
                 sum(written) desc, sum(heard) desc, max(last_at) desc limit 8",
        )
        .bind(like)
        .bind(&self.only)
        .fetch_all(&self.pool)
        .await?;
        Ok(found.into_iter().map(|(name, address)| Party::new(name, address)).collect())
    }

    /// What there has been with an address. The hub does not know who it is.
    pub async fn between(&self, address: &str) -> Result<AboutAddress> {
        #[derive(FromRow)]
        struct Between {
            heard: i64,
            written: i64,
            first_at: Option<SqlTimestamp>,
            last_at: Option<SqlTimestamp>,
        }
        let between: Between = sqlx::query_as(
            "select coalesce(sum(heard), 0) as heard, coalesce(sum(written), 0) as written, min(first_at) as first_at,
                 max(last_at) as last_at
             from acquaintances where address = lower($1) and ($2::uuid[] is null or mailbox = any($2))",
        )
        .bind(address)
        .bind(&self.only)
        .fetch_one(&self.pool)
        .await?;
        Ok(AboutAddress {
            heard: between.heard as u32,
            written: between.written as u32,
            first_at: between.first_at.map(|at| at.to_jiff()),
            last_at: between.last_at.map(|at| at.to_jiff()),
            ..AboutAddress::default()
        })
    }

    // Sorting

    /// New conversations in these mailboxes that the AI has not looked at.
    pub async fn unsorted(&self, mailboxes: &[Uuid], most: i64) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select t.id from threads t
             where t.mailbox = any($2) and t.sorted_at is null and t.roles @> '{inbox}'
                 and t.at > now() - interval '7 days'
                 and exists (select from mails m where m.thread = t.id and not m.is_mine)
             order by t.at desc limit $1",
        )
        .bind(most)
        .bind(mailboxes)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn sorted(&self, sorted: &Sorted, looked_at: Timestamp, by: &By) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let before = states(&mut tx, &[sorted.thread]).await?;
        let is_same: Option<(bool, bool)> = sqlx::query_as(
            // Only if nothing came meanwhile. What a person said about it counts more, and whoever answered is done.
            "update threads t set kind = case when kind_by_person then kind else $2 end, gist = nullif($3, ''),
                 to_answer = $4 and not coalesce((select is_mine from mails where thread = t.id order by at desc limit 1), false),
                 -- What has a file for the calendar gets there with that.
                 to_remember = $5 and not exists (select from invitations i join mails m on m.id = i.mail where m.thread = t.id),
                 sorted_at = now(),
                 -- What there is still to do can have changed too.
                 wants_digest = $4 or $5 or $7 or (to_do is not null and done_at is null and dropped is null)
                     or $2 = 'for_you' and (mails >= $8
                         or (select sum(length(body)) from mails where thread = t.id) >= $9)
             where id = $1 and at <= $6 returning kind_by_person, to_answer",
        )
        .bind(sorted.thread)
        .bind(word(sorted.kind))
        .bind(&sorted.gist)
        .bind(sorted.to_answer)
        .bind(sorted.to_remember)
        .bind(looked_at.to_sqlx())
        .bind(sorted.to_do)
        .bind(LONG.0)
        .bind(LONG.1)
        .fetch_optional(&mut *tx)
        .await?;
        if sorted.is_scam {
            is_scam(&mut tx, sorted.thread).await?;
        }
        if let Some((kind_by_person, to_answer)) = is_same {
            let did = [
                (!kind_by_person).then_some((Did::Sorted(sorted.kind), Some(Change::Sort(sorted.kind)))),
                to_answer.then_some((Did::NeedsReply(true), Some(Change::ToAnswer(true)))),
                sorted.is_scam.then_some((Did::Suspected(true), None)),
            ];
            let did: Vec<_> = did.into_iter().flatten().collect();
            let did = if did.is_empty() { vec![(Did::Looked, None)] } else { did };
            note_since(&mut tx, &before, did, by).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Conversations in these mailboxes that the AI should read as a whole.
    pub async fn undigested(&self, mailboxes: &[Uuid], most: i64) -> Result<Vec<Uuid>> {
        let query = format!(
            "select t.id from threads t
             where t.wants_digest and t.sorted_at is not null and t.mailbox = any($2) and {IN_INBOX}
                 -- Whoever pretends to be somebody else should not get an answer that is ready to send.
                 and not t.is_doubtful and t.at > now() - interval '7 days'
             order by t.at desc limit $1"
        );
        Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(query)).bind(most).bind(mailboxes).fetch_all(&self.pool).await?)
    }

    /// `is_asked` if the person wanted to read a summary, so nothing new has come.
    pub async fn digested(
        &self,
        thread: Uuid,
        digest: &Digest,
        looked_at: Timestamp,
        is_asked: bool,
        by: &By,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        // Only if nothing came meanwhile.
        let before: Option<(Option<String>, bool, bool)> = sqlx::query_as(
            "update threads set wants_digest = false where id = $1 and at <= $2
             returning to_do, done_at is not null, dropped is not null",
        )
        .bind(thread)
        .bind(looked_at.to_sqlx())
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((to_do, is_done, is_dropped)) = before {
            sqlx::query(
                "insert into digests (thread, points, replies) values ($1, $2, $3)
                 on conflict (thread) do update set points = $2, replies = $3, made_at = now()",
            )
            .bind(thread)
            .bind(Json(&digest.points))
            .bind(Json(&digest.replies))
            .execute(&mut *tx)
            .await?;
            let before = to_do.map(|text| to_dos::Before { text, is_done, is_dropped });
            let now = to_dos::Now::new(before.as_ref(), digest.to_do.as_deref(), is_asked);
            to_dos::write_down(&mut tx, thread, &now, digest.due).await?;
            let did = [
                (!digest.points.is_empty()).then_some(Did::Summarized),
                now.did(before.as_ref()),
                (!digest.replies.is_empty()).then_some(Did::Suggested(digest.replies.len() as u32)),
            ];
            let did: Vec<Did> = did.into_iter().flatten().collect();
            let did = if did.is_empty() { vec![Did::Looked] } else { did };
            note(&mut tx, &[thread], &by.did(did)).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The replies that would fit, as long as somebody waits for one.
    pub async fn replies(&self, threads: &[Uuid]) -> Result<Vec<(Uuid, Vec<Idea>)>> {
        let rows: Vec<(Uuid, Json<Vec<Idea>>)> = sqlx::query_as(
            "select d.thread, d.replies from digests d join threads t on t.id = d.thread
             where d.thread = any($1) and t.to_answer and not t.is_doubtful",
        )
        .bind(threads)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|(thread, replies)| (thread, replies.0)).collect())
    }

    /// What somebody still has to do because of mail in the inbox, the most urgent first.
    pub async fn to_do(&self) -> Result<Vec<ThreadLine>> {
        self.pick(HAS_TO_DO, "t.due, t.at desc", 30).await
    }

    /// What is new in the inbox and asked for nothing, the newest first.
    pub async fn unread_lately(&self, newsletters: bool) -> Result<Vec<ThreadLine>> {
        let kind = if newsletters { "=" } else { "<>" };
        let what = format!(
            "t.unread and t.at > now() - interval '3 days' and t.kind {kind} 'news' and not ({HAS_TO_DO}) and (t.to_do is null or t.dropped is not null or t.is_doubtful)"
        );
        self.pick(&what, "t.at desc", 12).await
    }

    async fn pick(&self, what: &str, order: &str, most: i64) -> Result<Vec<ThreadLine>> {
        let query = format!(
            "select {THREAD} from threads t where {IN_INBOX} and {what} and ($1::uuid[] is null or t.mailbox = any($1))
             order by {order} limit $2"
        );
        let query = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&self.only).bind(most);
        let rows: Vec<ThreadRow> = query.fetch_all(&self.pool).await?;
        self.lines(rows).await
    }

    /// Lets these be, because the AI has nothing to say about them.
    pub async fn give_up_sorting(&self, threads: &[Uuid]) -> Result<()> {
        sqlx::query("update threads set sorted_at = now() where id = any($1)")
            .bind(threads)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn remembered(&self, thread: Uuid) -> Result<()> {
        sqlx::query("update threads set to_remember = false where id = $1").bind(thread).execute(&self.pool).await?;
        Ok(())
    }

    // Drafts

    pub async fn drafts(&self) -> Result<Vec<Draft>> {
        let query = format!("{DRAFT} order by d.changed_at desc");
        let rows: Vec<DraftRow> = sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?;
        let all: Vec<(Uuid, i64, String, String, i32)> = sqlx::query_as(
            "select draft, id, name, mime, octet_length(content) from draft_files where not below order by id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut files: HashMap<Uuid, Vec<DraftFile>> = HashMap::new();
        for (of, index, name, mime, size) in all {
            files.entry(of).or_default().push((index, name, mime, size));
        }
        let rows = rows.into_iter().filter(|row| self.has(row.mailbox));
        Ok(rows
            .map(|row| (files.remove(&row.id).unwrap_or_default(), row))
            .map(|(files, row)| draft(row, files))
            .collect())
    }

    pub async fn draft_row(&self, id: Uuid) -> Result<DraftRow> {
        let query = format!("{DRAFT} and d.id = $1");
        let row: Option<DraftRow> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(id).fetch_optional(&self.pool).await?;
        row.filter(|row| self.has(row.mailbox)).ok_or(MailError::NotFound)
    }

    pub async fn draft(&self, id: Uuid) -> Result<Draft> {
        let row = self.draft_row(id).await?;
        let files = sqlx::query_as(
            "select id, name, mime, octet_length(content) from draft_files where draft = $1 and not below order by id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        Ok(draft(row, files))
    }

    /// What another program made of a draft, if nobody changed the text here since then.
    pub async fn draft_page(&self, id: Uuid) -> Result<Option<String>> {
        let page =
            sqlx::query_scalar("select page from drafts where id = $1").bind(id).fetch_optional(&self.pool).await?;
        Ok(page.flatten())
    }

    pub async fn add_draft(
        &self,
        content: &DraftContent,
        answers: Option<Uuid>,
        passes_on: Option<Uuid>,
    ) -> Result<Uuid> {
        Ok(sqlx::query_scalar(
            "insert into drafts (mailbox, receivers, copied, hidden, subject, body, answers, passes_on, answer, signs, quotes,
                 tells, news)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) returning id",
        )
        .bind(content.mailbox)
        .bind(Json(&content.to))
        .bind(Json(&content.cc))
        .bind(Json(&content.bcc))
        .bind(&content.subject)
        .bind(&content.text)
        .bind(answers)
        .bind(passes_on)
        .bind(content.answer.map(word))
        .bind(content.signs)
        .bind(content.quotes)
        .bind(content.tells.map(|tells| tells.event))
        .bind(content.tells.map(|tells| word(tells.news)))
        .fetch_one(&self.pool)
        .await?)
    }

    /// Changes what somebody is writing. Nothing that is about to go out or did changes any more, and whether it tells the
    /// guests of an event something never does.
    pub async fn change_draft(&self, id: Uuid, content: &DraftContent, by_ai: bool) -> Result<()> {
        let changed = sqlx::query(
            // What another program made of it is right as long as all that is in it stays.
            "with same as (
                 select id, body = $7 and signs = $11 and quotes = $12 as is_same from drafts
                 where id = $1 and state in ('writing', 'failed') for update),
             gone as (delete from draft_files f using same where f.draft = same.id and f.below and not same.is_same)
             update drafts d set mailbox = $2, receivers = $3, copied = $4, hidden = $5, subject = $6, body = $7,
                 by_ai = $8, event = $9, answer = $10, signs = $11, quotes = $12, state = 'writing', problem = null,
                 changed_at = now(), page = case when is_same then page end, styled = styled and is_same
             from same where d.id = same.id",
        )
        .bind(id)
        .bind(content.mailbox)
        .bind(Json(&content.to))
        .bind(Json(&content.cc))
        .bind(Json(&content.bcc))
        .bind(&content.subject)
        .bind(&content.text)
        .bind(by_ai)
        .bind(content.event.as_ref().map(Json))
        .bind(content.answer.map(word))
        .bind(content.signs)
        .bind(content.quotes)
        .execute(&self.pool)
        .await?;
        if changed.rows_affected() == 0 {
            self.draft_row(id).await?;
            return Err(MailError::Invalid("This message is already being sent".into()));
        }
        Ok(())
    }

    /// Nobody sees it any more, and it is not sent. It can still come back for a day.
    pub async fn remove_draft(&self, id: Uuid) -> Result<()> {
        let gone =
            sqlx::query("update drafts set gone_at = now() where id = $1 and state <> 'sending' and gone_at is null")
                .bind(id)
                .execute(&self.pool)
                .await?;
        if gone.rows_affected() == 0 { Err(MailError::NotFound) } else { Ok(()) }
    }

    /// Brings back a draft. What should have left meanwhile does not, because nobody expects it to any more.
    pub async fn restore_draft(&self, id: Uuid) -> Result<()> {
        let back = sqlx::query(
            "update drafts set gone_at = null, state = case when until < now() then 'writing' else state end,
                 until = case when until < now() then null else until end
             where id = $1 and gone_at is not null",
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        if back.rows_affected() == 0 { Err(MailError::NotFound) } else { Ok(()) }
    }

    /// Those that nobody took back.
    pub async fn let_drafts_go(&self) -> Result<()> {
        sqlx::query("delete from drafts where gone_at < now() - interval '1 day'").execute(&self.pool).await?;
        Ok(())
    }

    /// Moves a draft from one state into the next. `false` if it was in another one.
    pub async fn set_draft_state(&self, id: Uuid, from: &[&str], to: &DraftState) -> Result<bool> {
        self.set_state_of(id, None, from, to).await
    }

    /// The same, but only if nobody has written on it since then.
    pub async fn set_state_of(
        &self,
        id: Uuid,
        version: Option<Timestamp>,
        from: &[&str],
        to: &DraftState,
    ) -> Result<bool> {
        let (state, until, problem) = match to {
            DraftState::Writing => ("writing", None, None),
            DraftState::Waiting { until, problem } => ("waiting", Some(until.to_sqlx()), problem.as_ref()),
            DraftState::Sending => ("sending", None, None),
            DraftState::Failed { reason } => ("failed", None, Some(reason)),
        };
        let changed = sqlx::query(
            "update drafts set state = $3, until = $4, problem = $5 where id = $1 and state = any($2)
                 and ($6::timestamptz is null or changed_at = $6)",
        )
        .bind(id)
        .bind(from)
        .bind(state)
        .bind(until)
        .bind(problem)
        .bind(version.map(|version| version.to_sqlx()))
        .execute(&self.pool)
        .await?;
        Ok(changed.rows_affected() > 0)
    }

    /// Whoever sends a draft agrees to what is in it. `scheduled` says whether they chose when it goes out.
    pub async fn is_sent_by(&self, id: Uuid, reader: Reader, scheduled: bool) -> Result<()> {
        sqlx::query(
            "update drafts set sent_by_assistant = $3, scheduled = $4, failing_since = null,
                 event_for = case when event is not null or answer is not null or tells is not null then $2 end
             where id = $1",
        )
        .bind(id)
        .bind(reader.person)
        .bind(reader.is_assistant)
        .bind(scheduled)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Remembers since when it can't be sent.
    pub async fn is_failing_since(&self, id: Uuid, since: Timestamp) -> Result<()> {
        sqlx::query("update drafts set failing_since = $2 where id = $1")
            .bind(id)
            .bind(since.to_sqlx())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn remind_draft(&self, id: Uuid, at: Option<Timestamp>) -> Result<()> {
        sqlx::query("update drafts set remind_at = $2 where id = $1")
            .bind(id)
            .bind(at.map(|at| at.to_sqlx()))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn add_draft_file(&self, draft: Uuid, name: &str, mime: &str, content: &[u8]) -> Result<()> {
        sqlx::query(
            "with touched as (update drafts set changed_at = now() where id = $1)
             insert into draft_files (draft, name, mime, content) values ($1, $2, $3, $4)",
        )
        .bind(draft)
        .bind(name)
        .bind(mime)
        .bind(content)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn remove_draft_file(&self, draft: Uuid, index: i64) -> Result<()> {
        sqlx::query(
            // Without a picture that it shows, the page of another program is no good any more.
            "with gone as (delete from draft_files where draft = $1 and id = $2 returning cid)
             update drafts set changed_at = now(), page = case when gone.cid is null then page end,
                 styled = styled and gone.cid is null
             from gone where drafts.id = $1",
        )
        .bind(draft)
        .bind(index)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Their names, their types, what a page calls them that shows them, and what is in them.
    pub async fn draft_files(&self, draft: Uuid) -> Result<Vec<(String, String, Option<String>, Vec<u8>)>> {
        Ok(sqlx::query_as("select name, mime, cid, content from draft_files where draft = $1 order by id")
            .bind(draft)
            .fetch_all(&self.pool)
            .await?)
    }

    /// A mail went out. It is in the conversation from now on, both of which this answers, and `keep` is put with the others at the service.
    pub async fn sent(
        &self,
        draft: Uuid,
        mailbox: &MailboxRow,
        content: Content,
        keep: Option<&[u8]>,
    ) -> Result<(Uuid, Uuid)> {
        let mut tx = self.pool.begin().await?;
        let folder = folder_for(&mut tx, mailbox.id, FolderRole::Sent).await?;
        let query = format!("select {FOLDER} from folders where id = $1");
        let folder: FolderRow = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(folder).fetch_one(&mut *tx).await?;
        let (mail, thread) = add_mail(&mut tx, mailbox, &folder, content, true, false).await?;
        sqlx::query("insert into copies (folder, mail, uid, seen, flagged) values ($1, $2, null, true, false)")
            .bind(folder.id)
            .bind(mail)
            .execute(&mut *tx)
            .await?;
        if let (Some(raw), Some(path)) = (keep, folder.path) {
            add_errand(&mut tx, mailbox.id, &Errand::Keep { folder: path }, Some(raw)).await?;
        }
        sqlx::query(
            "with gone as (delete from drafts where id = $1 returning remind_at)
             update threads set remind_at = gone.remind_at, awaited_at = now(), awaits = null from gone
             where threads.id = $2 and gone.remind_at is not null",
        )
        .bind(draft)
        .bind(thread)
        .execute(&mut *tx)
        .await?;
        refresh(&mut tx, &[thread]).await?;
        tx.commit().await?;
        Ok((mail, thread))
    }
}

/// See [`Store::change`].
pub async fn change_all(tx: &mut PgConnection, threads: &[Uuid], changes: &[Change], by: &By) -> Result<()> {
    let is_for_all = !by.means_only_these() && changes.iter().any(|change| matches!(change, Change::Sort(_)));
    let touched = if is_for_all { with_same_senders(tx, threads).await? } else { threads.to_vec() };
    let before = states(tx, &touched).await?;
    for change in changes {
        match change_one(tx, threads, *change, by).await {
            Err(MailError::NotFound) if by.means_only_these() => {}
            done => done?,
        }
        refresh(tx, threads).await?;
    }
    note_changes(tx, &before, changes, by).await
}

/// These, and whatever else came from the same addresses.
async fn with_same_senders(tx: &mut PgConnection, threads: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "select id from threads where id = any($1) or id in (
             select thread from mails where not is_mine and lower(sender ->> 'address') in (
                 select lower(sender ->> 'address') from mails where thread = any($1) and not is_mine))",
    )
    .bind(threads)
    .fetch_all(tx)
    .await?)
}

async fn change_one(tx: &mut PgConnection, threads: &[Uuid], change: Change, by: &By) -> Result<()> {
    if matches!(change, Change::Move(_) | Change::MoveTo(_) | Change::Mute(true)) {
        // It has a place again.
        sqlx::query("update threads set snoozed_until = null, back_at = null where id = any($1)")
            .bind(threads)
            .execute(&mut *tx)
            .await?;
    }
    match change {
        Change::Read(on) => {
            lock_mailboxes(tx, threads).await?;
            let mails = to_mark(tx, threads, "seen", on).await?;
            mark_read(tx, &mails, on, by).await?;
        }
        Change::Flag(on) => {
            lock_mailboxes(tx, threads).await?;
            let mails = to_mark(tx, threads, "flagged", on).await?;
            mark(tx, &mails, "flagged", "\\Flagged", on).await?;
        }
        Change::ToAnswer(on) => {
            sqlx::query(
                "update threads set to_answer = $2,
                     done_at = case when not is_reply then done_at when $2 then null else coalesce(done_at, now()) end
                 where id = any($1)",
            )
            .bind(threads)
            .bind(on)
            .execute(&mut *tx)
            .await?;
            set_aside(tx, threads, !on).await?;
        }
        Change::Done(on) => {
            sqlx::query(
                "update threads t set done_at = case when $2 then coalesce(done_at, now()) end,
                     to_answer = case when $2 then false when not is_reply then to_answer
                         else not coalesce((select is_mine from mails where thread = t.id order by at desc limit 1), true)
                         end
                 where id = any($1) and to_do is not null and dropped is null",
            )
            .bind(threads)
            .bind(on)
            .execute(&mut *tx)
            .await?;
            set_aside(tx, threads, on).await?;
        }
        Change::NoToDo(on) => to_dos::drop_them(tx, threads, on.then_some("wrong")).await?,
        Change::Snooze(until) => {
            sqlx::query(
                "update threads set snoozed_until = $2, back_at = case when $2 is null then back_at end
                 where id = any($1)",
            )
            .bind(threads)
            .bind(until.map(|until| until.to_sqlx()))
            .execute(&mut *tx)
            .await?;
        }
        Change::Remind(at) => awaiting::remind(tx, threads, at).await?,
        Change::Label { label, on } => put_label(tx, threads, label, on).await?,
        Change::Mute(on) => {
            sqlx::query("update threads set muted = $2, to_answer = to_answer and not $2 where id = any($1)")
                .bind(threads)
                .bind(on)
                .execute(&mut *tx)
                .await?;
            if on {
                archive(tx, threads).await?;
            }
        }
        Change::Vouch(on) => {
            sqlx::query("update mails set is_vouched = $2 where thread = any($1) and not is_mine")
                .bind(threads)
                .bind(on)
                .execute(&mut *tx)
                .await?;
            // Whoever has only used an address says nothing about the one who has it.
            sqlx::query(
                "with senders as (
                     select distinct lower(sender ->> 'address') as address from mails
                     where thread = any($1) and not is_mine and not doubts @> '[{\"why\": \"forged\"}]'
                 ), gone as (delete from vouched where not $2 and address in (select address from senders))
                 insert into vouched select address from senders where $2 on conflict do nothing",
            )
            .bind(threads)
            .bind(on)
            .execute(&mut *tx)
            .await?;
        }
        // A rule means these alone, and not everything else from the same people. So does whoever undoes something.
        Change::Sort(kind) if by.means_only_these() => {
            sqlx::query("update threads set kind = $2, kind_by_person = true where id = any($1)")
                .bind(threads)
                .bind(word(kind))
                .execute(&mut *tx)
                .await?;
        }
        Change::Sort(kind) => {
            sqlx::query(
                "insert into senders (address, kind)
                 select distinct lower(sender ->> 'address'), $2 from mails where thread = any($1) and not is_mine
                 on conflict (address) do update set kind = excluded.kind",
            )
            .bind(threads)
            .bind(word(kind))
            .execute(&mut *tx)
            .await?;
            let threads = with_same_senders(tx, threads).await?;
            sqlx::query("update threads set kind = $2, kind_by_person = true where id = any($1)")
                .bind(&threads)
                .bind(word(kind))
                .execute(&mut *tx)
                .await?;
        }
        Change::Move(role) => move_to_role(tx, threads, role).await?,
        Change::MoveTo(folder) => {
            let known: Option<(Uuid, Option<String>)> =
                sqlx::query_as("select mailbox, role from folders where id = $1")
                    .bind(folder)
                    .fetch_optional(&mut *tx)
                    .await?;
            let (mailbox, role) = known.ok_or(MailError::NotFound)?;
            move_to(tx, threads, mailbox, folder, role.as_deref().and_then(from_word)).await?;
        }
    }
    Ok(())
}

/// Which conversations it is about, where they have to be, and in which mailbox. Nothing means all.
#[allow(clippy::type_complexity)]
fn erased(erase: &Erase) -> Result<(Option<&[Uuid]>, Vec<String>, Option<Uuid>)> {
    let gone = [FolderRole::Trash, FolderRole::Spam];
    match erase {
        Erase::Threads(threads) => Ok((Some(threads), gone.map(word).to_vec(), None)),
        Erase::All { role, mailbox } if gone.contains(role) => Ok((None, vec![word(*role)], *mailbox)),
        Erase::All { .. } => {
            Err(MailError::Invalid("Only mail in the trash or in spam can be deleted permanently".into()))
        }
    }
}

async fn archive(tx: &mut PgConnection, threads: &[Uuid]) -> Result<()> {
    let threads: Vec<Uuid> = sqlx::query_scalar("select id from threads where id = any($1) and roles @> '{inbox}'")
        .bind(threads)
        .fetch_all(&mut *tx)
        .await?;
    move_to_role(tx, &threads, FolderRole::Archive).await
}

async fn move_to_role(tx: &mut PgConnection, threads: &[Uuid], role: FolderRole) -> Result<()> {
    let mailboxes: Vec<Uuid> = sqlx::query_scalar("select distinct mailbox from threads where id = any($1)")
        .bind(threads)
        .fetch_all(&mut *tx)
        .await?;
    for mailbox in mailboxes {
        let folder = folder_for(tx, mailbox, role).await?;
        move_to(tx, threads, mailbox, folder, Some(role)).await?;
    }
    Ok(())
}

async fn has_errands(tx: &mut PgConnection, mailbox: Uuid) -> Result<bool> {
    // Whoever changes something locks the same row, so nothing comes in between.
    sqlx::query("select from mailboxes where id = $1 for update").bind(mailbox).execute(&mut *tx).await?;
    Ok(sqlx::query_scalar("select exists (select from errands where mailbox = $1)").bind(mailbox).fetch_one(tx).await?)
}

pub async fn add_errand(tx: &mut PgConnection, mailbox: Uuid, what: &Errand, raw: Option<&[u8]>) -> Result<()> {
    sqlx::query("insert into errands (mailbox, what, raw) values ($1, $2, $3)")
        .bind(mailbox)
        .bind(Json(what))
        .bind(raw)
        .execute(tx)
        .await?;
    Ok(())
}

/// The folder for something. One that is missing is made here now and at the service later.
async fn folder_for(tx: &mut PgConnection, mailbox: Uuid, role: FolderRole) -> Result<Uuid> {
    let known: Option<Uuid> = sqlx::query_scalar("select id from folders where mailbox = $1 and role = $2 limit 1")
        .bind(mailbox)
        .bind(word(role))
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(known) = known {
        return Ok(known);
    }
    let name = match role {
        FolderRole::Inbox => "Inbox",
        FolderRole::Sent => "Sent",
        FolderRole::Drafts => "Drafts",
        FolderRole::Archive => "Archive",
        FolderRole::Spam => "Spam",
        FolderRole::Trash => "Trash",
    };
    Ok(sqlx::query_scalar("insert into folders (mailbox, name, role) values ($1, $2, $3) returning id")
        .bind(mailbox)
        .bind(name)
        .bind(word(role))
        .fetch_one(tx)
        .await?)
}

/// Which mails of these conversations change when somebody marks the conversations.
async fn to_mark(tx: &mut PgConnection, threads: &[Uuid], column: &str, on: bool) -> Result<Vec<Uuid>> {
    // Only the newest one gets a flag or becomes unread, but all of them lose it.
    let is_one = (column == "flagged") == on;
    let query = format!(
        "select m.id from mails m where m.thread = any($1) and m.{column} <> $2
             and (not $3 or m.id = (select id from mails where thread = m.thread order by is_mine, at desc limit 1))"
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(query)).bind(threads).bind(on).bind(is_one).fetch_all(tx).await?)
}

/// Marks these mails, also at the mail service, and returns those that were different before.
async fn mark(tx: &mut PgConnection, mails: &[Uuid], column: &str, flag: &str, on: bool) -> Result<Vec<Uuid>> {
    let query = format!(
        "update mails set {column} = $2 where id = any($1) and {column} <> $2 returning id, mailbox, message_id"
    );
    let changed: Vec<(Uuid, Uuid, String)> =
        sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(mails).bind(on).fetch_all(&mut *tx).await?;
    for (mail, mailbox, message_id) in &changed {
        let query = format!(
            "update copies c set {column} = $2 from folders f
             where c.mail = $1 and f.id = c.folder and c.{column} <> $2 and f.path is not null returning f.path, c.uid"
        );
        let copies: Vec<(String, Option<i64>)> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(mail).bind(on).fetch_all(&mut *tx).await?;
        for (folder, uid) in copies {
            let errand = Errand::Mark { folder, uid, message_id: message_id.clone(), flag: flag.into(), on };
            add_errand(tx, *mailbox, &errand, None).await?;
        }
    }
    Ok(changed.into_iter().map(|(mail, ..)| mail).collect())
}

/// The same for whether they are read, and remembers what the assistant has read for the person.
async fn mark_read(tx: &mut PgConnection, mails: &[Uuid], on: bool, by: &By) -> Result<Vec<Uuid>> {
    let changed = mark(tx, mails, "seen", "\\Seen", on).await?;
    if on && by.is_assistant() {
        sqlx::query("update mails set is_read_by_ai = true, is_looked_at = false where id = any($1)")
            .bind(&changed)
            .execute(tx)
            .await?;
    }
    Ok(changed)
}

/// See [`has_errands`].
pub async fn lock_mailboxes(tx: &mut PgConnection, threads: &[Uuid]) -> Result<()> {
    sqlx::query(
        "select from mailboxes where id in (select mailbox from threads where id = any($1)) order by id for update",
    )
    .bind(threads)
    .execute(tx)
    .await?;
    Ok(())
}

#[derive(FromRow)]
struct Movable {
    id: Uuid,
    mail: Uuid,
    message_id: String,
    path: Option<String>,
    uid: Option<i64>,
    role: Option<String>,
    has_all: bool,
    seen: bool,
    flagged: bool,
}

async fn move_to(
    tx: &mut PgConnection,
    threads: &[Uuid],
    mailbox: Uuid,
    to: Uuid,
    role: Option<FolderRole>,
) -> Result<()> {
    lock_mailboxes(tx, threads).await?;
    for thread in threads {
        let copies: Vec<Movable> = sqlx::query_as(
            "select c.id, c.mail, m.message_id, f.path, c.uid, f.role, f.has_all, c.seen, c.flagged
             from copies c join mails m on m.id = c.mail join folders f on f.id = c.folder
             where m.thread = $1 and m.mailbox = $2 and c.folder <> $3 order by m.at",
        )
        .bind(thread)
        .bind(mailbox)
        .bind(to)
        .fetch_all(&mut *tx)
        .await?;
        let is = |copy: &Movable, role: FolderRole| copy.role.as_deref() == Some(&*word(role));
        let in_inbox = copies.iter().any(|copy| is(copy, FolderRole::Inbox));
        for copy in &copies {
            let moves = match role {
                Some(FolderRole::Trash) => true,
                // Nobody wants to teach a service that their own mail is spam.
                Some(FolderRole::Spam) => !is(copy, FolderRole::Sent),
                // The rest of the conversation is where it should be.
                _ if in_inbox => is(copy, FolderRole::Inbox),
                _ => !is(copy, FolderRole::Sent),
            };
            if !moves {
                continue;
            }
            let keeps = copy.has_all && !matches!(role, Some(FolderRole::Trash | FolderRole::Spam));
            if !keeps {
                sqlx::query("delete from copies where id = $1").bind(copy.id).execute(&mut *tx).await?;
            }
            sqlx::query(
                "insert into copies (folder, mail, uid, seen, flagged) select $1, $2, null, $3, $4
                 where not exists (select from copies where folder = $1 and mail = $2)",
            )
            .bind(to)
            .bind(copy.mail)
            .bind(copy.seen)
            .bind(copy.flagged)
            .execute(&mut *tx)
            .await?;
            if let Some(from) = copy.path.clone() {
                let errand = Errand::Move { from, uid: copy.uid, message_id: copy.message_id.clone(), to, keep: keeps };
                add_errand(tx, mailbox, &errand, None).await?;
            }
        }
    }
    Ok(())
}

/// Finds the conversation of a new mail, or begins one. A mail can turn out to be what holds several together.
async fn thread_for(
    tx: &mut PgConnection,
    mailbox: Uuid,
    content: &Content,
    kind: Kind,
    at: Timestamp,
) -> Result<Uuid> {
    let mut related = content.refs.clone();
    related.push(content.message_id.clone());
    let threads: Vec<Uuid> = sqlx::query_scalar(
        "select id from threads where mailbox = $1 and id in (
             select thread from mails where mailbox = $1 and (message_id = any($2) or refs && $2))
         order by begun_at",
    )
    .bind(mailbox)
    .bind(&related)
    .fetch_all(&mut *tx)
    .await?;
    let Some((first, others)) = threads.split_first() else {
        return Ok(sqlx::query_scalar(
            "insert into threads (mailbox, subject, begun_at, at, kind) values ($1, $2, $3, $3, $4) returning id",
        )
        .bind(mailbox)
        .bind(bare_subject(&content.subject))
        .bind(at.to_sqlx())
        .bind(word(kind))
        .fetch_one(tx)
        .await?);
    };
    if !others.is_empty() {
        sqlx::query("update mails set thread = $1 where thread = any($2)")
            .bind(first)
            .bind(others)
            .execute(&mut *tx)
            .await?;
        sqlx::query("update deeds set thread = $1 where thread = any($2)")
            .bind(first)
            .bind(others)
            .execute(&mut *tx)
            .await?;
        to_dos::merge(tx, *first, others).await?;
        sqlx::query("delete from threads where id = any($1)").bind(others).execute(&mut *tx).await?;
    }
    Ok(*first)
}

/// Whether the person wrote a mail themselves. Anybody can write their address into one as the sender, so that is not enough.
/// It has to be among the sent ones, where nobody else can put anything, or somewhere else without having come through the
/// post.
pub fn is_by_person(mailbox: &MailboxRow, folder: &FolderRow, content: &Content) -> bool {
    match folder.role() {
        Some(FolderRole::Sent) => true,
        Some(FolderRole::Inbox | FolderRole::Spam) => false,
        _ => content.from.address == mailbox.address && !content.was_delivered,
    }
}

/// A mailbox that is new here brings many old mails, which had their time.
fn is_new(at: Option<Timestamp>) -> bool {
    at.is_none_or(|at| Timestamp::now().duration_since(at) < jiff::SignedDuration::from_hours(48))
}

/// Whether a mail comes in now.
pub fn is_fresh(folder: &FolderRow, at: Option<Timestamp>) -> bool {
    folder.role() == Some(FolderRole::Inbox) && is_new(at)
}

/// Whether a mail comes from the site of its sender. A service checks all mail of a mailbox or none, so what somebody else
/// says about a single one was most likely written by whoever sent it.
async fn is_proven(tx: &mut PgConnection, mailbox: Uuid, content: &Content) -> Result<Option<bool>> {
    if content.is_proven != Some(true) {
        return Ok(content.is_proven);
    }
    let is_odd: bool = sqlx::query_scalar(
        "select count(*) >= 20 and count(*) filter (where checked_by = $2) * 10 < count(*) from (
             select checked_by from mails where mailbox = $1 and not is_mine and checked_by is not null
             order by at desc limit 100) last",
    )
    .bind(mailbox)
    .bind(&content.checked_by)
    .fetch_one(tx)
    .await?;
    Ok(Some(true).filter(|_| !is_odd))
}

/// Takes in a mail, unless it is known.
///
/// What people send to a group or to themselves also comes back to them, and may be here before the one they sent. Then the
/// sent one takes its place, with everything it says. Otherwise somebody else could send a mail with the same id, and
/// would have put words into the person's mouth.
async fn add_mail(
    tx: &mut PgConnection,
    mailbox: &MailboxRow,
    folder: &FolderRow,
    content: Content,
    seen: bool,
    flagged: bool,
) -> Result<(Uuid, Uuid)> {
    let is_mine = is_by_person(mailbox, folder, &content);
    let known: Option<(Uuid, Uuid, bool)> =
        sqlx::query_as("select id, thread, is_mine from mails where mailbox = $1 and message_id = $2")
            .bind(mailbox.id)
            .bind(&content.message_id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some((mail, thread, was_mine)) = known
        && (was_mine || !is_mine)
    {
        return Ok((mail, thread));
    }
    // Nothing is older than the first mail program or comes from the future.
    let now = Timestamp::now();
    let at = content.at.filter(|at| *at > Timestamp::UNIX_EPOCH).unwrap_or(now).min(now);
    let rule: Option<String> = sqlx::query_scalar("select kind from senders where address = $1")
        .bind(&content.from.address)
        .fetch_optional(&mut *tx)
        .await?;
    let by_person: Option<Kind> = rule.as_deref().and_then(from_word);
    let kind = by_person.unwrap_or(content.kind);
    let thread = thread_for(tx, mailbox.id, &content, kind, at).await?;
    if is_mine || !content.is_automatic {
        awaiting::goes_on(tx, thread, is_mine, at).await?;
    }
    if is_mine {
        // Whoever has answered need not be reminded.
        sqlx::query(
            "update threads set to_answer = false, done_at = case when is_reply then coalesce(done_at, now()) else done_at end
             where id = $1 and at <= $2",
        )
            .bind(thread)
            .bind(at.to_sqlx())
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            "update threads set sorted_at = null, kind_by_person = kind_by_person or $3,
                 kind = case when $3 or not kind_by_person and $2 = 'for_you' then $2 else kind end
             where id = $1",
        )
        .bind(thread)
        .bind(word(kind))
        .bind(by_person.is_some())
        .execute(&mut *tx)
        .await?;
    }
    let is_fresh = !is_mine && is_fresh(folder, Some(at));
    if is_fresh {
        // Whoever put it off wanted to hear if somebody writes.
        let was_snoozed: bool = sqlx::query_scalar(
            "with before as (select id, snoozed_until is not null as was_snoozed from threads where id = $1)
             update threads t set snoozed_until = null, back_at = null from before b where t.id = b.id returning b.was_snoozed",
        )
        .bind(thread)
        .fetch_one(&mut *tx)
        .await?;
        if was_snoozed {
            let back = By::new(Author::Hub).because("A new email arrived in the conversation").did(vec![Did::CameBack]);
            note(tx, &[thread], &back).await?;
        }
    }
    for party in everybody(&content) {
        let is_me = party.address == mailbox.address;
        if is_me || (!is_mine && *party != content.from) {
            continue;
        }
        sqlx::query(
            "insert into acquaintances (mailbox, address, name, written, heard, first_at, last_at)
             values ($6, $1, $2, $3, $4, $5, $5)
             on conflict (mailbox, address) do update set written = acquaintances.written + excluded.written,
                 heard = acquaintances.heard + excluded.heard,
                 name = case when excluded.name <> '' and (acquaintances.name = '' or excluded.last_at > acquaintances.last_at)
                     then excluded.name else acquaintances.name end,
                 first_at = least(acquaintances.first_at, excluded.first_at),
                 last_at = greatest(acquaintances.last_at, excluded.last_at)",
        )
        .bind(&party.address)
        .bind(&party.name)
        .bind(i32::from(is_mine))
        .bind(i32::from(!is_mine))
        .bind(at.to_sqlx())
        .bind(mailbox.id)
        .execute(&mut *tx)
        .await?;
    }
    let is_proven = is_proven(tx, mailbox.id, &content).await?;
    let mail = sqlx::query_scalar(
        "insert into mails (mailbox, thread, message_id, refs, sender, receivers, copied, reply_to, subject, at, body,
             quoted, files, has_page, unsubscribe, is_mine, seen, flagged, words, is_automatic, is_fresh, is_designed,
             reading, wants_looks, is_proven, is_to_hand_over, checked_by)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
             to_tsvector('simple', $19), $20, $21, $22, $23, $24, $25, $21, $26)
         on conflict (mailbox, message_id) do update set thread = excluded.thread, refs = excluded.refs,
             sender = excluded.sender, receivers = excluded.receivers, copied = excluded.copied,
             reply_to = excluded.reply_to, subject = excluded.subject, at = excluded.at, body = excluded.body,
             quoted = excluded.quoted, files = excluded.files, has_page = excluded.has_page,
             unsubscribe = excluded.unsubscribe, is_mine = excluded.is_mine, words = excluded.words,
             is_designed = excluded.is_designed, reading = excluded.reading
         returning id",
    )
    .bind(mailbox.id)
    .bind(thread)
    .bind(&content.message_id)
    .bind(&content.refs)
    .bind(Json(&content.from))
    .bind(Json(&content.to))
    .bind(Json(&content.cc))
    .bind(Json(&content.reply_to))
    .bind(&content.subject)
    .bind(at.to_sqlx())
    .bind(&content.text)
    .bind(&content.quoted)
    .bind(Json(&content.files))
    .bind(content.has_page)
    .bind(content.unsubscribe.as_ref().map(Json))
    .bind(is_mine)
    .bind(seen)
    .bind(flagged)
    .bind(searchable(&content))
    .bind(content.is_automatic)
    .bind(is_fresh)
    .bind(content.is_designed)
    .bind(READING)
    .bind(is_fresh && wants_looks(&content, kind))
    .bind(is_proven)
    .bind(&content.checked_by)
    .fetch_one(&mut *tx)
    .await?;
    keep_invite(tx, mailbox.id, mail, content.invite.as_ref()).await?;
    keep_said(tx, mailbox.id, mail, content.said.as_ref()).await?;
    if let Some(page) = content.page.filter(|_| is_fresh) {
        keep_page(tx, mail, &page, true).await?;
    }
    Ok((mail, thread))
}

async fn threads_with(tx: &mut PgConnection, mails: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar("select distinct thread from mails where id = any($1)").bind(mails).fetch_all(tx).await?)
}

/// Lets go of mails that are nowhere any more, and brings their conversations up to date.
pub async fn tidy_up(tx: &mut PgConnection, mails: &[Uuid]) -> Result<()> {
    if mails.is_empty() {
        return Ok(());
    }
    let threads = threads_with(tx, mails).await?;
    sqlx::query("delete from mails m where id = any($1) and not exists (select from copies where mail = m.id)")
        .bind(mails)
        .execute(&mut *tx)
        .await?;
    refresh(tx, &threads).await
}

/// Works out again what conversations look like in lists.
pub async fn refresh(tx: &mut PgConnection, threads: &[Uuid]) -> Result<()> {
    if threads.is_empty() {
        return Ok(());
    }
    sqlx::query("delete from threads t where id = any($1) and not exists (select from mails where thread = t.id)")
        .bind(threads)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "update threads t set at = s.at, begun_at = s.begun_at, subject = s.subject, mails = s.mails, unread = s.unread,
             is_read_by_ai = s.is_read_by_ai, flagged = s.flagged, has_files = s.has_files, is_doubtful = s.is_doubtful, folders = p.folders, roles = p.roles, is_gone = p.is_gone,
             labels = p.labels || array(select label from thread_labels where thread = t.id and label <> all(p.labels))
         from (
             select thread, max(at) as at, min(at) as begun_at, count(*)::int as mails, bool_or(not seen) as unread,
                 bool_or(is_read_by_ai and seen and not is_looked_at) as is_read_by_ai,
                 bool_or(flagged) as flagged, bool_or(files <> '[]') as has_files,
                 bool_or(doubts <> '[]' and not is_vouched) as is_doubtful,
                 (array_agg(regexp_replace(subject, '^((re|sv|aw|fwd?|vs|wg|tr|antw)\\s*:\\s*)+', '', 'i') order by at))[1]
                     as subject
             from mails where thread = any($1) group by thread
         ) s left join lateral (
             select coalesce(array_agg(distinct f.id), '{}') as folders,
                 coalesce(array_agg(distinct f.role) filter (where f.role is not null), '{}') as roles,
                 coalesce(array_agg(distinct f.label) filter (where f.label is not null), '{}') as labels,
                 coalesce(bool_and(coalesce(f.role, '') in ('spam', 'trash')), true) as is_gone
             from copies c join mails m on m.id = c.mail join folders f on f.id = c.folder where m.thread = s.thread
         ) p on true
         where t.id = s.thread",
    )
    .bind(threads)
    .execute(tx)
    .await?;
    Ok(())
}
