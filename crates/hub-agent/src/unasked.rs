//! What the AI may do that nobody has asked for, and undoing what it did while nobody was there.
//!
//! Code decides this and not the model. A tool that changes something only runs without being asked if it says in which
//! [`Area`] and if the hub can undo the call. The way back is written down before the change counts. Everything else is
//! something to suggest, see [`crate::ideas`]. Below the highest level it also leaves what people entered as it is, so it
//! only adds things and fills in what is empty.
//!
//! The rules about private things stay the same. The AI of a person knows what only they may know, so without being asked
//! it changes nothing that others see. What everyone shares is up to the AI of the household, which knows nothing private.

use std::sync::Arc;

use hub_home::{
    HomeError,
    undo::{self, Recorded},
};
use hub_protocol::{
    Audience, ChangeFile, Destination,
    ai::{Area, Autonomy, AutonomySettings, ConversationKind, Undone},
    house::Command,
    mail::ChangeThreads,
};
use serde::{Deserialize, Serialize};
use sqlx::{Connection, types::Json};
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    books::{Books, NewLetter, Origin, from_word, word},
    deeds, timer,
    tools::{self, Work},
};

/// How long something can be undone.
const DAYS_KEPT: i32 = 30;

/// How to undo one thing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Back {
    Rows {
        place: Audience,
        recorded: Recorded,
    },
    Screen {
        place: Audience,
        version: Uuid,
    },
    Draft {
        id: Uuid,
    },
    Mail {
        changes: Vec<ChangeThreads>,
    },
    MailRule {
        id: Uuid,
    },
    /// Out of the calendar again. An answer that went out to somebody is not undone.
    Invitation {
        mail: Uuid,
    },
    Schedule {
        id: Uuid,
    },
    RenameFile {
        id: Uuid,
        name: String,
    },
    MoveFile {
        id: Uuid,
        to: Destination,
    },
    ToTrash {
        id: Uuid,
    },
    FromTrash {
        id: Uuid,
    },
    RemoveAlbum {
        id: Uuid,
    },
    RenameAlbum {
        id: Uuid,
        name: String,
    },
    AddToAlbum {
        album: Uuid,
        photos: Vec<Uuid>,
    },
    RemoveFromAlbum {
        album: Uuid,
        photos: Vec<Uuid>,
    },
    Device {
        id: Uuid,
        commands: Vec<Command>,
    },
}

