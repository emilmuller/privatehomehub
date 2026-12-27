//! Chats with people of other homes.
//!
//! One hub keeps each chat. The hubs of the others visit it: they say how far they have come and what is new with their
//! people, and get what they are missing. That is one request, and it can be repeated at any time, so nothing has to be
//! queued or acknowledged. A visit follows whenever the keeper says that something about the chat changed, whenever
//! there is a connection again, and whenever somebody here did something.
//!
//! Apps never notice. They talk to their own hub, which passes on what has to be put in order by the keeper.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, Path, State},
    http::{StatusCode, header::CONTENT_LENGTH},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures::{StreamExt, stream};
use hub_homes::{FromHome, HomeNews, Homes, HomesError, Told};
use hub_live::{Changed, To};
use hub_protocol::{
    Bytes, Era, List,
    chats::*,
    homes::PEOPLE,
    known::all_known,
    meet::{GUESTS, Guest, GuestDoor},
};
use hub_web::{ApiError, Body};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Written;
use tokio::sync::{Notify, broadcast::error::RecvError};
use uuid::Uuid;

use crate::{
    GuestWish, Messages, MessagesError, PAGE, Result, Sender,
    calls::FarJoin,
    chats::{
        Copied, LetterRow, MEMBERS, MemberRow, hold, hold_archives, members_of, put_copy, put_letter, touch, vouch_for,
    },
    hub_key,
    now::{Now, Queues},
    routes::LARGEST_LETTER,
};

/// Letters that go out at once. One more is always added, however large it is.
const ENOUGH: usize = 2 * 1024 * 1024;

/// How often files are looked for that did not come at once.
const ANOTHER_LOOK: Duration = Duration::from_secs(10 * 60);

/// Nobody lets more people be found, or has more calls and guests at the same time.
pub(crate) const MOST_PEOPLE: usize = 1000;

/// No two homes have more chats with each other.
const MOST_CHATS: usize = 20_000;

/// What a hub says to the others when something about a chat is different.
pub(crate) fn about(chat: Uuid) -> String {
    format!("{CHATS}/{chat}")
}

#[derive(Default)]
pub(crate) struct Between {
    /// Only one visit to each chat at a time.
    pub(crate) turns: Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>,
    pub(crate) queues: Queues,
    /// There may be files to fetch.
    pub(crate) files: Notify,
}

/// Something that a hub passes on for one of its people.
#[derive(Serialize, Deserialize)]
pub(crate) struct By<T> {
    pub(crate) by: Sender,
    pub(crate) what: T,
}

/// A chat that is kept by the hub which says this, and has somebody in it from the home that asks.
#[derive(Serialize, Deserialize)]
struct Visited {
    chat: Uuid,
    /// Grows whenever something about it changes.
    version: i64,
}

/// Somebody who can be written to from another home.
#[derive(Serialize, Deserialize)]
struct Findable {
    account: Uuid,
    identity: PublicIdentity,
}

/// Everybody who can be written to from another home, as its answer has it.
#[derive(Serialize)]
struct People {
    #[serde(flatten)]
    people: List<Findable>,
    assistant: Option<Uuid>,
}

/// What it says next to them.
#[derive(Deserialize)]
struct NextToPeople {
    /// The account of the assistant of that home, by which others in a chat know that it is nobody. A hub that says
    /// nothing has none, or is an older one.
    #[serde(default)]
    assistant: Option<Uuid>,
}

/// How far somebody has read.
#[derive(Serialize, Deserialize)]
struct ReadTo {
    account: Uuid,
    letter: i64,
}

/// A key that only the devices of this person can open.
#[derive(Serialize, Deserialize)]
struct KeyFor {
    account: Uuid,
    key: Bytes,
}

#[derive(Serialize, Deserialize)]
struct FileNote {
    id: Uuid,
    from: Address,
    size: i64,
}

/// What a hub tells the keeper of a chat. The first time it knows nothing.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Visit {
    /// Everything up to this letter is there.
    after: i64,
    /// What it knows the chat as.
    version: i64,
    /// The era of the keeper, as it knows it.
    era: Option<Uuid>,
    files_after: i64,
    #[serde(deserialize_with = "all_known")]
    read: Vec<ReadTo>,
    /// Devices of its people that are signed out.
    #[serde(deserialize_with = "all_known")]
    gone: Vec<Uuid>,
    /// Files its people have sent.
    #[serde(deserialize_with = "all_known")]
    files: Vec<FileNote>,
}

#[derive(Serialize, Deserialize)]
struct Passed {
    letter: Letter,
    /// The same for people of the home, if they need it.
    #[serde(default)]
    copy: Option<Bytes>,
    #[serde(default, deserialize_with = "all_known")]
    keys: Vec<KeyFor>,
}

/// What the keeper answers.
#[derive(Serialize, Deserialize)]
struct Kept {
    seed: Bytes,
    #[serde(default)]
    era: Option<Era>,
    /// Those from the home that asks who are in the chat.
    people: Vec<Uuid>,
    /// The keeper went back to a backup. The letters after it are not true any more, and it has to be told everything
    /// again.
    #[serde(default)]
    starts_over: bool,
    /// The next ones, in order. Not one of them is left out, whatever is in it.
    letters: Vec<Passed>,
    /// `None` if there are more letters to fetch first.
    state: Option<KeptState>,
}

impl Kept {
    /// Whether the letters are the next ones after that, and there is a next one until there are no more.
    fn follows(&self, after: i64) -> bool {
        let after = if self.starts_over { 0 } else { after };
        let mut numbers = self.letters.iter().map(|passed| passed.letter.number);
        let is_in_order = numbers.try_fold(after, |last, number| (number > last).then_some(number)).is_some();
        is_in_order && (self.state.is_some() || !self.letters.is_empty())
    }
}

