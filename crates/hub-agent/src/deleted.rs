//! Chats and tasks that somebody deleted, and what only they have of a project. They can restore them for some time, see
//! [`hub_postgres::trash`].

use std::sync::Arc;

use futures::future::BoxFuture;
use hub_changes::{Trash, Viewer, who_deletes};
use hub_index::gone;
use hub_postgres::trash::{self, By, Thrown, Unwanted};
use hub_projects::KIND as PROJECT;
use hub_protocol::ai::{AiEvent, When, computers::ComputerEvent};
use jiff_sqlx::ToSqlx;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, types::Json};
use uuid::Uuid;

use crate::{
    Agents,
    account::Account,
    books::Talk,
    finds::{CONVERSATIONS, TASKS},
    tasks, timer,
};

/// What a chat is among the things that were deleted.
const TALK: &str = "conversation";
/// The same for something that the AI does by itself.
const TASK: &str = "scheduled_task";

/// What is about a chat and kept elsewhere: its lines in Activity, by whose they are.
#[derive(Default, Serialize, Deserialize)]
struct About {
    activity: Vec<(Option<Uuid>, Vec<Value>)>,
}

impl Account {
    /// Returns the change that restores it. None if it is gone already.
    pub async fn delete_talk(self: &Arc<Self>, talk: &Talk, person: Uuid) -> anyhow::Result<Option<Uuid>> {
        let (id, shown) = (talk.shown.id, &talk.shown);
        let about = About { activity: self.activity_of(shown).await? };
        let what = Unwanted {
            table: Some("conversations"),
            id,
            kind: TALK,
            name: if shown.title.is_empty() { "New chat" } else { &shown.title },
            about: &serde_json::to_value(about)?,
        };
        let by = who_deletes(person);
        let mut tx = self.books.pool.begin().await?;
        // The work on it notices that there is nothing left to work on.
        if !trash::throw_away(&mut tx, by, what).await? {
            return Ok(None);
        }
        tx.commit().await?;
        self.forget_activity(shown).await;
        self.nudge(id);
        self.forget_commands(id);
        self.changed(CONVERSATIONS, id);
        self.question_is(id, None);
        self.emit(AiEvent::ConversationDeleted { conversation: id });
        self.schedules_changed();
        self.show_changes();
        Ok(Some(by.deed))
    }

    async fn restore_talk(self: &Arc<Self>, id: Uuid, person: Uuid) -> anyhow::Result<bool> {
        let mut tx = self.books.pool.begin().await?;
        let Some(thing) = trash::restore(&mut tx, id, person).await? else { return Ok(false) };
        // Nobody expects it to go on with what it did back then.
        let stopped: Vec<Uuid> = sqlx::query_scalar(
            "with recursive all_of_it as (
                 select id from conversations where id = $1
                 union all select c.id from conversations c join all_of_it a on c.parent_id = a.id
             )
             update runs set stop = true where conversation_id in (select id from all_of_it)
                 and state in ('working', 'waiting') returning conversation_id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        for conversation in stopped {
            self.nudge(conversation);
        }
        let about: About = serde_json::from_value(thing.about.0).unwrap_or_default();
        self.bring_activity_back(about.activity).await;
        self.changed(CONVERSATIONS, id);
        if let Some(talk) = self.books.talk(id).await? {
            self.show(talk.shown);
        }
        self.schedules_changed();
        self.show_changes();
        Ok(true)
    }

    /// Deletes a task with everything that was set up for it. False if it is gone already. For what somebody deletes
    /// themselves, there is [`Account::remove_task`].
    pub async fn throw_task_away(self: &Arc<Self>, id: Uuid, by: By) -> anyhow::Result<bool> {
        let task: Option<(String, Uuid, bool)> =
            sqlx::query_as("select title, conversation_id, own from schedules where id = $1 and source is null")
                .bind(id)
                .fetch_optional(&self.books.pool)
                .await?;
        let Some((title, talk, is_own)) = task else { return Ok(false) };
        let what = Unwanted { table: Some("schedules"), id, kind: TASK, name: &title, about: &Value::Null };
        let mut tx = self.books.pool.begin().await?;
        if !trash::throw_away(&mut tx, by, what).await? {
            return Ok(false);
        }
        tx.commit().await?;
        // Nobody needs it to be set up any more.
        if is_own && self.books.ask_to_stop(talk).await? {
            self.nudge(talk);
        }
        gone(TASKS, id, (TASK, &title), Some(self.audience()));
        self.changed(TASKS, id);
        self.schedules_changed();
        self.show_changes();
        Ok(true)
    }

