//! Taking back a change to events.
//!
//! What the database said before is kept in memory for some minutes: long enough for "oh no", and nothing of what
//! somebody deleted stays around for longer than that.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use hub_protocol::calendar::Audience;
use uuid::Uuid;

use crate::{CalendarError, Calendars, Result, Viewer, store::Back};

const KEPT: Duration = Duration::from_secs(10 * 60);

/// Per person. Nobody makes more changes than this and wants the first one back.
const MOST: usize = 50;

struct Undo {
    at: Instant,
    id: Uuid,
    steps: Vec<(Audience, Vec<Back>)>,
}

/// By account, so that nobody can bring back what somebody else deleted, or learn about it.
#[derive(Clone, Default)]
pub(crate) struct Undos(Arc<Mutex<HashMap<Uuid, Vec<Undo>>>>);

impl Undos {
    /// `steps` are in the order they happened. Without an id, nobody will ask for it.
    pub fn keep(&self, user: Uuid, id: Option<Uuid>, steps: Vec<(Audience, Vec<Back>)>) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, undos| {
            undos.retain(|undo| undo.at.elapsed() < KEPT);
            !undos.is_empty()
        });
        let Some(id) = id else { return };
        let undos = all.entry(user).or_default();
        if undos.len() >= MOST {
            undos.remove(0);
        }
        undos.push(Undo { at: Instant::now(), id, steps });
    }

    fn take(&self, user: Uuid, id: Uuid) -> Option<Vec<(Audience, Vec<Back>)>> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let undos = all.get_mut(&user)?;
        let index = undos.iter().position(|undo| undo.id == id && undo.at.elapsed() < KEPT)?;
        Some(undos.remove(index).steps)
    }
}

impl Calendars {
    /// Takes back a change, unless somebody changed the same events since.
    pub async fn undo(&self, viewer: Viewer, id: Uuid) -> Result<()> {
        let stores = self.stores(viewer).await?;
        let steps = self.undos.take(viewer.user, id).ok_or(CalendarError::NotFound)?;
        for (audience, back) in steps.into_iter().rev() {
            stores.of(audience).go_back(back).await?;
        }
        Ok(())
    }
}