#[derive(Serialize, Deserialize)]
struct KeptState {
    version: i64,
    epoch: u64,
    last: i64,
    door: Bytes,
    /// Opens the door, for the people of the home.
    #[serde(deserialize_with = "all_known")]
    door_keys: Vec<KeyFor>,
    members: Vec<ChatMember>,
    #[serde(deserialize_with = "all_known")]
    files: Vec<FileNote>,
    files_last: i64,
}

impl Messages {
    // Keeping up with the others

    pub(crate) async fn follow_homes(self) {
        let mut news = self.0.homes.news();
        let mut live = self.0.live.listen_for_all();
        self.forget_ended().await;
        self.greet_all();
        loop {
            tokio::select! {
                news = news.recv() => match news {
                    Ok(HomeNews::Came(home)) => self.greet_soon(home),
                    // Apps show who cannot be reached.
                    Ok(HomeNews::Went(home)) => {
                        self.0.live.tell(To::Everyone, CHATS);
                        self.keep_going(home, Vec::new()).await;
                        self.keep_guests(home, Vec::new()).await;
                    }
                    Ok(HomeNews::Changed(home, topic)) => self.hear(home, &topic),
                    Ok(HomeNews::Shared(_)) => {}
                    Ok(HomeNews::Ended(home)) => {
                        self.forget_ended().await;
                        self.keep_going(home, Vec::new()).await;
                        self.keep_guests(home, Vec::new()).await;
                    }
                    Err(RecvError::Lagged(_)) => {
                        self.forget_ended().await;
                        self.greet_all();
                    }
                    Err(RecvError::Closed) => return,
                },
                changed = live.next() => match changed {
                    None => return,
                    Some(Changed::Topics(topics)) if !topics.contains("devices") => {}
                    Some(_) => {
                        if let Err(error) = self.tell_signed_out().await {
                            tracing::warn!("Other homes do not know which devices are signed out: {error}");
                        }
                    }
                },
            }
        }
    }

    fn greet_all(&self) {
        for home in self.0.homes.connected().into_iter().filter(|home| self.0.homes.is_here(home.id)) {
            self.greet_soon(home.id);
        }
    }

    fn connected(&self, home: Uuid) -> Option<FromHome> {
        self.0.homes.connected().into_iter().find(|known| known.id == home)
    }

    fn greet_soon(&self, home: Uuid) {
        self.learn(home, CONTACTS, move |this| async move { this.meet_people(home).await });
        self.learn(home, CALLS, move |this| async move { this.learn_calls(home).await });
        self.learn(home, GUESTS, move |this| async move { this.learn_guests(home).await });
        self.learn(home, CHATS, move |this| async move {
            let greeted = this.greet(home).await;
            // What waits in the apps can go out now.
            this.0.live.tell(To::Everyone, CHATS);
            this.0.between.files.notify_one();
            greeted
        });
    }