    /// False if it is not in the trash any more.
    pub async fn restore_task(self: &Arc<Self>, id: Uuid, person: Uuid) -> anyhow::Result<bool> {
        let mut tx = self.books.pool.begin().await?;
        let is_restored = trash::restore(&mut tx, id, person).await?.is_some();
        let restored: Vec<(Uuid, Json<When>, String)> = sqlx::query_as(
            "select id, rule, time_zone from schedules where $2 and (id = $1 or part_of = $1) and next_at < now()",
        )
        .bind(id)
        .bind(is_restored)
        .fetch_all(&mut *tx)
        .await?;
        for (id, Json(when), time_zone) in restored {
            sqlx::query("update schedules set next_at = $2 where id = $1")
                .bind(id)
                .bind(timer::next_after_a_while(&when, &time_zone).to_sqlx())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        let task: Option<(String, bool)> =
            sqlx::query_as("select words, is_ready or not own from schedules where id = $1")
                .bind(id)
                .fetch_optional(&self.books.pool)
                .await?;
        let Some((words, is_ready)) = task else { return Ok(false) };
        if is_restored && !is_ready {
            tasks::reword(self, id, &words).await?;
        }
        self.changed(TASKS, id);
        self.schedules_changed();
        self.show_changes();
        Ok(true)
    }

    /// The project itself comes back in the databases of the home.
    async fn restore_project(self: &Arc<Self>, id: Uuid, person: Uuid) -> anyhow::Result<bool> {
        let mut tx = self.books.pool.begin().await?;
        let is_there = trash::restore(&mut tx, id, person).await?.is_some();
        tx.commit().await?;
        self.restore_page_of(id).await?;
        self.project_changed(id).await?;
        Ok(is_there)
    }

    /// Nobody can restore these any more, so what computers keep for them can go as well.
    pub async fn forget_deleted_talks(self: &Arc<Self>) -> sqlx::Result<()> {
        let mut gone = trash::forget(&self.books.pool).await?;
        gone.retain(|gone| gone.kind == TALK);
        if !gone.is_empty() {
            // What was made there has no other place, so it goes with the chat.
            self.wake_the_hub();
        }
        for gone in gone {
            self.tell_computers(&ComputerEvent::ConversationDeleted { conversation: gone.id });
        }
        Ok(())
    }
}

impl Trash for Agents {
    fn databases(&self, viewer: Viewer) -> BoxFuture<'_, anyhow::Result<Vec<PgPool>>> {
        Box::pin(async move {
            if !self.0.books.is_there(viewer.user).await? {
                return Ok(Vec::new());
            }
            Ok(vec![self.account(viewer.user, viewer.person).await?.books.pool.clone()])
        })
    }

    fn restore(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            let account = self.account(viewer.user, viewer.person).await?;
            match &*thing.kind {
                PROJECT => account.restore_project(thing.id, viewer.person).await,
                TASK => account.restore_task(thing.id, viewer.person).await,
                _ => account.restore_talk(thing.id, viewer.person).await,
            }
        })
    }

    fn delete(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            let account = self.account(viewer.user, viewer.person).await?;
            if thing.kind == PROJECT {
                return Ok(account.delete_own_project(thing.id, &thing.name, viewer.person).await?);
            }
            if thing.kind == TASK {
                return Ok(account.remove_task(thing.id).await?.is_some());
            }
            match account.books.talk(thing.id).await? {
                Some(talk) => Ok(account.delete_talk(&talk, viewer.person).await?.is_some()),
                None => Ok(false),
            }
        })
    }
}
