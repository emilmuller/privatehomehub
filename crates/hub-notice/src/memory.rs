//! What each part said last, for the moments in which it cannot answer.
//!
//! Without this, cards would vanish from somebody's day whenever a part of the hub has trouble for a moment, and come back
//! soon after, with everything around them moving up and down.
//!
//! It is only good for as long as nothing has changed that they can see. Otherwise it could still show the name of
//! something that is private by now. Nobody knows what a part looks at, so everything counts.

use std::collections::HashMap;

use hub_live::{Live, Moment};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use uuid::Uuid;

use crate::Asked;

/// Older than this, it is more likely to be wrong than of use.
const KEPT: SignedDuration = SignedDuration::from_mins(5);

/// Tables that the hub writes to because somebody looks at Home. What a part says never comes from there.
const LOOKS: &[&str] = &["home_pages", "home_looks", "home_opened"];

/// Gone when the hub stops.
pub struct Memory<T> {
    live: Live,
    /// Under the account that asked, because everybody sees something else.
    said: Mutex<HashMap<(Uuid, &'static str), Said<T>>>,
}

struct Said<T> {
    what: Vec<T>,
    at: Timestamp,
    during: Moment,
}

impl<T: Clone> Memory<T> {
    pub fn new(live: Live) -> Self {
        Self { live, said: Mutex::default() }
    }

    /// Has to be taken before the parts are asked. What changes while they look may not be in their answers.
    pub fn moment(&self, asked: &Asked) -> Moment {
        self.live.moment(asked.user, Some(asked.person), LOOKS)
    }

    pub fn keep(&self, asked: &Asked, part: &'static str, during: Moment, what: &[T]) {
        self.said.lock().insert((asked.user, part), Said { what: what.to_vec(), at: asked.now, during });
    }

    /// What this part said last to the same person, or nothing if that may not be true any more. `None` once it has had
    /// trouble for too long.
    pub fn last(&self, asked: &Asked, part: &'static str) -> Option<Vec<T>> {
        let now = self.moment(asked);
        let mut said = self.said.lock();
        // If it has never answered, the time counts from its first trouble.
        let said = said.entry((asked.user, part)).or_insert(Said { what: vec![], at: asked.now, during: now });
        if said.during != now {
            said.what.clear();
        }
        (asked.now.duration_since(said.at) < KEPT).then(|| said.what.clone())
    }

    /// Only these are still the matter, so the others must not come back.
    pub fn retain(&self, asked: &Asked, part: &'static str, is_open: impl FnMut(&T) -> bool) {
        if let Some(said) = self.said.lock().get_mut(&(asked.user, part)) {
            said.what.retain(is_open);
        }
    }
}