    fn learn<F>(&self, home: Uuid, what: &str, look: impl Fn(Self) -> F + Send + 'static)
    where
        F: Future<Output = Result<()>> + Send,
    {
        let this = self.clone();
        self.0.homes.learn(home, what, move || look(this.clone()));
    }

    /// Visits a chat that is kept there, until it has worked.
    fn look_after(&self, home: Uuid, chat: Uuid) {
        self.learn(home, &about(chat), move |this| async move { this.catch_up(home, chat).await });
    }

    /// Anything may have happened since the last time.
    async fn greet(&self, home: Uuid) -> Result<()> {
        let Some(FromHome { key, .. }) = self.connected(home) else { return Ok(()) };
        let there: Vec<Visited> = self.0.homes.list(home, "/chats", MOST_CHATS).await?;
        let here: Vec<(Uuid, i64)> = sqlx::query_as("select id, version from chats where keeper = $1")
            .bind(&key.0[..])
            .fetch_all(&self.0.pool)
            .await?;
        // Also those where only this hub has something to say, and those that are gone.
        let known: HashMap<Uuid, i64> = here.iter().copied().collect();
        let new = there.into_iter().map(|there| there.chat).filter(|chat| !known.contains_key(chat));
        let all: Vec<Uuid> = here.iter().map(|(chat, _)| *chat).chain(new).collect();
        stream::iter(all)
            .for_each_concurrent(8, async |chat| {
                // Whatever is wrong with one of them does not hold up the others.
                if self.catch_up(home, chat).await.is_err() {
                    self.look_after(home, chat);
                }
            })
            .await;
        Ok(())
    }

    fn hear(&self, home: Uuid, topic: &str) {
        let this = self.clone();
        if let Some(chat) = topic.strip_prefix(CHATS).and_then(|rest| rest.strip_prefix('/')?.parse().ok()) {
            tokio::spawn(async move {
                // Only the keeper has something to say.
                let keeper = this.keeper(chat).await;
                if matches!(keeper, Ok(Some(keeper)) if keeper == home)
                    || matches!(keeper, Err(MessagesError::NotFound))
                {
                    this.look_after(home, chat);
                }
            });
        } else if topic == CALLS {
            self.learn(home, CALLS, move |this| async move { this.learn_calls(home).await });
        } else if topic == GUESTS {
            self.learn(home, GUESTS, move |this| async move { this.learn_guests(home).await });
        } else if topic == CONTACTS || topic == PEOPLE {
            self.learn(home, CONTACTS, move |this| async move { this.meet_people(home).await });
        }
    }

    /// Learns the keys of those who can be written to.
    pub(crate) async fn meet_people(&self, home: Uuid) -> Result<()> {
        let found: Vec<Findable> = self.0.homes.list(home, "/chats/people", MOST_PEOPLE).await?;
        let NextToPeople { assistant } = self.0.homes.get(home, "/chats/people").await?;
        let Some(FromHome { key, .. }) = self.connected(home) else { return Ok(()) };
        let accounts: Vec<Uuid> = found.iter().map(|one| one.account).collect();
        let mut tx = self.0.pool.begin().await?;
        // Nobody who can be written to is an assistant.
        match assistant.filter(|assistant| !accounts.contains(assistant)) {
            Some(assistant) => {
                sqlx::query(
                    "insert into assistants (home, account) values ($1, $2)
                     on conflict (home) do update set account = excluded.account",
                )
                .bind(&key.0[..])
                .bind(assistant)
                .execute(&mut *tx)
                .await?
            }
            None => {
                let none = sqlx::query("delete from assistants where home = $1").bind(&key.0[..]);
                none.execute(&mut *tx).await?
            }
        };
        let mut changed = sqlx::query("delete from identities where home = $1 and account <> all($2)")
            .bind(&key.0[..])
            .bind(&accounts)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        for Findable { account, identity } in &found {
            changed += sqlx::query(
                "insert into identities (home, account, signing, sealing) values ($1, $2, $3, $4)
                 on conflict (home, account) do update set signing = $3, sealing = $4, since = now()
                 where (identities.signing, identities.sealing) is distinct from ($3, $4)",
            )
            .bind(&key.0[..])
            .bind(account)
            .bind(&identity.signing.0)
            .bind(&identity.sealing.0)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
        tx.commit().await?;
        if changed > 0 {
            self.0.live.tell(To::Everyone, CONTACTS);
        }
        Ok(())
    }

    /// Nothing goes to homes that are not connected any more. Their chats end here, and what was said in them stays with
    /// those who were there.
    async fn forget_ended(&self) {
        let here = &self.0.key.0[..];
        let connected = self.0.homes.connected();
        let mut known: Vec<&[u8]> = connected.iter().map(|home| &home.key.0[..]).collect();
        known.push(here);
        let forgotten = async {
            let mut tx = self.0.pool.begin().await?;
            let ended: Vec<Uuid> = sqlx::query_scalar(
                "select id from chats where keeper <> all($1)
                 union select chat from members where home <> all($1)
                 union select chat from visitors where home <> all($1)",
            )
            .bind(&known)
            .fetch_all(&mut *tx)
            .await?;
            hold(&mut tx, &ended).await?;
            sqlx::query("delete from chats where keeper <> all($1)").bind(&known).execute(&mut *tx).await?;
            sqlx::query("delete from identities where home <> all($1)").bind(&known).execute(&mut *tx).await?;
            sqlx::query("delete from assistants where home <> all($1)").bind(&known).execute(&mut *tx).await?;
            let lonely: Vec<Uuid> = sqlx::query_scalar(
                "with gone as (
                     delete from members m using chats c
                     where c.id = m.chat and c.keeper = $2 and m.home <> all($1) returning m.chat)
                 select distinct chat from gone",
            )
            .bind(&known)
            .bind(here)
            .fetch_all(&mut *tx)
            .await?;
            sqlx::query("delete from visitors where home <> all($1)").bind(&known).execute(&mut *tx).await?;
            for chat in &lonely {
                touch(&mut tx, *chat).await?;
            }
            tx.commit().await?;
            for chat in lonely {
                self.tell_chat(chat).await?;
            }
            Ok::<_, MessagesError>(())
        };
        if let Err(error) = forgotten.await {
            tracing::error!("The chats with a home that is not connected any more could not be ended: {error}");
        }
        self.0.live.tell(To::Everyone, CHATS);
        self.0.live.tell(To::Everyone, CONTACTS);
    }

    /// Somebody here signed a device out. It should leave the chats with other homes, too.
    async fn tell_signed_out(&self) -> Result<()> {
        let in_use: Vec<Uuid> = self.devices_in_use().await?.into_iter().collect();
        let chats: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
            "select distinct c.id, c.keeper from chats c join devices d on d.chat = c.id
             where d.home = $1 and d.device <> all($2)
                 and (c.keeper <> $1 or exists (select from visitors v where v.chat = c.id))",
        )
        .bind(&self.0.key.0[..])
        .bind(&in_use)
        .fetch_all(&self.0.pool)
        .await?;
        for (chat, keeper) in chats {
            if hub_key(keeper) == self.0.key {
                touch(&mut *self.0.pool.acquire().await?, chat).await?;
                self.tell_chat(chat).await?;
            } else {
                self.catch_up_soon(chat);
            }
        }
        Ok(())
    }

    // Visiting

    /// Visits the keeper of a chat, if that is another hub. If it is away, there is another visit once it is back.
    pub(crate) fn catch_up_soon(&self, chat: Uuid) {
        let this = self.clone();
        tokio::spawn(async move {
            if let Ok(Some(keeper)) = this.keeper(chat).await {
                this.look_after(keeper, chat);
            }
        });
    }

    pub(crate) async fn catch_up(&self, keeper: Uuid, chat: Uuid) -> Result<()> {
        let turn = self.0.between.turns.lock().entry(chat).or_default().clone();
        let result = {
            let _turn = turn.lock().await;
            self.catch_up_now(keeper, chat).await
        };
        drop(turn);
        self.0.between.turns.lock().retain(|_, turn| Arc::strong_count(turn) > 1);
        result
    }

