//! What people want the AI to keep doing, in their own words, such as "sort all my mail".
//!
//! A task is a [schedule](crate::timer) with a conversation of its own. There the AI works out when it has to do what, and
//! goes through what is there already. The words of the person stay as they wrote them, and what the AI has worked out
//! stands beside them.
//!
//! Every time that it does its work is a conversation of its own, which begins with the words, the instructions and what
//! has happened, and nothing else. So a question that waits for an answer holds up nothing else, what belongs to one
//! time does not get into another, and a task that runs for years does not get more expensive. What it changes can be
//! undone, see [`crate::backs`].

use std::{borrow::Cow, collections::HashMap, sync::Arc};

use anyhow::{Context, ensure};
use hub_protocol::{
    access::Saved,
    ai::{AiEvent, Approval, ConversationKind, ConversationState, NewTask, Schedule, TaskRun, Undone, WaitsFor, When},
    notices::Thing,
};
use hub_words::shortened;
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{AssertSqlSafe, FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Agents,
    account::Account,
    backs,
    books::{Books, NewLetter, Origin, Talk, from_word, word},
    clock,
    finds::TASKS,
    handling, saved,
    secrecy::Secrecy,
    show, timer,
};

/// So much can be seen of what it did.
const SHOWN: i64 = 12;

/// So many earlier times the AI hears about when it goes on.
const REMEMBERED: i64 = 6;

/// When the AI works so often in a day, something is wrong, such as two tasks that wake up each other. A small model may
/// do it more often, because it costs next to nothing.
const MOST_A_DAY: i64 = 200;

const LONGEST_WORDS: usize = 4000;

const DAYS_KEPT: i32 = 30;

const SET_UP: &str = "\
This is your task {id}. Set it up with change_schedule:
- title: what it is about, in two to five words.
- time and only_when_changed: when you have to do something. For everything new of a kind, such as all mail, use new. For \
only some of it, say in happens what. For something regular, use cron.
- about: the kinds of things it is about, such as mail.
- instructions: what their words leave open and you have worked out: what you decided, where things are, and what is worth telling them. \
Their words are there every time, so do not repeat them.
- ask_first: true if they want to see or approve what you send. The hub then shows them each email and message and waits, so \
neither you nor the instructions have to take care of that. It replaces questions beforehand: each time, you write what fits best \
with what you know, and they change it or say no.
If it takes two different times, such as each new email and every morning, use create_schedule for the second one.

Then do what can be done now. If their words mean what is there already as well, go through all of it, with run_script and \
hub.ask_each when it is a lot. If it is something to do once, do it now, and finish with done in change_schedule.
If the hub can do the rest exactly and without you, such as with save_mail_rule for everything from one sender, set that up instead and \
finish with done as well. It costs nothing and misses nothing. Keep the task for what takes reading or judgement.
Choose sensible defaults. Ask with ask_person only if something is open that would be bad to get wrong, and ask one thing. If the hub \
cannot do a part of it, build what is missing or say so plainly.
At the end, tell them here in two or three short sentences what you have done and what you do from now on.";

/// What the AI has to know where it sets up a task.
const SETTING_UP: &str = "\
# This conversation
Here you set up a task for {person} that they have written down in their own words. From then on you do it by yourself. Each time is a \
conversation of its own, which only knows their words, your instructions and what has happened, so whatever you will need belongs into \
the instructions. Keep their words as the measure: do all of what they say and nothing that they do not.
When they write here, they want something different about the task. Change it with change_schedule.";

/// What the AI has to know each time that a task does its work.
const ONE_TIME: &str = "\
# This conversation
You do one of {person}'s tasks here. Each time is a conversation of its own, and this is one of them. The first message has everything \
that you know about it. Nobody is watching.
- Do what the task says with what has happened this time. Leave everything else alone, and do not go through older things.
- They have asked for this task, so do it without asking whether you should. If a step needs their yes, make the call: the hub shows \
them what you want to do and waits. Never ask with notify.
- If several things came at once, give away with hand_over what has to wait for their yes or their answer, and do the rest \
yourself. What belongs to one person or one thing never goes to another.
- notify is for what they wanted to hear about, or would be sorry to find out later. They see the rest in their list.
- If you cannot finish it, do what you can. Then tell them once, with notify: what you wanted to do, how far you came, what \
stopped you and what they can do now. A to-do or a note that you leave for them is good, but does not tell them. If this app is \
missing something for it, note that with feature_requests first, and say in the message that you did. A page that is down or someone \
who has not answered yet is nothing that is missing.
- End with one sentence for that list, about what you did and for whom, in the language of their task and not longer than 15 words. If \
you could not finish, begin it with what did not work, so that nobody takes it for done. If there was nothing to do, answer only with \
the word none.
When {person} writes here, they want something about this time changed. If it should be so from now on, put it into the instructions \
of the task with change_schedule as well.";

