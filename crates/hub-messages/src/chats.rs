//! What a chat consists of, and the order of its letters. All of this only happens on the hub that keeps the chat. The
//! others have a copy, see `between`.

use std::collections::{HashMap, HashSet};

use hub_homes::{FromHome, Parcel};
use hub_live::To;
use hub_protocol::{Era, HubKey, chats::*, homes::PEOPLE, known::More};
use hub_vault::VaultError;
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{PgConnection, types::Json as Written};
use uuid::Uuid;

use crate::{Messages, MessagesError, PAGE, Result, Sender, between::about, hub_key};

/// A chat, a home and an account in it, what that person has read, and their devices.
pub(crate) type MemberRow = (Uuid, Vec<u8>, Uuid, i64, Vec<Uuid>);

pub(crate) const MEMBERS: &str = "select m.chat, m.home, m.account, m.read,
         array(select d.device from devices d
               where (d.chat, d.home, d.account) = (m.chat, m.home, m.account) and not d.is_gone)
     from members m where m.chat = any($1) order by m.home, m.account";

/// A number after `$last` that is never used twice, not even after a hub went back to a backup: it follows the clock.
macro_rules! next {
    ($last:literal) => {
        concat!("greatest(", $last, " + 1, (extract(epoch from clock_timestamp()) * 1000000)::bigint)")
    };
}

/// Has to come before anything else in these chats changes. Every change takes the chat first and what belongs to it
/// after that, and several chats always in the same order, so that nobody waits for each other.
pub(crate) async fn hold(tx: &mut PgConnection, chats: &[Uuid]) -> Result<()> {
    sqlx::query("select from chats where id = any($1) order by id for update").bind(chats).execute(tx).await?;
    Ok(())
}

/// Notes that something about a chat is different.
pub(crate) async fn touch(tx: &mut PgConnection, chat: Uuid) -> Result<()> {
    sqlx::query(concat!("update chats set version = ", next!("version"), " where id = $1"))
        .bind(chat)
        .execute(tx)
        .await?;
    Ok(())
}

/// Notes who may be brought into a chat by anybody in it, because somebody of their own home has said so.
pub(crate) async fn vouch_for(
    tx: &mut PgConnection,
    chat: Uuid,
    all: impl Iterator<Item = &Address> + Clone,
) -> Result<()> {
    sqlx::query(
        "insert into vouched (chat, home, account) select $1, * from unnest($2::bytea[], $3::uuid[])
         on conflict do nothing",
    )
    .bind(chat)
    .bind(all.clone().map(|who| &who.home.0[..]).collect::<Vec<_>>())
    .bind(all.map(|who| who.account).collect::<Vec<_>>())
    .execute(tx)
    .await?;
    Ok(())
}

impl Messages {
    pub(crate) fn lives_here(&self, address: Address) -> bool {
        address.home == self.0.key
    }

    /// The home whose hub keeps a chat. `None` if it is this one.
    pub async fn keeper(&self, chat: Uuid) -> Result<Option<Uuid>> {
        let key: Option<Vec<u8>> = sqlx::query_scalar("select keeper from chats where id = $1")
            .bind(chat)
            .fetch_optional(&self.0.pool)
            .await?;
        self.home_with(hub_key(key.ok_or(MessagesError::NotFound)?))
    }

    /// The connected home with this key. `None` for this one.
    pub(crate) fn home_with(&self, key: HubKey) -> Result<Option<Uuid>> {
        if key == self.0.key {
            return Ok(None);
        }
        let home = self.0.homes.connected().into_iter().find(|home| home.key == key);
        home.map(|home| Some(home.id)).ok_or(MessagesError::NotFound)
    }

    pub async fn is_member(&self, chat: Uuid, who: Address) -> Result<bool> {
        let is_member =
            sqlx::query_scalar("select exists (select from members where (chat, home, account) = ($1, $2, $3))");
        Ok(is_member.bind(chat).bind(&who.home.0[..]).bind(who.account).fetch_one(&self.0.pool).await?)
    }