    async fn catch_up_now(&self, keeper: Uuid, chat: Uuid) -> Result<()> {
        let mut has_started_over = false;
        loop {
            let visit = self.visit(chat).await?;
            let path = format!("/chats/{chat}/visit");
            let kept: Option<Kept> = match self.0.homes.post(keeper, &path, &visit).await.map_err(Into::into) {
                Ok(kept) => kept,
                Err(MessagesError::NotFound) => return self.lose(keeper, chat).await,
                Err(error) => return Err(error),
            };
            self.is_told(chat, &visit).await?;
            let Some(kept) = kept else { return Ok(()) };
            // Whatever the keeper says, this comes to an end.
            let is_again = kept.starts_over && std::mem::replace(&mut has_started_over, true);
            if is_again || !kept.follows(visit.after) {
                return Err(MessagesError::Homes(HomesError::Nonsense));
            }
            if self.take_over(keeper, chat, kept).await? {
                return Ok(());
            }
        }
    }

    async fn visit(&self, chat: Uuid) -> Result<Visit> {
        let here = &self.0.key.0[..];
        let known: Option<(i64, i64, i64, Option<Written<Era>>)> =
            sqlx::query_as("select last, version, files_after, era from chats where id = $1")
                .bind(chat)
                .fetch_optional(&self.0.pool)
                .await?;
        let Some((after, version, files_after, era)) = known else { return Ok(Visit::default()) };
        let era = era.map(|Written(era)| era.id);
        let read: Vec<(Uuid, i64)> =
            sqlx::query_as("select account, read from members where chat = $1 and home = $2 and read > told")
                .bind(chat)
                .bind(here)
                .fetch_all(&self.0.pool)
                .await?;
        let read = read.into_iter().map(|(account, letter)| ReadTo { account, letter }).collect();
        let in_use: Vec<Uuid> = self.devices_in_use().await?.into_iter().collect();
        let gone = sqlx::query_scalar("select device from devices where chat = $1 and home = $2 and device <> all($3)")
            .bind(chat)
            .bind(here)
            .bind(in_use)
            .fetch_all(&self.0.pool)
            .await?;
        let files: Vec<(Uuid, Uuid, i64)> =
            sqlx::query_as("select id, account, size from files where chat = $1 and not is_told")
                .bind(chat)
                .fetch_all(&self.0.pool)
                .await?;
        let files = files.into_iter().map(|(id, account, size)| FileNote { id, from: self.here(account), size });
        Ok(Visit { after, version, era, files_after, read, gone, files: files.collect() })
    }

    async fn is_told(&self, chat: Uuid, visit: &Visit) -> Result<()> {
        for ReadTo { account, letter } in &visit.read {
            sqlx::query("update members set told = $4 where (chat, home, account) = ($1, $2, $3)")
                .bind(chat)
                .bind(&self.0.key.0[..])
                .bind(account)
                .bind(letter)
                .execute(&self.0.pool)
                .await?;
        }
        if !visit.files.is_empty() {
            let files: Vec<Uuid> = visit.files.iter().map(|file| file.id).collect();
            sqlx::query("update files set is_told = true where id = any($1)").bind(files).execute(&self.0.pool).await?;
        }
        Ok(())
    }

    /// Nobody here is in the chat any more.
    async fn lose(&self, keeper: Uuid, chat: Uuid) -> Result<()> {
        let Some(FromHome { key, .. }) = self.connected(keeper) else { return Ok(()) };
        let before = self.members(chat).await?;
        sqlx::query("delete from chats where id = $1 and keeper = $2")
            .bind(chat)
            .bind(&key.0[..])
            .execute(&self.0.pool)
            .await?;
        self.tell_people(before);
        Ok(())
    }

    fn tell_people(&self, people: impl IntoIterator<Item = Address>) {
        for who in people.into_iter().filter(|who| self.lives_here(*who)) {
            self.0.live.tell(To::User(who.account), CHATS);
        }
    }