/// Added to that when they see everything before it goes out.
const SEEN_FIRST: &str = "
The hub shows {person} every email and message before it goes out, and they can change it or say no. That is the question, so ask \
nothing beforehand. Write what fits best with what you know, such as a friendly no when the calendar is taken, and send it. Use \
ask_person only if you could not even guess.";

/// What the AI has to know in a conversation of a task.
pub fn instructions(talk: &Talk, person: &str) -> String {
    if let Some(topic) = &talk.source {
        return handling::instructions(topic, person);
    }
    let mut text = if talk.is_run() { ONE_TIME.to_owned() } else { SETTING_UP.into() };
    if talk.is_run() && talk.asks_first {
        text.push_str(SEEN_FIRST);
    }
    text.replace("{person}", person)
}

impl Agents {
    /// A task of this person, without what it did. None if it is gone.
    pub async fn task(&self, user: Uuid, person: Uuid, id: Uuid) -> anyhow::Result<Option<Schedule>> {
        let account = self.account(user, person).await?;
        Ok(timer::one(&account, id).await?)
    }
}

/// Somebody has written down what they want. The AI sets it up right away.
pub async fn add(account: &Arc<Account>, new: NewTask) -> anyhow::Result<Schedule> {
    readable(&new.words)?;
    if let Some(zone) = new.time_zone.filter(|zone| jiff::tz::TimeZone::get(zone).is_ok()) {
        account.set_time_zone(&zone).await?;
    }
    let place = match new.about.as_slice() {
        [] => String::new(),
        about => format!("They wrote it where they have only this in front of them: {}.\n", about.join(", ")),
    };
    let id = add_from(account, &new.words, &Given { place: &place, about: &new.about, secrecy: Secrecy::Open }).await?;
    shown(account, id).await
}

/// Where somebody has written what they want.
pub struct Given<'a> {
    /// In words for the AI.
    pub place: &'a str,
    /// The kinds of things that it is about.
    pub about: &'a [String],
    pub secrecy: Secrecy,
}

/// The same for what they have written elsewhere. Returns the task.
pub async fn add_from(account: &Arc<Account>, words: &str, given: &Given<'_>) -> anyhow::Result<Uuid> {
    let words = readable(words)?;
    let title = shortened(&words, 60);
    let talk = account.books.new_talk(ConversationKind::Task, &title, None, None, &given.secrecy).await?;
    let id: Uuid = sqlx::query_scalar(
        "insert into schedules (conversation_id, title, instructions, words, about, rule, time_zone, private, groups,
             enabled, is_ready, own)
         values ($1, $2, '', $3, $4, $5, $6, $7, $8, false, false, true) returning id",
    )
    .bind(talk.shown.id)
    .bind(&title)
    .bind(&words)
    .bind(given.about)
    // Nothing counts of this until it is set up.
    .bind(Json(When::Once(Timestamp::now())))
    .bind(account.time_zone().await?)
    .bind(!given.secrecy.is_open())
    .bind(given.secrecy.groups())
    .fetch_one(&account.books.pool)
    .await?;
    account.changed(TASKS, id);
    let orders = format!("{}{}", given.place, SET_UP.replace("{id}", &id.to_string()));
    set_up(account, talk.shown.id, id, show::given(&words, &orders)).await?;
    Ok(id)
}