    /// Also refuses a child for whom the chat is [locked](Self::locked).
    pub(crate) async fn require_member(&self, me: Sender, chat: Uuid) -> Result<()> {
        if !self.is_member(chat, me.address).await? {
            return Err(MessagesError::NotFound);
        }
        match self.locked(me.address, Some(chat)).await?.is_empty() {
            true => Ok(()),
            false => Err(VaultError::NeedsPermission.into()),
        }
    }

    pub async fn chats(&self, me: Sender) -> Result<Vec<Chat>> {
        let in_use = self.devices_in_use().await?;
        let away: HashSet<HubKey> = self
            .0
            .homes
            .connected()
            .iter()
            .filter(|home| !self.0.homes.is_here(home.id))
            .map(|home| home.key)
            .collect();
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("set transaction isolation level repeatable read, read only").execute(&mut *tx).await?;
        let chats: Vec<(Uuid, i64, i64, Vec<u8>, Vec<u8>, Option<Written<Era>>)> = sqlx::query_as(
            "select id, epoch, last, keeper, seed, era from chats
             where id in (select chat from members where home = $1 and account = $2)",
        )
        .bind(&me.address.home.0[..])
        .bind(me.address.account)
        .fetch_all(&mut *tx)
        .await?;
        let ids: Vec<Uuid> = chats.iter().map(|chat| chat.0).collect();
        let members: Vec<MemberRow> = sqlx::query_as(MEMBERS).bind(ids).fetch_all(&mut *tx).await?;
        let options: Vec<(Uuid, Written<ChatOptions>)> =
            sqlx::query_as("select chat, options from chat_options where account = $1")
                .bind(me.address.account)
                .fetch_all(&mut *tx)
                .await?;
        let options: HashMap<Uuid, ChatOptions> = options.into_iter().map(|(chat, Written(its))| (chat, its)).collect();
        tx.commit().await?;
        let locked = self.locked(me.address, None).await?;
        let mut chats: HashMap<Uuid, Chat> = chats
            .into_iter()
            .map(|(id, epoch, last, keeper, seed, era)| {
                let keeper = hub_key(keeper);
                let away = away.contains(&keeper).then_some(keeper).into_iter().collect();
                let era = if keeper == self.0.key { Some(self.0.era.clone()) } else { era.map(|Written(era)| era) };
                let seed = Some(seed.into());
                let options = options.get(&id).copied().unwrap_or_default();
                let (epoch, is_locked) = (epoch as u64, locked.contains(&id));
                (id, Chat { id, epoch, last, keeper, era, seed, away, is_locked, members: Vec::new(), options })
            })
            .collect();
        for (chat, home, account, read, mut devices) in members {
            let Some(chat) = chats.get_mut(&chat) else { continue };
            let address = Address { home: hub_key(home), account };
            if self.lives_here(address) {
                devices.retain(|device| in_use.contains(device));
            } else if away.contains(&address.home) && !chat.away.contains(&address.home) {
                chat.away.push(address.home);
            }
            chat.members.push(ChatMember { address, read, devices });
        }
        Ok(chats.into_values().collect())
    }

    pub async fn letters(&self, me: Sender, chat: Uuid, after: i64) -> Result<Vec<Letter>> {
        self.require_member(me, chat).await?;
        let rows: Vec<LetterRow> = sqlx::query_as(
            "select number, previous, id, kind, device, at, data, first, first_at, more from letters
             where chat = $1 and number > $2 order by number limit $3",
        )
        .bind(chat)
        .bind(after)
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(rows.into_iter().map(LetterRow::letter).collect())
    }

    pub async fn door(&self, me: Sender, chat: Uuid) -> Result<ChatDoor> {
        self.require_member(me, chat).await?;
        let row: Option<(i64, i64, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "select c.epoch, c.last, c.door, m.door_key from chats c join members m on m.chat = c.id
             where c.id = $1 and m.home = $2 and m.account = $3 and m.door_key is not null",
        )
        .bind(chat)
        .bind(&me.address.home.0[..])
        .bind(me.address.account)
        .fetch_optional(&self.0.pool)
        .await?;
        let (epoch, last, data, key) = row.ok_or(MessagesError::NotFound)?;
        Ok(ChatDoor { epoch: epoch as u64, last, data: data.into(), key: key.into() })
    }

