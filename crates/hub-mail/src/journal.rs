//! What the hub does with mail when nobody is looking: it gets what is new, sends what somebody scheduled, answers for
//! whoever is away. Each of these is on the page Activity, with the reason, whom the hub spoke to, and what went wrong.
//!
//! Only the person whose mail it is sees any of it. What was done to conversations is in [`activity`](crate::activity).

use std::collections::BTreeMap;

use hub_accounts::Account;
use hub_home::Entry;
use hub_internet::reqwest::Url;
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    Mail, servers_of,
    store::{DraftRow, MailboxRow},
};

/// What everything about one mailbox is under. It is forgotten together with it.
pub(crate) fn key_of(mailbox: Uuid) -> String {
    format!("mail:{mailbox}")
}

fn key_of_drafts(mailbox: Uuid) -> String {
    format!("mail-drafts:{mailbox}")
}

fn key_of_draft(draft: Uuid) -> String {
    format!("mail-draft:{draft}")
}

/// Whom the hub speaks to for an account, to get mail and to send it.
fn hosts_of(account: &Account) -> (String, String) {
    servers_of(account).map(|servers| (servers.has.host, servers.sends.host)).unwrap_or_default()
}

/// Such as `“Boat”`.
fn named(draft: &DraftRow) -> String {
    match draft.subject.trim() {
        "" => "an email without a subject".into(),
        subject => format!("“{subject}”"),
    }
}

fn receivers(draft: &DraftRow) -> String {
    let all = draft.receivers.iter().chain(draft.copied.iter()).chain(draft.hidden.iter());
    all.map(|party| party.address.as_str()).collect::<Vec<_>>().join(", ")
}

/// When the hub gets pictures.
#[derive(Debug, Clone, Copy)]
pub enum Gets {
    /// Nobody waits for it.
    Ahead,
    /// Somebody opened a mail that has it.
    Opened,
}

impl Mail {
    /// Many of these come at once, so they are put together first.
    fn put_down(&self, user: Uuid, entry: Entry) {
        self.0.setup.journal.add(Some(user), entry);
    }

    async fn write_down(&self, user: Uuid, entry: Entry) {
        self.0.setup.journal.write(Some(user), entry).await;
    }

    /// The hub is up to date with a mailbox, and so many mails came that it did not have before. `is_told` says whether the
    /// service says when there is something new.
    pub(crate) fn has_fetched(&self, account: &Account, mailbox: &MailboxRow, new: u64, is_told: bool) {
        let why = match is_told {
            true => "The provider notifies the hub when something changes in the mailbox",
            false => "The hub checks for new email every minute",
        };
        let entry = Entry::hub(key_of(mailbox.id), format!("Synced email for {}", mailbox.address))
            .because(why)
            .counting(new, "email", "emails")
            .sent(hosts_of(account).0, "Requests for new email, and changes you made in Mail");
        self.put_down(account.user, if new == 0 { entry.routine() } else { entry });
    }

    /// The hub does not get to a mailbox, and tries again then.
    pub(crate) async fn cannot_fetch(&self, account: &Account, problem: &str, next: Timestamp) {
        let title = format!("Couldn't sync email for {}", account.username);
        let entry = Entry::hub(key_of(account.id), title).failed(problem).next(next).routine();
        self.write_down(account.user, entry.sent(hosts_of(account).0, "An attempt to sign in")).await;
    }

    pub(crate) async fn forget_what_was_fetched(&self, user: Uuid, mailbox: Uuid) {
        self.leave_out(user, &key_of(mailbox)).await;
        self.leave_out(user, &key_of_drafts(mailbox)).await;
    }

    /// Drafts came from the service, or went there.
    pub(crate) fn has_synced_drafts(&self, user: Uuid, mailbox: &MailboxRow, taken: u64, given: u64) {
        let Some(account) = self.accounts().get(user, mailbox.id).ok().filter(|_| taken + given > 0) else { return };
        let entry = Entry::hub(key_of_drafts(mailbox.id), format!("Synced drafts for {}", mailbox.address))
            .because("Drafts are saved in the mailbox too, so you can continue them in other apps")
            .counting(taken + given, "draft", "drafts");
        self.put_down(
            user,
            if given > 0 { entry.sent(hosts_of(&account).0, "Drafts you wrote in Mail") } else { entry },
        );
    }

