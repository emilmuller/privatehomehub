use hub_protocol::{
    accounts::FinishSignIn,
    connectors::{ChangeConnector, Connector, LookFor, NewConnector, Offer},
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, PageSignIn, Session};

/// How signing in to a connector goes on.
pub enum ConnectorPage {
    /// The page to open in a browser.
    Open(PageSignIn),
    /// The service only lets in programs that somebody has registered there.
    Register {
        site: String,
        /// The address to enter there.
        go_back_to: String,
        /// Where somebody does that, if the hub knows the page.
        page: Option<String>,
    },
}

/// Servers outside of the home that the assistant of whoever is signed in can use. Follow the topic
/// [`CONNECTORS`](hub_protocol::connectors::CONNECTORS).
impl Session {
    pub async fn connectors(&self) -> Result<Vec<Connector>, Error> {
        self.get("/connectors").await
    }

    /// What somebody could add from what they have pasted. Adds nothing yet.
    pub async fn look_for_connectors(&self, text: &str) -> Result<Vec<Offer>, Error> {
        self.post("/connectors/look", &LookFor { text: text.into() }).await
    }

    pub async fn add_connector(&self, new: &NewConnector) -> Result<Connector, Error> {
        self.post("/connectors", new).await
    }

    pub async fn change_connector(&self, id: Uuid, change: &ChangeConnector) -> Result<Connector, Error> {
        self.post(&format!("/connectors/{id}"), change).await
    }

    /// Asks the server again what it can do.
    pub async fn refresh_connector(&self, id: Uuid) -> Result<Connector, Error> {
        self.post(&format!("/connectors/{id}/refresh"), &()).await
    }

    /// Takes it away from everybody who uses it, with all the keys.
    pub async fn remove_connector(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/connectors/{id}"), |request| request).await.map(drop)
    }

    /// Hands in what the page has answered.
    pub async fn finish_connector_sign_in(&self, answer: &FinishSignIn) -> Result<Connector, Error> {
        self.post("/connectors/finish", answer).await
    }

    pub async fn sign_out_of_connector(&self, id: Uuid) -> Result<Connector, Error> {
        self.post(&format!("/connectors/{id}/sign-out"), &()).await
    }
}
