//! Chats that somebody deleted, and what only they have of a project. They can restore them for some time, see
//! [`hub_postgres::trash`].

use std::sync::Arc;

use futures::future::BoxFuture;
use hub_changes::{Trash, Viewer, who_deletes};
use hub_postgres::trash::{self, Thrown, Unwanted};
use hub_projects::KIND as PROJECT;
use hub_protocol::ai::{AiEvent, computers::ComputerEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{Agents, account::Account, books::Talk, finds::CONVERSATIONS};

/// What a chat is among the things that were deleted.
const TALK: &str = "conversation";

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
        Ok(true)
    }

    /// The project itself comes back in the databases of the home.
    async fn restore_project(self: &Arc<Self>, id: Uuid, person: Uuid) -> anyhow::Result<bool> {
        let mut tx = self.books.pool.begin().await?;
        let is_there = trash::restore(&mut tx, id, person).await?.is_some();
        tx.commit().await?;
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
            match account.books.talk(thing.id).await? {
                Some(talk) => Ok(account.delete_talk(&talk, viewer.person).await?.is_some()),
                None => Ok(false),
            }
        })
    }
}
