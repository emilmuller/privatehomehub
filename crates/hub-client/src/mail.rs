use hub_protocol::{
    Destination, File,
    accounts::{FinishSignIn, Service},
    mail::{
        Change, ChangeThreads, Counts, Draft, DraftContent, FindNews, FindThreads, FoundService, MailNews, MailPage,
        Mailbox, MailboxDetails, NewDraft, NewMailbox, Party, Thread, Threads, Wish,
    },
    papers::Paper,
};
use reqwest::{Method, header::CONTENT_TYPE};
use uuid::Uuid;

use crate::{Error, Session};

/// The mail of whoever is signed in. Nobody can ask for that of somebody else.
impl Session {
    pub async fn mail_services(&self) -> Result<Vec<Service>, Error> {
        self.get("/mail/services").await
    }

    /// Finds out where the mail of an address is.
    pub async fn find_mail_service(&self, email: &str) -> Result<FoundService, Error> {
        self.post("/mail/services/find", &email).await
    }

    pub async fn mailboxes(&self) -> Result<Vec<Mailbox>, Error> {
        self.get("/mail/mailboxes").await
    }

    /// Lets the hub into a mailbox with a password, or again.
    pub async fn add_mailbox(&self, new: &NewMailbox) -> Result<Mailbox, Error> {
        self.post("/mail/mailboxes", new).await
    }

    /// The same with the answer from a page, see [`PageSignIn`](crate::PageSignIn).
    pub async fn finish_mail_sign_in(&self, finish: &FinishSignIn) -> Result<Mailbox, Error> {
        self.post("/mail/accounts/finish", finish).await
    }

    pub async fn change_mailbox(&self, id: Uuid, details: &MailboxDetails) -> Result<Mailbox, Error> {
        self.put(&format!("/mail/mailboxes/{id}"), details).await
    }

    /// The mail stays at the service.
    pub async fn remove_mailbox(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/mail/mailboxes/{id}"), |request| request).await.map(drop)
    }

    /// Looks for new mail right away.
    pub async fn look_for_mail(&self) -> Result<(), Error> {
        self.send(Method::POST, "/mail/look", |request| request).await.map(drop)
    }

    pub async fn mail_counts(&self) -> Result<Counts, Error> {
        self.get("/mail/counts").await
    }

    pub async fn mail_threads(&self, find: &FindThreads) -> Result<Threads, Error> {
        self.post("/mail/threads/find", find).await
    }

    pub async fn mail_news(&self, find: &FindNews) -> Result<MailNews, Error> {
        self.post("/mail/news", find).await
    }

    pub async fn mail_thread(&self, id: Uuid) -> Result<Thread, Error> {
        self.get(&format!("/mail/threads/{id}")).await
    }

    pub async fn change_mail(&self, threads: Vec<Uuid>, change: Change) -> Result<(), Error> {
        let change = ChangeThreads { threads, change };
        self.send(Method::POST, "/mail/threads/change", |request| request.json(&change)).await.map(drop)
    }

    /// Tells whoever sends this to stop.
    pub async fn unsubscribe_mail(&self, thread: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/mail/threads/{thread}/unsubscribe"), |request| request).await.map(drop)
    }

    /// Has the hub look for dates and bills in it.
    pub async fn remember_mail(&self, thread: Uuid) -> Result<Paper, Error> {
        self.post(&format!("/mail/threads/{thread}/remember"), &()).await
    }

    /// The mail as its sender designed it.
    pub async fn mail_page(&self, mail: Uuid) -> Result<Vec<u8>, Error> {
        let page: MailPage = self.get(&format!("/mail/mails/{mail}/page")).await?;
        Ok(page.html.0)
    }

    pub async fn mail_file(&self, mail: Uuid, index: u32) -> Result<Vec<u8>, Error> {
        let response = self.send(Method::GET, &format!("/mail/mails/{mail}/files/{index}"), |request| request).await?;
        Ok(response.bytes().await?.to_vec())
    }

    /// Puts a file of a mail among the files of the hub.
    pub async fn keep_mail_file(&self, mail: Uuid, index: u32, to: &Destination) -> Result<File, Error> {
        self.post(&format!("/mail/mails/{mail}/files/{index}/keep"), to).await
    }

    /// Whom the person may mean, while they type.
    pub async fn mail_people(&self, beginning: &str) -> Result<Vec<Party>, Error> {
        let response =
            self.send(Method::GET, "/mail/people", |request| request.query(&[("beginning", beginning)])).await?;
        Ok(response.json().await?)
    }

    pub async fn mail_drafts(&self) -> Result<Vec<Draft>, Error> {
        self.get("/mail/drafts").await
    }

    pub async fn mail_draft(&self, id: Uuid) -> Result<Draft, Error> {
        self.get(&format!("/mail/drafts/{id}")).await
    }

    pub async fn begin_mail(&self, new: &NewDraft) -> Result<Draft, Error> {
        self.post("/mail/drafts", new).await
    }

    pub async fn change_mail_draft(&self, id: Uuid, content: &DraftContent) -> Result<Draft, Error> {
        self.put(&format!("/mail/drafts/{id}"), content).await
    }

    pub async fn remove_mail_draft(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/mail/drafts/{id}"), |request| request).await.map(drop)
    }

    /// Has the AI write it.
    pub async fn write_mail(&self, id: Uuid, wish: &Wish) -> Result<Draft, Error> {
        self.post(&format!("/mail/drafts/{id}/write"), wish).await
    }

    /// Sends it in a moment. Until then [`stop_mail`](Self::stop_mail) can stop it.
    pub async fn send_mail(&self, id: Uuid) -> Result<Draft, Error> {
        self.post(&format!("/mail/drafts/{id}/send"), &()).await
    }

    pub async fn stop_mail(&self, id: Uuid) -> Result<Draft, Error> {
        self.post(&format!("/mail/drafts/{id}/stop"), &()).await
    }

    pub async fn attach_to_mail(&self, id: Uuid, name: &str, mime: &str, content: Vec<u8>) -> Result<Draft, Error> {
        let attach = |request: reqwest::RequestBuilder| {
            request.query(&[("name", name)]).header(CONTENT_TYPE, mime).body(content.clone())
        };
        Ok(self.send(Method::POST, &format!("/mail/drafts/{id}/files"), attach).await?.json().await?)
    }

    /// Adds a file that is on the hub.
    pub async fn attach_hub_file(&self, id: Uuid, file: Uuid) -> Result<Draft, Error> {
        self.post(&format!("/mail/drafts/{id}/files/hub/{file}"), &()).await
    }

    pub async fn detach_from_mail(&self, id: Uuid, index: u32) -> Result<Draft, Error> {
        let response =
            self.send(Method::DELETE, &format!("/mail/drafts/{id}/files/{index}"), |request| request).await?;
        Ok(response.json().await?)
    }
}
