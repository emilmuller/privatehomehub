//! Links with which people without an account join the calls of a chat, and the guests who opened one. This only decides
//! who may do what. `hub-guests` talks to the browsers of the guests.
//!
//! Like the calls, links are on the hub that keeps the chat. Other homes ask it.

use std::collections::{HashMap, HashSet};

use axum::Router;
use hub_guests::{Link, Works};
use hub_homes::FromHome;
use hub_meet::sealed::Key;
use hub_protocol::{
    Bytes, HubKey,
    meet::{Decision, GUESTS, Guest, GuestDoor, MeetingTime, NewGuestLink},
};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    Messages, MessagesError, Result, Sender,
    between::{By, MOST_PEOPLE},
};

/// Whoever opens an old link within this time learns that it has expired.
const KEEP_DAYS: i32 = 30;
/// How many links of one chat can work at the same time.
const MOST: usize = 100;
/// A card is a title and a name.
const LARGEST_CARD: usize = 4 * 1024;
/// The key of a call and who is in it.
const LARGEST_ROOM: usize = 64 * 1024;

type LinkRow = (Uuid, Uuid, Vec<u8>, Vec<u8>, Option<SqlTimestamp>);

/// What somebody in a chat wants to do about guests.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestWish {
    /// Makes a link work, or changes when it does.
    Link(NewGuestLink),
    Revoke(Uuid),
    Decide {
        guest: Uuid,
        decision: Decision,
    },
    /// Gives a guest what they need to know about the call. Nobody else can open it.
    Tell {
        guest: Uuid,
        room: Bytes,
    },
    /// Something that only newer versions can do.
    #[serde(untagged)]
    Unknown(Value),
}

impl Messages {
    /// The page for people who open a link, and where it connects.
    pub fn for_guests(&self) -> Router {
        self.0.guests.router()
    }

    /// What a device needs to make a link for a chat.
    pub async fn guest_door(&self, me: Sender, chat: Uuid) -> Result<GuestDoor> {
        self.require_member(me, chat).await?;
        if let Some(keeper) = self.keeper(chat).await? {
            let path = format!("/chats/{chat}/guests/door");
            return Ok(self.0.homes.post(keeper, &path, &By { by: me, what: () }).await?);
        }
        let page = self.0.web_address.of(hub_guests::PATH);
        let page = page.ok_or(MessagesError::bad(
            "Meeting links need a web address. An administrator can set one up in Settings > Your home.",
        ))?;
        Ok(GuestDoor { page })
    }

    /// Everybody who wants to join a chat of this person with a link, or did.
    pub async fn guests(&self, me: Sender) -> Result<Vec<Guest>> {
        let here = self.guests_here().into_iter().map(|guest| (self.0.key, guest));
        let mut guests: Vec<(HubKey, Guest)> = here.collect();
        {
            let far = self.0.far_guests.lock();
            for home in self.0.homes.connected() {
                guests.extend(far.get(&home.id).into_iter().flatten().map(|guest| (home.key, guest.clone())));
            }
        }
        if !guests.is_empty() {
            let chats = self.keepers(me).await?;
            guests.retain(|(keeper, guest)| chats.get(&guest.chat) == Some(keeper));
        }
        Ok(guests.into_iter().map(|(_, guest)| guest).collect())
    }

    fn guests_here(&self) -> Vec<Guest> {
        self.0.guests.chats().into_iter().flat_map(|chat| self.0.guests.of(chat)).collect()
    }

    /// Those that people of another home may let in.
    pub(crate) async fn guests_for(&self, home: &FromHome) -> Result<Vec<Guest>> {
        let mut guests = self.guests_here();
        if !guests.is_empty() {
            let theirs = self.visited(home).await?;
            guests.retain(|guest| theirs.iter().any(|(chat, _)| *chat == guest.chat));
        }
        Ok(guests)
    }

    /// Asks another home who is at the door there.
    pub(crate) async fn learn_guests(&self, home: Uuid) -> Result<()> {
        let guests: Vec<Guest> = self.0.homes.list(home, "/chats/guests", MOST_PEOPLE).await?;
        self.keep_guests(home, guests).await;
        Ok(())
    }

    /// Notes who is at the door of another home, which is nobody if it cannot be reached.
    pub(crate) async fn keep_guests(&self, home: Uuid, guests: Vec<Guest>) {
        let mut chats: HashSet<Uuid> = guests.iter().map(|guest| guest.chat).collect();
        let before = self.0.far_guests.lock().insert(home, guests);
        chats.extend(before.into_iter().flatten().map(|guest| guest.chat));
        for chat in chats {
            if let Err(error) = self.tell_here(chat, GUESTS).await {
                tracing::warn!("Nobody hears of a guest in another home: {error}");
            }
        }
    }