    /// Writes down what the keeper said. Answers whether that was all.
    async fn take_over(&self, keeper: Uuid, chat: Uuid, kept: Kept) -> Result<bool> {
        let home = self.connected(keeper).ok_or(MessagesError::NotFound)?;
        if NewChat::id_of(home.key, &kept.seed.0) != chat {
            return Err(MessagesError::bad("This chat is on another hub"));
        }
        let here = &self.0.key.0[..];
        let mut tx = self.0.pool.begin().await?;
        let before = members_of(&mut tx, chat).await?;
        // Another hub cannot bring just anybody into a chat.
        let vouched: Vec<Uuid> = sqlx::query_scalar("select account from vouched where chat = $1 and home = $2")
            .bind(chat)
            .bind(here)
            .fetch_all(&mut *tx)
            .await?;
        let mut mine = HashSet::new();
        for account in &kept.people {
            let is_known = before.contains(&self.here(*account)) || vouched.contains(account);
            if is_known || self.can_be_found(keeper, *account).await? {
                mine.insert(*account);
            }
        }
        if mine.is_empty() {
            return Ok(true);
        }
        sqlx::query(
            "insert into chats (id, keeper, seed, door, version) values ($1, $2, $3, '', 0) on conflict do nothing",
        )
        .bind(chat)
        .bind(&home.key.0[..])
        .bind(&kept.seed.0)
        .execute(&mut *tx)
        .await?;
        if kept.starts_over {
            sqlx::query("delete from letters where chat = $1").bind(chat).execute(&mut *tx).await?;
            sqlx::query("update files set is_told = false where chat = $1 and home = $2")
                .bind(chat)
                .bind(here)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("update chats set era = $2 where id = $1")
            .bind(chat)
            .bind(kept.era.as_ref().map(Written))
            .execute(&mut *tx)
            .await?;
        let copied = kept.letters.iter().filter(|passed| passed.copy.is_some()).flat_map(|passed| &passed.keys);
        let copied = copied.map(|key| key.account).filter(|account| mine.contains(account)).collect();
        hold_archives(&mut tx, copied).await?;
        for Passed { letter, copy, keys } in &kept.letters {
            put_letter(&mut tx, chat, letter).await?;
            let Some(copy) = copy else { continue };
            for KeyFor { account, key } in keys.iter().filter(|key| mine.contains(&key.account)) {
                let item = Copied { letter: letter.id, spot: letter.spot(), data: &copy.0, key: &key.0 };
                put_copy(&mut tx, chat, *account, letter.device, item).await?;
            }
        }
        let Some(state) = kept.state else {
            let last = kept.letters.last().map_or(0, |passed| passed.letter.number);
            sqlx::query("update chats set last = $2 where id = $1").bind(chat).bind(last).execute(&mut *tx).await?;
            tx.commit().await?;
            return Ok(false);
        };
        sqlx::query("update chats set epoch = $2, last = $3, door = $4, version = $5, files_after = $6 where id = $1")
            .bind(chat)
            .bind(state.epoch as i64)
            .bind(state.last)
            .bind(&state.door.0)
            .bind(state.version)
            .bind(state.files_last)
            .execute(&mut *tx)
            .await?;

        let is_wanted = |who: Address| !self.lives_here(who) || mine.contains(&who.account);
        let members: Vec<&ChatMember> = state.members.iter().filter(|member| is_wanted(member.address)).collect();
        let homes: Vec<&[u8]> = members.iter().map(|member| &member.address.home.0[..]).collect();
        let accounts: Vec<Uuid> = members.iter().map(|member| member.address.account).collect();
        sqlx::query(
            "delete from members where chat = $1
                 and (home, account) not in (select * from unnest($2::bytea[], $3::uuid[]))",
        )
        .bind(chat)
        .bind(&homes)
        .bind(&accounts)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from devices where chat = $1").bind(chat).execute(&mut *tx).await?;
        let keys: HashMap<Uuid, &Bytes> = state.door_keys.iter().map(|one| (one.account, &one.key)).collect();
        for ChatMember { address: Address { home, account }, read, devices } in members {
            let key = keys.get(account).filter(|_| home.0 == here).map(|key| &key.0);
            // What somebody here has read counts at once, and the keeper hears of it later.
            sqlx::query(
                "insert into members (chat, home, account, door_key, read, told) values ($1, $2, $3, $4, $5, $5)
                 on conflict (chat, home, account) do update set door_key = $4, told = $5,
                     read = case when members.home = $6 then least(greatest(members.read, $5), $7) else $5 end",
            )
            .bind(chat)
            .bind(&home.0[..])
            .bind(account)
            .bind(key)
            .bind(read)
            .bind(here)
            .bind(state.last)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "insert into devices (chat, device, home, account) select $1, unnest($2::uuid[]), $3, $4
                 on conflict do nothing",
            )
            .bind(chat)
            .bind(devices)
            .bind(&home.0[..])
            .bind(account)
            .execute(&mut *tx)
            .await?;
        }
        self.note_files(&mut tx, chat, &state.files).await?;
        let after = members_of(&mut tx, chat).await?;
        tx.commit().await?;
        if after.iter().any(|who| !before.contains(who)) {
            self.ask_for_children(chat).await?;
        }
        self.tell_people(before.into_iter().chain(after));
        if !state.files.is_empty() {
            self.0.between.files.notify_one();
        }
        // Otherwise the keeper still has to hear of the files from here.
        Ok(!kept.starts_over)
    }

    /// Files that are somewhere else. Answers whether any of them is new.
    async fn note_files(&self, tx: &mut sqlx::PgConnection, chat: Uuid, files: &[FileNote]) -> Result<bool> {
        let mut is_new = false;
        for FileNote { id, from, size } in files.iter().filter(|file| file.size >= 0) {
            let noted = sqlx::query(
                "insert into files (id, chat, home, account, size) values ($1, $2, $3, $4, $5) on conflict do nothing",
            )
            .bind(id)
            .bind(chat)
            .bind(&from.home.0[..])
            .bind(from.account)
            .bind(size)
            .execute(&mut *tx)
            .await?;
            is_new |= noted.rows_affected() > 0;
        }
        Ok(is_new)
    }

    /// Notes whom somebody here lets into a chat that another hub keeps, now or later.
    async fn vouch(&self, chat: Uuid, change: &Change) -> Result<()> {
        let all = change.members.iter().chain(&change.expected).filter(|who| self.lives_here(**who));
        vouch_for(&mut *self.0.pool.acquire().await?, chat, all).await
    }

    /// The answer of the keeper only counts once this hub has it as well, because the app asks this one next.
    async fn settle<T>(&self, keeper: Uuid, chat: Uuid, answer: Result<T, HomesError>) -> Result<T> {
        let answer = answer.map_err(MessagesError::from);
        if !matches!(answer, Err(MessagesError::Away))
            && let Err(error) = self.catch_up(keeper, chat).await
        {
            tracing::debug!("Chat {chat} is not up to date: {error}");
        }
        answer
    }

    pub(crate) async fn start_there(&self, keeper: Uuid, me: Sender, new: &NewChat) -> Result<()> {
        self.vouch(new.id, &new.change).await?;
        let started = self.0.homes.post(keeper, "/chats", &By { by: me, what: new }).await;
        self.settle(keeper, new.id, started).await
    }

    pub(crate) async fn post_there(&self, keeper: Uuid, me: Sender, chat: Uuid, letter: &NewLetter) -> Result<Posted> {
        if let Some(change) = &letter.change {
            self.vouch(chat, change).await?;
        }
        let has_files: bool = sqlx::query_scalar("select exists (select from files where chat = $1 and not is_told)")
            .bind(chat)
            .fetch_one(&self.0.pool)
            .await?;
        if has_files {
            // Nobody should see a message before its pictures can be found.
            self.catch_up(keeper, chat).await?;
        }
        let path = format!("/chats/{chat}/letters");
        let posted = self.0.homes.post(keeper, &path, &By { by: me, what: letter }).await;
        self.settle(keeper, chat, posted).await
    }

