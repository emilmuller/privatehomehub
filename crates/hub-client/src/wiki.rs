use hub_protocol::{
    Audience,
    wiki::{
        AppliesTo, Instruction, NewInstruction, NewWikiMemo, NewWikiSource, SaveWikiPage, SavedWikiPage, SettleWiki,
        WikiCard, WikiEdit, WikiMemo, WikiPage, WikiQuestion, WikiSource, WikiTopic,
    },
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// All pages of the family's wiki and of this person's own.
    pub async fn wiki(&self) -> Result<Vec<WikiCard>, Error> {
        self.get("/wiki").await
    }

    pub async fn wiki_page(&self, of: Audience, id: Uuid) -> Result<WikiPage, Error> {
        self.get(&format!("/wiki/{of}/pages/{id}")).await
    }

    /// A page as it was.
    pub async fn wiki_page_then(&self, of: Audience, id: Uuid, version: u32) -> Result<WikiPage, Error> {
        self.get(&format!("/wiki/{of}/pages/{id}?version={version}")).await
    }

    /// Makes a page, or changes one. What others did at the same time stays.
    pub async fn save_wiki_page(&self, change: &SaveWikiPage) -> Result<SavedWikiPage, Error> {
        self.post("/wiki/pages", change).await
    }

    /// For the next change of a page, which names it by its id. The hub keeps what a page on the web says now.
    pub async fn add_wiki_source(&self, of: Audience, new: &NewWikiSource) -> Result<WikiSource, Error> {
        self.post(&format!("/wiki/{of}/sources"), new).await
    }

    /// It can be brought back with [`go_back_in_wiki`](Self::go_back_in_wiki).
    pub async fn remove_wiki_page(&self, of: Audience, id: Uuid) -> Result<(), Error> {
        self.gone(&format!("/wiki/{of}/pages/{id}")).await
    }

    /// Makes an earlier version of a page the current one.
    pub async fn go_back_in_wiki(&self, of: Audience, id: Uuid, version: u32) -> Result<WikiPage, Error> {
        self.post(&format!("/wiki/{of}/pages/{id}/versions/{version}"), &()).await
    }

    /// Says which of two lines is right.
    pub async fn settle_in_wiki(&self, settle: &SettleWiki) -> Result<WikiPage, Error> {
        self.post("/wiki/settle", settle).await
    }

    /// What was done lately on all pages, the last first.
    pub async fn wiki_history(&self) -> Result<Vec<WikiEdit>, Error> {
        self.get("/wiki/history").await
    }

    pub async fn wiki_page_history(&self, of: Audience, id: Uuid) -> Result<Vec<WikiEdit>, Error> {
        self.get(&format!("/wiki/{of}/pages/{id}/history")).await
    }

    /// What the AI kept from talks, the last first, for these people or for all that there is to see. `before` is the last
    /// one that somebody has seen already.
    pub async fn wiki_memos(
        &self,
        of: impl Into<Option<Audience>>,
        before: Option<Uuid>,
    ) -> Result<Vec<WikiMemo>, Error> {
        let of = of.into().map(|of| format!("of={of}"));
        let before = before.map(|before| format!("before={before}"));
        let asked: Vec<String> = of.into_iter().chain(before).collect();
        self.get(&format!("/wiki/memos?{}", asked.join("&"))).await
    }

    /// The ones that this person has said and that others see.
    pub async fn shared_wiki_memos(&self, before: Option<Uuid>) -> Result<Vec<WikiMemo>, Error> {
        let before = before.map(|before| format!("&before={before}")).unwrap_or_default();
        self.get(&format!("/wiki/memos?shared=true{before}")).await
    }

    /// Something that the AI should know from now on.
    pub async fn add_wiki_memo(&self, memo: &NewWikiMemo) -> Result<WikiMemo, Error> {
        self.post("/wiki/memos", memo).await
    }

    /// Everything goes that rests on it.
    pub async fn forget_wiki_memo(&self, of: Audience, id: Uuid) -> Result<(), Error> {
        self.gone(&format!("/wiki/{of}/memos/{id}")).await
    }

    /// What nobody knows yet.
    pub async fn wiki_questions(&self) -> Result<Vec<WikiQuestion>, Error> {
        self.get("/wiki/questions").await
    }

    /// What this person can give the assistant instructions for, besides everything.
    pub async fn wiki_topics(&self) -> Result<Vec<WikiTopic>, Error> {
        self.get("/wiki/topics").await
    }

    /// The page with the instructions for something, if there is one.
    pub async fn wiki_instructions(&self, of: Audience, applies_to: &AppliesTo) -> Result<Option<WikiPage>, Error> {
        self.get(&format!("/wiki/instructions?of={of}&applies_to={applies_to}")).await
    }

    /// Tells the assistant what to do from now on. The page is made if there is none yet.
    pub async fn instruct(&self, new: &NewInstruction) -> Result<Instruction, Error> {
        self.post("/wiki/instructions", new).await
    }

    /// Takes back what this person has asked for.
    pub async fn withdraw_instruction(
        &self,
        of: Audience,
        Instruction { page, line }: Instruction,
    ) -> Result<(), Error> {
        self.gone(&format!("/wiki/{of}/pages/{page}/instructions/{line}")).await
    }

    /// Nobody has to ask that any more.
    pub async fn settle_wiki_question(&self, of: Audience, id: Uuid) -> Result<(), Error> {
        self.gone(&format!("/wiki/{of}/questions/{id}")).await
    }

    async fn gone(&self, path: &str) -> Result<(), Error> {
        self.send(Method::DELETE, path, |request| request).await.map(drop)
    }
}
