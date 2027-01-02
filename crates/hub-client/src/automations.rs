use hub_protocol::house::{
    AskPreview, Automation, AutomationInside, AutomationTest, CheckAutomation, CheckedAutomation, HomeScene, Preview,
    RoomHeating, SaveAutomation, SavedAutomation, SetRoomHeating, SetScene, SetSchedule, UseDevice, WeekSchedule,
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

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

    /// Runs the tests that are in its code, in a home that doesn't exist.
    pub async fn automation_tests(&self, id: Uuid) -> Result<Vec<AutomationTest>, Error> {
        self.get(&format!("/house/automations/{id}/tests")).await
    }

    /// What a change would have done in the last days, next to what is there now. It changes nothing.
    pub async fn preview_automation(&self, ask: &AskPreview) -> Result<Preview, Error> {
        self.post("/house/automations/preview", ask).await
    }

    /// What keeps the temperature of each room that has something for it. Follow the same topics as for the automations.
    pub async fn heating(&self) -> Result<Vec<RoomHeating>, Error> {
        self.get("/house/heating").await
    }

    /// Has an automation keep the temperature of a room with these devices. To end that, delete the automation.
    pub async fn heat_room(&self, room: Uuid, new: &SetRoomHeating) -> Result<RoomHeating, Error> {
        read(self.send(Method::PUT, &format!("/house/rooms/{room}/heating"), |request| request.json(new)).await?).await
    }

    /// The scenes that people have made here. Follow the same topics as for the automations.
    pub async fn scenes(&self) -> Result<Vec<HomeScene>, Error> {
        self.get("/house/scenes").await
    }

    /// Saves a new scene, or changes the one of this automation. To remove one, delete the automation.
    pub async fn set_scene(&self, automation: Option<Uuid>, new: &SetScene) -> Result<HomeScene, Error> {
        match automation {
            None => self.post("/house/scenes", new).await,
            Some(id) => {
                read(self.send(Method::PUT, &format!("/house/scenes/{id}"), |request| request.json(new)).await?).await
            }
        }
    }

    /// What happens with devices every week. Follow the same topics as for the automations.
    pub async fn schedules(&self) -> Result<Vec<WeekSchedule>, Error> {
        self.get("/house/schedules").await
    }

    /// Saves a new weekly schedule, or changes the one of this automation. It is removed if there is nothing left in it.
    pub async fn set_schedule(
        &self,
        automation: Option<Uuid>,
        new: &SetSchedule,
    ) -> Result<Option<WeekSchedule>, Error> {
        match automation {
            None => self.post("/house/schedules", new).await,
            Some(id) => {
                let to = format!("/house/schedules/{id}");
                read(self.send(Method::PUT, &to, |request| request.json(new)).await?).await
            }
        }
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
