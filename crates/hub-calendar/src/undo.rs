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
    steps: Vec<(Audience, Vec<Back>)>,
    guests: Option<Coming>,
    /// What attaches it again, and the other way around.
    attached: Attached,
}

/// By account, so that nobody can bring back what somebody else deleted, or learn about it.
#[derive(Clone, Default)]
pub(crate) struct Undos(Arc<Mutex<HashMap<Uuid, Vec<Undo>>>>);

impl Undos {
    /// `steps` are in the order they happened. Without an id, nobody will ask for it.
    pub fn keep(
        &self,
        user: Uuid,
        id: Option<Uuid>,
        steps: Vec<(Audience, Vec<Back>)>,
        (guests, attached): (Option<Coming>, Attached),
    ) {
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
        undos.push(Undo { at: Instant::now(), id, steps, guests, attached });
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
        let undo = self.undos.take(viewer.user, id).ok_or(CalendarError::NotFound)?;
        let has_moved = undo.steps.len() > 1;
        for (audience, back) in undo.steps.into_iter().rev() {
            stores.of(audience)?.go_back(back, has_moved).await?;
        }
        if let Some(guests) = undo.guests {
            self.let_come(&stores, viewer, &guests.back()).await?;
        }
        self.undo_attached(viewer, undo.attached).await
    }
}
