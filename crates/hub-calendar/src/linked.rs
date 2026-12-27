//! What belongs to events without being in their databases, because it can be for other people than they are: the contacts
//! who come, and what is attached.

use std::collections::HashMap;

use hub_attachments::{Attachments, AttachmentsError, thing};
use hub_contacts::Ties;
use hub_index::Reader;
use hub_protocol::attachments::{Attachable, ChangeAttachments};
use uuid::Uuid;

use crate::{
    Calendars, Result, Stores, Viewer,
    store::{Change, Row},
};

/// Cheap to clone.
#[derive(Clone)]
pub struct Linked {
    /// Which contacts come, also those that somebody cannot see.
    pub ties: Ties,
    pub attachments: Attachments,
}

/// What was attached to events and removed from them, by one change.
pub(crate) type Attached = Vec<(Uuid, ChangeAttachments)>;

impl Linked {
    /// Whatever belongs to `from` belongs to `to` as well, also what nobody here can see. `is_part` says whether `to` is one
    /// time of `from`.
    pub(crate) async fn bring(&self, from: Uuid, to: Uuid, is_part: bool) -> Result<()> {
        self.ties.copy(from, to, is_part).await?;
        Ok(self.attachments.copy(&thing(from), &thing(to)).await?)
    }

    /// The same for all those times that get an event of their own with these changes.
    pub(crate) async fn come_along(&self, changes: &[Change]) -> Result<()> {
        for change in changes {
            if let Change::Add(Row { id, series_id: Some(series), .. }) = change {
                self.bring(*series, *id, true).await?;
            }
        }
        Ok(())
    }

    /// What a calendar from elsewhere has attached to events that are here, or not any more.
    pub(crate) async fn follow(&self, attached: &Attached) -> Result<()> {
        for (event, change) in attached {
            self.attachments.follow(&thing(*event), change).await?;
        }
        Ok(())
    }
}

/// What a file has attached to the events that are new with these changes.
pub(crate) fn with_new(changes: &[Change], attached: &HashMap<Uuid, Vec<Attachable>>) -> Attached {
    let new = changes.iter().filter_map(|change| match change {
        Change::Add(row) => Some((row.id, ChangeAttachments::add(attached.get(&row.id)?.clone()))),
        _ => None,
    });
    new.collect()
}

impl Stores {
    /// Attaches and removes something, also for those times of a repeating event that are different. Returns what undoes it.
    /// `user` is the account of whoever reads.
    pub(crate) async fn attach(
        &self,
        reader: &Reader,
        user: Option<Uuid>,
        event: Uuid,
        change: &ChangeAttachments,
    ) -> Result<Attached> {
        if change.is_empty() {
            return Ok(Vec::new());
        }
        let (store, row) = self.event(event).await?;
        let mut all = vec![event];
        if row.repeat.is_some() {
            all.extend(store.exceptions(event).await?.into_iter().map(|row| row.id));
        }
        let mut attached = Vec::new();
        for event in all {
            let done = self.linked.attachments.change(reader, user, &thing(event), change).await?;
            attached.push((event, done.back()));
        }
        Ok(attached)
    }
}

impl Calendars {
    pub(crate) async fn undo_attached(&self, viewer: Viewer, attached: Attached) -> Result<()> {
        for (event, back) in attached {
            let attachments = &self.linked.attachments;
            match attachments.change(&reader(viewer), Some(viewer.user), &thing(event), &back).await {
                // An event that came to be with the change is gone, or somebody has deleted the file since.
                Ok(_) | Err(AttachmentsError::NotFound) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

pub(crate) fn reader(viewer: Viewer) -> Reader {
    Reader::now(viewer.user, viewer.person)
}