/// They have changed their words. Until the AI has adapted it, the task goes on as it was, but with the new words.
pub async fn reword(account: &Arc<Account>, id: Uuid, words: &str) -> anyhow::Result<()> {
    let words = readable(words)?;
    let before: Option<(Uuid, String)> = sqlx::query_as(
        "update schedules new set words = $2, is_ready = false, problem = null from schedules old
         where new.id = $1 and old.id = new.id and new.own returning new.conversation_id, old.words",
    )
    .bind(id)
    .bind(&words)
    .fetch_optional(&account.books.pool)
    .await?;
    let (talk, before) = before.context("There is no such task")?;
    account.changed(TASKS, id);
    let orders = format!(
        "Before, they were: “{before}”\nChange what is different now.\n{}",
        SET_UP.replace("{id}", &id.to_string())
    );
    set_up(account, talk, id, show::reworded(&words, &orders)).await
}

fn readable(words: &str) -> anyhow::Result<String> {
    let words = words.trim().replace('\0', "");
    ensure!(!words.is_empty(), "Write what the assistant should do");
    ensure!(words.chars().count() <= LONGEST_WORDS, "This is too long");
    Ok(words)
}

async fn set_up(account: &Arc<Account>, talk: Uuid, task: Uuid, text: String) -> anyhow::Result<()> {
    let letter = NewLetter { schedule: Some(task), ..NewLetter::notice(Origin::Person, text, false) };
    Books::post(&mut *account.books.pool.acquire().await?, talk, &letter).await?;
    if let Some(talk) = account.books.talk(talk).await? {
        account.emit(AiEvent::Conversation { conversation: talk.shown });
    }
    account.schedules_changed();
    account.nudge(talk);
    Ok(())
}

async fn shown(account: &Account, id: Uuid) -> anyhow::Result<Schedule> {
    let all = timer::list(account).await?;
    let one = all.into_iter().map(|(schedule, _)| schedule).find(|schedule| schedule.id == id);
    one.context("There is no such task")
}

/// Between what a task is and what is new this time.
pub const THIS_TIME: &str = "\n\nThis time:\n";

/// What a task needs to know when it does its work.
pub struct Brief<'a> {
    pub task: Uuid,
    /// Where it was set up.
    pub talk: Uuid,
    pub title: &'a str,
    pub words: &'a str,
    pub instructions: &'a str,
    pub model: Option<&'a str>,
    pub secrecy: Secrecy,
    /// What came in that it is about this time, see [`handling`].
    pub thing: Option<&'a Thing>,
}

/// The task does its work, in a conversation of its own that is called `title`. `call` is what started it, if another one of
/// its times did. It counts as working from the start, so that nobody takes it for done before it has begun. Call [`begun`]
/// when the transaction is through.
pub async fn begin(
    tx: &mut PgConnection,
    brief: &Brief<'_>,
    title: &str,
    news: &str,
    call: Option<&str>,
) -> sqlx::Result<Uuid> {
    let (earlier, theirs) = earlier(&mut *tx, brief).await?;
    let secrecy = brief.secrecy.clone().and(theirs);
    let talk: Uuid = sqlx::query_scalar(
        "insert into conversations (kind, parent_id, schedule_id, title, model, project_id, private, calls, groups, used,
             from_outside, state)
         select 'task', id, $2, $3, $4, project_id, $5, array_remove(array[$6], null), $7, array(
             select distinct body->>'name' from entries where kind = 'result' and conversation_id in (
                 select id from conversations where schedule_id = $2 order by id desc limit 3
             )
         ), exists (select from schedules where id = $2 and (from_outside or source is not null)), 'working'
         from conversations where id = $1 returning id",
    )
    .bind(brief.talk)
    .bind(brief.task)
    .bind(title)
    .bind(brief.model)
    .bind(!secrecy.is_open())
    .bind(call)
    .bind(secrecy.groups())
    .fetch_one(&mut *tx)
    .await?;
    let mut text = format!("Its id is {}.", brief.task);
    if !brief.words.is_empty() {
        text += &format!("\nIn their own words: “{}”", brief.words);
    }
    if !brief.instructions.trim().is_empty() {
        text += &format!("\n\nYour instructions:\n{}", brief.instructions.trim());
    }
    text += &format!("{THIS_TIME}{}", news.trim());
    if !earlier.is_empty() {
        text += &format!("\n\nEarlier times, the latest first:\n{}", earlier.join("\n"));
    }
    let text = match brief.thing {
        Some(_) => show::arrived(brief.title, &text),
        None => show::due(brief.title, &text),
    };
    let notice = NewLetter::notice(Origin::Schedule, text, secrecy == Secrecy::Own);
    let letter = NewLetter { schedule: Some(brief.task), ..notice };
    Books::post(&mut *tx, talk, &letter).await?;
    Ok(talk)
}

