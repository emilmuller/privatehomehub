//! What there is to do because of a conversation is a task on the person's own list in To-do, next to everything else that
//! they have to do. Mail shows it as well, and it can be ticked off in both places.
//!
//! The two are in different databases, so each has its own copy, and [`Mail::agree`] makes them the same again whenever one
//! of them has changed. `told` is how the task was when they last agreed, so whichever side differs from it has something
//! new to say. If both do, Mail speaks first, and [`hub_to_dos`] sees to it that nothing is lost that the person has decided.
//!
//! The task stays on the list when the email is archived. It goes when the email goes to the trash or among the spam, or
//! turns out to be a scam, and comes back with it.

use std::collections::{HashMap, HashSet};

use hub_home::Asking;
use hub_protocol::{
    mail::{Author, Change, Did, MAIL, Party},
    notices::{Thing, ThingKind},
};
use hub_to_dos::{Found, State, Task};
use jiff::civil::Date;
use jiff_sqlx::{Date as SqlDate, ToSqlx};
use sqlx::{AssertSqlSafe, FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Mail, Result,
    history::{By, note},
    invitations::set_aside,
    store::{Store, change_all},
};

/// What there was to do before a model read the conversation again.
pub struct Before {
    pub text: String,
    pub is_done: bool,
    pub is_dropped: bool,
}

/// What there is to do now that a model has read it.
#[derive(Debug, PartialEq, Eq)]
pub enum Now {
    /// The same as before, or still nothing.
    Same,
    /// Something else than what was done already.
    New(String),
    /// The same task in other words, or with another day.
    Changed(String),
    /// There was something, and by now it is settled.
    Settled,
}

fn is_same(one: &str, other: &str) -> bool {
    let plain = |text: &str| text.trim().trim_end_matches('.').to_lowercase();
    plain(one) == plain(other)
}

impl Now {
    /// `is_asked` if nothing new has come and somebody only wanted a summary. Then the task stays as it is, because models
    /// never say the same twice.
    pub fn new(before: Option<&Before>, found: Option<&str>, is_asked: bool) -> Self {
        match (before, found) {
            (None, Some(text)) => Self::New(text.into()),
            (Some(_), _) if is_asked => Self::Same,
            (Some(before), Some(text)) if before.is_dropped && is_same(&before.text, text) => Self::Same,
            (Some(before), Some(text)) if before.is_done || before.is_dropped => Self::New(text.into()),
            (Some(_), Some(text)) => Self::Changed(text.into()),
            (Some(before), None) if !before.is_done && !before.is_dropped => Self::Settled,
            (_, None) => Self::Same,
        }
    }

    pub fn did(&self, before: Option<&Before>) -> Option<Did> {
        match self {
            Self::New(text) => Some(Did::ToDo(text.clone())),
            Self::Changed(text) if before.is_none_or(|before| before.text != *text) => {
                Some(Did::ChangedToDo(text.clone()))
            }
            Self::Settled => Some(Did::Done(true)),
            Self::Same | Self::Changed(_) => None,
        }
    }
}

pub async fn write_down(tx: &mut PgConnection, thread: Uuid, now: &Now, due: Option<Date>) -> Result<()> {
    let due = due.map(|due| due.to_sqlx());
    let query = match now {
        Now::Same => return Ok(()),
        Now::New(text) => sqlx::query(
            "update threads set to_do = $2, due = $3, done_at = null, dropped = null, is_reply = to_answer,
                 task = gen_random_uuid(), told = null
             where id = $1",
        )
        .bind(thread)
        .bind(text)
        .bind(due),
        Now::Changed(text) => {
            sqlx::query("update threads set to_do = $2, due = $3, is_reply = to_answer where id = $1")
                .bind(thread)
                .bind(text)
                .bind(due)
        }
        Now::Settled => sqlx::query("update threads set done_at = now() where id = $1").bind(thread),
    };
    query.execute(tx).await?;
    Ok(())
}