    pub async fn start(&self, me: Sender, new: &NewChat) -> Result<()> {
        if new.id != NewChat::id_of(new.keeper, &new.seed.0) {
            return Err(MessagesError::bad("This chat has the id of another one"));
        }
        if new.two().is_some_and(|two| !two.contains(&me.address)) {
            return Err(MessagesError::bad("This is a chat between two other people"));
        }
        if self.lives_here(me.address) {
            self.may_bring_together(me, new.id, &new.change).await?;
        }
        if let Some(keeper) = self.home_with(new.keeper)? {
            return self.start_there(keeper, me, new).await;
        }
        let mut tx = self.0.pool.begin().await?;
        let created = sqlx::query(
            "insert into chats (id, keeper, seed, door, version) values ($1, $2, $3, $4, 0) on conflict do nothing",
        )
        .bind(new.id)
        .bind(&new.keeper.0[..])
        .bind(&new.seed.0)
        .bind(&new.change.door.data.0)
        .execute(&mut *tx)
        .await?;
        if created.rows_affected() == 0 {
            // Either the answer to the first attempt got lost, or somebody else was faster. Two people who start a chat
            // with each other choose the same id, and the slower one comes in through the door.
            let mine: bool = sqlx::query_scalar(
                "select exists (select from devices where (chat, device, home, account) = ($1, $2, $3, $4))",
            )
            .bind(new.id)
            .bind(me.device)
            .bind(&me.address.home.0[..])
            .bind(me.address.account)
            .fetch_one(&mut *tx)
            .await?;
            return if mine { Ok(()) } else { Err(MessagesError::Conflict) };
        }
        self.change(&mut tx, me, new.id, &new.change).await?;
        tx.commit().await?;
        self.ask_for_children(new.id).await?;
        self.tell_chat(new.id).await
    }

    /// Whether somebody new may be in a chat, going by who let them in.
    async fn may_come_in(&self, tx: &mut PgConnection, chat: Uuid, by: Sender, who: Address) -> Result<bool> {
        // Somebody of their home has said so before.
        let expected =
            sqlx::query_scalar("select exists (select from vouched where (chat, home, account) = ($1, $2, $3))");
        if expected.bind(chat).bind(&who.home.0[..]).bind(who.account).fetch_one(&mut *tx).await? {
            return Ok(true);
        }
        if !self.lives_here(by.address) {
            // Their own hub vouches for them.
            if who.home == by.address.home {
                return Ok(true);
            }
            if self.lives_here(who) {
                let from = self.home_with(by.address.home)?.ok_or(MessagesError::NotFound)?;
                return self.can_be_found(from, who.account).await;
            }
        }
        let known = sqlx::query_scalar("select exists (select from identities where (home, account) = ($1, $2))");
        Ok(known.bind(&who.home.0[..]).bind(who.account).fetch_one(tx).await?)
    }

    /// Whether this was an account of this home. The AI has none, but it has an identity.
    async fn was_deleted(&self, tx: &mut PgConnection, who: Address) -> Result<bool> {
        if !self.lives_here(who) || self.0.vault.has_account(who.account).await? {
            return Ok(false);
        }
        let known = sqlx::query_scalar("select exists (select from identities where (home, account) = ($1, $2))");
        let known: bool = known.bind(&who.home.0[..]).bind(who.account).fetch_one(tx).await?;
        Ok(!known)
    }

    /// Whether somebody who lives here lets people of that home find them.
    pub(crate) async fn can_be_found(&self, from: Uuid, account: Uuid) -> Result<bool> {
        let owners = self.0.vault.owners().await?;
        let Some((_, person)) = owners.into_iter().find(|(owner, _)| *owner == account) else { return Ok(false) };
        Ok(self.0.homes.may(from, PEOPLE, &person.to_string()).await?)
    }

