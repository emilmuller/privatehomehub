//! What each part said last, for the moments in which it cannot answer.
//!
//! While a restore point is made, nobody reaches the home database for some seconds. Without this, cards would vanish
//! from somebody's day and come back a moment later, and everything around them would move up and down.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use hub_protocol::notices::Notice;
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::Asked;

/// Older than this, it is more likely to be wrong than of use.
const KEPT: SignedDuration = SignedDuration::from_mins(5);

/// Cheap to clone, and gone when the hub stops.
#[derive(Clone, Default)]
pub struct Memory(Arc<Mutex<Everybody>>);

#[derive(Default)]
struct Everybody {
    /// Under the account that asked, because everybody sees something else.
    said: HashMap<(Uuid, &'static str), Said>,
    /// The accounts whose apps are about to be told to look again.
    waiting: HashSet<Uuid>,
}

struct Said {
    notices: Vec<Notice>,
    at: Timestamp,
}

impl Memory {
    fn everybody(&self) -> MutexGuard<'_, Everybody> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn keep(&self, asked: &Asked, part: &'static str, notices: &[Notice]) {
        let said = Said { notices: notices.to_vec(), at: asked.now };
        self.everybody().said.insert((asked.user, part), said);
    }

    /// What this part said last to the same person. There is nothing once it has had trouble for too long.
    pub fn last(&self, asked: &Asked, part: &'static str) -> Option<Vec<Notice>> {
        let mut everybody = self.everybody();
        // If it has never answered, the time counts from its first trouble.
        let said = everybody.said.entry((asked.user, part)).or_insert(Said { notices: vec![], at: asked.now });
        (asked.now.duration_since(said.at) < KEPT).then(|| said.notices.clone())
    }

    /// This one is no longer the matter, so it must not come back.
    pub fn settled(&self, asked: &Asked, part: &'static str, id: &str) {
        if let Some(said) = self.everybody().said.get_mut(&(asked.user, part)) {
            said.notices.retain(|notice| notice.id != id);
        }
    }

    /// Whether nobody has begun to wait for this account. Whoever does ends it with [`waited`](Self::waited).
    pub fn begin_to_wait(&self, user: Uuid) -> bool {
        self.everybody().waiting.insert(user)
    }

    pub fn waited(&self, user: Uuid) {
        self.everybody().waiting.remove(&user);
    }
}