/// Takes away what there was to do, and says why in a word, or brings it back. Nobody waits for an answer either if that is
/// what it was about.
pub async fn drop_them(tx: &mut PgConnection, threads: &[Uuid], why: Option<&str>) -> Result<()> {
    sqlx::query(
        "update threads t set dropped = $2,
             to_answer = case when not is_reply then to_answer when $2 is not null then false
                 else done_at is null
                     and not coalesce((select is_mine from mails where thread = t.id order by at desc limit 1), true)
                 end
         where id = any($1) and to_do is not null",
    )
    .bind(threads)
    .bind(why)
    .execute(&mut *tx)
    .await?;
    set_aside(tx, threads, why.is_some()).await
}

/// These others are about to become a part of the first one, which takes over what there is to do in one of them.
pub async fn merge(tx: &mut PgConnection, first: Uuid, others: &[Uuid]) -> Result<()> {
    sqlx::query(
        "with other as (
             update threads set task = null
             from (select id, task from threads
                   where id = any($2) and to_do is not null and done_at is null and dropped is null
                   order by at desc limit 1) was
             where threads.id = was.id
             returning to_do, due, is_reply, told, was.task
         )
         update threads t set to_do = other.to_do, due = other.due, is_reply = other.is_reply, told = other.told,
             task = other.task, done_at = null, dropped = null
         from other where t.id = $1 and (t.to_do is null or t.done_at is not null or t.dropped is not null)",
    )
    .bind(first)
    .bind(others)
    .execute(tx)
    .await?;
    Ok(())
}

impl Store {
    /// What the person has said about what there was to do, for the model that reads the conversation again.
    pub async fn said_to_do(&self, thread: Uuid) -> Result<String> {
        let before: Option<(String, Option<SqlDate>, bool, bool)> = sqlx::query_as(
            "select to_do, due, done_at is not null, dropped is not null from threads where id = $1 and to_do is not null",
        )
        .bind(thread)
        .fetch_optional(&self.pool)
        .await?;
        Ok(match before {
            None => String::new(),
            Some((text, _, true, _)) => format!("The person has done this already: {text}\n"),
            Some((text, _, _, true)) => {
                format!("The person took this off their list, so it is nothing to do: {text}\n")
            }
            Some((text, due, ..)) => {
                let due = due.map(|due| format!(", by {}", due.to_jiff())).unwrap_or_default();
                format!("On their to-do list because of this conversation: {text}{due}\n")
            }
        })
    }
}

/// How Mail would have the task. There is none if the person dropped it, or if the conversation is nothing to go by.
const WANTED: &str = "case when t.to_do is not null and t.dropped is null and not t.is_gone and not t.is_doubtful then
    jsonb_strip_nulls(jsonb_build_object('name', t.to_do, 'due', t.due, 'is_done', t.done_at is not null)) end";

#[derive(FromRow)]
struct Line {
    id: Uuid,
    task: Uuid,
    subject: String,
    sender: Option<Json<Party>>,
    wanted: Option<Json<Task>>,
    told: Option<Json<Task>>,
    is_wrong: bool,
    /// The conversation is in the trash or cannot be trusted.
    is_away: bool,
}

impl Line {
    fn found(&self, task: &Task) -> Found {
        let sender = self.sender.as_ref().map(|sender| sender.called().to_owned());
        Found {
            id: self.task,
            source: Thing::new(ThingKind::Mail, self.id),
            title: sender.unwrap_or_else(|| self.subject.clone()),
            name: task.name.clone(),
            due: task.due,
        }
    }
}