    pub(crate) async fn cannot_keep_draft(&self, user: Uuid, mailbox: &MailboxRow, problem: &str) {
        let title = format!("Couldn't save a draft in {}", mailbox.address);
        self.write_down(user, Entry::hub(key_of_drafts(mailbox.id), title).failed(problem)).await;
    }

    /// Somebody stopped an email that the hub was trying to send, or sends it anew.
    pub(crate) async fn no_longer_tries(&self, user: Uuid, draft: Uuid) {
        self.leave_out(user, &key_of_draft(draft)).await;
    }

    async fn leave_out(&self, user: Uuid, key: &str) {
        if let Err(error) = self.0.setup.journal.forget(Some(user), key).await {
            tracing::warn!("Something about mail is still in the activity: {error}");
        }
    }

    /// What somebody sends while they look needs no line of its own. What goes out later does, and so does what did not go
    /// out at first.
    pub(crate) async fn has_sent(&self, account: &Account, draft: &DraftRow) {
        let why = match (draft.scheduled, draft.sent_by_assistant, draft.failing_since) {
            (true, false, _) => "You scheduled it",
            (true, true, _) => "The assistant scheduled it",
            (false, _, Some(_)) => "It couldn't be sent at first, so the hub tried again",
            (false, _, None) => return,
        };
        let entry = Entry::hub(key_of_draft(draft.id), format!("Sent {}", named(draft)))
            .because(why)
            .sent(hosts_of(account).1, format!("The email to {}", receivers(draft)));
        self.write_down(account.user, entry).await;
    }

    /// `next` is when the hub tries again, if it does. `account` is there if the hub got as far as asking its service.
    pub(crate) async fn has_not_sent(
        &self,
        user: Uuid,
        draft: &DraftRow,
        account: Option<&Account>,
        problem: &str,
        next: Option<Timestamp>,
    ) {
        let about = |title: String| Entry::hub(key_of_draft(draft.id), title);
        let entry = match next {
            Some(next) => about(format!("Trying to send {}", named(draft))).waiting(problem).next(next),
            None => about(format!("Couldn't send {}", named(draft))).failed(problem),
        };
        let what = format!("An attempt to send the email to {}", receivers(draft));
        let entry = account.map(hosts_of).into_iter().fold(entry, |entry, (_, host)| entry.sent(host, &what));
        self.write_down(user, entry).await;
    }

    /// Somebody who wrote got to know that the person is away, or did not.
    pub(crate) fn has_replied_away(&self, account: &Account, to: &str, problem: Option<&str>) {
        let entry = match problem {
            None => Entry::hub("mail-away", "Sent automatic replies")
                .counting(1, "reply", "replies")
                .sent(hosts_of(account).1, format!("Your automatic reply to {to}")),
            Some(problem) => {
                Entry::hub("mail-away", format!("Couldn't send an automatic reply to {to}")).failed(problem)
            }
        };
        self.put_down(account.user, entry.because("Automatic replies are on"));
    }

    /// The websites that the hub asked for a logo, and whether each had one.
    pub(crate) fn has_looked_for_logos(&self, user: Uuid, asked: &BTreeMap<String, bool>) {
        if asked.is_empty() {
            return;
        }
        let found = asked.values().filter(|found| **found).count() as u64;
        let entry = Entry::hub("mail-logos", "Looked for logos of companies that email you")
            .because("They make it easier to see who an email is from")
            .counting(found, "logo", "logos");
        let sent = |entry: Entry, site: &String| entry.sent(site, "Requests for the logo on its website");
        self.put_down(user, asked.keys().fold(entry, sent));
    }

    /// `from` are the addresses of the pictures.
    pub(crate) fn has_got_pictures<'a>(&self, user: Uuid, from: impl Iterator<Item = &'a str>, when: Gets) {
        let (mut hosts, mut count) = (vec![], 0);
        for host in from.filter_map(|from| Url::parse(from).ok()?.host_str().map(str::to_owned)) {
            count += 1;
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        if count == 0 {
            return;
        }
        let entry = match when {
            Gets::Ahead => Entry::hub("mail-pictures", "Downloaded pictures in new email")
                .because("Downloaded on arrival, so that senders can't see when you open an email"),
            Gets::Opened => Entry::hub("mail-pictures-opened", "Downloaded pictures in email you opened")
                .because("The hub didn't have them yet"),
        };
        let entry = entry.counting(count, "picture", "pictures");
        self.put_down(user, hosts.into_iter().fold(entry, |entry, host| entry.sent(host, "Requests for pictures")));
    }
}
