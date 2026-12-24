use hub_protocol::wiki::{
    NewWikiMemo, SaveWikiPage, SavedWikiPage, SettleWiki, WikiCard, WikiEdit, WikiMemo, WikiOf, WikiPage, WikiQuestion,
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

fn name(of: WikiOf) -> &'static str {
    match of {
        WikiOf::Home => "home",
        WikiOf::Mine => "mine",
    }
}

impl Session {
    /// All pages of the family's wiki and of this person's own.
    pub async fn wiki(&self) -> Result<Vec<WikiCard>, Error> {
        self.get("/wiki").await
    }

    pub async fn wiki_page(&self, of: WikiOf, id: Uuid) -> Result<WikiPage, Error> {
        self.get(&format!("/wiki/{}/pages/{id}", name(of))).await
    }

    /// A page as it was.
    pub async fn wiki_page_then(&self, of: WikiOf, id: Uuid, version: u32) -> Result<WikiPage, Error> {
        self.get(&format!("/wiki/{}/pages/{id}?version={version}", name(of))).await
    }

    /// Makes a page, or changes one. What others did at the same time stays.
    pub async fn save_wiki_page(&self, change: &SaveWikiPage) -> Result<SavedWikiPage, Error> {
        self.post("/wiki/pages", change).await
    }

    /// It can be brought back with [`go_back_in_wiki`](Self::go_back_in_wiki).
    pub async fn remove_wiki_page(&self, of: WikiOf, id: Uuid) -> Result<(), Error> {
        self.gone(&format!("/wiki/{}/pages/{id}", name(of))).await
    }

    /// Makes an earlier version of a page the current one.
    pub async fn go_back_in_wiki(&self, of: WikiOf, id: Uuid, version: u32) -> Result<WikiPage, Error> {
        self.post(&format!("/wiki/{}/pages/{id}/versions/{version}", name(of)), &()).await
    }

    /// Says which of two lines is right.
    pub async fn settle_in_wiki(&self, settle: &SettleWiki) -> Result<WikiPage, Error> {
        self.post("/wiki/settle", settle).await
    }

    /// What was done lately on all pages, the last first.
    pub async fn wiki_history(&self) -> Result<Vec<WikiEdit>, Error> {
        self.get("/wiki/history").await
    }

    pub async fn wiki_page_history(&self, of: WikiOf, id: Uuid) -> Result<Vec<WikiEdit>, Error> {
        self.get(&format!("/wiki/{}/pages/{id}/history", name(of))).await
    }

    /// What the AI kept from talks, the last first. `skip` is how many of them somebody has seen already.
    pub async fn wiki_memos(&self, of: WikiOf, skip: u32) -> Result<Vec<WikiMemo>, Error> {
        self.get(&format!("/wiki/memos?of={}&skip={skip}", name(of))).await
    }

    /// Something that the AI should know from now on.
    pub async fn add_wiki_memo(&self, memo: &NewWikiMemo) -> Result<WikiMemo, Error> {
        self.post("/wiki/memos", memo).await
    }

    /// Everything goes that rests on it.
    pub async fn forget_wiki_memo(&self, of: WikiOf, id: Uuid) -> Result<(), Error> {
        self.gone(&format!("/wiki/{}/memos/{id}", name(of))).await
    }

    /// What nobody knows yet.
    pub async fn wiki_questions(&self) -> Result<Vec<WikiQuestion>, Error> {
        self.get("/wiki/questions").await
    }

    /// Nobody has to ask that any more.
    pub async fn settle_wiki_question(&self, of: WikiOf, id: Uuid) -> Result<(), Error> {
        self.gone(&format!("/wiki/{}/questions/{id}", name(of))).await
    }

    async fn gone(&self, path: &str) -> Result<(), Error> {
        self.send(Method::DELETE, path, |request| request).await.map(drop)
    }
}