    /// Notes what a chat is like after a change. Whether the change was allowed is for the members to judge: their
    /// devices ignore what is not.
    async fn change(&self, tx: &mut PgConnection, me: Sender, chat: Uuid, change: &Change) -> Result<()> {
        if !change.members.contains(&me.address) {
            return Err(MessagesError::bad("You can't remove yourself from a chat. Leave it instead"));
        }
        let before: HashSet<Address> = members_of(tx, chat).await?.into_iter().collect();
        let mut members = Vec::new();
        for who in &change.members {
            if before.contains(who) || self.may_come_in(tx, chat, me, *who).await? {
                members.push(*who);
            } else if self.home_with(who.home).is_ok() && !self.was_deleted(tx, *who).await? {
                return Err(MessagesError::bad("Someone in this chat can't be reached"));
            }
            // Whoever lives in a home that is not connected any more stays in the group, and gets nothing. The same goes
            // for an account that was deleted.
        }
        // After those above have come in. Nobody speaks for another home.
        sqlx::query(
            "delete from vouched where chat = $1
                 and (home, account) not in (select * from unnest($2::bytea[], $3::uuid[]))",
        )
        .bind(chat)
        .bind(change.expected.iter().map(|who| &who.home.0[..]).collect::<Vec<_>>())
        .bind(change.expected.iter().map(|who| who.account).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        vouch_for(tx, chat, change.expected.iter().filter(|who| who.home == me.address.home)).await?;
        let keys: HashMap<Address, &[u8]> =
            change.door.keys.iter().map(|key| (key.address, key.key.0.as_slice())).collect();
        if !members.iter().all(|who| keys.contains_key(who)) {
            return Err(MessagesError::bad("Someone in this chat can't be reached"));
        }
        sqlx::query("update chats set door = $2 where id = $1")
            .bind(chat)
            .bind(&change.door.data.0)
            .execute(&mut *tx)
            .await?;
        let homes: Vec<&[u8]> = members.iter().map(|who| &who.home.0[..]).collect();
        let accounts: Vec<Uuid> = members.iter().map(|who| who.account).collect();
        // Takes the devices of former members along.
        sqlx::query(
            "delete from members where chat = $1
                 and (home, account) not in (select * from unnest($2::bytea[], $3::uuid[]))",
        )
        .bind(chat)
        .bind(&homes)
        .bind(&accounts)
        .execute(&mut *tx)
        .await?;
        let door_keys: Vec<&[u8]> = members.iter().map(|who| keys[who]).collect();
        // Somebody new has nothing to catch up on.
        sqlx::query(
            "insert into members (chat, home, account, door_key, read)
             select $1, who.home, who.account, who.key, c.last
             from unnest($2::bytea[], $3::uuid[], $4::bytea[]) as who (home, account, key), chats c where c.id = $1
             on conflict (chat, home, account) do update set door_key = excluded.door_key",
        )
        .bind(chat)
        .bind(&homes)
        .bind(&accounts)
        .bind(&door_keys)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from visitors where chat = $1 and home <> all($2)")
            .bind(chat)
            .bind(&homes)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into visitors (chat, home, since, got)
             select distinct $1, who.home, c.last, c.last from unnest($2::bytea[]) as who (home), chats c
             where c.id = $1 and who.home <> $3 on conflict do nothing",
        )
        .bind(chat)
        .bind(&homes)
        .bind(&self.0.key.0[..])
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from devices where chat = $1 and device <> all($2)")
            .bind(chat)
            .bind(&change.devices)
            .execute(&mut *tx)
            .await?;
        if change.devices.contains(&me.device) {
            let put = sqlx::query(
                "insert into devices (chat, device, home, account) values ($1, $2, $3, $4)
                 on conflict (chat, device) do update set is_gone = false
                 where (devices.home, devices.account) = ($3, $4)",
            )
            .bind(chat)
            .bind(me.device)
            .bind(&me.address.home.0[..])
            .bind(me.address.account)
            .execute(&mut *tx)
            .await?;
            if put.rows_affected() == 0 {
                return Err(MessagesError::bad("This device belongs to someone else"));
            }
        }
        touch(tx, chat).await
    }

    pub async fn post(&self, me: Sender, chat: Uuid, letter: &NewLetter) -> Result<Posted> {
        let posted = self.take_letter(me, chat, letter).await?;
        // The others are how devices keep the chat going.
        if letter.change.is_none() {
            self.note_sent(me, chat, Parcel::Message);
        }
        Ok(posted)
    }