    /// Does what somebody in a chat wants.
    pub async fn with_guests(&self, me: Sender, chat: Uuid, wish: GuestWish) -> Result<()> {
        self.require_member(me, chat).await?;
        if matches!(wish, GuestWish::Link(_) | GuestWish::Decide { .. }) {
            self.may_invite_guests(me, chat).await?;
        }
        if let Some(keeper) = self.keeper(chat).await? {
            let path = format!("/chats/{chat}/guests");
            return Ok(self.0.homes.post(keeper, &path, &By { by: me, what: wish }).await?);
        }
        let is_done = match wish {
            GuestWish::Link(link) => {
                self.keep_link(chat, &link).await?;
                true
            }
            GuestWish::Revoke(link) => self.revoke_link(chat, link).await?,
            GuestWish::Decide { guest, decision } => self.0.guests.decide(chat, guest, decision),
            GuestWish::Tell { room, .. } if room.0.len() > LARGEST_ROOM => {
                return Err(MessagesError::bad("This is too large"));
            }
            GuestWish::Tell { guest, room } => self.0.guests.tell(chat, guest, room),
            GuestWish::Unknown(_) => return Err(MessagesError::NotSupported),
        };
        if is_done { Ok(()) } else { Err(MessagesError::NotFound) }
    }

    async fn keep_link(&self, chat: Uuid, link: &NewGuestLink) -> Result<()> {
        let NewGuestLink { id, key, card, until } = link;
        if key.0.len() != 32 || card.0.len() > LARGEST_CARD {
            return Err(MessagesError::bad("This isn't a meeting link"));
        }
        let others: i64 = sqlx::query_scalar(
            "select count(*) from guest_links where chat = $1 and id <> $2 and coalesce(until > now(), true)",
        )
        .bind(chat)
        .bind(id)
        .fetch_one(&self.0.pool)
        .await?;
        if others >= MOST as i64 {
            return Err(MessagesError::bad("This chat has too many meeting links"));
        }
        // Nobody can take over the link of another chat.
        let kept = sqlx::query(
            "insert into guest_links (id, chat, key, card, until) values ($1, $2, $3, $4, $5)
             on conflict (id) do update set key = $3, card = $4, until = $5 where guest_links.chat = $2",
        )
        .bind(id)
        .bind(chat)
        .bind(&key.0)
        .bind(&card.0)
        .bind(until.map(|until| until.to_sqlx()))
        .execute(&self.0.pool)
        .await?;
        if kept.rows_affected() == 0 {
            return Err(MessagesError::Conflict);
        }
        self.renew_links().await
    }

    /// Notes when the meetings are that somebody planned in the calendars of the family, or in the private ones of
    /// `whose`. Those are all there are: what is not among them was cancelled.
    pub async fn plan_meetings(&self, whose: Option<Uuid>, meetings: &[(Uuid, Vec<MeetingTime>)]) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        let whose = whose.unwrap_or_default();
        sqlx::query("delete from meetings where whose = $1").bind(whose).execute(&mut *tx).await?;
        for (chat, times) in meetings {
            let (starts, ends): (Vec<SqlTimestamp>, Vec<SqlTimestamp>) =
                times.iter().map(|time| (time.starts.to_sqlx(), time.ends.to_sqlx())).unzip();
            sqlx::query(
                "insert into meetings (chat, whose, starts, ends)
                 select $1, $2, t.starts, t.ends from unnest($3::timestamptz[], $4::timestamptz[]) t(starts, ends)
                 on conflict do nothing",
            )
            .bind(chat)
            .bind(whose)
            .bind(starts)
            .bind(ends)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.renew_links().await
    }

    /// The link stays for a while, so that whoever opens it learns that it does not work any more.
    async fn revoke_link(&self, chat: Uuid, link: Uuid) -> Result<bool> {
        let revoked = sqlx::query("update guest_links set until = least(until, now()) where chat = $1 and id = $2");
        let revoked = revoked.bind(chat).bind(link).execute(&self.0.pool).await?.rows_affected() > 0;
        self.renew_links().await?;
        Ok(revoked)
    }

    /// Tells the part that talks to guests which links there are.
    pub(crate) async fn renew_links(&self) -> Result<()> {
        // Two at once could tell it about the older ones last.
        let _one_at_a_time = self.0.renewing_links.lock().await;
        sqlx::query("delete from guest_links where until < now() - make_interval(days => $1)")
            .bind(KEEP_DAYS)
            .execute(&self.0.pool)
            .await?;
        let times: Vec<(Uuid, SqlTimestamp, SqlTimestamp)> =
            sqlx::query_as("select chat, starts, ends from meetings order by starts").fetch_all(&self.0.pool).await?;
        let mut meetings: HashMap<Uuid, Vec<(i64, i64)>> = HashMap::new();
        for (chat, starts, ends) in times {
            meetings.entry(chat).or_default().push((starts.to_jiff().as_second(), ends.to_jiff().as_second()));
        }
        let links: Vec<LinkRow> =
            sqlx::query_as("select id, chat, key, card, until from guest_links").fetch_all(&self.0.pool).await?;
        let links = links.into_iter().filter_map(|(id, chat, key, card, until)| {
            let works = match until {
                Some(until) => Works::Until(until.to_jiff().as_second()),
                None => Works::AtMeetings(meetings.get(&chat).cloned().unwrap_or_default()),
            };
            Some(Link { id, chat, key: Key::read(&key.into())?, card: card.into(), works })
        });
        self.0.guests.keep(links.collect());
        Ok(())
    }

    /// Tells the members of a chat whenever one of its guests comes, goes or says something new.
    pub(crate) async fn follow_guests(self) {
        let mut changed = self.0.changed_guests.lock().await;
        while let Some(chat) = changed.recv().await {
            if let Err(error) = self.tell_chat_and_homes(chat, GUESTS).await {
                tracing::warn!("Nobody hears of a guest: {error}");
            }
        }
    }
}
