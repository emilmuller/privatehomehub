use hub_protocol::{
    Keep, Kept,
    accounts::NewAccount,
    changes::DeletedBy,
    data::{BroughtMail, MailCopy},
    mail::{
        AboutAddress, AnswerInvitation, Away, Change, ChangeThreads, Counts, Deed, Draft, DraftContent, Erase, Erased,
        FileLook, FindNews, FindThreads, GuestList, Invitation, Label, MailNews, MailPage, Mailbox, MailboxDetails,
        NewDraft, NewLabel, NewRule, Overview, Party, Rule, RuleDetails, SendDraft, StopSubscription, Subscription,
        TellGuests, Template, TemplateContent, Thread, Threads, TriedRule, Wish,
    },
    papers::Paper,
};
use reqwest::{Method, header::CONTENT_TYPE};
use uuid::Uuid;

use crate::{Error, Session, hub::read};

mod undo;

pub use undo::MailBefore;

/// The mail of whoever is signed in. Nobody can ask for that of somebody else.
impl Session {
    pub async fn mailboxes(&self) -> Result<Vec<Mailbox>, Error> {
        self.get("/mail/mailboxes").await
    }

    /// The one of this account.
    pub async fn mailbox(&self, id: Uuid) -> Result<Mailbox, Error> {
        self.mailboxes().await?.into_iter().find(|mailbox| mailbox.id == id).ok_or(Error::Protocol)
    }

    /// Lets the hub into the mail of an account with a password.
    pub async fn add_mailbox(&self, account: &NewAccount) -> Result<Mailbox, Error> {
        let opened = self.open_account(account).await?;
        self.mailbox(opened.account.id).await
    }

    pub async fn change_mailbox(&self, id: Uuid, details: &MailboxDetails) -> Result<Mailbox, Error> {
        self.put(&format!("/mail/mailboxes/{id}"), details).await
    }

    /// Turns automatic replies on or off.
    pub async fn set_mail_away(&self, id: Uuid, away: Option<&Away>) -> Result<Mailbox, Error> {
        self.put(&format!("/mail/mailboxes/{id}/away"), &away).await
    }

    /// Looks for new mail right away.
    pub async fn look_for_mail(&self) -> Result<(), Error> {
        self.send(Method::POST, "/mail/look", |request| request).await.map(drop)
    }

    pub async fn mail_counts(&self) -> Result<Counts, Error> {
        self.get("/mail/counts").await
    }

    pub async fn mail_threads(&self, find: &FindThreads) -> Result<Threads, Error> {
        self.ask("/mail/threads/find", find).await
    }

    pub async fn mail_news(&self, find: &FindNews) -> Result<MailNews, Error> {
        self.post("/mail/news", find).await
    }

    pub async fn mail_thread(&self, id: Uuid) -> Result<Thread, Error> {
        self.get(&format!("/mail/threads/{id}")).await
    }

    /// What there is to do, and what is new.
    pub async fn mail_overview(&self) -> Result<Overview, Error> {
        self.get("/mail/overview").await
    }

    /// What happened to a conversation, by whom and why, the newest first.
    pub async fn mail_history(&self, thread: Uuid) -> Result<Vec<Deed>, Error> {
        self.get(&format!("/mail/threads/{thread}/history")).await
    }

    /// Has the AI read a whole conversation, for its points and what could be done about it.
    pub async fn summarize_mail(&self, thread: Uuid) -> Result<Thread, Error> {
        self.post(&format!("/mail/threads/{thread}/summarize"), &()).await
    }

    pub async fn change_mail(&self, threads: Vec<Uuid>, change: Change) -> Result<(), Error> {
        let change = ChangeThreads { threads, change };
        self.send(Method::POST, "/mail/threads/change", |request| request.json(&change)).await.map(drop)
    }

