//! The post office for chats.
//!
//! Devices seal letters for each other (`hub-messenger`). The hub gives every letter of a chat a number, so that all
//! devices see the same order, and keeps it until everybody has it. It cannot open any of them. What it decides is
//! only what keeps the post moving: who is in a chat, that a letter is sealed for the newest keys, and that nobody is
//! left out.

mod ai_rooms;
mod calls;
mod error;
mod files;
mod old_chats;
mod positions;
mod routes;
mod signals;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use hub_home::Home;
use hub_live::{Live, To};
use hub_protocol::chats::*;
use hub_vault::Vault;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{PgConnection, PgPool};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use uuid::Uuid;

pub use ai_rooms::AiRoom;
pub use error::{MessagesError, Result};
pub use files::Files;
pub use positions::PositionForAi;
pub use routes::router;

/// Letters are kept this long, and longer if somebody has not put them into their own archive yet.
const KEEP_DAYS: i32 = 30;

/// How many letters or archived messages go out at once.
const PAGE: i64 = 200;

/// Cheap to clone.
#[derive(Clone)]
pub struct Messages(Arc<Inner>);

struct Inner {
    pool: PgPool,
    vault: Vault,
    home: Home,
    live: Live,
    files: Files,
    positions: positions::Positions,
    signals: signals::Signals,
    calls: hub_relay::Calls,
    /// Taken by [`Messages::work`].
    changed_calls: Mutex<Option<UnboundedReceiver<Uuid>>>,
}

/// The device that asks.
#[derive(Debug, Clone, Copy)]
pub struct Sender {
    pub account: Uuid,
    pub device: Uuid,
}

impl Messages {
    pub async fn open(pool: PgPool, vault: Vault, home: Home, live: Live, files: Files) -> anyhow::Result<Self> {
        sqlx::migrate!().run(&pool).await?;
        let (changed, changed_calls) = unbounded_channel();
        let calls = hub_relay::Calls::start(changed, None)?;
        Ok(Self(Arc::new(Inner {
            pool,
            vault,
            home,
            live,
            files,
            positions: Default::default(),
            signals: Default::default(),
            calls,
            changed_calls: Mutex::new(Some(changed_calls)),
        })))
    }

    /// Throws away what everybody has, and tells people about calls, for as long as the hub runs.
    pub async fn work(self) {
        let changed = self.0.changed_calls.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(changed) = changed {
            tokio::join!(self.clone().follow_calls(changed), self.throw_away());
        }
    }

    async fn throw_away(self) {
        let mut hours = tokio::time::interval(Duration::from_secs(60 * 60));
        loop {
            hours.tick().await;
            if let Err(error) = self.sweep().await {
                tracing::error!("Old letters could not be thrown away: {error}");
            }
        }
    }

    async fn sweep(&self) -> Result<()> {
        self.forget_old_positions();
        // Changes of the group are of use for as long as an older letter is still there.
        sqlx::query(
            "with wanted as (
                 select l.chat, min(l.number) as number from letters l
                 where l.at > now() - make_interval(days => $1)
                     or l.kind = 'message' and exists (
                         select from members m where m.chat = l.chat and not exists (
                             select from archive a
                             where a.account = m.account and a.chat = l.chat and a.letter = l.id))
                 group by l.chat)
             delete from letters l
             where l.at <= now() - make_interval(days => $1)
                 and l.number < coalesce((select number from wanted w where w.chat = l.chat), l.number + 1)",
        )
        .bind(KEEP_DAYS)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    // People