impl Account {
    /// What this account has chosen, before the owner's limit.
    pub fn chosen_autonomy(&self) -> AutonomySettings {
        match self.works_for {
            WorksFor::Home => self.hub.settings.household().shared,
            _ => self.autonomy.read().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    /// How much it does that nobody has asked for.
    pub fn autonomy(&self) -> Autonomy {
        match self.works_for {
            WorksFor::Person { .. } => self.chosen_autonomy().level.min(self.hub.settings.household().most),
            WorksFor::Home => self.chosen_autonomy().level,
            // In a chat it takes part in what people say, which is another matter.
            WorksFor::Chat(_) => Autonomy::OnlyWhenAsked,
            // It keeps a wiki and does nothing else.
            WorksFor::Group(_) => Autonomy::OnlyWhenAsked,
        }
    }

    pub fn may_change(&self, area: Area) -> bool {
        self.autonomy() >= Autonomy::HelpsOut && !self.chosen_autonomy().asks.contains(&area)
    }

    pub async fn load_autonomy(&self) -> sqlx::Result<()> {
        let (level, asks): (String, Vec<String>) =
            sqlx::query_as("select autonomy, asks_first from settings").fetch_one(&self.books.pool).await?;
        let settings = AutonomySettings {
            level: from_word(&level).unwrap_or_default(),
            asks: asks.iter().filter_map(|area| from_word(area)).collect(),
        };
        *self.autonomy.write().unwrap_or_else(|e| e.into_inner()) = settings;
        Ok(())
    }

    pub async fn choose_autonomy(&self, settings: &AutonomySettings) -> sqlx::Result<()> {
        sqlx::query("update settings set autonomy = $1, asks_first = $2")
            .bind(word(settings.level))
            .bind(settings.asks.iter().map(word).collect::<Vec<_>>())
            .execute(&self.books.pool)
            .await?;
        self.load_autonomy().await
    }
}

impl Back {
    /// The things that were made or changed, as the search knows them.
    fn things(&self) -> Vec<Uuid> {
        match self {
            Self::Rows { recorded, .. } => recorded.things().collect(),
            Self::Draft { id } | Self::Schedule { id } | Self::MailRule { id } => vec![*id],
            Self::RenameFile { id, .. } | Self::MoveFile { id, .. } => vec![*id],
            Self::ToTrash { id } | Self::FromTrash { id } | Self::Device { id, .. } => vec![*id],
            Self::RemoveAlbum { id } | Self::RenameAlbum { id, .. } => vec![*id],
            Self::AddToAlbum { album, .. } | Self::RemoveFromAlbum { album, .. } => vec![*album],
            // Nothing about the mail itself is different, and the search does not know the pages of the app.
            Self::Mail { .. } | Self::Invitation { .. } | Self::Screen { .. } => vec![],
        }
    }
}

impl Work {
    /// Whether nobody has asked for this.
    pub fn is_unasked(&self) -> bool {
        self.talk.shown.kind == ConversationKind::Idea
    }

    /// Whether nobody sees what is done here, so that it is written down and can be undone: what nobody has asked for,
    /// and what a task does.
    pub fn is_recorded(&self) -> bool {
        self.is_unasked() || self.talk.shown.task.is_some()
    }

    /// Whether this may change what people entered themselves. Otherwise it only adds things and fills in what is empty.
    pub fn may_replace(&self) -> bool {
        !self.is_unasked() || self.account.autonomy() >= Autonomy::WorksFreely
    }

    /// Whether it made this version of a screen in this conversation.
    pub async fn has_made(&self, version: Uuid) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "select exists (
                 select from backs
                 where conversation_id = $1 and back->>'type' = 'screen' and (back->>'version')::uuid = $2
             )",
        )
        .bind(self.talk.shown.id)
        .bind(version)
        .fetch_one(&self.account.books.pool)
        .await
    }

    /// The rows that it has changed in this conversation so far.
    pub async fn recorded(&self) -> sqlx::Result<Vec<Recorded>> {
        let backs: Vec<Json<Back>> = sqlx::query_scalar(
            "select back from backs where conversation_id = $1 and back->>'type' = 'rows' order by id",
        )
        .bind(self.talk.shown.id)
        .fetch_all(&self.account.books.pool)
        .await?;
        let rows = |Json(back)| match back {
            Back::Rows { recorded, .. } => Some(recorded),
            _ => None,
        };
        Ok(backs.into_iter().filter_map(rows).collect())
    }

    /// Writes down how to undo something. Call it before the change counts, or right after if there is no other way.
    pub async fn can_go_back(&self, back: Back) -> sqlx::Result<()> {
        if !self.is_recorded() {
            return Ok(());
        }
        // A task does not wake up because of what it did itself.
        if self.talk.shown.task.is_some() {
            sqlx::query("insert into touched select $1, unnest($2::uuid[]) on conflict do nothing")
                .bind(self.talk.shown.id)
                .bind(back.things())
                .execute(&self.account.books.pool)
                .await?;
        }
        sqlx::query("insert into backs (conversation_id, back) values ($1, $2)")
            .bind(self.talk.shown.id)
            .bind(Json(back))
            .execute(&self.account.books.pool)
            .await?;
        Ok(())
    }

    /// Writes down what it changed, for people.
    pub async fn did(&self, what: &str) -> sqlx::Result<()> {
        let query = match self.is_unasked() {
            true => "update ideas set did = array_append(did, $2) where conversation_id = $1",
            false => "update conversations set did = array_append(did, $2) where id = $1 and cardinality(did) < 50",
        };
        sqlx::query(query).bind(self.talk.shown.id).bind(what).execute(&self.account.books.pool).await?;
        Ok(())
    }
}

/// Undoes everything that was done in this conversation, the last thing first.
async fn undo(account: &Arc<Account>, talk: Uuid) -> anyhow::Result<Undone> {
    let backs: Vec<(i64, Json<Back>)> =
        sqlx::query_as("select id, back from backs where conversation_id = $1 order by id desc")
            .bind(talk)
            .fetch_all(&account.books.pool)
            .await?;
    let mut undone = Undone { stayed: 0, out_of_reach: 0 };
    for (id, Json(back)) in backs {
        match go_back(account, back).await {
            Ok(stayed) => undone.stayed += stayed,
            Err(error) if matches!(error.downcast_ref(), Some(HomeError::NoSuchCircle)) => undone.out_of_reach += 1,
            Err(error) => {
                tracing::warn!("Something that the AI did could not be undone: {error:#}");
                undone.stayed += 1;
            }
        }
        // Never twice, also if the hub stops in the middle.
        sqlx::query("delete from backs where id = $1").bind(id).execute(&account.books.pool).await?;
    }
    Ok(undone)
}