    // Being visited

    /// Chats that are kept here and have somebody from that home in them.
    pub(crate) async fn visited(&self, home: &FromHome) -> Result<Vec<(Uuid, i64)>> {
        let chats = sqlx::query_as(
            "select c.id, c.version from chats c join visitors v on v.chat = c.id where v.home = $1 and c.keeper = $2",
        );
        Ok(chats.bind(&home.key.0[..]).bind(&self.0.key.0[..]).fetch_all(&self.0.pool).await?)
    }

    async fn require_kept_here(&self, chat: Uuid) -> Result<()> {
        match self.keeper(chat).await? {
            None => Ok(()),
            Some(_) => Err(MessagesError::NotFound),
        }
    }

    async fn receive(&self, home: &FromHome, chat: Uuid, visit: Visit) -> Result<Option<Kept>> {
        let there = &home.key.0[..];
        let in_use = self.devices_in_use().await?;
        let mut tx = self.0.pool.begin().await?;
        let row: Option<(i64, i64, Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
            "select c.epoch, c.last, c.door, c.seed, v.since from chats c join visitors v on v.chat = c.id
             where c.id = $1 and v.home = $2 and c.keeper = $3 for update of c",
        )
        .bind(chat)
        .bind(there)
        .bind(&self.0.key.0[..])
        .fetch_optional(&mut *tx)
        .await?;
        let (epoch, last, door, seed, since) = row.ok_or(MessagesError::NotFound)?;

        // What is new with them.
        let mut changed = 0;
        for ReadTo { account, letter } in &visit.read {
            changed += sqlx::query(
                "update members set read = least($4, $5)
                 where (chat, home, account) = ($1, $2, $3) and read < least($4, $5)",
            )
            .bind(chat)
            .bind(there)
            .bind(account)
            .bind(letter)
            .bind(last)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
        changed += sqlx::query(
            "update devices set is_gone = true where chat = $1 and home = $2 and device = any($3) and not is_gone",
        )
        .bind(chat)
        .bind(there)
        .bind(&visit.gone)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let is_theirs = |file: &FileNote| file.from.home == home.key;
        let files: Vec<FileNote> = visit.files.into_iter().filter(is_theirs).collect();
        let has_files = self.note_files(&mut tx, chat, &files).await?;
        sqlx::query("update visitors set got = greatest(got, least($3, $4)) where chat = $1 and home = $2")
            .bind(chat)
            .bind(there)
            .bind(visit.after)
            .bind(last)
            .execute(&mut *tx)
            .await?;
        let is_changed = changed > 0 || has_files;
        if is_changed {
            touch(&mut tx, chat).await?;
        }
        let version: i64 =
            sqlx::query_scalar("select version from chats where id = $1").bind(chat).fetch_one(&mut *tx).await?;

        // What is new for them.
        let starts_over = visit.after > last || visit.era.is_some_and(|era| era != self.0.era.id);
        let kept = if version == visit.version && !starts_over {
            None
        } else {
            let (after, files_after) =
                if starts_over { (since, 0) } else { (visit.after.max(since), visit.files_after) };
            let (letters, is_all) = self.letters_for(&mut tx, home, chat, after).await?;
            let state = if is_all {
                let members: Vec<MemberRow> = sqlx::query_as(MEMBERS).bind(vec![chat]).fetch_all(&mut *tx).await?;
                let members = members.into_iter().map(|(_, at, account, read, mut devices)| {
                    let address = Address { home: hub_key(at), account };
                    devices.retain(|device| !self.lives_here(address) || in_use.contains(device));
                    ChatMember { address, read, devices }
                });
                let door_keys: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
                    "select account, door_key from members where chat = $1 and home = $2 and door_key is not null",
                )
                .bind(chat)
                .bind(there)
                .fetch_all(&mut *tx)
                .await?;
                let key_for = door_keys.into_iter().map(|(account, key)| KeyFor { account, key: key.into() });
                let files: Vec<(Uuid, Vec<u8>, Uuid, i64, i64)> = sqlx::query_as(
                    "select id, home, account, size, running from files
                     where chat = $1 and running > $2 and home is not null order by running",
                )
                .bind(chat)
                .bind(files_after)
                .fetch_all(&mut *tx)
                .await?;
                Some(KeptState {
                    version,
                    epoch: epoch as u64,
                    last,
                    door: door.into(),
                    door_keys: key_for.collect(),
                    members: members.collect(),
                    files_last: files.last().map_or(files_after, |file| file.4),
                    files: files
                        .into_iter()
                        .map(|(id, at, account, size, _)| FileNote {
                            id,
                            from: Address { home: hub_key(at), account },
                            size,
                        })
                        .collect(),
                })
            } else {
                None
            };
            let people = sqlx::query_scalar("select account from members where chat = $1 and home = $2");
            let people = people.bind(chat).bind(there).fetch_all(&mut *tx).await?;
            Some(Kept { seed: seed.into(), era: Some(self.0.era.clone()), people, starts_over, letters, state })
        };
        tx.commit().await?;
        if is_changed {
            self.tell_chat(chat).await?;
        }
        if has_files {
            self.0.between.files.notify_one();
        }
        Ok(kept)
    }

