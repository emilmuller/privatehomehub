//! Letting a browser in that shows a code. The browser's side is [`crate::browser::Approval`].

use hub_crypto::approval::Approval;
use hub_protocol::in_browser::{AnswerBrowser, FindBrowser, FoundBrowser};

use crate::{Error, Session};

/// One that waits to be let in.
pub struct Browser {
    seals: Approval,
    name: String,
}

impl Browser {
    /// Such as `Chrome on Windows`.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Session {
    /// Finds the browser that shows this code.
    pub async fn find_browser(&self, code: &str) -> Result<Browser, Error> {
        let code = code.to_owned();
        let seals = hub_tasks::spawn_blocking(move || Approval::of(&code)).await.map_err(|_| Error::Protocol)?;
        let FoundBrowser { name } = self.post("/auth/browsers/find", &FindBrowser { id: id(&seals) }).await?;
        Ok(Browser { seals, name })
    }

    /// Signs this person in there. The hub ends that by itself soon after the page is closed.
    pub async fn allow_browser(&self, browser: Browser) -> Result<(), Error> {
        let key = browser.seals.seal(self.account_key()).into();
        self.post("/auth/browsers/answer", &AnswerBrowser { id: id(&browser.seals), account_key: Some(key) }).await
    }

    pub async fn deny_browser(&self, browser: Browser) -> Result<(), Error> {
        self.post("/auth/browsers/answer", &AnswerBrowser { id: id(&browser.seals), account_key: None }).await
    }
}

fn id(seals: &Approval) -> hub_protocol::Bytes {
    seals.id().to_vec().into()
}
