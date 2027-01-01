use hub_protocol::{
    Audience,
    changes::DeletedBy,
    screens::{Look, Touch},
    tables::{RowOrigin, TableChange, TableChanged},
    wiki::{
        AppliesTo, BringWikiPage, Instruction, NewInstruction, NewWikiMemo, NewWikiSource, SaveWikiPage,
        SaveWithPictures, SavedWikiPage, SettleWiki, WikiCard, WikiEdit, WikiMemo, WikiPage, WikiQuestion, WikiSource,
        WikiTopic,
    },
};
use reqwest::{Method, RequestBuilder};
use uuid::Uuid;

use crate::{Error, Session, calendar::here, hub::read, time_zone};

impl Session {
    /// All pages of the family's wiki and of this person's own.
    pub async fn wiki(&self) -> Result<Vec<WikiCard>, Error> {
        self.get("/wiki").await
    }

    pub async fn wiki_page(&self, of: Audience, id: Uuid) -> Result<WikiPage, Error> {
        self.get(&here(&format!("/wiki/{of}/pages/{id}"))).await
    }

    /// A page for whoever only reads text: what its blocks of data show is written in the lines.
    pub async fn wiki_page_as_text(&self, of: Audience, id: Uuid) -> Result<WikiPage, Error> {
        self.get(&format!("{}&as_text=true", here(&format!("/wiki/{of}/pages/{id}")))).await
    }

    /// Where the values of a row are from. `key` tells it from all others, as it stands beside the row.
    pub async fn row_origins(&self, of: Audience, table: &str, key: &[String]) -> Result<Vec<RowOrigin>, Error> {
        let key = serde_json::to_string(key).unwrap_or_default();
        let path = format!("/wiki/{of}/table/origins");
        let ask = self.send(Method::GET, &path, |request| request.query(&[("name", table), ("key", &key)]));
        Ok(ask.await?.json().await?)
    }

    pub async fn change_wiki_table(
        &self,
        of: Audience,
        name: &str,
        change: &TableChange,
    ) -> Result<TableChanged, Error> {
        let address = here(&format!("/wiki/{of}/table"));
        let send = self.send(Method::POST, &address, |request| request.query(&[("name", name)]).json(change));
        Ok(send.await?.json().await?)
    }

    /// What is in a file that belongs to a page, as it is now or was in an earlier version.
    pub async fn wiki_file(
        &self,
        of: Audience,
        page: Uuid,
        path: &str,
        version: Option<u32>,
    ) -> Result<Vec<u8>, Error> {
        let address = format!("/wiki/{of}/pages/{page}/file");
        let asked = move |request: RequestBuilder| request.query(&[("path", path)]).query(&[("version", version)]);
        let response = self.send(Method::GET, &address, asked).await?;
        Ok(response.bytes().await?.to_vec())
    }

    /// What the block of data in this line of a page shows now, after doing what somebody has pressed there.
    pub async fn wiki_data(&self, of: Audience, page: Uuid, line: u32, touch: &Touch) -> Result<Look, Error> {
        let touch = Touch { time_zone: Some(time_zone()), ..touch.clone() };
        let path = format!("/wiki/{of}/pages/{page}/lines/{line}");
        if touch.only_looks() { self.ask(&path, &touch).await } else { self.post(&path, &touch).await }
    }

    /// A page as it was.
    pub async fn wiki_page_then(&self, of: Audience, id: Uuid, version: u32) -> Result<WikiPage, Error> {
        self.get(&format!("{}&version={version}", here(&format!("/wiki/{of}/pages/{id}")))).await
    }

    /// Makes a page, or changes one. What others did at the same time stays.
    pub async fn save_wiki_page(&self, change: &SaveWikiPage) -> Result<SavedWikiPage, Error> {
        self.post(&here("/wiki/pages"), change).await
    }

    /// The same, with pictures that its text shows.
    pub async fn save_wiki_page_with(&self, change: &SaveWithPictures) -> Result<SavedWikiPage, Error> {
        self.post(&here("/wiki/pages"), change).await
    }

    /// Adds a page from another hub, with everything that belongs to it.
    pub async fn bring_wiki_page(&self, page: &BringWikiPage) -> Result<SavedWikiPage, Error> {
        self.post(&here("/wiki/pages/bring"), page).await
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
        self.post(&here(&format!("/wiki/{of}/pages/{id}/versions/{version}")), &()).await
    }