    /// The next letters for a home, and whether there are no more after them.
    async fn letters_for(
        &self,
        tx: &mut sqlx::PgConnection,
        home: &FromHome,
        chat: Uuid,
        after: i64,
    ) -> Result<(Vec<Passed>, bool)> {
        #[derive(sqlx::FromRow)]
        struct Row {
            #[sqlx(flatten)]
            letter: LetterRow,
            copy: Option<Vec<u8>>,
        }
        let mut letters = Vec::new();
        let mut is_all = true;
        {
            let mut size = 0;
            let mut rows = sqlx::query_as::<_, Row>(
                "select number, previous, id, kind, device, at, data, first, first_at, more, copy
                 from letters
                 where chat = $1 and number > $2 order by number",
            )
            .bind(chat)
            .bind(after)
            .fetch(&mut *tx);
            while let Some(row) = rows.next().await {
                let Row { letter, copy } = row?;
                let letter = letter.letter();
                size += letter.data.0.len() + copy.as_ref().map_or(0, Vec::len);
                if !letters.is_empty() && (size > ENOUGH || letters.len() as i64 >= PAGE) {
                    is_all = false;
                    break;
                }
                letters.push(Passed { letter, copy: copy.map(Into::into), keys: Vec::new() });
            }
        }
        let numbers: Vec<i64> = letters.iter().map(|passed| passed.letter.number).collect();
        let keys: Vec<(i64, Uuid, Vec<u8>)> = sqlx::query_as(
            "select number, account, key from copy_keys where chat = $1 and home = $2 and number = any($3)",
        )
        .bind(chat)
        .bind(&home.key.0[..])
        .bind(numbers)
        .fetch_all(&mut *tx)
        .await?;
        let mut by_letter: HashMap<i64, Vec<KeyFor>> = HashMap::new();
        for (number, account, key) in keys {
            by_letter.entry(number).or_default().push(KeyFor { account, key: key.into() });
        }
        for passed in &mut letters {
            passed.keys = by_letter.remove(&passed.letter.number).unwrap_or_default();
            if passed.keys.is_empty() {
                passed.copy = None;
            }
        }
        Ok((letters, is_all))
    }

    /// The keys of those who can be written to from that home, or share a chat with somebody there.
    async fn findable(&self, home: &FromHome) -> Result<Vec<Findable>> {
        let shared: HashSet<String> = self.0.homes.shared(home.id, PEOPLE).await?.into_iter().collect();
        let owners = self.0.vault.owners().await?.into_iter();
        let mut accounts: Vec<Uuid> =
            owners.filter(|(_, person)| shared.contains(&person.to_string())).map(|(account, _)| account).collect();
        let together: Vec<Uuid> = sqlx::query_scalar(
            "select distinct mine.account from members mine join members theirs using (chat)
             where mine.home = $1 and theirs.home = $2",
        )
        .bind(&self.0.key.0[..])
        .bind(&home.key.0[..])
        .fetch_all(&self.0.pool)
        .await?;
        accounts.extend(together);
        let rows: Vec<(Uuid, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "select account, signing, sealing from identities where home = $1 and account = any($2) and not is_ai",
        )
        .bind(&self.0.key.0[..])
        .bind(accounts)
        .fetch_all(&self.0.pool)
        .await?;
        let found = rows.into_iter().map(|(account, signing, sealing)| Findable {
            account,
            identity: PublicIdentity { signing: signing.into(), sealing: sealing.into() },
        });
        Ok(found.collect())
    }

    /// The account of the assistant of this home.
    async fn assistant(&self) -> Result<Option<Uuid>> {
        let assistant = sqlx::query_scalar("select account from identities where is_ai and home = $1");
        Ok(assistant.bind(&self.0.key.0[..]).fetch_optional(&self.0.pool).await?)
    }

    // Files

    /// Where to ask for a file that is not here: the keeper, and if this is the keeper, the home that sent it.
    pub(crate) async fn source(&self, chat: Uuid, sent_from: Option<Vec<u8>>) -> Result<Uuid> {
        if let Some(keeper) = self.keeper(chat).await? {
            return Ok(keeper);
        }
        let home = self.home_with(hub_key(sent_from.ok_or(MessagesError::NotFound)?))?;
        home.ok_or(MessagesError::NotFound)
    }

    /// Brings files here that people of other homes have sent, so that they are still here when that home is not.
    pub(crate) async fn fetch_files(self) {
        loop {
            if let Err(error) = self.fetch_missing_files().await {
                tracing::warn!("Files from other homes could not be fetched: {error}");
            }
            _ = tokio::time::timeout(ANOTHER_LOOK, self.0.between.files.notified()).await;
        }
    }

    async fn fetch_missing_files(&self) -> Result<()> {
        let missing: Vec<(Uuid, Uuid, Option<Vec<u8>>)> =
            sqlx::query_as("select id, chat, home from files where blob is null order by at")
                .fetch_all(&self.0.pool)
                .await?;
        for (id, chat, home) in missing {
            let Ok(source) = self.source(chat, home).await else { continue };
            if !self.0.homes.is_here(source) {
                continue;
            }
            match self.fetch_file(source, chat, id).await {
                Ok(()) => {}
                // Whoever sent it has taken it back.
                Err(MessagesError::NotFound) => self.forget_file(chat, id).await?,
                Err(error) => tracing::debug!("A file from another home is not here yet: {error}"),
            }
        }
        Ok(())
    }
}

// What other hubs can ask

/// What the routes for other homes work with.
#[derive(Clone, FromRef)]
struct BetweenHomesState {
    homes: Homes,
    messages: Messages,
}

pub fn between_homes(homes: Homes, messages: Messages) -> Router {
    Router::new()
        .route("/chats", get(visited).post(start))
        .route("/chats/people", get(findable))
        .route("/chats/calls", get(going_calls))
        .route("/chats/{id}/call", post(join_call))
        .route("/chats/{id}/call/left", post(leave_call))
        .route("/chats/guests", get(guests))
        .route("/chats/{id}/guests", post(with_guests))
        .route("/chats/{id}/guests/door", post(guest_door))
        .route("/chats/{id}/visit", post(visit))
        .route("/chats/{id}/letters", post(letter))
        .route("/chats/{id}/now", post(now))
        .route("/chats/{id}/files/{file}", get(file))
        .route("/chats/{id}/files/{file}/taken-back", post(taken_back))
        // The same as from an app, with a little around it.
        .layer(DefaultBodyLimit::max(LARGEST_LETTER + 64 * 1024))
        .with_state(BetweenHomesState { homes, messages })
}