    /// Everybody on this hub, with the AI last.
    pub async fn contacts(&self) -> Result<Vec<Contact>> {
        let rows: Vec<(Uuid, Vec<u8>, Vec<u8>, bool)> =
            sqlx::query_as("select account, signing, sealing, is_ai from identities").fetch_all(&self.0.pool).await?;
        let mut ai = None;
        let mut identities = HashMap::new();
        for (account, signing, sealing, is_ai) in rows {
            let identity = PublicIdentity { signing: signing.into(), sealing: sealing.into() };
            if is_ai {
                ai = Some(Contact {
                    account,
                    person: None,
                    name: self.0.home.assistant().await?.name,
                    identity: Some(identity),
                });
            } else {
                identities.insert(account, identity);
            }
        }
        let names: HashMap<Uuid, String> =
            self.0.home.people().await?.into_iter().map(|person| (person.id, person.name)).collect();
        let accounts: HashMap<Uuid, String> =
            self.0.vault.accounts().await?.into_iter().map(|(person, account)| (person, account.username)).collect();
        let mut contacts: Vec<Contact> = self
            .0
            .vault
            .owners()
            .await?
            .into_iter()
            .map(|(account, person)| Contact {
                account,
                person: Some(person),
                // The home database may have been taken back to before this person was added.
                name: names.get(&person).or(accounts.get(&person)).cloned().unwrap_or_default(),
                identity: identities.remove(&account),
            })
            .collect();
        contacts.sort_by_key(|contact| contact.name.to_lowercase());
        contacts.extend(ai);
        Ok(contacts)
    }

    pub async fn set_identity(&self, account: Uuid, identity: &PublicIdentity, is_ai: bool) -> Result<()> {
        let changed = sqlx::query(
            "insert into identities (account, signing, sealing, is_ai) values ($1, $2, $3, $4)
             on conflict (account) do update set signing = $2, sealing = $3, since = now()
             where (identities.signing, identities.sealing) is distinct from ($2, $3)",
        )
        .bind(account)
        .bind(&identity.signing.0)
        .bind(&identity.sealing.0)
        .bind(is_ai)
        .execute(&self.0.pool)
        .await?;
        if changed.rows_affected() > 0 {
            self.0.live.tell(To::Everyone, CONTACTS);
        }
        Ok(())
    }

    /// Devices that are signed in. The AI is always there.
    async fn devices_in_use(&self) -> Result<HashSet<Uuid>> {
        let mut devices: HashSet<Uuid> =
            self.0.vault.all_devices().await?.into_iter().map(|(device, _)| device).collect();
        let ai: Vec<Uuid> = sqlx::query_scalar(
            "select distinct device from devices where account in (select account from identities where is_ai)",
        )
        .fetch_all(&self.0.pool)
        .await?;
        devices.extend(ai);
        Ok(devices)
    }

    // Chats

    pub async fn chats(&self, me: Sender) -> Result<Vec<Chat>> {
        let in_use = self.devices_in_use().await?;
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("set transaction isolation level repeatable read, read only").execute(&mut *tx).await?;
        let chats: Vec<(Uuid, i64, i64)> = sqlx::query_as(
            "select c.id, c.epoch, c.last from chats c join members m on m.chat = c.id where m.account = $1",
        )
        .bind(me.account)
        .fetch_all(&mut *tx)
        .await?;
        let members: Vec<(Uuid, Uuid, i64, Vec<Uuid>)> = sqlx::query_as(
            "select m.chat, m.account, m.read,
                 array(select d.device from devices d where d.chat = m.chat and d.account = m.account)
             from members m where m.chat in (select chat from members where account = $1)
             order by m.account",
        )
        .bind(me.account)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let mut chats: HashMap<Uuid, Chat> = chats
            .into_iter()
            .map(|(id, epoch, last)| (id, Chat { id, epoch: epoch as u64, last, members: Vec::new() }))
            .collect();
        for (chat, account, read, mut devices) in members {
            devices.retain(|device| in_use.contains(device));
            if let Some(chat) = chats.get_mut(&chat) {
                chat.members.push(ChatMember { account, read, devices });
            }
        }
        Ok(chats.into_values().collect())
    }