    /// Deletes what is in the trash or among the spam permanently.
    pub async fn erase_mail(&self, erase: &Erase) -> Result<Erased, Error> {
        self.post("/mail/threads/erase", erase).await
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
    pub async fn mail_page(&self, mail: Uuid) -> Result<MailPage, Error> {
        self.get(&format!("/mail/mails/{mail}/page")).await
    }

    /// One of the pictures of its page.
    pub async fn mail_picture(&self, mail: Uuid, number: u32) -> Result<Vec<u8>, Error> {
        let path = format!("/mail/mails/{mail}/pictures/{number}");
        let response = self.send(Method::GET, &path, |request| request).await?;
        Ok(response.bytes().await?.to_vec())
    }

    /// The logo of a company that wrote to this person, see [`Party::picture`].
    pub async fn mail_logo(&self, logo: Uuid) -> Result<Vec<u8>, Error> {
        let response = self.send(Method::GET, &format!("/mail/logos/{logo}"), |request| request).await?;
        Ok(response.bytes().await?.into())
    }

    /// The mail that goes out below a draft, as whoever gets it sees it.
    pub async fn draft_original(&self, draft: Uuid) -> Result<MailPage, Error> {
        self.get(&format!("/mail/drafts/{draft}/original")).await
    }

    /// One of the pictures in it.
    pub async fn draft_picture(&self, draft: Uuid, number: u32) -> Result<Vec<u8>, Error> {
        let path = format!("/mail/drafts/{draft}/original/pictures/{number}");
        let response = self.send(Method::GET, &path, |request| request).await?;
        Ok(response.bytes().await?.to_vec())
    }

    /// Has the hub get the pictures of a mail that it holds back.
    pub async fn show_mail_pictures(&self, mail: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/mail/mails/{mail}/pictures"), |request| request).await.map(drop)
    }

    /// What a file of a mail looks like. Ask [`MailFile::has_look`] first.
    pub async fn mail_file_look(&self, mail: Uuid, index: u32) -> Result<FileLook, Error> {
        self.get(&format!("/mail/mails/{mail}/files/{index}/look")).await
    }

    /// A JPEG of one of its pages, small for a list or large for a whole window.
    pub async fn mail_file_page(&self, mail: Uuid, index: u32, page: u32, large: bool) -> Result<Vec<u8>, Error> {
        let size = if large { "large" } else { "small" };
        let path = format!("/mail/mails/{mail}/files/{index}/look/{page}/{size}");
        let response = self.send(Method::GET, &path, |request| request).await?;
        Ok(response.bytes().await?.to_vec())
    }

    pub async fn mail_file(&self, mail: Uuid, index: u32) -> Result<Vec<u8>, Error> {
        let response = self.send(Method::GET, &format!("/mail/mails/{mail}/files/{index}"), |request| request).await?;
        Ok(response.bytes().await?.to_vec())
    }

    /// Puts a file of a mail among the files of the hub.
    pub async fn keep_mail_file(&self, mail: Uuid, index: u32, keep: &Keep) -> Result<Kept, Error> {
        self.post(&format!("/mail/mails/{mail}/files/{index}/keep"), keep).await
    }

    /// Labels, rules and templates from another hub.
    pub async fn bring_mail(&self, copy: &MailCopy) -> Result<BroughtMail, Error> {
        self.post("/mail/bring", copy).await
    }

    pub async fn mail_labels(&self) -> Result<Vec<Label>, Error> {
        self.get("/mail/labels").await
    }

    pub async fn add_mail_label(&self, new: &NewLabel) -> Result<Label, Error> {
        self.post("/mail/labels", new).await
    }

    pub async fn change_mail_label(&self, id: Uuid, new: &NewLabel) -> Result<Label, Error> {
        self.put(&format!("/mail/labels/{id}"), new).await
    }

    /// The mail stays where it is.
    pub async fn remove_mail_label(&self, id: Uuid) -> Result<DeletedBy, Error> {
        read(self.send(Method::DELETE, &format!("/mail/labels/{id}"), |request| request).await?).await
    }

    /// What happens with mail that comes in.
    pub async fn mail_rules(&self) -> Result<Vec<Rule>, Error> {
        self.get("/mail/rules").await
    }

    pub async fn add_mail_rule(&self, new: &NewRule) -> Result<Rule, Error> {
        self.post("/mail/rules", new).await
    }

    /// Which mail a rule would be for.
    pub async fn try_mail_rule(&self, details: &RuleDetails) -> Result<TriedRule, Error> {
        self.post("/mail/rules/try", details).await
    }

    pub async fn change_mail_rule(&self, id: Uuid, details: &RuleDetails) -> Result<Rule, Error> {
        self.put(&format!("/mail/rules/{id}"), details).await
    }

    pub async fn remove_mail_rule(&self, id: Uuid) -> Result<DeletedBy, Error> {
        read(self.send(Method::DELETE, &format!("/mail/rules/{id}"), |request| request).await?).await
    }

    /// Everybody who sends newsletters and the like.
    pub async fn mail_subscriptions(&self) -> Result<Vec<Subscription>, Error> {
        self.get("/mail/subscriptions").await
    }

    pub async fn stop_mail_subscription(&self, stop: &StopSubscription) -> Result<(), Error> {
        self.send(Method::POST, "/mail/subscriptions/stop", |request| request.json(stop)).await.map(drop)
    }

    pub async fn mail_templates(&self) -> Result<Vec<Template>, Error> {
        self.get("/mail/templates").await
    }

    pub async fn add_mail_template(&self, content: &TemplateContent) -> Result<Template, Error> {
        self.post("/mail/templates", content).await
    }

    pub async fn change_mail_template(&self, id: Uuid, content: &TemplateContent) -> Result<Template, Error> {
        self.put(&format!("/mail/templates/{id}"), content).await
    }

    pub async fn remove_mail_template(&self, id: Uuid) -> Result<DeletedBy, Error> {
        read(self.send(Method::DELETE, &format!("/mail/templates/{id}"), |request| request).await?).await
    }

    /// Whom the person may mean, while they type.
    pub async fn mail_people(&self, beginning: &str) -> Result<Vec<Party>, Error> {
        let response =
            self.send(Method::GET, "/mail/people", |request| request.query(&[("beginning", beginning)])).await?;
        Ok(response.json().await?)
    }

    /// What the hub knows about an address. `name` is what a mail from there says.
    pub async fn about_mail_address(&self, address: &str, name: &str) -> Result<AboutAddress, Error> {
        let query = [("address", address), ("name", name)];
        Ok(self.send(Method::GET, "/mail/about-address", |request| request.query(&query)).await?.json().await?)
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

    /// Brings back a draft that somebody deleted a moment ago.
    pub async fn restore_mail_draft(&self, id: Uuid) -> Result<Draft, Error> {
        self.post(&format!("/mail/drafts/{id}/restore"), &()).await
    }

    pub async fn remove_mail_draft(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/mail/drafts/{id}"), |request| request).await.map(drop)
    }

    /// Has the AI write it.
    pub async fn write_mail(&self, id: Uuid, wish: &Wish) -> Result<Draft, Error> {
        self.post(&format!("/mail/drafts/{id}/write"), wish).await
    }

    /// Sends it in a moment, or later. Until then [`stop_mail`](Self::stop_mail) can stop it.
    pub async fn send_mail(&self, id: Uuid, how: &SendDraft) -> Result<Draft, Error> {
        self.post(&format!("/mail/drafts/{id}/send"), how).await
    }

    /// Says yes, maybe or no to the invitation in a mail.
    pub async fn answer_invitation(&self, mail: Uuid, said: &AnswerInvitation) -> Result<Invitation, Error> {
        self.post(&format!("/mail/mails/{mail}/invitation"), said).await
    }

    /// Takes the answer back, as long as it has not gone out, or takes the event out of the calendar.
    pub async fn take_back_answer(&self, mail: Uuid) -> Result<Invitation, Error> {
        let path = format!("/mail/mails/{mail}/invitation");
        Ok(self.send(Method::DELETE, &path, |request| request).await?.json().await?)
    }

    /// Who comes to an event from outside the home, and what they know about it.
    pub async fn guest_list(&self, event: Uuid) -> Result<GuestList, Error> {
        self.get(&format!("/mail/invites/{event}")).await
    }

    /// Sends the guests of an event what they do not know yet.
    pub async fn tell_guests(&self, event: Uuid, how: &TellGuests) -> Result<GuestList, Error> {
        self.post(&format!("/mail/invites/{event}"), how).await
    }

    /// Stops what has not gone out yet to the guests of an event.
    pub async fn stop_telling(&self, event: Uuid) -> Result<GuestList, Error> {
        let path = format!("/mail/invites/{event}");
        Ok(self.send(Method::DELETE, &path, |request| request).await?.json().await?)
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