    async fn take_letter(&self, me: Sender, chat: Uuid, letter: &NewLetter) -> Result<Posted> {
        if self.lives_here(me.address) {
            self.require_member(me, chat).await?;
            if let Some(change) = &letter.change {
                self.may_bring_together(me, chat, change).await?;
            }
            if let Some(keeper) = self.keeper(chat).await? {
                return self.post_there(keeper, me, chat, letter).await;
            }
        } else if self.0.vault.all_devices().await?.iter().any(|(device, _)| *device == me.device) {
            return Err(MessagesError::bad("This device belongs to someone else"));
        }
        let in_use = self.devices_in_use().await?;
        let mut tx = self.0.pool.begin().await?;
        // Holds everybody else back, which gives the letters their order.
        let row: Option<(i64, i64)> = sqlx::query_as(
            "select epoch, last from chats c where id = $1
                 and exists (select from members m where (m.chat, m.home, m.account) = (c.id, $2, $3)) for update",
        )
        .bind(chat)
        .bind(&me.address.home.0[..])
        .bind(me.address.account)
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
        let before: Vec<MemberRow> = sqlx::query_as(MEMBERS).bind(vec![chat]).fetch_all(&mut *tx).await?;
        let before: Vec<(Address, Vec<Uuid>)> = before
            .into_iter()
            .map(|(_, home, account, _, devices)| (Address { home: hub_key(home), account }, devices))
            .collect();
        let is_in = before.iter().any(|(who, devices)| *who == me.address && devices.contains(&me.device));
        if !is_in && letter.change.is_none() {
            return Err(MessagesError::Conflict);
        }

        // Letters after a change have to be sealed for what it made of the group.
        let number: i64 = sqlx::query_scalar(concat!(
            "with new as (select id, ",
            next!("last"),
            " as number from chats where id = $1)
             update chats c set last = n.number, epoch = case when $2 then n.number else c.epoch end
             from new n where c.id = n.id returning n.number"
        ))
        .bind(chat)
        .bind(letter.change.is_some())
        .fetch_one(&mut *tx)
        .await?;
        let kind = if letter.change.is_some() { "change" } else { "message" };
        let is_visited = before.iter().any(|(who, _)| !self.lives_here(*who));
        let copy = letter.copy.as_ref().filter(|_| is_visited && letter.change.is_none());
        // Nobody puts a message where the hub knows for sure that there was none.
        let again = letter.again.map(|spot| match self.0.era.has_lost(spot.at) && spot.number < number {
            true => spot,
            false => Spot { number, at: Timestamp::now() },
        });
        let at: SqlTimestamp = sqlx::query_scalar(
            "insert into letters (chat, number, previous, id, kind, device, data, copy, first, first_at, more)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) returning at",
        )
        .bind(chat)
        .bind(number)
        .bind(last)
        .bind(letter.id)
        .bind(kind)
        .bind(me.device)
        .bind(&letter.data.0)
        .bind(copy.map(|copy| &copy.data.0))
        .bind(again.map(|spot| spot.number))
        .bind(again.map(|spot| spot.at.to_sqlx()))
        .bind(more_of(&letter.more))
        .fetch_one(&mut *tx)
        .await?;
        // Whoever writes has read what is above, unless they say otherwise.
        sqlx::query("update members set read = $4 where (chat, home, account) = ($1, $2, $3) and (read = $6 or $5)")
            .bind(chat)
            .bind(&me.address.home.0[..])
            .bind(me.address.account)
            .bind(number)
            .bind(letter.change.is_none() && letter.again.is_none() && !letter.unread)
            .bind(last)
            .execute(&mut *tx)
            .await?;

        if let Some(change) = &letter.change {
            self.change(&mut tx, me, chat, change).await?;
        } else {
            // Somebody without a device in the chat could never open the letter, so they need a copy.
            let copies: HashMap<Address, &hub_protocol::Bytes> =
                letter.copy.iter().flat_map(|copy| &copy.keys).map(|key| (key.address, &key.key)).collect();
            let here = copies.keys().filter(|who| self.lives_here(**who)).map(|who| who.account).collect();
            hold_archives(&mut tx, here).await?;
            for (who, devices) in &before {
                let is_here = self.lives_here(*who);
                match (copies.get(who), &letter.copy) {
                    (Some(key), Some(copy)) if is_here => {
                        let spot = again.unwrap_or(Spot { number, at: at.to_jiff() });
                        let item = Copied { letter: letter.id, spot, data: &copy.data.0, key: &key.0 };
                        put_copy(&mut tx, chat, who.account, me.device, item).await?;
                    }
                    (Some(key), Some(_)) => {
                        sqlx::query(
                            "insert into copy_keys (chat, number, home, account, key) values ($1, $2, $3, $4, $5)",
                        )
                        .bind(chat)
                        .bind(number)
                        .bind(&who.home.0[..])
                        .bind(who.account)
                        .bind(&key.0)
                        .execute(&mut *tx)
                        .await?;
                    }
                    _ if devices.iter().any(|device| !is_here || in_use.contains(device)) => {}
                    _ => return Err(MessagesError::Conflict),
                }
            }
            touch(&mut tx, chat).await?;
        }
        tx.commit().await?;
        if letter.change.is_some() {
            self.ask_for_children(chat).await?;
        }
        // Those who were taken out a moment ago have to hear of it too.
        let after = self.members(chat).await?;
        self.tell_members(before.into_iter().map(|(who, _)| who).chain(after), chat, true);
        Ok(Posted { number, at: at.to_jiff() })
    }

