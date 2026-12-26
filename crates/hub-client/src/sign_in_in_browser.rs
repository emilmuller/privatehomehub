//! Signing in to an email or calendar service ends on a page that only the app can wait for. The browser may also be on
//! somebody else's computer, where nobody should be signed in to their mail. So people do this in the app.

use std::convert::Infallible;

use hub_protocol::{
    Problem, ProblemCode,
    accounts::{FinishSignIn, Part},
    connectors::HubThere,
};
use uuid::Uuid;

use crate::{ConnectorPage, Error, Session};

pub struct PageSignIn(Infallible);

impl PageSignIn {
    pub async fn begin(
        _: &Session,
        _: &str,
        _: Vec<Part>,
        _: Option<String>,
        _: Option<Uuid>,
    ) -> Result<Self, Error> {
        Err(only_in_the_app())
    }

    pub fn address(&self) -> &str {
        match self.0 {}
    }

    pub async fn answer(self) -> Option<FinishSignIn> {
        match self.0 {}
    }
}

impl Session {
    pub async fn sign_in_to_connector(&self, _: Uuid, _: Option<HubThere>) -> Result<ConnectorPage, Error> {
        Err(only_in_the_app())
    }
}

/// The hub says the same about what a browser may not do.
fn only_in_the_app() -> Error {
    let title = "Use the app on one of your own devices for this".into();
    Error::Refused(Problem { status: 403, code: ProblemCode::NotAllowed, title })
}
