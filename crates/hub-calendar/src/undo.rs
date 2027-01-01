//! Taking back a change to events.
//!
//! What the database said before is kept in memory for some minutes: long enough for "oh no", and nothing of what
//! somebody deleted stays around for longer than that.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_protocol::Audience;
use parking_lot::Mutex;
use uuid::Uuid;

use crate::{CalendarError, Calendars, Result, Viewer, guests::Coming, linked::Attached, store::Back};

const KEPT: Duration = Duration::from_secs(10 * 60);

/// Per person. Nobody makes more changes than this and wants the first one back.
const MOST: usize = 50;

struct Undo {
    at: Instant,
    id: Uuid,
    what: TakesBack,
}

/// What it takes to take a change back.
pub(crate) struct TakesBack {
    pub audience: Audience,
    pub back: Vec<Back>,
    /// Who had the events before, if others have them now, and what is to do there.
    pub before: Option<(Audience, Vec<Back>)>,
    pub guests: Option<Coming>,
    /// What attaches it again, and the other way around.
    pub attached: Attached,
}

/// By account, so that nobody can bring back what somebody else deleted, or learn about it.
#[derive(Clone, Default)]
pub(crate) struct Undos(Arc<Mutex<HashMap<Uuid, Vec<Undo>>>>);

impl Undos {
    /// Without an id, nobody will ask for it.
    pub fn keep(&self, user: Uuid, id: Option<Uuid>, what: TakesBack) {
        let mut all = self.0.lock();
        all.retain(|_, undos| {
            undos.retain(|undo| undo.at.elapsed() < KEPT);
            !undos.is_empty()
        });
        let Some(id) = id else { return };
        let undos = all.entry(user).or_default();
        if undos.len() >= MOST {
            undos.remove(0);
        }
        undos.push(Undo { at: Instant::now(), id, what });
    }

    fn take(&self, user: Uuid, id: Uuid) -> Option<Undo> {
        let mut all = self.0.lock();
        let undos = all.get_mut(&user)?;
        let index = undos.iter().position(|undo| undo.id == id && undo.at.elapsed() < KEPT)?;
        Some(undos.remove(index))
    }
}

impl Calendars {
    /// Takes back a change, unless somebody changed the same events since.
    pub async fn undo(&self, viewer: Viewer, id: Uuid) -> Result<()> {
        let stores = self.stores(viewer).await?;
        let undo = self.undos.take(viewer.user, id).ok_or(CalendarError::NotFound)?.what;
        let store = stores.of(undo.audience)?;
        match undo.before {
            Some((before, theirs)) => store.hand_back(undo.back, stores.of(before)?, theirs).await?,
            None => store.go_back(undo.back).await?,
        }
        if let Some(guests) = undo.guests {
            self.let_come(&stores, viewer, &guests.back()).await?;
        }
        self.undo_attached(viewer, undo.attached).await
    }
}