    pub async fn read(&self, me: Sender, chat: Uuid, number: i64) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        hold(&mut tx, &[chat]).await?;
        let changed = sqlx::query(
            "update members m set read = least($4, c.last) from chats c
             where c.id = m.chat and (m.chat, m.home, m.account) = ($1, $2, $3) and m.read < least($4, c.last)",
        )
        .bind(chat)
        .bind(&me.address.home.0[..])
        .bind(me.address.account)
        .bind(number)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 0 {
            return Ok(());
        }
        if self.keeper(chat).await?.is_none() {
            touch(&mut tx, chat).await?;
        }
        tx.commit().await?;
        self.tell_chat(chat).await?;
        self.catch_up_soon(chat);
        Ok(())
    }

    /// Only their own devices hear of it, and no other home.
    pub async fn set_options(&self, me: Sender, chat: Uuid, options: ChatOptions) -> Result<()> {
        self.require_member(me, chat).await?;
        sqlx::query(
            "insert into chat_options (chat, account, options) values ($1, $2, $3)
             on conflict (chat, account) do update set options = excluded.options",
        )
        .bind(chat)
        .bind(me.address.account)
        .bind(Written(options))
        .execute(&self.0.pool)
        .await?;
        self.0.live.tell(To::User(me.address.account), CHATS);
        Ok(())
    }

    /// The current epoch of a chat this person is in.
    pub(crate) async fn epoch(&self, me: Sender, chat: Uuid) -> Result<u64> {
        let epoch: Option<i64> = sqlx::query_scalar(
            "select epoch from chats c where id = $1
                 and exists (select from members m where (m.chat, m.home, m.account) = (c.id, $2, $3))",
        )
        .bind(chat)
        .bind(&me.address.home.0[..])
        .bind(me.address.account)
        .fetch_optional(&self.0.pool)
        .await?;
        epoch.map(|epoch| epoch as u64).ok_or(MessagesError::NotFound)
    }

    pub(crate) async fn members(&self, chat: Uuid) -> Result<Vec<Address>> {
        members_of(&mut *self.0.pool.acquire().await?, chat).await
    }

    /// Something about a chat is different: everybody in it hears that, and so do the hubs of other homes if this one
    /// keeps it.
    pub(crate) async fn tell_chat(&self, chat: Uuid) -> Result<()> {
        let is_kept_here = self.keeper(chat).await?.is_none();
        self.tell_members(self.members(chat).await?, chat, is_kept_here);
        Ok(())
    }

    fn tell_members(&self, members: impl IntoIterator<Item = Address>, chat: Uuid, is_kept_here: bool) {
        let (here, elsewhere): (HashSet<Address>, HashSet<Address>) =
            members.into_iter().partition(|who| self.lives_here(*who));
        for who in here {
            self.0.live.tell(To::User(who.account), CHATS);
        }
        let homes =
            self.0.homes.connected().into_iter().filter(|home| elsewhere.iter().any(|who| who.home == home.key));
        for FromHome { id, .. } in homes.filter(|_| is_kept_here) {
            self.0.homes.tell(id, &about(chat));
        }
    }

    /// Tells those in a chat who live here.
    pub(crate) async fn tell_here(&self, chat: Uuid, topic: &str) -> Result<()> {
        for who in self.members(chat).await?.into_iter().filter(|who| self.lives_here(*who)) {
            self.0.live.tell(To::User(who.account), topic);
        }
        Ok(())
    }
}