pub async fn begun(account: &Arc<Account>, talk: Uuid) -> sqlx::Result<()> {
    if let Some(talk) = account.books.talk(talk).await? {
        account.emit(AiEvent::Conversation { conversation: talk.shown });
    }
    account.nudge(talk);
    Ok(())
}

/// What it did the last times, and who may know that. When it is about something that came in, only what belongs to the
/// same thing matters, and what the person did not want.
async fn earlier(tx: &mut PgConnection, brief: &Brief<'_>) -> sqlx::Result<(Vec<String>, Secrecy)> {
    let earlier: Vec<EarlierRow> = sqlx::query_as(
        "select c.created_at, c.summary, c.undone, s.time_zone, c.private, c.groups
         from conversations c join schedules s on s.id = c.schedule_id
         where c.schedule_id = $1 and c.summary <> '' and ($3::jsonb is null or c.undone
             or exists (select from arrivals a where a.conversation_id = c.id and a.thing = $3))
         order by c.created_at desc limit $2",
    )
    .bind(brief.task)
    .bind(REMEMBERED)
    .bind(brief.thing.map(Json))
    .fetch_all(tx)
    .await?;
    let mut secrecy = Secrecy::Open;
    let lines = earlier.into_iter().map(|row| {
        let undone = if row.undone { " (they have undone it, so do not do such a thing again)" } else { "" };
        secrecy = std::mem::take(&mut secrecy).and(Secrecy::read(row.private, row.groups));
        let at = clock::written(row.created_at.to_jiff(), &clock::zone(&row.time_zone));
        format!("- {at}: {}{undone}", row.summary)
    });
    let lines = lines.collect();
    Ok((lines, secrecy))
}

#[derive(FromRow)]
struct EarlierRow {
    created_at: SqlTimestamp,
    summary: String,
    undone: bool,
    time_zone: String,
    private: bool,
    groups: Vec<Uuid>,
}

/// Whether it has worked much too often since somebody turned it on. Then something is wrong, and it is paused.
pub async fn is_too_often(account: &Account, task: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "select count(*) >= $2 from conversations c join schedules s on s.id = c.schedule_id
         where s.id = $1 and c.created_at > greatest(s.on_since, now() - interval '1 day')",
    )
    .bind(task)
    .bind(MOST_A_DAY)
    .fetch_one(&account.books.pool)
    .await
}

/// Writes down what came of the work on one of the times of a task, or on setting it up. This comes before the work counts
/// as over, so that nobody reads that there was nothing to do.
pub async fn sum_up(account: &Account, talk: &Talk, last_words: &str) -> anyhow::Result<()> {
    let is_nothing = last_words.trim().trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case("none");
    let words = if is_nothing { String::new() } else { shortened(last_words, 400) };
    // Whatever it says, what it changed is worth knowing.
    sqlx::query("update conversations set summary = coalesce(nullif($2, ''), did[cardinality(did)], '') where id = $1")
        .bind(talk.shown.id)
        .bind(&words)
        .execute(&account.books.pool)
        .await?;
    if !talk.is_run() {
        // It has asked something instead of setting it up, or has said why it cannot.
        sqlx::query(
            "update schedules set is_ready = true, problem = case when enabled or last_at is not null then problem else $2 end
             where id = $1 and not is_ready",
        )
        .bind(talk.shown.task)
        .bind(&words)
        .execute(&account.books.pool)
        .await?;
    }
    Ok(())
}

/// That work is over.
pub async fn finished(account: &Account, talk: &Talk) -> anyhow::Result<()> {
    if talk.source.is_some() {
        handling::finished(account, talk, None).await?;
    }
    account.emit(AiEvent::SchedulesChanged);
    Ok(())
}

#[derive(FromRow)]
struct RunRow {
    #[sqlx(default)]
    task: Uuid,
    id: Uuid,
    created_at: SqlTimestamp,
    state: String,
    summary: String,
    did: Vec<String>,
    undone: bool,
    can_undo: bool,
    call: Option<Uuid>,
    waits_for: Option<Json<WaitsFor>>,
}