    /// Says which of two lines is right.
    pub async fn settle_in_wiki(&self, settle: &SettleWiki) -> Result<WikiPage, Error> {
        self.post(&here("/wiki/settle"), settle).await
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

    /// The latest that the AI kept from posts and notes that everyone at home sees.
    pub async fn wiki_memos_from_posts(&self) -> Result<Vec<WikiMemo>, Error> {
        self.get("/wiki/memos/posts").await
    }

    /// Something that the AI should know from now on.
    pub async fn add_wiki_memo(&self, memo: &NewWikiMemo) -> Result<WikiMemo, Error> {
        self.post("/wiki/memos", memo).await
    }

    /// Everything goes that rests on it. Undoing the change that comes back restores it.
    pub async fn delete_wiki_memo(&self, of: Audience, id: Uuid) -> Result<DeletedBy, Error> {
        let path = format!("/wiki/{of}/memos/{id}");
        read(self.send(Method::DELETE, &path, |request| request).await?).await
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
        let about = [("of", of.to_string()), ("applies_to", applies_to.to_string())];
        let response = self.send(Method::GET, "/wiki/instructions", |request| request.query(&about)).await?;
        Ok(response.json().await?)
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

    /// Yes to an instruction that the hub suggests, see [`WikiQuestion::instruction`].
    pub async fn accept_wiki_suggestion(&self, of: Audience, id: Uuid) -> Result<Instruction, Error> {
        self.post(&format!("/wiki/{of}/questions/{id}"), &()).await
    }

    /// Nobody has to ask that any more.
    pub async fn settle_wiki_question(&self, of: Audience, id: Uuid) -> Result<(), Error> {
        self.gone(&format!("/wiki/{of}/questions/{id}")).await
    }

    async fn gone(&self, path: &str) -> Result<(), Error> {
        self.send(Method::DELETE, path, |request| request).await.map(drop)
    }
}

/// A page before and after a change, to take it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiChange {
    pub before: SaveWikiPage,
    pub after: SaveWikiPage,
}

/// What takes several steps on the hub.
impl Session {
    /// Changes pages as they are on the hub now. All of them are changed, or none.
    pub async fn change_wiki_pages(
        &self,
        cards: &[WikiCard],
        change: impl Fn(&mut SaveWikiPage),
    ) -> Result<Vec<WikiChange>, Error> {
        let mut changed = Vec::with_capacity(cards.len());
        for card in cards {
            match self.change_wiki_page(card, &change).await {
                Ok(one) => changed.push(one),
                Err(error) => {
                    self.undo_in_wiki(changed).await?;
                    return Err(error);
                }
            }
        }
        Ok(changed)
    }

    async fn change_wiki_page(&self, card: &WikiCard, change: impl Fn(&mut SaveWikiPage)) -> Result<WikiChange, Error> {
        let before = self.wiki_page(card.of, card.id).await?.unchanged();
        let mut wanted = before.clone();
        change(&mut wanted);
        let after = self.save_wiki_page(&wanted).await?.page.unchanged();
        Ok(WikiChange { before, after })
    }

    /// Makes pages what they were before. What others have changed since then stays.
    pub async fn undo_in_wiki(&self, changes: impl IntoIterator<Item = WikiChange>) -> Result<(), Error> {
        for WikiChange { before, after } in changes {
            let Some(id) = after.id else { continue };
            if self.wiki_page(after.of, id).await?.version == after.version {
                self.go_back_in_wiki(after.of, id, before.version).await?;
            } else {
                // For whoever had the page in front of them as it was after the change, the earlier text is a change of its
                // own.
                let back = SaveWikiPage { version: after.version, shown: after.shown, ..before };
                self.save_wiki_page(&back).await?;
            }
        }
        Ok(())
    }

    /// Says that one line is right and all of these are wrong. Gives back the page as it is then.
    pub async fn settle_all_in_wiki(
        &self,
        of: Audience,
        page: Uuid,
        mut right: u32,
        wrong: &[u32],
    ) -> Result<WikiPage, Error> {
        let mut last = None;
        for wrong in wrong {
            let settled = self.settle_in_wiki(&SettleWiki { of, page, right, wrong: *wrong }).await?;
            // It is another line after every step, and the last one of the page.
            right = settled.lines.iter().map(|line| line.number).max().unwrap_or(right);
            last = Some(settled);
        }
        last.ok_or(Error::Protocol)
    }

    /// Deletes these pages. Gives back which version each of them had, for
    /// [`bring_back_wiki_pages`](Self::bring_back_wiki_pages).
    pub async fn remove_wiki_pages(
        &self,
        pages: impl IntoIterator<Item = (Audience, Uuid)>,
    ) -> Result<Vec<(Audience, Uuid, u32)>, Error> {
        let mut gone = Vec::new();
        for (of, id) in pages {
            let version = self.wiki_page(of, id).await?.version;
            self.remove_wiki_page(of, id).await?;
            gone.push((of, id, version));
        }
        Ok(gone)
    }

    pub async fn bring_back_wiki_pages(&self, pages: Vec<(Audience, Uuid, u32)>) -> Result<(), Error> {
        for (of, id, version) in pages {
            self.go_back_in_wiki(of, id, version).await?;
        }
        Ok(())
    }
}
