use hub_protocol::{
    access::{AboutToShare, Access, AfterDoubt, Checked, Standing},
    search::Named,
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// Who can see one thing, and where it is kept.
    pub async fn access(&self, which: &Named) -> Result<Access, Error> {
        self.ask("/access", which).await
    }

    /// How these are right now. Those that are gone, or not for this person any more, are missing.
    pub async fn standing(&self, which: &[Named]) -> Result<Vec<Standing>, Error> {
        self.ask("/access/now", &which).await
    }

    /// Whether something fits those who are about to see it. The AI of the home has a look at it.
    pub async fn check_sharing(&self, what: &AboutToShare) -> Result<Checked, Error> {
        self.post("/ai/sharing/check", what).await
    }

    /// What they chose after the AI was in doubt.
    pub async fn answer_doubt(&self, doubt: Uuid, chose: AfterDoubt) -> Result<(), Error> {
        self.send(Method::PUT, &format!("/ai/sharing/check/{doubt}"), |request| request.json(&chose)).await.map(drop)
    }
}