const RUN: &str = "select c.id, c.created_at, c.state, coalesce(c.summary, '') as summary, c.did, c.undone,
        not c.undone and exists (select from backs b where b.conversation_id = c.id and b.undone_at is null) as can_undo,
        q.id as call, q.waits_for
    from conversations c left join lateral (
        select id, waits_for from calls where conversation_id = c.id and state = 'waiting' and answer is null
            and waits_for is not null order by position limit 1
    ) q on true";

/// The latest times that each task did something or wants to know something, with the id of the task.
pub async fn runs(books: &Books) -> sqlx::Result<Vec<(Uuid, TaskRun)>> {
    let query = format!(
        "select s.id as task, run.* from schedules s cross join lateral (
             {RUN}
             where s.own and s.source is null and (c.schedule_id = s.id or c.id = s.conversation_id) and (c.summary <> '' or c.state <> 'idle')
             order by c.state = 'waiting' desc, c.created_at desc limit $1
         ) run"
    );
    let rows: Vec<RunRow> = sqlx::query_as(AssertSqlSafe(query)).bind(SHOWN).fetch_all(&books.pool).await?;
    all(books, rows).await
}

/// The same for some of them, by their conversations.
pub async fn runs_in(books: &Books, talks: &[Uuid]) -> sqlx::Result<HashMap<Uuid, TaskRun>> {
    let query = format!("{RUN} where c.id = any($1)");
    let rows: Vec<RunRow> = sqlx::query_as(AssertSqlSafe(query)).bind(talks).fetch_all(&books.pool).await?;
    Ok(all(books, rows).await?.into_iter().map(|(_, run)| (run.conversation, run)).collect())
}

/// For people, with the task that each of them belongs to.
async fn all(books: &Books, rows: Vec<RunRow>) -> sqlx::Result<Vec<(Uuid, TaskRun)>> {
    let mut saved = saved::in_all(books, &rows.iter().map(|row| row.id).collect::<Vec<_>>()).await?;
    let run = |row: RunRow| (row.task, run(saved.remove(&row.id).unwrap_or_default(), row));
    Ok(rows.into_iter().map(run).collect())
}

fn run(saved: Vec<Saved>, row: RunRow) -> TaskRun {
    let waits_for = row.waits_for.map(|waits_for| waits_for.0);
    let question = waits_for.as_ref().and_then(|waits_for| waits_for.asks().map(Cow::into_owned));
    let approval = match (waits_for, row.call) {
        (Some(WaitsFor::Approval { details, .. }), Some(call)) => Some(Approval { call, details }),
        _ => None,
    };
    TaskRun {
        saved,
        conversation: row.id,
        at: row.created_at.to_jiff(),
        state: from_word(&row.state).unwrap_or(ConversationState::Idle),
        summary: row.summary,
        did: row.did,
        can_undo: row.can_undo,
        undone: row.undone,
        question,
        approval,
    }
}

/// Undoes what a task did in one of its times. None if it did nothing there that can be undone.
pub async fn undo(account: &Arc<Account>, talk: Uuid) -> anyhow::Result<Option<Undone>> {
    let done = sqlx::query(
        "update conversations c set undone = true
         where id = $1 and not undone and state <> 'working' and exists (
                 select from backs where conversation_id = $1 and undone_at is null
             )
             and (schedule_id is not null or exists (select from schedules s where s.conversation_id = c.id and s.own))",
    );
    if done.bind(talk).execute(&account.books.pool).await?.rows_affected() == 0 {
        return Ok(None);
    }
    let undone = backs::undo_and_say(account, talk).await?;
    account.emit(AiEvent::SchedulesChanged);
    account.emit(AiEvent::HandlingChanged);
    Ok(Some(undone))
}

/// Takes away what is long over. What somebody wrote into stays, and so does what they were told about.
pub async fn forget_old_ones(account: &Account) -> sqlx::Result<()> {
    sqlx::query(
        "delete from conversations c where c.schedule_id is not null and c.state = $2
             and c.updated_at < now() - make_interval(days => $1)
             and not exists (select from entries e where e.conversation_id = c.id and e.kind = 'person')
             and not exists (select from notifications n where n.conversation_id = c.id)",
    )
    .bind(DAYS_KEPT)
    .bind(word(ConversationState::Idle))
    .execute(&account.books.pool)
    .await?;
    Ok(())
}
