use hub_protocol::house::{
    AskPreview, Automation, AutomationInside, CheckAutomation, CheckedAutomation, Preview, SaveAutomation,
    SavedAutomation, UseDevice,
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// What the house does automatically. Follow the topics [`AUTOMATIONS`](hub_protocol::house::AUTOMATIONS) and
    /// [`AUTOMATIONS_NOW`](hub_protocol::house::AUTOMATIONS_NOW).
    pub async fn automations(&self) -> Result<Vec<Automation>, Error> {
        self.get("/house/automations").await
    }

    /// Everything about one of them: its code, what its rules are doing and its earlier versions.
    pub async fn automation(&self, id: Uuid) -> Result<AutomationInside, Error> {
        self.get(&format!("/house/automations/{id}")).await
    }

    /// Lets something do what it can that only a private automation has, see `own` in [`AutomationInside`].
    pub async fn use_own_device(&self, automation: Uuid, device: Uuid, does: &UseDevice) -> Result<(), Error> {
        let path = format!("/house/automations/{automation}/devices/{device}/do");
        self.send(Method::POST, &path, |request| request.json(does)).await.map(drop)
    }

    /// What would be wrong with this code. It changes nothing.
    pub async fn check_automation(&self, check: &CheckAutomation) -> Result<CheckedAutomation, Error> {
        self.post("/house/automations/check", check).await
    }

    /// What a change would have done in the last days, next to what is there now. It changes nothing.
    pub async fn preview_automation(&self, ask: &AskPreview) -> Result<Preview, Error> {
        self.post("/house/automations/preview", ask).await
    }

    /// Saves a new one or a new version of one, if nothing is wrong with it. Otherwise the answer says what.
    pub async fn save_automation(&self, new: &SaveAutomation) -> Result<SavedAutomation, Error> {
        self.post("/house/automations", new).await
    }

    /// Goes back to an earlier version, also of one that was deleted.
    pub async fn restore_automation(&self, version: Uuid) -> Result<Automation, Error> {
        self.post(&format!("/house/automations/versions/{version}/restore"), &()).await
    }

    pub async fn delete_automation(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/house/automations/{id}"), |request| request).await.map(drop)
    }
}
