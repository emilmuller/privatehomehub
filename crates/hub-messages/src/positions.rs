//! Where people are who share it. The hub cannot open any of it but what is for its own AI, and it keeps only the newest position of each share, in
//! memory. So there is nothing to find on its disk or in a backup, and nobody can work out where somebody has been.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use hub_protocol::{
    Bytes,
    chats::{NewPosition, POSITIONS, Sealed, SealedPosition},
};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender};

/// After this long without news, nobody wants to know any more.
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);
/// A position with its signature, and room for a longer one.
const LARGEST: usize = 16 * 1024;
/// How many shares one person can have at the same time.
const MOST: usize = 50;

/// By chat and share.
pub(crate) type Positions = Mutex<HashMap<(Uuid, Uuid), Kept>>;

pub(crate) struct Kept {
    from: Sender,
    /// `None` once the share has ended, so that a position that comes late does not bring it back.
    data: Option<Bytes>,
    for_ai: Option<Sealed>,
    until: Timestamp,
}

/// A position that the AI of this home may know.
#[derive(Debug, Clone)]
pub struct PositionForAi {
    pub chat: Uuid,
    pub share: Uuid,
    /// The account it is from.
    pub from: Uuid,
    /// Everybody who is in the chat right now.
    pub members: HashSet<Uuid>,
    pub sealed: Sealed,
}

impl Messages {
    fn kept(&self) -> MutexGuard<'_, HashMap<(Uuid, Uuid), Kept>> {
        self.0.positions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn forget_old_positions(&self) {
        let now = Timestamp::now();
        self.kept().retain(|_, kept| kept.until > now);
    }

    /// The newest position of every share in the chats of this person.
    pub async fn positions(&self, me: Sender) -> Result<Vec<SealedPosition>> {
        let members: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "select chat, account from members where chat in (select chat from members where account = $1)",
        )
        .bind(me.account)
        .fetch_all(&self.0.pool)
        .await?;
        let members: HashSet<(Uuid, Uuid)> = members.into_iter().collect();
        self.forget_old_positions();
        let kept = self.kept();
        let there = kept.iter().filter(|((chat, _), kept)| members.contains(&(*chat, kept.from.account)));
        let positions =
            there.filter_map(|(&(chat, share), kept)| Some(SealedPosition { chat, share, data: kept.data.clone()? }));
        Ok(positions.collect())
    }

    /// The newest position of every share that includes the AI.
    pub async fn positions_for_ai(&self) -> Result<Vec<PositionForAi>> {
        self.forget_old_positions();
        let sealed: Vec<(Uuid, Uuid, Uuid, Sealed)> = {
            let kept = self.kept();
            let for_ai = kept.iter().filter_map(|(id, kept)| Some((id, kept, kept.for_ai.clone()?)));
            for_ai.map(|(&(chat, share), kept, sealed)| (chat, share, kept.from.account, sealed)).collect()
        };
        let chats: Vec<Uuid> = sealed.iter().map(|(chat, ..)| *chat).collect();
        let rows: Vec<(Uuid, Uuid)> = sqlx::query_as("select chat, account from members where chat = any($1)")
            .bind(chats)
            .fetch_all(&self.0.pool)
            .await?;
        let mut members: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
        for (chat, account) in rows {
            members.entry(chat).or_default().insert(account);
        }
        let positions = sealed.into_iter().map(|(chat, share, from, sealed)| {
            let members = members.get(&chat).cloned().unwrap_or_default();
            PositionForAi { chat, share, from, members, sealed }
        });
        Ok(positions.filter(|position| position.members.contains(&position.from)).collect())
    }

    /// The people in the chat hear of it, and the AI, which may not be in it.
    async fn tell_positions(&self, chat: Uuid) -> Result<()> {
        let accounts: Vec<Uuid> = sqlx::query_scalar(
            "select account from members where chat = $1 union select account from identities where is_ai",
        )
        .bind(chat)
        .fetch_all(&self.0.pool)
        .await?;
        self.tell(accounts, POSITIONS);
        Ok(())
    }

    pub async fn put_position(&self, me: Sender, chat: Uuid, share: Uuid, position: &NewPosition) -> Result<()> {
        let for_ai = position.for_ai.as_ref();
        let is_large = |sealed: &Sealed| sealed.keys.len() > 1 || sealed.data.0.len() > LARGEST;
        if position.data.0.len() > LARGEST || for_ai.is_some_and(is_large) {
            return Err(MessagesError::BadRequest("That is too large for a position"));
        }
        let epoch: Option<i64> = sqlx::query_scalar(
            "select epoch from chats c where id = $1
                 and exists (select from members m where m.chat = c.id and m.account = $2)",
        )
        .bind(chat)
        .bind(me.account)
        .fetch_optional(&self.0.pool)
        .await?;
        if epoch.ok_or(MessagesError::NotFound)? as u64 != position.epoch {
            // Somebody may have left, who has the key to this position.
            return Err(MessagesError::Conflict);
        }
        self.forget_old_positions();
        {
            let latest = Timestamp::now() + KEEP;
            let until = position.until.map_or(latest, |until| until.min(latest));
            let mut kept = self.kept();
            match kept.get(&(chat, share)) {
                Some(known) if known.from.account != me.account || known.from.device != me.device => {
                    return Err(MessagesError::BadRequest("This is somebody else's"));
                }
                Some(Kept { data: None, .. }) => return Err(MessagesError::NotFound),
                Some(_) => {}
                None if kept.values().filter(|kept| kept.from.account == me.account).count() >= MOST => {
                    return Err(MessagesError::BadRequest("Too many people know already where you are"));
                }
                None => {}
            }
            let (data, for_ai) = (Some(position.data.clone()), position.for_ai.clone());
            kept.insert((chat, share), Kept { from: me, data, for_ai, until });
        }
        self.tell_positions(chat).await
    }

    /// Any device of the person who shares can end it.
    pub async fn end_position(&self, me: Sender, chat: Uuid, share: Uuid) -> Result<()> {
        {
            let mut kept = self.kept();
            match kept.get_mut(&(chat, share)).filter(|kept| kept.from.account == me.account) {
                Some(kept) => (kept.data, kept.for_ai, kept.until) = (None, None, Timestamp::now() + KEEP),
                None => return Err(MessagesError::NotFound),
            }
        }
        self.tell_positions(chat).await
    }
}
