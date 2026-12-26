//! Signing in to a connector, which goes through a page in the browser and back to this app.

use hub_protocol::connectors::{BeginConnectorSignIn, ConnectorSignInStep, HubThere};
use uuid::Uuid;

use crate::{Error, PageSignIn, Session, sign_in::listen};

/// Where a service comes back to after somebody has signed in. Some only go to an address that somebody has entered
/// there exactly like this, so it stays the same as long as no other program has taken it.
const PORT: u16 = 47_653;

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

impl Session {
    /// Finds out where to sign in. `client` is what the hub is called there, once somebody has registered it.
    pub async fn sign_in_to_connector(&self, id: Uuid, client: Option<HubThere>) -> Result<ConnectorPage, Error> {
        let listener = match listen(PORT).await {
            Ok(listener) => listener,
            Err(_) => listen(0).await?,
        };
        let begin = BeginConnectorSignIn { port: listener.local_addr()?.port(), client };
        Ok(match self.post(&format!("/connectors/{id}/begin"), &begin).await? {
            ConnectorSignInStep::Page(page) => ConnectorPage::Open(PageSignIn { listener, page }),
            ConnectorSignInStep::Register { site, go_back_to, page } => {
                ConnectorPage::Register { site, go_back_to, page }
            }
        })
    }
}
