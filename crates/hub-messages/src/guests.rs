//! Links with which people without an account join the calls of a chat, and the guests who opened one. This only decides
//! who may do what. `hub-guests` talks to the browsers of the guests.
//!
//! Like the calls, links are on the hub that keeps the chat. Other homes ask it.

use std::collections::HashMap;

use hub_guests::Link;
use hub_meet::sealed::Key;
use hub_protocol::{
    Bytes,
    meet::{Decision, GUESTS, Guest, GuestDoor, NewGuestLink},
};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedReceiver;
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender, between::By};

/// Whoever opens an old link within this time learns that it has expired.
const KEEP_DAYS: i32 = 30;
/// How many links of one chat can work at the same time, and how often one can open.
const MOST: usize = 100;
const MOST_TIMES: usize = 500;
/// A card is a title and a name.
const LARGEST_CARD: usize = 4 * 1024;
/// The key of a call and who is in it.
const LARGEST_ROOM: usize = 64 * 1024;

/// What somebody in a chat wants to do about guests.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestWish {
    /// Only wants to know who is there.
    Look,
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
}

impl Messages {
    /// What a device needs to make a link for a chat.
    pub async fn guest_door(&self, me: Sender, chat: Uuid) -> Result<GuestDoor> {
        self.require_member(me, chat).await?;
        if let Some(keeper) = self.keeper(chat).await? {
            let path = format!("/chats/{chat}/guests/door");
            return Ok(self.0.homes.post(keeper, &path, &By { by: me, what: () }).await?);
        }
        let relay = self.0.guests.relay().await;
        let relay = relay.ok_or(MessagesError::bad("The hub isn't connected to the internet"))?;
        Ok(GuestDoor { page: self.0.guest_page.clone(), key: self.0.guests.key().to_vec().into(), relay })
    }

    /// Does what somebody wants, and returns the guests of the chat after it.
    pub async fn with_guests(&self, me: Sender, chat: Uuid, wish: GuestWish) -> Result<Vec<Guest>> {
        self.require_member(me, chat).await?;
        if let Some(keeper) = self.keeper(chat).await? {
            let path = format!("/chats/{chat}/guests");
            return Ok(self.0.homes.post(keeper, &path, &By { by: me, what: wish }).await?);
        }
        let is_done = match wish {
            GuestWish::Look => true,
            GuestWish::Link(link) => {
                self.keep_link(chat, &link).await?;
                true
            }
            GuestWish::Revoke(link) => self.revoke_link(chat, link).await?,
            GuestWish::Decide { guest, decision } => self.0.guests.decide(chat, guest, decision),
            GuestWish::Tell { room, .. } if room.0.len() > LARGEST_ROOM => {
                return Err(MessagesError::bad("That is too large"));
            }
            GuestWish::Tell { guest, room } => self.0.guests.tell(chat, guest, room),
        };
        if is_done { Ok(self.0.guests.of(chat)) } else { Err(MessagesError::NotFound) }
    }

    async fn keep_link(&self, chat: Uuid, link: &NewGuestLink) -> Result<()> {
        let NewGuestLink { id, key, card, relay, times } = link;
        if key.0.len() != 32 || card.0.len() > LARGEST_CARD || times.len() > MOST_TIMES || !self.0.guests.uses(relay) {
            return Err(MessagesError::bad("That is not a meeting link"));
        }
        let mut tx = self.0.pool.begin().await?;
        let others: i64 = sqlx::query_scalar(
            "select count(*) from guest_links l where chat = $1 and id <> $2
                 and exists (select from guest_link_times t where t.link = l.id and t.closes > now())",
        )
        .bind(chat)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if others >= MOST as i64 {
            return Err(MessagesError::bad("This chat has too many meeting links"));
        }
        // Nobody can take over the link of another chat.
        let kept = sqlx::query(
            "insert into guest_links (id, chat, key, card, relay) values ($1, $2, $3, $4, $5)
             on conflict (id) do update set key = $3, card = $4, relay = $5 where guest_links.chat = $2",
        )
        .bind(id)
        .bind(chat)
        .bind(&key.0)
        .bind(&card.0)
        .bind(relay)
        .execute(&mut *tx)
        .await?;
        if kept.rows_affected() == 0 {
            return Err(MessagesError::Conflict);
        }
        sqlx::query("delete from guest_link_times where link = $1").bind(id).execute(&mut *tx).await?;
        for time in times.iter().filter(|time| time.opens < time.closes) {
            sqlx::query(
                "insert into guest_link_times (link, opens, closes) values ($1, $2, $3) on conflict do nothing",
            )
            .bind(id)
            .bind(time.opens.to_sqlx())
            .bind(time.closes.to_sqlx())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.renew_links().await
    }

    /// The link stays for a while without any time, so that whoever opens it learns that it does not work any more.
    async fn revoke_link(&self, chat: Uuid, link: Uuid) -> Result<bool> {
        let revoked = sqlx::query(
            "with gone as (delete from guest_link_times where link = $2)
             update guest_links set at = now() where chat = $1 and id = $2",
        );
        let revoked = revoked.bind(chat).bind(link).execute(&self.0.pool).await?.rows_affected() > 0;
        self.renew_links().await?;
        Ok(revoked)
    }

    /// Tells the part that talks to guests which links there are.
    pub(crate) async fn renew_links(&self) -> Result<()> {
        // Two at once could tell it about the older ones last.
        let _one_at_a_time = self.0.renewing_links.lock().await;
        sqlx::query(
            "delete from guest_links l where at < now() - make_interval(days => $1) and not exists (
                 select from guest_link_times t where t.link = l.id and t.closes > now() - make_interval(days => $1))",
        )
        .bind(KEEP_DAYS)
        .execute(&self.0.pool)
        .await?;
        let times: Vec<(Uuid, SqlTimestamp, SqlTimestamp)> =
            sqlx::query_as("select link, opens, closes from guest_link_times order by opens")
                .fetch_all(&self.0.pool)
                .await?;
        let mut by_link: HashMap<Uuid, Vec<(i64, i64)>> = HashMap::new();
        for (link, opens, closes) in times {
            by_link.entry(link).or_default().push((opens.to_jiff().as_second(), closes.to_jiff().as_second()));
        }
        let links: Vec<(Uuid, Uuid, Vec<u8>, Vec<u8>, String)> =
            sqlx::query_as("select id, chat, key, card, relay from guest_links").fetch_all(&self.0.pool).await?;
        let links = links.into_iter().filter_map(|(id, chat, key, card, relay)| {
            let times = by_link.remove(&id).unwrap_or_default();
            Some(Link { id, chat, key: Key::read(&key.into())?, card: card.into(), relay, times })
        });
        self.0.guests.keep(links.collect());
        Ok(())
    }

    /// Tells the members of a chat whenever one of its guests comes, goes or says something new.
    pub(crate) async fn follow_guests(self, mut changed: UnboundedReceiver<Uuid>) {
        while let Some(chat) = changed.recv().await {
            if let Err(error) = self.tell_chat_and_homes(chat, GUESTS).await {
                tracing::warn!("Nobody hears of a guest: {error}");
            }
        }
    }
}
