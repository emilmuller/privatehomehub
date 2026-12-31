//! Undoing what the AI did.
//!
//! What is in the databases of the home has a history of its own, see [`hub_home::changes`]. For everything else, such as
//! files and mail, the way back is written down here before the change counts, and people see it among the other changes.
//! What is done while nobody is there is written down completely, so that all of a task can be undone at once.

use std::{collections::HashSet, sync::Arc};

use futures::future::BoxFuture;
use hub_attachments::key;
use hub_changes::{Asked, Elsewhere, Turned, Viewer};
use hub_files::FilesError;
use hub_home::{Doer, HomeError, undo::Recorded};
use hub_protocol::{
    Audience, ChangeFile, Destination, Role,
    ai::Undone,
    attachments::ChangeAttachments,
    changes::{Change, ChangedThing, UndoneBy},
    house::Command,
    mail::{ChangeThreads, NewRule, RuleDetails},
    search::Named,
};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{
    Agents, FAMILY,
    account::{Account, WorksFor},
    books::{Books, NewLetter, Origin},
    deeds, timer,
    tools::{self, Work},
};

/// How long something can be undone.
const DAYS_KEPT: i32 = hub_home::changes::KEPT as i32;

/// How to undo one thing. Where it says what it was changed to, it only goes back if nobody has changed it since.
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
    /// A version of what the house does automatically.
    Automation {
        version: Uuid,
    },
    Draft {
        id: Uuid,
    },
    Mail {
        changes: Vec<ChangeThreads>,
        /// The change itself, for doing it again.
        #[serde(default)]
        again: Vec<ChangeThreads>,
    },
    MailRule {
        id: Uuid,
    },
    /// A rule that was changed.
    MailRuleWas {
        id: Uuid,
        details: RuleDetails,
    },
    /// A rule that was removed.
    NewMailRule {
        details: RuleDetails,
        task: Option<Uuid>,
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
        #[serde(default)]
        now: Option<String>,
    },
    DescribeFile {
        id: Uuid,
        about: String,
        now: String,
    },
    MoveFile {
        id: Uuid,
        to: Destination,
        #[serde(default)]
        now: Option<Destination>,
    },
    ToTrash {
        id: Uuid,
    },
    FromTrash {
        id: Uuid,
    },
    /// Two files again, where one had become a newer version of the other. `version` is what that one held before.
    PartFiles {
        new: Uuid,
        old: Uuid,
        #[serde(default)]
        version: Option<Uuid>,
    },
    /// The other way round.
    JoinFiles {
        new: Uuid,
        old: Uuid,
    },
    /// Into the trash with a new folder, unless somebody has put something into it.
    RemoveFolder {
        id: Uuid,
    },
    RemoveAlbum {
        id: Uuid,
    },
    RestoreAlbum {
        id: Uuid,
    },
    RenameAlbum {
        id: Uuid,
        name: String,
    },
    AlbumCover {
        album: Uuid,
        cover: Uuid,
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
    Attachments {
        to: Named,
        change: ChangeAttachments,
    },
}

impl Back {
    /// The things that were made or changed, as the search knows them.
    fn things(&self) -> Vec<Uuid> {
        match self {
            Self::Rows { recorded, .. } => recorded.things().collect(),
            Self::Draft { id } | Self::Schedule { id } => vec![*id],
            Self::MailRule { id } | Self::MailRuleWas { id, .. } => vec![*id],
            Self::RenameFile { id, .. } | Self::MoveFile { id, .. } => vec![*id],
            Self::DescribeFile { id, .. } | Self::RemoveFolder { id } => vec![*id],
            Self::ToTrash { id } | Self::FromTrash { id } | Self::Device { id, .. } => vec![*id],
            Self::PartFiles { new, old, .. } | Self::JoinFiles { new, old } => vec![*old, *new],
            Self::RemoveAlbum { id } | Self::RestoreAlbum { id } | Self::RenameAlbum { id, .. } => vec![*id],
            Self::AddToAlbum { album, .. } | Self::RemoveFromAlbum { album, .. } => vec![*album],
            Self::AlbumCover { album, .. } => vec![*album],
            Self::Attachments { to, .. } => vec![to.id],
            // Nothing about the mail itself is different, and the search does not know the pages of the app.
            Self::Mail { .. } | Self::NewMailRule { .. } | Self::Invitation { .. } => vec![],
            Self::Screen { .. } | Self::Automation { .. } => vec![],
        }
    }
}

