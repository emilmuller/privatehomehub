//! What only matters at this moment, for people of other homes: that somebody calls, writes or moves. It goes out at
//! once and in order. Late is worse than lost, so nothing waits for a hub that is away.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use hub_homes::Parcel;
use hub_protocol::{HubKey, chats::*};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender};

/// Nobody wants to hear it any more after this long.
const TOO_LATE: Duration = Duration::from_secs(5);
/// What waits for one hub at most.
const MOST: usize = 500;
/// As JSON, for what this version cannot look into.
const LARGEST_UNKNOWN: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Now {
    Writing,
    Signal(NewSignal),
    Position {
        share: Uuid,
        position: NewPosition,
    },
    PositionEnds {
        share: Uuid,
    },
    /// Something from a newer version. Others in the chat may know what it is, so it is passed on.
    #[serde(untagged)]
    Unknown(Value),
}

impl Now {
    /// The newer one of these makes the older one useless.
    fn replaces(&self, older: &Self) -> bool {
        match (self, older) {
            (Self::Writing, Self::Writing) => true,
            (Self::Signal(new), Self::Signal(old)) => new.about.is_some() && new.about == old.about,
            (Self::Position { share, .. } | Self::PositionEnds { share }, Self::Position { share: old, .. }) => {
                share == old
            }
            _ => false,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Waiting {
    #[serde(skip)]
    since: Instant,
    #[serde(skip)]
    chat: Uuid,
    by: Sender,
    what: Now,
}

/// What is on its way to each home. There is an entry for as long as somebody brings it there.
pub(crate) type Queues = Mutex<HashMap<Uuid, VecDeque<Waiting>>>;

impl Messages {
    /// Says something to the other hubs with somebody in a chat: to the keeper, who passes it on, or as the keeper to
    /// all the others. `from` knows it already.
    async fn pass_on(&self, by: Sender, chat: Uuid, what: Now, from: Option<HubKey>) -> Result<()> {
        if let Some(keeper) = self.keeper(chat).await? {
            // It came from there if it is not from here.
            if from.is_none() {
                self.queue(keeper, by, chat, what);
            }
            return Ok(());
        }
        let homes: HashSet<HubKey> = self.members(chat).await?.into_iter().map(|who| who.home).collect();
        let homes = self.0.homes.connected().into_iter().filter(|home| homes.contains(&home.key));
        for home in homes.filter(|home| Some(home.key) != from) {
            self.queue(home.id, by, chat, what.clone());
        }
        Ok(())
    }

    fn queue(&self, home: Uuid, by: Sender, chat: Uuid, what: Now) {
        if !self.0.homes.is_here(home) {
            return;
        }
        let mut queues = self.0.between.queues.lock().unwrap_or_else(PoisonError::into_inner);
        let is_busy = queues.contains_key(&home);
        let queue = queues.entry(home).or_default();
        queue.retain(|old| (old.by, old.chat) != (by, chat) || !what.replaces(&old.what));
        if queue.len() < MOST {
            queue.push_back(Waiting { since: Instant::now(), chat, by, what });
        }
        if !is_busy {
            let this = self.clone();
            tokio::spawn(async move { this.bring(home).await });
        }
    }

    async fn bring(&self, home: Uuid) {
        loop {
            let next = {
                let mut queues = self.0.between.queues.lock().unwrap_or_else(PoisonError::into_inner);
                match queues.get_mut(&home).and_then(VecDeque::pop_front) {
                    Some(next) => next,
                    None => return drop(queues.remove(&home)),
                }
            };
            if next.since.elapsed() > TOO_LATE {
                continue;
            }
            let path = format!("/chats/{}/now", next.chat);
            if let Err(error) = self.0.homes.post::<()>(home, &path, &next).await {
                tracing::debug!("Another home did not hear something in time: {error}");
            }
        }
    }

    /// For what an app here says in a chat that another hub keeps. That hub decides whether it fits what the chat is
    /// like. Answers whether there was somebody to ask.
    pub(crate) async fn ask_keeper(&self, by: Sender, chat: Uuid, what: &Now) -> Result<bool> {
        #[derive(Serialize)]
        struct By<'a> {
            by: Sender,
            what: &'a Now,
        }
        let Some(keeper) = self.keeper(chat).await? else { return Ok(false) };
        let answer = self.0.homes.post::<()>(keeper, &format!("/chats/{chat}/now"), &By { by, what }).await;
        match answer.map_err(MessagesError::from) {
            Err(MessagesError::Conflict) => {
                self.catch_up(keeper, chat).await?;
                Err(MessagesError::Conflict)
            }
            other => other.map(|()| true),
        }
    }

    /// Another hub passes something on for somebody who does not live here.
    pub(crate) async fn hear_now(&self, from: HubKey, by: Sender, chat: Uuid, what: Now) -> Result<()> {
        if let Some(keeper) = self.keeper(chat).await?
            && let Now::Signal(NewSignal { epoch, .. }) = &what
            && !self.is_up_to(chat, *epoch).await?
        {
            // The apps need the letters in between to open it.
            self.catch_up(keeper, chat).await?;
        }
        match &what {
            Now::Writing => {
                self.require_member(by, chat).await?;
                self.tell_here(chat, &Writing { chat, address: by.address }.topic()).await?;
            }
            Now::Signal(signal) => self.keep_signal(by, chat, signal).await?,
            Now::Position { share, position } => {
                let position = NewPosition { for_ai: None, ..position.clone() };
                self.keep_position(by, chat, *share, &position).await?;
            }
            Now::PositionEnds { share } => self.forget_position(by, chat, *share).await?,
            Now::Unknown(what) => {
                self.require_member(by, chat).await?;
                if what.to_string().len() > LARGEST_UNKNOWN {
                    return Err(MessagesError::bad("This is too large"));
                }
            }
        }
        self.pass_on(by, chat, what, Some(from)).await
    }

    async fn is_up_to(&self, chat: Uuid, epoch: u64) -> Result<bool> {
        let is_up_to = sqlx::query_scalar("select exists (select from chats where id = $1 and epoch >= $2)");
        Ok(is_up_to.bind(chat).bind(epoch as i64).fetch_one(&self.0.pool).await?)
    }

    // What apps here say

    pub async fn writing(&self, me: Sender, chat: Uuid) -> Result<()> {
        self.require_member(me, chat).await?;
        self.tell_here(chat, &Writing { chat, address: me.address }.topic()).await?;
        self.pass_on(me, chat, Now::Writing, None).await
    }

    pub async fn signal(&self, me: Sender, chat: Uuid, new: &NewSignal) -> Result<()> {
        // The keeper goes first, because it knows whether somebody has just left.
        self.require_member(me, chat).await?;
        let what = Now::Signal(new.clone());
        let is_passed_on = self.ask_keeper(me, chat, &what).await?;
        self.keep_signal(me, chat, new).await?;
        if !is_passed_on { self.pass_on(me, chat, what, None).await } else { Ok(()) }
    }

    pub async fn put_position(&self, me: Sender, chat: Uuid, share: Uuid, position: &NewPosition) -> Result<()> {
        self.require_member(me, chat).await?;
        // What is for the AI of this home stays here.
        let what = Now::Position { share, position: NewPosition { for_ai: None, ..position.clone() } };
        let is_passed_on = self.ask_keeper(me, chat, &what).await?;
        self.keep_position(me, chat, share, position).await?;
        if !is_passed_on {
            self.pass_on(me, chat, what, None).await?;
        }
        self.note_sent(me, chat, Parcel::Location);
        Ok(())
    }

    /// Any device of the person who shares can end it.
    pub async fn end_position(&self, me: Sender, chat: Uuid, share: Uuid) -> Result<()> {
        self.forget_position(me, chat, share).await?;
        // The letter that says so ends it everywhere, whether this arrives or not.
        self.pass_on(me, chat, Now::PositionEnds { share }, None).await
    }
}
