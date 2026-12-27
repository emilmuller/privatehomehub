use std::path::Path;

use hub_protocol::{
    Destination,
    notices::Thing,
    papers::{Accept, NewPaper, Page, Paper},
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

impl Session {
    /// What was handed in by whoever is signed in, newest first.
    pub async fn papers(&self) -> Result<Vec<Paper>, Error> {
        self.get("/papers").await
    }

    /// The newest one that somebody finds in this place, such as a conversation by mail.
    pub async fn paper_at(&self, place: &Thing) -> Result<Option<Uuid>, Error> {
        read(self.send(Method::GET, "/papers/at", |request| request.query(place)).await?).await
    }

    pub async fn paper(&self, id: Uuid) -> Result<Paper, Error> {
        self.get(&format!("/papers/{id}")).await
    }

    /// What a paper looks like, whatever kind of file it is.
    pub async fn paper_pages(&self, id: Uuid) -> Result<Vec<Page>, Error> {
        self.get(&format!("/papers/{id}/pages")).await
    }

    /// Where to upload the originals to before [`hand_in`](Self::hand_in).
    pub async fn papers_place(&self) -> Result<Destination, Error> {
        self.post("/papers/place", &()).await
    }

    /// Brings a file for a message to the assistant to the hub. It is where the originals of letters are until the assistant
    /// has found the folder where it belongs.
    pub async fn attach_file(&self, path: &Path) -> Result<Uuid, Error> {
        Ok(self.upload_unsorted_to(path, self.papers_place().await?).await?.id)
    }

    /// Has the hub read files that belong together, such as photos of the pages of one letter.
    pub async fn hand_in(&self, files: &[Uuid]) -> Result<Paper, Error> {
        self.post("/papers", &NewPaper { files: files.to_vec(), place: None }).await
    }

    pub async fn read_paper_again(&self, id: Uuid) -> Result<Paper, Error> {
        self.post(&format!("/papers/{id}/again"), &()).await
    }

    /// Lets everybody at home open the originals.
    pub async fn share_paper(&self, id: Uuid) -> Result<Paper, Error> {
        self.post(&format!("/papers/{id}/share"), &()).await
    }

    pub async fn accept_proposals(&self, paper: Uuid, accepted: &[Accept]) -> Result<Paper, Error> {
        self.post(&format!("/papers/{paper}/accept"), &accepted).await
    }

    pub async fn dismiss_proposal(&self, paper: Uuid, proposal: Uuid) -> Result<Paper, Error> {
        self.post(&format!("/papers/{paper}/{proposal}/dismiss"), &()).await
    }

    /// Removes what was added, or brings back what was dismissed.
    pub async fn take_back_proposal(&self, paper: Uuid, proposal: Uuid) -> Result<Paper, Error> {
        self.post(&format!("/papers/{paper}/{proposal}/take-back"), &()).await
    }

    /// Forgets a paper. What was added because of it stays.
    pub async fn remove_paper(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/papers/{id}"), |request| request).await.map(drop)
    }
}
