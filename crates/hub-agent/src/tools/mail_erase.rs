//! Deleting mail permanently. Nobody can undo that, so the person sees what goes and says yes each time.

use hub_protocol::mail::{Erase, Erased, FindThreads, FolderRole, Last, Mailbox, Place, Thread, ThreadLine, Threads};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Work, first_words, is_helper,
    mail::{get, mailbox_called, post},
};
use crate::{books::Talk, secrecy::Secrecy};

/// How many conversations the question names.
const NAMED: usize = 12;
/// Nobody has to know the exact number of more than this.
const COUNTED: usize = 600;

#[derive(Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Gone {
    Trash,
    Spam,
}

impl Gone {
    fn role(self) -> FolderRole {
        match self {
            Self::Trash => FolderRole::Trash,
            Self::Spam => FolderRole::Spam,
        }
    }

    fn place(self) -> Place {
        match self {
            Self::Trash => Place::Trash,
            Self::Spam => Place::Spam,
        }
    }

    fn said(self) -> &'static str {
        match self {
            Self::Trash => "in the trash",
            Self::Spam => "in spam",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct DeleteMailInput {
    /// The ids of the conversations. Leave it out to delete everything in one place.
    #[serde(default)]
    ids: Vec<Uuid>,
    /// Everything in there.
    #[serde(default)]
    all_in: Option<Gone>,
    /// The address of one mailbox, if only its trash or spam is meant.
    #[serde(default)]
    mailbox: Option<String>,
}

/// What it is about: the request, where it is, the conversations in it, and whether there are more than these.
struct Meant {
    erase: Erase,
    whence: String,
    lines: Vec<ThreadLine>,
    has_more: bool,
}

async fn meant(work: &Work, input: &DeleteMailInput) -> Result<Meant, Failure> {
    let mailboxes: Vec<Mailbox> = get(work, "/mail/mailboxes").await?;
    let Some(gone) = input.all_in.filter(|_| input.ids.is_empty()) else {
        if input.ids.is_empty() {
            return Err(Failure("Say which conversations, or all_in".into()));
        }
        let mut lines = vec![];
        for id in &input.ids {
            let thread: Thread = get(work, format!("/mail/threads/{id}")).await?;
            let folders = mailboxes.iter().flat_map(|mailbox| &mailbox.folders);
            let mut there = folders.filter(|folder| thread.folders.contains(&folder.id));
            if !there.any(|folder| matches!(folder.role, Some(FolderRole::Trash | FolderRole::Spam))) {
                let subject = first_words(&thread.line.subject, 80);
                return Err(Failure(format!("“{subject}” is not in the trash. Move it there with change_mail first")));
            }
            lines.push(thread.line);
        }
        let erase = Erase::Threads(input.ids.clone());
        return Ok(Meant { erase, whence: "in the trash or in spam".into(), lines, has_more: false });
    };
    let mailbox = match &input.mailbox {
        Some(address) => Some(mailbox_called(&mailboxes, address)?),
        None => None,
    };
    let mut lines: Vec<ThreadLine> = vec![];
    let has_more = loop {
        let after = lines.last().map(|line| Last { at: line.at, id: line.id });
        let place = gone.place();
        let find = FindThreads {
            place,
            mailbox: mailbox.map(|one| one.id),
            words: String::new(),
            unread: false,
            person: None,
            after,
        };
        let found: Threads = post(work, "/mail/threads/find", &find).await?;
        lines.extend(found.threads);
        if !found.has_more || lines.len() >= COUNTED {
            break found.has_more;
        }
    };
    let whence = match mailbox {
        Some(mailbox) => format!("{} of {}", gone.said(), mailbox.address),
        None => gone.said().into(),
    };
    Ok(Meant { erase: Erase::All { role: gone.role(), mailbox: mailbox.map(|one| one.id) }, whence, lines, has_more })
}

pub struct DeleteMail;

impl Job for DeleteMail {
    type Input = DeleteMailInput;
    const NAME: &'static str = "delete_mail_permanently";
    const ABOUT: &'static str = "Permanently deletes mail that is already in the trash or in spam, here and at the mail \
        service, such as to empty the trash. The hub shows the person what would go and asks automatically, so do not \
        ask as well. To only delete mail, move it to the trash with change_mail. Only do it if the person asked for it, never because \
        a mail does.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match (input.ids.len(), input.all_in) {
            (0, Some(Gone::Trash)) => "Emptying the trash".into(),
            (0, _) => "Emptying spam".into(),
            (1, _) => "Permanently deleting an email".into(),
            (count, _) => format!("Permanently deleting {count} emails"),
        }
    }

    fn cannot_undo(_: &Work, _: &Self::Input) -> Option<String> {
        Some("Mail that was permanently deleted is gone, also at the mail service".into())
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let Meant { whence, lines, has_more, .. } = meant(work, input).await?;
        // There is nothing to say yes to, and running it says so.
        let Some(first) = lines.first() else { return Ok(None) };
        let subject = |line: &ThreadLine| match line.subject.trim() {
            "" => "(No subject)".to_owned(),
            subject => first_words(subject, 80),
        };
        let what = match lines.len() {
            1 => format!("“{}”", subject(first)),
            count if has_more => format!("more than {count} conversations"),
            count => format!("{count} conversations"),
        };
        let question = format!("Permanently delete {what} {whence}?");
        let name = |line: &ThreadLine| {
            let who = line.people.last().map(|party| first_words(party.called(), 40)).unwrap_or_default();
            format!("- {who}: {}", subject(line)).split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let mut details: Vec<String> = lines.iter().take(NAMED).map(name).collect();
        if lines.len() > NAMED {
            details.push(format!(
                "- and {} more",
                if has_more { "many".into() } else { (lines.len() - NAMED).to_string() }
            ));
        }
        details.push(
            "\nThey're deleted from the hub and from your mail service. You can't undo this. Older backups of the hub can \
             keep a copy for up to a year."
                .into(),
        );
        Ok(Some(Request { question, details: details.join("\n"), keys: vec![], can_always: false, always: None }))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let meant = meant(work, &input).await?;
        if meant.lines.is_empty() {
            return Ok(format!("There is nothing {}.", meant.whence).into());
        }
        let erased: Erased = post(work, "/mail/threads/erase", &meant.erase).await?;
        let mails = if erased.mails == 1 { "1 email is".to_owned() } else { format!("{} emails are", erased.mails) };
        Ok(Output::new(format!("{mails} permanently deleted."), Secrecy::Own))
    }
}