/// The same, and lets the conversation know, for when somebody goes on with it.
pub async fn undo_and_say(account: &Arc<Account>, talk: Uuid) -> anyhow::Result<Undone> {
    let undone = undo(account, talk).await?;
    let mut said = "Someone has undone what you did here.".to_owned();
    if undone.stayed > 0 {
        said +=
            &format!(" {} of the changes stayed, because someone has changed the same things since.", undone.stayed);
    }
    if undone.out_of_reach > 0 {
        said += &format!(
            " {} of the changes stayed, because they are in a group that the person is not in any more.",
            undone.out_of_reach
        );
    }
    let letter = NewLetter { quiet: true, ..NewLetter::notice(Origin::Person, said, false) };
    Books::post(&mut *account.books.pool.acquire().await?, talk, &letter).await?;
    Ok(undone)
}

async fn go_back(account: &Arc<Account>, back: Back) -> anyhow::Result<usize> {
    let files = &account.hub.files;
    let viewer = match &account.works_for {
        WorksFor::Person { user, person } => files.viewer(*user, *person, false).await?,
        _ => files.viewer_of_the_home().await?,
    };
    let mut stayed = 0;
    match back {
        Back::Rows { place, recorded } => {
            let mut connection = account.space(place).await?.home.connection().await?;
            let mut tx = connection.begin().await?;
            stayed = undo::undo(&mut tx, &recorded).await?;
            tx.commit().await?;
        }
        Back::Screen { place, version } => {
            let by = tools::screen::maker(account);
            // It was allowed once, and going back to how it was needs no permission.
            let undone = hub_screens::undo(&account.space(place).await?.home, version, by, true).await;
            stayed = usize::from(!undone.unwrap_or_default());
        }
        Back::Draft { id } => {
            let path = format!("/mail/drafts/{id}");
            ask(account, deeds::HubRequest { method: "DELETE", path, body: None }).await?;
        }
        Back::Mail { changes } => {
            for change in changes {
                let body = Some(serde_json::to_value(&change)?);
                let request = deeds::HubRequest { method: "POST", path: "/mail/threads/change".into(), body };
                stayed += usize::from(ask(account, request).await.is_err());
            }
        }
        Back::MailRule { id } => {
            let path = format!("/mail/rules/{id}");
            ask(account, deeds::HubRequest { method: "DELETE", path, body: None }).await?;
        }
        Back::Invitation { mail } => {
            let path = format!("/mail/mails/{mail}/invitation");
            ask(account, deeds::HubRequest { method: "DELETE", path, body: None }).await?;
        }
        Back::Schedule { id } => stayed = usize::from(!timer::remove(account, id).await?),
        Back::RenameFile { id, name } => {
            files.change(&viewer, id, ChangeFile { name: Some(name), ..ChangeFile::default() }).await?;
        }
        Back::MoveFile { id, to } => {
            let change = ChangeFile { move_to: Some(to), whole: true, ..ChangeFile::default() };
            files.change(&viewer, id, change).await?;
        }
        Back::ToTrash { id } => files.move_to_trash(&viewer, id, None, true).await?,
        Back::FromTrash { id } => {
            files.bring_back(&viewer, id).await?;
        }
        Back::RemoveAlbum { id } => files.delete_album(&viewer, id).await?,
        Back::RenameAlbum { id, name } => {
            files.rename_album(&viewer, id, &name).await?;
        }
        Back::AddToAlbum { album, photos } => {
            for photo in photos {
                stayed += usize::from(files.add_to_album(&viewer, album, photo).await.is_err());
            }
        }
        Back::RemoveFromAlbum { album, photos } => {
            for photo in photos {
                stayed += usize::from(files.remove_from_album(&viewer, album, photo).await.is_err());
            }
        }
        Back::Device { id, commands } => {
            for command in commands {
                account.hub.plugins.use_device(id, command, false).await?;
            }
        }
    }
    Ok(stayed)
}

async fn ask(account: &Account, request: deeds::HubRequest) -> anyhow::Result<()> {
    let WorksFor::Person { user, .. } = account.works_for else { anyhow::bail!("Only people use the app") };
    let hands = account.hub.hands().ok_or_else(|| anyhow::anyhow!("The hub is still starting"))?;
    let (status, answer) = hands.ask(user, request).await?;
    anyhow::ensure!((200..300).contains(&status), "{answer}");
    Ok(())
}

pub async fn forget_old_ones(account: &Account) -> sqlx::Result<()> {
    sqlx::query("delete from backs where created_at < now() - make_interval(days => $1)")
        .bind(DAYS_KEPT)
        .execute(&account.books.pool)
        .await?;
    Ok(())
}
