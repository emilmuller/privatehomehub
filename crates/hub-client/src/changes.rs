use hub_protocol::{
    activity::{Activity, Area, Filter, ModelRequest},
    changes::{Change, Changes, Reverted},
};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{Error, Session, calendar::here};

impl Session {
    /// What people and the assistant changed lately, the newest first, or what came before `before`.
    pub async fn recent_changes(&self, before: Option<Timestamp>) -> Result<Changes, Error> {
        let before = before.map(|before| format!("&before={before}")).unwrap_or_default();
        self.get(&(here("/changes") + &before)).await
    }

    /// Those of these that this person can see.
    pub async fn changes_among(&self, ids: &[Uuid]) -> Result<Vec<Change>, Error> {
        let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
        let found: Changes = self.get(&format!("{}&only={}", here("/changes"), ids.join(","))).await?;
        Ok(found.changes)
    }

    /// One of them, with everything that it changed.
    pub async fn change(&self, id: Uuid) -> Result<Change, Error> {
        self.get(&here(&format!("/changes/{id}"))).await
    }

    /// Everything that happened lately, the newest first, or what was before `before`.
    pub async fn activity(&self, before: Option<Timestamp>, show: Filter) -> Result<Activity, Error> {
        self.activity_in(None, before, show).await
    }

    /// The same for a single app.
    pub async fn activity_in(
        &self,
        area: Option<Area>,
        before: Option<Timestamp>,
        show: Filter,
    ) -> Result<Activity, Error> {
        let area = area.map(|area| format!("&area={}", area.id())).unwrap_or_default();
        let before = before.map(|before| format!("&before={before}")).unwrap_or_default();
        let show = match show {
            Filter::Everything => "everything",
            Filter::People => "people",
            Filter::Assistant => "assistant",
            Filter::Hub => "hub",
            Filter::Outside => "outside",
        };
        self.get(&format!("{}{before}{area}&show={show}", here("/activity"))).await
    }

    /// What models got to read for something in the list, and what they answered.
    pub async fn model_requests(&self, id: Uuid) -> Result<Vec<ModelRequest>, Error> {
        self.get(&format!("/activity/{id}/requests")).await
    }

    /// The same for a single request, unless the hub has forgotten it by now.
    pub async fn model_request(&self, id: Uuid) -> Result<ModelRequest, Error> {
        self.get(&format!("/activity/requests/{id}")).await
    }

    pub async fn undo_change(&self, id: Uuid) -> Result<Reverted, Error> {
        self.post(&format!("/changes/{id}/undo"), &()).await
    }

    /// Does again what somebody has undone.
    pub async fn redo_change(&self, id: Uuid) -> Result<Reverted, Error> {
        self.post(&format!("/changes/{id}/redo"), &()).await
    }
}