type Answer<T> = std::result::Result<T, ApiError>;

/// A hub only speaks for its own people.
fn speaks_for(home: &FromHome, who: Address) -> Result<()> {
    if home.key == who.home { Ok(()) } else { Err(MessagesError::bad("This person belongs to another home")) }
}

async fn visited(State(messages): State<Messages>, home: FromHome) -> Answer<Json<List<Visited>>> {
    let chats = messages.visited(&home).await?.into_iter();
    Ok(Json(chats.map(|(chat, version)| Visited { chat, version }).collect()))
}

async fn findable(State(messages): State<Messages>, home: FromHome) -> Answer<Json<People>> {
    let people = List::whole(messages.findable(&home).await?);
    Ok(Json(People { people, assistant: messages.assistant().await? }))
}

async fn start(
    State(messages): State<Messages>,
    home: FromHome,
    Body(By { by, what }): Body<By<NewChat>>,
) -> Answer<StatusCode> {
    speaks_for(&home, by.address)?;
    if messages.home_with(what.keeper)?.is_some() {
        return Err(ApiError::bad_request("This chat is on another hub"));
    }
    messages.start(by, &what).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn visit(
    State(messages): State<Messages>,
    home: FromHome,
    Path(chat): Path<Uuid>,
    Told(visit): Told<Visit>,
) -> Answer<Json<Option<Kept>>> {
    Ok(Json(messages.receive(&home, chat, visit).await?))
}

async fn letter(
    State(messages): State<Messages>,
    home: FromHome,
    Path(chat): Path<Uuid>,
    Body(By { by, what }): Body<By<NewLetter>>,
) -> Answer<Json<Posted>> {
    speaks_for(&home, by.address)?;
    messages.require_kept_here(chat).await?;
    Ok(Json(messages.post(by, chat, &what).await?))
}

async fn now(
    State(messages): State<Messages>,
    home: FromHome,
    Path(chat): Path<Uuid>,
    Body(By { by, what }): Body<By<Now>>,
) -> Answer<StatusCode> {
    match messages.keeper(chat).await? {
        None => speaks_for(&home, by.address)?,
        // The keeper passes on what others say, but not what somebody here says.
        Some(keeper) if keeper == home.id && !messages.lives_here(by.address) => {}
        Some(_) => return Err(ApiError::not_found()),
    }
    messages.hear_now(home.key, by, chat, what).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn going_calls(State(messages): State<Messages>, home: FromHome) -> Answer<Json<List<GoingCall>>> {
    Ok(Json(List::whole(messages.going_for(&home).await?)))
}

async fn guests(State(messages): State<Messages>, home: FromHome) -> Answer<Json<List<Guest>>> {
    Ok(Json(List::whole(messages.guests_for(&home).await?)))
}

async fn join_call(
    State(messages): State<Messages>,
    home: FromHome,
    Path(chat): Path<Uuid>,
    Body(By { by, what }): Body<By<FarJoin>>,
) -> Answer<Json<JoinedCall>> {
    speaks_for(&home, by.address)?;
    messages.require_kept_here(chat).await?;
    Ok(Json(messages.join_from(&home, by, chat, what).await?))
}

async fn leave_call(
    State(messages): State<Messages>,
    home: FromHome,
    Path(chat): Path<Uuid>,
    Body(By { by, what: () }): Body<By<()>>,
) -> Answer<Json<LeftCall>> {
    speaks_for(&home, by.address)?;
    messages.require_kept_here(chat).await?;
    Ok(Json(messages.leave_here(by, chat).await?))
}

async fn file(
    State(messages): State<Messages>,
    home: FromHome,
    Path((chat, file)): Path<(Uuid, Uuid)>,
) -> Answer<Response> {
    let is_keeper = messages.keeper(chat).await? == Some(home.id);
    if !is_keeper && !messages.members(chat).await?.iter().any(|who| who.home == home.key) {
        return Err(ApiError::not_found());
    }
    let (size, sealed) = messages.open_file(chat, file).await?;
    let mut response = axum::body::Body::from_stream(sealed).into_response();
    response.headers_mut().insert(CONTENT_LENGTH, size.into());
    Ok(response)
}

async fn taken_back(
    State(messages): State<Messages>,
    home: FromHome,
    Path((chat, file)): Path<(Uuid, Uuid)>,
    Body(by): Body<Address>,
) -> Answer<StatusCode> {
    match messages.keeper(chat).await? {
        None => speaks_for(&home, by)?,
        Some(keeper) if keeper == home.id => {}
        Some(_) => return Err(ApiError::not_found()),
    }
    messages.take_back(chat, file, by).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn with_guests(
    State(messages): State<Messages>,
    home: FromHome,
    Path(chat): Path<Uuid>,
    Body(By { by, what }): Body<By<GuestWish>>,
) -> Answer<Json<()>> {
    speaks_for(&home, by.address)?;
    messages.require_kept_here(chat).await?;
    Ok(Json(messages.with_guests(by, chat, what).await?))
}

async fn guest_door(
    State(messages): State<Messages>,
    home: FromHome,
    Path(chat): Path<Uuid>,
    Body(By { by, .. }): Body<By<()>>,
) -> Answer<Json<GuestDoor>> {
    speaks_for(&home, by.address)?;
    messages.require_kept_here(chat).await?;
    Ok(Json(messages.guest_door(by, chat).await?))
}