impl Work {
    /// Whether it made this version of a screen or an automation in this conversation, or one of its helpers.
    pub async fn has_made(&self, version: Uuid) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "select exists (
                 select from backs
                 where conversation_id = $1 and back->>'type' in ('screen', 'automation') and (back->>'version')::uuid = $2
             )",
        )
        .bind(self.talk.whole())
        .bind(version)
        .fetch_one(&self.account.books.pool)
        .await
    }

    /// The rows that it and its helpers have changed in this conversation so far.
    pub async fn recorded(&self) -> sqlx::Result<Vec<Recorded>> {
        let backs: Vec<Json<Back>> = sqlx::query_scalar(
            "select back from backs where conversation_id = $1 and back->>'type' = 'rows' order by id",
        )
        .bind(self.talk.whole())
        .fetch_all(&self.account.books.pool)
        .await?;
        let rows = |Json(back)| match back {
            Back::Rows { recorded, .. } => Some(recorded),
            _ => None,
        };
        Ok(backs.into_iter().filter_map(rows).collect())
    }

    /// Writes down how to undo something. Call it before the change counts, or right after if there is no other way.
    /// `things` say to people what is different. There are none if that is in the history of the home already.
    pub async fn can_go_back(&self, back: Back, things: Vec<ChangedThing>) -> sqlx::Result<()> {
        if things.is_empty() && !self.is_recorded() {
            return Ok(());
        }
        // A task does not wake up because of what it did itself.
        if self.talk.for_task.is_some() {
            sqlx::query("insert into touched select $1, unnest($2::uuid[]) on conflict do nothing")
                .bind(self.talk.whole())
                .bind(back.things())
                .execute(&self.account.books.pool)
                .await?;
        }
        sqlx::query("insert into backs (conversation_id, deed, back, things) values ($1, $2, $3, $4)")
            // What another app does has no conversation here.
            .bind(Some(self.talk.whole()).filter(|id| !id.is_nil()))
            .bind(self.doer.deed)
            .bind(Json(back))
            .bind(Json(things))
            .execute(&self.account.books.pool)
            .await?;
        Ok(())
    }
}