pub(crate) async fn members_of(tx: &mut PgConnection, chat: Uuid) -> Result<Vec<Address>> {
    let rows: Vec<(Vec<u8>, Uuid)> =
        sqlx::query_as("select home, account from members where chat = $1").bind(chat).fetch_all(tx).await?;
    Ok(rows.into_iter().map(|(home, account)| Address { home: hub_key(home), account }).collect())
}

/// Has to come before anything goes into the archives of these people. A device remembers up to which number it has read
/// its archive, so nothing with a lower number may appear there later.
pub(crate) async fn hold_archives(tx: &mut PgConnection, mut accounts: Vec<Uuid>) -> Result<()> {
    // Always in the same order, so that nobody waits for each other.
    accounts.sort();
    accounts.dedup();
    sqlx::query(
        "select pg_advisory_xact_lock(hashtextextended('hub: archive ' || account, 0)) from unnest($1) as account",
    )
    .bind(accounts)
    .execute(tx)
    .await?;
    Ok(())
}

/// A message for one person who lives here.
pub(crate) struct Copied<'a> {
    pub letter: Uuid,
    pub spot: Spot,
    pub data: &'a [u8],
    pub key: &'a [u8],
}

pub(crate) async fn put_copy(
    tx: &mut PgConnection,
    chat: Uuid,
    account: Uuid,
    device: Uuid,
    copy: Copied<'_>,
) -> Result<()> {
    sqlx::query(
        "insert into archive (account, chat, letter, number, at, data, key, device)
         values ($1, $2, $3, $4, $5, $6, $7, $8) on conflict do nothing",
    )
    .bind(account)
    .bind(chat)
    .bind(copy.letter)
    .bind(copy.spot.number)
    .bind(copy.spot.at.to_sqlx())
    .bind(copy.data)
    .bind(copy.key)
    .bind(device)
    .execute(tx)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
pub(crate) struct LetterRow {
    pub number: i64,
    previous: i64,
    pub id: Uuid,
    kind: String,
    device: Uuid,
    at: SqlTimestamp,
    data: Vec<u8>,
    first: Option<i64>,
    first_at: Option<SqlTimestamp>,
    more: Option<Written<More>>,
}

impl LetterRow {
    pub fn letter(self) -> Letter {
        Letter {
            number: self.number,
            previous: Some(self.previous),
            id: self.id,
            kind: if self.kind == "change" { LetterKind::Change } else { LetterKind::Message },
            device: self.device,
            at: self.at.to_jiff(),
            data: self.data.into(),
            again: self.first.zip(self.first_at).map(|(number, at)| Spot { number, at: at.to_jiff() }),
            more: self.more.map(|Written(more)| more).unwrap_or_default(),
        }
    }
}

/// What newer versions say about a letter, unless somebody wants to use it to keep something large here.
fn more_of(more: &More) -> Option<Written<&More>> {
    const LARGEST: usize = 4 * 1024;
    let is_kept = !more.is_empty() && serde_json::to_vec(more).is_ok_and(|more| more.len() <= LARGEST);
    is_kept.then_some(Written(more))
}

pub(crate) async fn put_letter(tx: &mut PgConnection, chat: Uuid, letter: &Letter) -> Result<()> {
    sqlx::query(
        "insert into letters (chat, number, previous, id, kind, device, at, data, first, first_at, more)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) on conflict do nothing",
    )
    .bind(chat)
    .bind(letter.number)
    // A hub that does not say it yet leaves nothing out.
    .bind(letter.previous.unwrap_or(letter.number - 1))
    .bind(letter.id)
    .bind(if letter.kind == LetterKind::Change { "change" } else { "message" })
    .bind(letter.device)
    .bind(letter.at.to_sqlx())
    .bind(&letter.data.0)
    .bind(letter.again.map(|spot| spot.number))
    .bind(letter.again.map(|spot| spot.at.to_sqlx()))
    .bind(more_of(&letter.more))
    .execute(tx)
    .await?;
    Ok(())
}
