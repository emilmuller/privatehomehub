use hub_protocol::changes::{Changes, Reverted};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{Error, Session, calendar::here};

impl Session {
    /// What people and the assistant changed lately, the newest first, or what came before `before`.
    pub async fn recent_changes(&self, before: Option<Timestamp>) -> Result<Changes, Error> {
        let before = before.map(|before| format!("&before={before}")).unwrap_or_default();
        self.get(&(here("/changes") + &before)).await
    }

    pub async fn undo_change(&self, id: Uuid) -> Result<Reverted, Error> {
        self.post(&format!("/changes/{id}/undo"), &()).await
    }

    /// Does again what somebody has undone.
    pub async fn redo_change(&self, id: Uuid) -> Result<Reverted, Error> {
        self.post(&format!("/changes/{id}/redo"), &()).await
    }
}