/// Undoes everything that was done in this conversation, the last thing first.
async fn undo(account: &Arc<Account>, talk: Uuid) -> anyhow::Result<Undone> {
    let backs: Vec<i64> = sqlx::query_scalar(
        "select id from backs where conversation_id = $1 and undone_at is null and back is not null order by id desc",
    )
    .bind(talk)
    .fetch_all(&account.books.pool)
    .await?;
    let mut undone = Undone { stayed: 0, out_of_reach: 0 };
    for id in backs {
        match turn(account, id, false).await {
            Ok(turned) => undone.stayed += turned.stayed,
            Err(error) if matches!(error.downcast_ref(), Some(HomeError::NoSuchCircle)) => undone.out_of_reach += 1,
            Err(error) => {
                tracing::warn!("Something that the AI did could not be undone: {error:#}");
                undone.stayed += 1;
            }
        }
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
    say(account, talk, said).await?;
    account.show_changes();
    Ok(undone)
}

async fn say(account: &Account, talk: Uuid, said: String) -> anyhow::Result<()> {
    let letter = NewLetter { quiet: true, ..NewLetter::notice(Origin::Person, said, false) };
    Books::post(&mut *account.books.pool.acquire().await?, talk, &letter).await?;
    Ok(())
}

/// Undoes one thing, or does it again, but never twice, also if the hub stops in the middle.
async fn turn(account: &Arc<Account>, id: i64, again: bool) -> anyhow::Result<Turned> {
    let person = Doer::now().and_then(|doer| doer.person);
    let pool = &account.books.pool;
    let claimed: Option<(Json<Back>, i32)> = sqlx::query_as(
        "update backs set undone_at = case when $2 then null else now() end, undone_by = case when $2 then null else $3 end
         where id = $1 and (undone_at is not null) = $2 and back is not null
         returning back, json_array_length(things)",
    )
    .bind(id)
    .bind(again)
    .bind(person)
    .fetch_optional(pool)
    .await?;
    let Some((Json(back), things)) = claimed else { return Ok(Turned::default()) };
    let went = go_back(account, back).await;
    let the_other_way = went.as_ref().ok().and_then(|(_, back)| back.as_ref()).map(Json);
    sqlx::query("update backs set back = $2 where id = $1").bind(id).bind(the_other_way).execute(pool).await?;
    let (stayed, _) = went?;
    Ok(Turned { went_back: (things as usize).max(1).saturating_sub(stayed), stayed })
}

/// Returns how many things had to stay, and the way back from here. Not everything has one.
async fn go_back(account: &Arc<Account>, back: Back) -> anyhow::Result<(usize, Option<Back>)> {
    let files = &account.hub.files;
    let viewer = match &account.works_for {
        WorksFor::Person { user, person } => files.viewer(*user, *person, false).await?,
        _ => files.viewer_of_the_home().await?,
    };
    let mut stayed = 0;
    let the_other_way = match back {
        Back::Rows { place, recorded } => {
            stayed = account.space(place).await?.home.put_back(&recorded).await?;
            None
        }
        Back::Screen { place, version } => {
            let by = tools::screen::maker(account);
            // It was allowed once, and going back to how it was needs no permission.
            let undone = hub_screens::undo(&account.space(place).await?.home, version, by, true).await;
            stayed = usize::from(!undone.unwrap_or_default());
            None
        }
        Back::Automation { version } => {
            // Somebody has changed it since then, or it is gone from where this person can see it.
            let undone = account.hub.automations.undo(&tools::automation::who(account).await?, version).await;
            stayed = usize::from(undone.is_err());
            None
        }
        Back::Draft { id } => {
            let path = format!("/mail/drafts/{id}");
            ask(account, deeds::HubRequest { method: "DELETE", path, body: None }).await?;
            None
        }
        Back::Mail { changes, again } => {
            for change in &changes {
                let body = Some(serde_json::to_value(change)?);
                let request = deeds::HubRequest { method: "POST", path: "/mail/threads/change".into(), body };
                stayed += usize::from(ask(account, request).await.is_err());
            }
            (!again.is_empty()).then_some(Back::Mail { changes: again, again: changes })
        }
        Back::MailRule { id } => {
            let path = format!("/mail/rules/{id}");
            ask(account, deeds::HubRequest { method: "DELETE", path, body: None }).await?;
            None
        }
        Back::MailRuleWas { id, details } => {
            let (path, body) = (format!("/mail/rules/{id}"), Some(serde_json::to_value(&details)?));
            ask(account, deeds::HubRequest { method: "PUT", path, body }).await?;
            None
        }
        Back::NewMailRule { details, task } => {
            let rule = NewRule { details, also_old: false, task };
            let (path, body) = ("/mail/rules".into(), Some(serde_json::to_value(&rule)?));
            ask(account, deeds::HubRequest { method: "POST", path, body }).await?;
            None
        }
        Back::Invitation { mail } => {
            let path = format!("/mail/mails/{mail}/invitation");
            ask(account, deeds::HubRequest { method: "DELETE", path, body: None }).await?;
            None
        }
        Back::Schedule { id } => {
            stayed = usize::from(!timer::unplan(account, id).await?);
            None
        }
        Back::RenameFile { id, name, now } => {
            let current = files.file(&viewer, id).await?.name;
            if now.is_some_and(|now| now != current) {
                return Ok((1, None));
            }
            files.change(&viewer, id, ChangeFile { name: Some(name.clone()), ..ChangeFile::default() }).await?;
            Some(Back::RenameFile { id, name: current, now: Some(name) })
        }
        Back::DescribeFile { id, about, now } => {
            let current = files.file(&viewer, id).await?.about;
            if now != current {
                return Ok((1, None));
            }
            files.change(&viewer, id, ChangeFile { about: Some(about.clone()), ..ChangeFile::default() }).await?;
            Some(Back::DescribeFile { id, about: current, now: about })
        }
        Back::MoveFile { id, to, now } => {
            let file = files.file(&viewer, id).await?;
            let current = Destination { space: file.space, parent: file.parent };
            if file.trashed_at.is_some() || now.is_some_and(|now| now != current) {
                return Ok((1, None));
            }
            let change = ChangeFile { move_to: Some(to), whole: true, ..ChangeFile::default() };
            files.change(&viewer, id, change).await?;
            Some(Back::MoveFile { id, to: current, now: Some(to) })
        }
        Back::ToTrash { id } => {
            files.move_to_trash_as_part(&viewer, id).await?;
            Some(Back::FromTrash { id })
        }
        Back::FromTrash { id } => {
            files.bring_back(&viewer, id).await?;
            Some(Back::ToTrash { id })
        }
        Back::PartFiles { new, old, version } => {
            // Somebody may have changed it since. Then it stays as they left it.
            if !files.are_the_same(&viewer, new, old).await? {
                return Ok((1, None));
            }
            files.part_again(&viewer, new, old, version).await?;
            let (back, stays) = (Named::file(new), Named::file(old));
            account.hub.linked.attachments.apart(&key(&back), &key(&stays)).await?;
            Some(Back::JoinFiles { new, old })
        }
        Back::JoinFiles { new, old } => {
            let (_, version) = files.become_version(&viewer, new, old).await?;
            let (gone, stays) = (Named::file(new), Named::file(old));
            account.hub.linked.attachments.became(&key(&gone), &key(&stays)).await?;
            Some(Back::PartFiles { new, old, version })
        }
        Back::RemoveFolder { id } => {
            let folder = files.file(&viewer, id).await?;
            if !files.list(&viewer, folder.space, Some(id), 0).await?.is_empty() {
                return Ok((1, None));
            }
            files.move_to_trash_as_part(&viewer, id).await?;
            Some(Back::FromTrash { id })
        }
        Back::RemoveAlbum { id } => {
            files.delete_album(&viewer, id).await?;
            None
        }
        Back::RestoreAlbum { id } => {
            stayed = usize::from(!files.restore_album(&viewer, id).await?);
            None
        }
        Back::RenameAlbum { id, name } => {
            let known = files.albums(&viewer).await?.into_iter().find(|album| album.id == id);
            let known = known.ok_or(FilesError::NotFound)?.name;
            files.rename_album(&viewer, id, &name).await?;
            Some(Back::RenameAlbum { id, name: known })
        }
        Back::AlbumCover { album, cover } => {
            let known = files.albums(&viewer).await?.into_iter().find(|known| known.id == album);
            let known = known.ok_or(FilesError::NotFound)?.cover;
            files.choose_cover(&viewer, album, cover).await?;
            known.map(|cover| Back::AlbumCover { album, cover })
        }
        Back::AddToAlbum { album, mut photos } => {
            let all = photos.len();
            photos = keep(photos, |photo| files.add_to_album(&viewer, album, photo)).await;
            stayed = all - photos.len();
            Some(Back::RemoveFromAlbum { album, photos })
        }
        Back::RemoveFromAlbum { album, mut photos } => {
            let all = photos.len();
            photos = keep(photos, |photo| files.remove_from_album(&viewer, album, photo)).await;
            stayed = all - photos.len();
            Some(Back::AddToAlbum { album, photos })
        }
        Back::Device { id, commands } => {
            for command in commands {
                account.hub.plugins.use_device(id, command, false).await?;
            }
            None
        }
        Back::Attachments { to, change } => {
            let (attachments, thing) = (&account.hub.linked.attachments, key(&to));
            let done = attachments.change(&account.reader(), account.user(), &thing, &change).await?;
            stayed = usize::from(done.is_empty());
            Some(Back::Attachments { to, change: done.back() })
        }
    };
    Ok((stayed, the_other_way))
}

/// Those for which it worked.
async fn keep<T, F: Future<Output = hub_files::Result<T>>>(ids: Vec<Uuid>, change: impl Fn(Uuid) -> F) -> Vec<Uuid> {
    let mut kept = Vec::new();
    for id in ids {
        kept.extend(change(id).await.is_ok().then_some(id));
    }
    kept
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

/// Everything of one deed that is written down here.
#[derive(FromRow)]
struct Row {
    deed: Uuid,
    at: SqlTimestamp,
    things: Json<Vec<ChangedThing>>,
    how_many: i64,
    undone: bool,
    undone_at: Option<SqlTimestamp>,
    undone_by: Option<Uuid>,
    can_turn: bool,
}

/// The things of a row in `backs`. Whatever has none is in the history of the home.
const TOLD: &str = "select d.*, (
        select coalesce(json_agg(t.thing order by t.id, t.at), '[]') from (
            select b.id, x.at, x.thing from backs b, json_array_elements(b.things) with ordinality x (thing, at)
            where b.deed = d.deed order by b.id, x.at limit $4
        ) t
    ) as things
    from (
        select deed, max(created_at) as at, sum(json_array_length(things))::bigint as how_many,
            bool_and(undone_at is not null) as undone, max(undone_at) as undone_at,
            (array_agg(undone_by order by id))[1] as undone_by, bool_or(back is not null) as can_turn
        from backs where json_array_length(things) > 0 and ($1::uuid[] is null or deed = any($1))
        group by deed having ($2::timestamptz is null or max(created_at) < $2)
        order by max(created_at) desc, deed desc limit $3
    ) d order by d.at desc, d.deed desc";

impl Agents {
    /// The accounts of which somebody sees what the AI did: their own, that of the household, and the chats they are in.
    async fn seen_by(&self, viewer: Viewer) -> anyhow::Result<Vec<Arc<Account>>> {
        let mut accounts = Vec::new();
        if self.0.books.is_there(viewer.user).await? {
            accounts.push(self.account(viewer.user, viewer.person).await?);
        }
        if self.0.books.is_there(FAMILY).await? {
            accounts.push(self.keeper().await?);
        }
        let chats = match self.0.shared.post.chats() {
            Some(chats) => chats.shared_with(viewer.user).await,
            None => vec![],
        };
        let chats: HashSet<Uuid> = chats.into_iter().map(|chat| chat.id).collect();
        let is_theirs = |account: &Arc<Account>| account.chat().is_some_and(|chat| chats.contains(&chat.room().chat));
        accounts.extend(self.opened().into_iter().filter(is_theirs));
        Ok(accounts)
    }
}

/// Everybody undoes what the AI did for them. What it did for all of them is for those who are grown up.
fn may_undo(viewer: Viewer, account: &Account) -> bool {
    matches!(account.works_for, WorksFor::Person { .. }) || viewer.role != Role::Child
}

impl Elsewhere for Agents {
    fn changes<'a>(&'a self, viewer: Viewer, asked: Asked<'a>) -> BoxFuture<'a, anyhow::Result<Vec<Change>>> {
        Box::pin(async move {
            let (among, before, most) = match asked {
                Asked::Among(ids) => (Some(ids), None, ids.len()),
                Asked::Whole(ref id) => (Some(std::slice::from_ref(id)), None, 1),
                Asked::Newest { before, most } => (None, before, most),
            };
            let mut found = Vec::new();
            for account in self.seen_by(viewer).await? {
                let rows: Vec<Row> = sqlx::query_as(TOLD)
                    .bind(among)
                    .bind(before.map(ToSqlx::to_sqlx))
                    .bind(most as i64)
                    .bind(asked.things() as i64)
                    .fetch_all(&account.books.pool)
                    .await?;
                found.extend(rows.into_iter().map(|row| (account.clone(), row)));
            }
            found.sort_by_key(|(_, row)| std::cmp::Reverse((row.at.to_jiff(), row.deed)));
            found.truncate(most);
            let people = match found.is_empty() {
                true => Vec::new(),
                false => self.0.shared.home.home.people().await?,
            };
            let who = |id: Option<Uuid>| people.iter().find(|person| Some(person.id) == id).cloned();
            let change = |(account, row): (Arc<Account>, Row)| {
                let person = match account.works_for {
                    WorksFor::Person { person, .. } => Some(person),
                    _ => None,
                };
                let undone_at = row.undone_at.filter(|_| row.undone).map(SqlTimestamp::to_jiff);
                Change {
                    id: row.deed,
                    at: row.at.to_jiff(),
                    by: who(person),
                    by_assistant: true,
                    home: None,
                    audience: if person.is_some() { Audience::Private } else { Audience::Home },
                    more: (row.how_many as usize).saturating_sub(row.things.len()),
                    things: row.things.0,
                    undone: undone_at.map(|at: Timestamp| UndoneBy { by: who(row.undone_by), at }),
                    can_undo: row.can_turn && may_undo(viewer, &account),
                }
            };
            Ok(found.into_iter().map(change).collect())
        })
    }

    fn turn_back(&self, viewer: Viewer, id: Uuid, again: bool) -> BoxFuture<'_, anyhow::Result<Option<Turned>>> {
        Box::pin(async move {
            if !again {
                self.0.shared.undone.lock().insert(id);
            }
            let mut all: Option<Turned> = None;
            for account in self.seen_by(viewer).await?.into_iter().filter(|account| may_undo(viewer, account)) {
                // The last thing that was done goes back first, and is done again last.
                let backs: Vec<(i64, Option<Uuid>)> = sqlx::query_as(match again {
                    false => {
                        "select id, conversation_id from backs where deed = $1 and json_array_length(things) > 0
                             and undone_at is null and back is not null order by id desc"
                    }
                    true => {
                        "select id, conversation_id from backs where deed = $1 and json_array_length(things) > 0
                             and undone_at is not null and back is not null order by id"
                    }
                })
                .bind(id)
                .fetch_all(&account.books.pool)
                .await?;
                for (back, _) in &backs {
                    let turned = turn(&account, *back, again).await.unwrap_or_else(|error| {
                        tracing::warn!("Something that the AI did could not be undone: {error:#}");
                        Turned { went_back: 0, stayed: 1 }
                    });
                    let all = all.get_or_insert_default();
                    all.went_back += turned.went_back;
                    all.stayed += turned.stayed;
                }
                let by_a_person = Doer::now().is_none_or(|doer| !doer.is_assistant);
                let talk = match backs.first() {
                    Some((_, talk)) => *talk,
                    // Most of it is only in the history of the home.
                    None => account.books.talk_of_run(id).await?,
                };
                if let Some(talk) = talk.filter(|_| by_a_person) {
                    let what = if again { "done again" } else { "undone" };
                    say(&account, talk, format!("Someone has {what} what you changed here.")).await?;
                }
                if !backs.is_empty() {
                    account.show_changes();
                }
            }
            Ok(all)
        })
    }
}
