//! Letting a browser in that shows a code. The browser's side is [`crate::browser::Approval`].

use hub_crypto::approval::Approval;
use hub_protocol::{
    Bytes,
    in_browser::{AnswerBrowser, FindBrowser, FoundBrowser},
};
use reqwest::Method;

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
        self.answer_browser(browser, Some(key)).await
    }

    pub async fn deny_browser(&self, browser: Browser) -> Result<(), Error> {
        self.answer_browser(browser, None).await
    }

    async fn answer_browser(&self, browser: Browser, account_key: Option<Bytes>) -> Result<(), Error> {
        let answer = AnswerBrowser { id: id(&browser.seals), account_key };
        self.send(Method::POST, "/auth/browsers/answer", |request| request.json(&answer)).await.map(drop)
    }
}

fn id(seals: &Approval) -> Bytes {
    seals.id().to_vec().into()
}
