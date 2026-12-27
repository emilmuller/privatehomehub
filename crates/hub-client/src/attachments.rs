use hub_protocol::{
    attachments::{Attachments, ChangeAttachments, WithAttachments},
    search::Named,
};

use crate::{Error, Session};

impl Session {
    /// What is attached to something, and what it is attached to itself.
    pub async fn attachments(&self, to: &Named) -> Result<Attachments, Error> {
        self.get(&path(to)).await
    }

    /// Everything that has attachments, as far as this person can see.
    pub async fn all_attachments(&self) -> Result<Vec<WithAttachments>, Error> {
        self.get("/attachments").await
    }

    /// Attaches and removes something. Returns all that is there afterwards. For an event, use
    /// [`change_event`](Self::change_event): it knows which occurrences are meant.
    pub async fn change_attachments(&self, to: &Named, change: &ChangeAttachments) -> Result<Attachments, Error> {
        self.post(&path(to), change).await
    }
}

fn path(to: &Named) -> String {
    format!("/attachments/{}/{}", to.source, to.id)
}
