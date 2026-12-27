//! Where people are who share it. The hub cannot open any of it but what is for its own AI, and it keeps only the newest position of each share, in
//! memory. So there is nothing to find on its disk or in a backup, and nobody can work out where somebody has been.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use hub_live::To;
use hub_protocol::{
    Bytes,
    chats::{Address, NewPosition, POSITIONS, Sealed, SealedPosition},
};
use jiff::Timestamp;
use parking_lot::{Mutex, MutexGuard};
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender, hub_key};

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
    pub from: Address,
    /// Everybody who is in the chat right now.
    pub members: HashSet<Address>,
    pub sealed: Sealed,
}

impl Messages {
    fn kept(&self) -> MutexGuard<'_, HashMap<(Uuid, Uuid), Kept>> {
        self.0.positions.lock()
    }

    pub(crate) fn forget_old_positions(&self) {
        let now = Timestamp::now();
        self.kept().retain(|_, kept| kept.until > now);
    }

    /// The newest position of every share in the chats of this person.
    pub async fn positions(&self, me: Sender) -> Result<Vec<SealedPosition>> {
        let members: Vec<(Uuid, Vec<u8>, Uuid)> = sqlx::query_as(
            "select chat, home, account from members
             where chat in (select chat from members where home = $1 and account = $2)",
        )
        .bind(&me.address.home.0[..])
        .bind(me.address.account)
        .fetch_all(&self.0.pool)
        .await?;
        let locked = self.locked(me.address, None).await?;
        let members = members.into_iter().filter(|(chat, ..)| !locked.contains(chat));
        let members: HashSet<(Uuid, Address)> =
            members.map(|(chat, home, account)| (chat, Address { home: hub_key(home), account })).collect();
        self.forget_old_positions();
        let kept = self.kept();
        let there = kept.iter().filter(|((chat, _), kept)| members.contains(&(*chat, kept.from.address)));
        let positions =
            there.filter_map(|(&(chat, share), kept)| Some(SealedPosition { chat, share, data: kept.data.clone()? }));
        Ok(positions.collect())
    }

    /// The newest position of every share that includes the AI.
    pub async fn positions_for_ai(&self) -> Result<Vec<PositionForAi>> {
        self.forget_old_positions();
        let sealed: Vec<(Uuid, Uuid, Address, Sealed)> = {
            let kept = self.kept();
            let for_ai = kept.iter().filter_map(|(id, kept)| Some((id, kept, kept.for_ai.clone()?)));
            for_ai.map(|(&(chat, share), kept, sealed)| (chat, share, kept.from.address, sealed)).collect()
        };
        let chats: Vec<Uuid> = sealed.iter().map(|(chat, ..)| *chat).collect();
        let rows: Vec<(Uuid, Vec<u8>, Uuid)> =
            sqlx::query_as("select chat, home, account from members where chat = any($1)")
                .bind(chats)
                .fetch_all(&self.0.pool)
                .await?;
        let mut members: HashMap<Uuid, HashSet<Address>> = HashMap::new();
        for (chat, home, account) in rows {
            members.entry(chat).or_default().insert(Address { home: hub_key(home), account });
        }
        let positions = sealed.into_iter().map(|(chat, share, from, sealed)| {
            let members = members.get(&chat).cloned().unwrap_or_default();
            PositionForAi { chat, share, from, members, sealed }
        });
        Ok(positions.filter(|position| position.members.contains(&position.from)).collect())
    }

    /// The people in the chat hear of it, and the AI, which may not be in it.
    async fn tell_positions(&self, chat: Uuid) -> Result<()> {
        let ai: Option<Uuid> =
            sqlx::query_scalar("select account from identities where is_ai").fetch_optional(&self.0.pool).await?;
        if let Some(ai) = ai {
            self.0.live.tell(To::User(ai), POSITIONS);
        }
        self.tell_here(chat, POSITIONS).await
    }

    pub(crate) async fn keep_position(
        &self,
        me: Sender,
        chat: Uuid,
        share: Uuid,
        position: &NewPosition,
    ) -> Result<()> {
        let for_ai = position.for_ai.as_ref();
        let is_large = |sealed: &Sealed| sealed.keys.len() > 1 || sealed.data.0.len() > LARGEST;
        if position.data.0.len() > LARGEST || for_ai.is_some_and(is_large) {
            return Err(MessagesError::bad("That is too large for a position"));
        }
        if self.epoch(me, chat).await? != position.epoch {
            // Somebody may have left, who has the key to this position.
            return Err(MessagesError::Conflict);
        }
        self.forget_old_positions();
        {
            let latest = Timestamp::now() + KEEP;
            let until = position.until.map_or(latest, |until| until.min(latest));
            let mut kept = self.kept();
            match kept.get(&(chat, share)) {
                Some(known) if known.from != me => {
                    return Err(MessagesError::bad("This belongs to someone else"));
                }
                Some(Kept { data: None, .. }) => return Err(MessagesError::NotFound),
                Some(_) => {}
                None if kept.values().filter(|kept| kept.from.address == me.address).count() >= MOST => {
                    return Err(MessagesError::bad("You're already sharing your location with too many people"));
                }
                None => {}
            }
            let (data, for_ai) = (Some(position.data.clone()), position.for_ai.clone());
            kept.insert((chat, share), Kept { from: me, data, for_ai, until });
        }
        self.tell_positions(chat).await
    }

    pub(crate) async fn forget_position(&self, me: Sender, chat: Uuid, share: Uuid) -> Result<()> {
        {
            let mut kept = self.kept();
            match kept.get_mut(&(chat, share)).filter(|kept| kept.from.address == me.address) {
                Some(kept) => (kept.data, kept.for_ai, kept.until) = (None, None, Timestamp::now() + KEEP),
                None => return Err(MessagesError::NotFound),
            }
        }
        self.tell_positions(chat).await
    }
}