impl Store {
    /// The conversations with a task, or only those where Mail has something new to say about it.
    async fn tasks(&self, is_new: bool) -> Result<Vec<Line>> {
        let query = format!(
            "select * from (
                 select t.id, t.task, t.subject, {WANTED} as wanted, t.told, coalesce(t.dropped = 'wrong', false) as is_wrong,
                     t.is_gone or t.is_doubtful as is_away,
                     (select sender from mails where thread = t.id and not is_mine order by at desc limit 1) as sender
                 from threads t where t.task is not null
             ) lines where not $1 or wanted is distinct from told"
        );
        Ok(sqlx::query_as(AssertSqlSafe(query)).bind(is_new).fetch_all(&self.pool).await?)
    }

    /// Both sides agree on this.
    async fn agreed(&self, thread: Uuid, on: Option<&Task>) -> Result<()> {
        sqlx::query("update threads set told = $2 where id = $1")
            .bind(thread)
            .bind(on.map(Json))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Takes over how the task is on the list. If something has happened in Mail since the `line` was read, that comes first.
    async fn hear(&self, line: &Line, state: &State) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let query = format!("select {WANTED} from threads t where t.id = $1 for update");
        let now: Option<Option<Json<Task>>> =
            sqlx::query_scalar(AssertSqlSafe(query)).bind(line.id).fetch_optional(&mut *tx).await?;
        let before = line.wanted.as_deref();
        if now.is_none_or(|now| now.as_deref() != before) {
            return Ok(());
        }
        let threads = [line.id];
        let by = By::new(Author::ToDo);
        match state {
            State::There(task) => {
                if before.is_none() {
                    change_all(&mut tx, &threads, &[Change::NoToDo(false)], &by).await?;
                }
                if before.is_none_or(|before| (&before.name, before.due) != (&task.name, task.due)) {
                    sqlx::query("update threads set to_do = $2, due = $3 where id = $1")
                        .bind(line.id)
                        .bind(&task.name)
                        .bind(task.due.map(|due| due.to_sqlx()))
                        .execute(&mut *tx)
                        .await?;
                }
                if before.is_some_and(|before| before.name != task.name) {
                    note(&mut tx, &threads, &by.did(vec![Did::ChangedToDo(task.name.clone())])).await?;
                }
                if before.is_some_and(|before| before.is_done) != task.is_done {
                    change_all(&mut tx, &threads, &[Change::Done(task.is_done)], &by).await?;
                }
            }
            State::Wrong => change_all(&mut tx, &threads, &[Change::NoToDo(true)], &by).await?,
            State::Removed => {
                drop_them(&mut tx, &threads, Some("removed")).await?;
                note(&mut tx, &threads, &by.did(vec![Did::RemovedToDo])).await?;
            }
        }
        sqlx::query("update threads set told = $2 where id = $1")
            .bind(line.id)
            .bind(state.task().map(Json))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

impl Mail {
    /// Keeps the lists of To-do and Mail the same, for as long as the hub runs. Activity hears of what was done as well.
    pub(crate) async fn keep_agreeing(&self) {
        let mut news = self.0.setup.to_dos.news(ThingKind::Mail);
        let mut waiting = self.0.to_agree.lock().await;
        let mut next: (HashSet<Uuid>, bool) = (self.everybody().into_iter().collect(), true);
        loop {
            let (users, is_about_lists) = next;
            for user in users {
                if let Err(error) = self.agree(user, is_about_lists).await {
                    tracing::warn!("Mail and To-do could not agree on what there is to do: {error}");
                }
                if let Err(error) = self.tell_activity(user).await {
                    tracing::warn!("What was done to email is not in the activity yet: {error}");
                }
            }
            next = tokio::select! {
                user = waiting.recv() => {
                    // One change rarely comes alone.
                    let others = std::iter::from_fn(|| waiting.try_recv().ok());
                    (user.into_iter().chain(others).collect(), false)
                }
                users = news.next() => (users, true),
            };
        }
    }

    /// Something in this mail has changed, which can be about what there is to do.
    pub(crate) fn agree_soon(&self, user: Uuid) {
        let _ = self.0.agreeing.send(user);
    }

    /// What this person said was nothing to do, for the model that looks for more.
    pub(crate) async fn mistakes(&self, user: Uuid) -> String {
        let mistakes = async {
            let asking = Asking { user, person: (self.0.setup.person)(user).await? };
            anyhow::Ok(self.0.setup.to_dos.mistakes(asking).await?)
        };
        match mistakes.await {
            Ok(mistakes) if mistakes.is_empty() => String::new(),
            Ok(mistakes) => format!(
                "For other mails, these were written down as something to do, and the person said that they are not. Leave out \
                 what is like them: {}\n",
                mistakes.join("; ")
            ),
            Err(error) => {
                tracing::warn!("What is nothing to do could not be looked up: {error}");
                String::new()
            }
        }
    }

    async fn agree(&self, user: Uuid, is_about_lists: bool) -> anyhow::Result<()> {
        let store = self.store(user).await?;
        let new = store.tasks(true).await?;
        if new.is_empty() && !is_about_lists {
            return Ok(());
        }
        let asking = Asking { user, person: (self.0.setup.person)(user).await? };
        let mut is_changed = false;
        for line in new {
            is_changed |= self.speak(asking, &store, &line).await?;
        }
        if is_about_lists {
            is_changed |= self.listen(asking, &store).await?;
        }
        if is_changed {
            self.tell(user, MAIL);
        }
        Ok(())
    }

    /// Says on the list what is new in Mail. Returns whether Mail shows it differently afterwards.
    async fn speak(&self, asking: Asking, store: &Store, line: &Line) -> Result<bool> {
        let to_dos = &self.0.setup.to_dos;
        let Some(wanted) = line.wanted.as_deref() else {
            match line.is_away {
                true => to_dos.withdraw(asking, &[line.task]).await?,
                false => to_dos.remove(asking, line.task, line.is_wrong).await?,
            }
            store.agreed(line.id, None).await?;
            return Ok(true);
        };
        let state = match line.told.as_deref() {
            Some(told) if (&told.name, told.due) == (&wanted.name, wanted.due) => Some(State::There(told.clone())),
            Some(_) => to_dos.find(asking, &line.found(wanted)).await?,
            // It was in the trash, or somebody took back that there was nothing to do.
            None => to_dos.bring_back(asking, &line.found(wanted)).await?,
        };
        // Without any lists, only Mail knows of it.
        let Some(mut state) = state else { return Ok(false) };
        let was_done = line.told.as_ref().is_some_and(|told| told.is_done);
        if let State::There(task) = &mut state
            && task.is_done != wanted.is_done
            && was_done != wanted.is_done
        {
            to_dos.tick(asking, line.task, wanted.is_done).await?;
            task.is_done = wanted.is_done;
        }
        if state.task() == Some(wanted) {
            store.agreed(line.id, state.task()).await?;
        } else {
            store.hear(line, &state).await?;
        }
        Ok(true)
    }

    /// Hears what people have changed on their lists. Returns whether anything did.
    async fn listen(&self, asking: Asking, store: &Store) -> Result<bool> {
        let to_dos = &self.0.setup.to_dos;
        let Some(mut states) = to_dos.look(asking, ThingKind::Mail).await? else { return Ok(false) };
        let mut is_changed = false;
        for line in store.tasks(false).await? {
            let state = states.remove(&line.task);
            // One that Mail has not said yet comes first. And whatever is in the trash is not Mail's business any more.
            if line.is_away || line.wanted != line.told {
                continue;
            }
            match state {
                Some(state) if state.task() != line.told.as_deref() => {
                    store.hear(&line, &state).await?;
                    is_changed = true;
                }
                // The lists are as they were before it was found, because somebody went back to a restore point.
                None if line.told.is_some() => {
                    store.agreed(line.id, None).await?;
                    is_changed = true;
                }
                _ => {}
            }
        }
        // Their conversations are gone from the hub.
        let lost: Vec<Uuid> = HashMap::into_keys(states).collect();
        if !lost.is_empty() {
            to_dos.lose(asking, &lost).await?;
        }
        Ok(is_changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_that_reads_it_again_only_changes_what_is_new() {
        let before = |is_done, is_dropped| Before { text: "Pay the bill".into(), is_done, is_dropped };
        let now = |before: Before, found| Now::new(Some(&before), found, false);
        assert_eq!(Now::new(None, Some("Pay"), false), Now::New("Pay".into()));
        assert_eq!(Now::new(None, None, false), Now::Same);
        assert_eq!(now(before(false, false), Some("Pay 20 kr")), Now::Changed("Pay 20 kr".into()));
        assert_eq!(now(before(false, false), None), Now::Settled, "they wrote that it is paid");
        assert_eq!(now(before(true, false), None), Now::Same);
        assert_eq!(
            now(before(true, false), Some("Pay the bill")),
            Now::New("Pay the bill".into()),
            "there is another one"
        );
        assert_eq!(
            now(before(false, true), Some("pay the bill.")),
            Now::Same,
            "the person said that it is nothing to do"
        );
        assert_eq!(now(before(false, true), Some("Send the form")), Now::New("Send the form".into()));
        let asked = Now::new(Some(&before(false, false)), None, true);
        assert_eq!(asked, Now::Same, "nothing has come since");
    }
}