    pub async fn letters(&self, me: Sender, chat: Uuid, after: i64) -> Result<Vec<Letter>> {
        self.require_member(me, chat).await?;
        let rows: Vec<(i64, Uuid, String, Uuid, SqlTimestamp, Vec<u8>)> = sqlx::query_as(
            "select number, id, kind, device, at, data from letters where chat = $1 and number > $2
             order by number limit $3",
        )
        .bind(chat)
        .bind(after)
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        let letters = rows.into_iter().map(|(number, id, kind, device, at, data)| Letter {
            number,
            id,
            kind: if kind == "change" { LetterKind::Change } else { LetterKind::Message },
            device,
            at: at.to_jiff(),
            data: data.into(),
        });
        Ok(letters.collect())
    }

    async fn require_member(&self, me: Sender, chat: Uuid) -> Result<()> {
        let is_member: bool =
            sqlx::query_scalar("select exists (select from members where chat = $1 and account = $2)")
                .bind(chat)
                .bind(me.account)
                .fetch_one(&self.0.pool)
                .await?;
        if is_member { Ok(()) } else { Err(MessagesError::NotFound) }
    }

    pub async fn door(&self, me: Sender, chat: Uuid) -> Result<ChatDoor> {
        let row: Option<(i64, i64, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "select c.epoch, c.last, c.door, m.door_key from chats c join members m on m.chat = c.id
             where c.id = $1 and m.account = $2",
        )
        .bind(chat)
        .bind(me.account)
        .fetch_optional(&self.0.pool)
        .await?;
        let (epoch, last, data, key) = row.ok_or(MessagesError::NotFound)?;
        Ok(ChatDoor { epoch: epoch as u64, last, data: data.into(), key: key.into() })
    }

