//! Signing in to an email or calendar service ends on a page that only the app can wait for. The browser may also be on
//! somebody else's computer, where nobody should be signed in to their mail. So people do this in the app.

use std::convert::Infallible;

use hub_protocol::{
    Problem, ProblemCode,
    accounts::{FinishSignIn, Part},
};
use uuid::Uuid;

use crate::{Error, Session};

pub struct PageSignIn(Infallible);

impl PageSignIn {
    pub async fn begin(
        _: &Session,
        _: &str,
        _: Vec<Part>,
        _: Option<String>,
        _: Option<Uuid>,
    ) -> Result<Self, Error> {
        let title = "Use the app on one of your own devices for this".into();
        Err(Error::Refused(Problem { status: 403, code: ProblemCode::NotAllowed, title }))
    }

    pub fn address(&self) -> &str {
        match self.0 {}
    }

    pub async fn answer(self) -> Option<FinishSignIn> {
        match self.0 {}
    }
}