    pub async fn start(&self, me: Sender, new: &NewChat) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        let created = sqlx::query("insert into chats (id, door) values ($1, $2) on conflict do nothing")
            .bind(new.id)
            .bind(&new.change.door.data.0)
            .execute(&mut *tx)
            .await?;
        if created.rows_affected() == 0 {
            // Either the answer to the first attempt got lost, or somebody else was faster. Two people who start a chat
            // with each other choose the same id, and the slower one comes in through the door.
            let mine: bool = sqlx::query_scalar("select exists (select from devices where chat = $1 and device = $2)")
                .bind(new.id)
                .bind(me.device)
                .fetch_one(&mut *tx)
                .await?;
            return if mine { Ok(()) } else { Err(MessagesError::Conflict) };
        }
        self.change(&mut tx, me, new.id, &new.change).await?;
        tx.commit().await?;
        self.tell(new.change.members.iter().copied(), CHATS);
        Ok(())
    }

    /// Notes what a chat is like after a change. Whether the change was allowed is for the members to judge: their
    /// devices ignore what is not.
    async fn change(&self, tx: &mut PgConnection, me: Sender, chat: Uuid, change: &Change) -> Result<()> {
        if !change.members.contains(&me.account) {
            return Err(MessagesError::BadRequest("Nobody can put themselves out of a chat"));
        }
        let known: i64 = sqlx::query_scalar("select count(*) from identities where account = any($1)")
            .bind(&change.members)
            .fetch_one(&mut *tx)
            .await?;
        let has_key = |account: &Uuid| change.door.keys.iter().any(|key| key.account == *account);
        if known != change.members.len() as i64 || !change.members.iter().all(has_key) {
            return Err(MessagesError::BadRequest("Somebody in this chat cannot be reached"));
        }
        sqlx::query("update chats set door = $2 where id = $1")
            .bind(chat)
            .bind(&change.door.data.0)
            .execute(&mut *tx)
            .await?;
        // Takes the devices of former members along.
        sqlx::query("delete from members where chat = $1 and account <> all($2)")
            .bind(chat)
            .bind(&change.members)
            .execute(&mut *tx)
            .await?;
        for key in change.door.keys.iter().filter(|key| change.members.contains(&key.account)) {
            // Somebody new has nothing to catch up on.
            sqlx::query(
                "insert into members (chat, account, door_key, read)
                 values ($1, $2, $3, (select last from chats where id = $1))
                 on conflict (chat, account) do update set door_key = excluded.door_key",
            )
            .bind(chat)
            .bind(key.account)
            .bind(&key.key.0)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("delete from devices where chat = $1 and device <> all($2)")
            .bind(chat)
            .bind(&change.devices)
            .execute(&mut *tx)
            .await?;
        if change.devices.contains(&me.device) {
            sqlx::query("insert into devices (chat, device, account) values ($1, $2, $3) on conflict do nothing")
                .bind(chat)
                .bind(me.device)
                .bind(me.account)
                .execute(&mut *tx)
                .await?;
        }
        Ok(())
    }

    pub async fn post(&self, me: Sender, chat: Uuid, letter: &NewLetter) -> Result<Posted> {
        let in_use = self.devices_in_use().await?;
        let mut tx = self.0.pool.begin().await?;
        // Holds everybody else back, which gives the letters their order.
        let row: Option<(i64, i64)> = sqlx::query_as(
            "select epoch, last from chats c where id = $1
                 and exists (select from members m where m.chat = c.id and m.account = $2) for update",
        )
        .bind(chat)
        .bind(me.account)
        .fetch_optional(&mut *tx)
        .await?;
        let (epoch, last) = row.ok_or(MessagesError::NotFound)?;
        let earlier: Option<(i64, SqlTimestamp)> =
            sqlx::query_as("select number, at from letters where chat = $1 and id = $2")
                .bind(chat)
                .bind(letter.id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some((number, at)) = earlier {
            return Ok(Posted { number, at: at.to_jiff() });
        }
        if letter.epoch != epoch as u64 {
            return Err(MessagesError::Conflict);
        }
        let before: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "select m.account, d.device from members m left join devices d using (chat, account)
             where m.chat = $1 and d.device is not null",
        )
        .bind(chat)
        .fetch_all(&mut *tx)
        .await?;
        let members: Vec<Uuid> =
            sqlx::query_scalar("select account from members where chat = $1").bind(chat).fetch_all(&mut *tx).await?;
        let is_in = before.iter().any(|(_, device)| *device == me.device);
        if !is_in && letter.change.is_none() {
            return Err(MessagesError::Conflict);
        }

        let (number, kind) = (last + 1, if letter.change.is_some() { "change" } else { "message" });
        let at: SqlTimestamp = sqlx::query_scalar(
            "insert into letters (chat, number, id, kind, device, data) values ($1, $2, $3, $4, $5, $6) returning at",
        )
        .bind(chat)
        .bind(number)
        .bind(letter.id)
        .bind(kind)
        .bind(me.device)
        .bind(&letter.data.0)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("update chats set last = $2, epoch = epoch + $3 where id = $1")
            .bind(chat)
            .bind(number)
            .bind(i64::from(letter.change.is_some()))
            .execute(&mut *tx)
            .await?;
        // Whoever writes has read what is above.
        sqlx::query("update members set read = $3 where chat = $1 and account = $2 and (read = $3 - 1 or $4)")
            .bind(chat)
            .bind(me.account)
            .bind(number)
            .bind(letter.change.is_none())
            .execute(&mut *tx)
            .await?;

        if let Some(change) = &letter.change {
            self.change(&mut tx, me, chat, change).await?;
        } else {
            // Somebody without a device in the chat could never open the letter, so they need a copy.
            let copies: HashMap<Uuid, &hub_protocol::Bytes> =
                letter.copy.iter().flat_map(|copy| &copy.keys).map(|key| (key.account, &key.key)).collect();
            for account in &members {
                let has_device = before.iter().any(|(owner, device)| owner == account && in_use.contains(device));
                match (copies.get(account), &letter.copy) {
                    (Some(key), Some(copy)) => {
                        sqlx::query(
                            "insert into archive (account, chat, letter, number, at, data, key, device)
                             values ($1, $2, $3, $4, $5, $6, $7, $8) on conflict do nothing",
                        )
                        .bind(account)
                        .bind(chat)
                        .bind(letter.id)
                        .bind(number)
                        .bind(at)
                        .bind(&copy.data.0)
                        .bind(&key.0)
                        .bind(me.device)
                        .execute(&mut *tx)
                        .await?;
                    }
                    _ if has_device => {}
                    _ => return Err(MessagesError::Conflict),
                }
            }
        }
        tx.commit().await?;
        let after = letter.change.iter().flat_map(|change| &change.members);
        self.tell(members.iter().chain(after).copied(), CHATS);
        Ok(Posted { number, at: at.to_jiff() })
    }

    pub async fn read(&self, me: Sender, chat: Uuid, number: i64) -> Result<()> {
        let changed = sqlx::query(
            "update members m set read = least($3, c.last) from chats c
             where c.id = m.chat and m.chat = $1 and m.account = $2 and m.read < least($3, c.last)",
        )
        .bind(chat)
        .bind(me.account)
        .bind(number)
        .execute(&self.0.pool)
        .await?;
        if changed.rows_affected() > 0 {
            self.tell_chat(chat, CHATS).await?;
        }
        Ok(())
    }

    pub async fn writing(&self, me: Sender, chat: Uuid) -> Result<()> {
        self.require_member(me, chat).await?;
        self.tell_chat(chat, &Writing { chat, account: me.account }.topic()).await
    }

    /// The current epoch of a chat this person is in.
    async fn epoch(&self, me: Sender, chat: Uuid) -> Result<u64> {
        let epoch: Option<i64> = sqlx::query_scalar(
            "select epoch from chats c where id = $1
                 and exists (select from members m where m.chat = c.id and m.account = $2)",
        )
        .bind(chat)
        .bind(me.account)
        .fetch_optional(&self.0.pool)
        .await?;
        epoch.map(|epoch| epoch as u64).ok_or(MessagesError::NotFound)
    }

    async fn tell_chat(&self, chat: Uuid, topic: &str) -> Result<()> {
        let members: Vec<Uuid> = sqlx::query_scalar("select account from members where chat = $1")
            .bind(chat)
            .fetch_all(&self.0.pool)
            .await?;
        self.tell(members, topic);
        Ok(())
    }

    fn tell(&self, accounts: impl IntoIterator<Item = Uuid>, topic: &str) {
        for account in accounts.into_iter().collect::<HashSet<_>>() {
            self.0.live.tell(To::User(account), topic);
        }
    }

    // The archive

    /// What the other devices of this person, or somebody who wrote to them, put into the archive after `running`.
    pub async fn archive(&self, me: Sender, running: i64) -> Result<ArchivePage> {
        type Row = (i64, Uuid, Uuid, i64, SqlTimestamp, Vec<u8>, Option<Vec<u8>>);
        let rows: Vec<Row> = sqlx::query_as(
            "select running, chat, letter, number, at, data, key from archive
             where account = $1 and running > $2 and device <> $3 order by running limit $4",
        )
        .bind(me.account)
        .bind(running)
        .bind(me.device)
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        let next = rows.last().map_or(running, |row| row.0);
        let more = rows.len() as i64 == PAGE;
        let items = rows.into_iter().map(|(_, chat, letter, number, at, data, key)| Archived {
            chat,
            letter,
            number,
            at: at.to_jiff(),
            data: data.into(),
            key: key.map(Into::into),
        });
        Ok(ArchivePage { items: items.collect(), next, more })
    }

    /// Adds messages this device could open. Its own version replaces a copy from somebody else.
    pub async fn put_away(&self, me: Sender, items: &[Archived]) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        for item in items {
            sqlx::query(
                "insert into archive (account, chat, letter, number, at, data, device)
                 values ($1, $2, $3, $4, $5, $6, $7)
                 on conflict (account, chat, letter) do update set data = excluded.data, key = null
                 where archive.key is not null",
            )
            .bind(me.account)
            .bind(item.chat)
            .bind(item.letter)
            .bind(item.number)
            .bind(item.at.to_sqlx())
            .bind(&item.data.0)
            .bind(me.device)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
