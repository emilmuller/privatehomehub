//! What somebody has set up for their email: labels, rules and templates. The email itself stays with their email provider.

use std::path::Path;

use hub_client::{
    Error,
    protocol::{
        data::{MAIL, MailCopy, MailboxCopy},
        mail::{Mailbox, Rule, Template},
    },
};
use hub_views::mail::does;
use hub_words::capital;

use crate::Export;

impl Export<'_> {
    /// One file for people, and what another hub needs to do the same.
    pub async fn mail(&mut self, to: &Path, exact: &Path) -> Result<(), Error> {
        let session = self.session;
        let (labels, rules) = (session.mail_labels().await?, session.mail_rules().await?);
        let (templates, mailboxes) = (session.mail_templates().await?, session.mailboxes().await?);
        if labels.is_empty() && rules.is_empty() && templates.is_empty() {
            return Ok(());
        }
        let copied = |mailbox: &Mailbox| MailboxCopy {
            id: mailbox.id,
            address: mailbox.address.clone(),
            folders: mailbox.folders.iter().map(|folder| (folder.id, folder.name.clone())).collect(),
        };
        let copy = MailCopy { labels, rules, templates, mailboxes: mailboxes.iter().map(copied).collect() };
        self.write(to.join("Labels, rules and templates.md"), in_words(&copy, &mailboxes)).await?;
        self.write(exact.join(MAIL), crate::json(&copy)?).await
    }
}

fn in_words(copy: &MailCopy, mailboxes: &[Mailbox]) -> String {
    let labels = copy.labels.iter().map(|label| format!("- {}\n", label.name)).collect();
    let rules = copy.rules.iter().map(|rule| rule_in_words(rule, copy, mailboxes)).collect();
    let template = |Template { content, .. }: &Template| {
        let mut texts = vec![format!("### {}", content.name), content.subject.clone(), content.text.clone()];
        texts.retain(|text| !text.is_empty());
        texts.join("\n\n") + "\n"
    };
    let templates = copy.templates.iter().map(template).collect::<Vec<_>>().join("\n");
    let parts: [(&str, String); 3] = [("Labels", labels), ("Rules", rules), ("Templates", templates)];
    let parts = parts.into_iter().filter(|(_, text)| !text.is_empty());
    parts.map(|(name, text)| format!("## {name}\n\n{text}")).collect::<Vec<_>>().join("\n")
}

/// Such as `- From @shop.example: archive, label “Receipts”`.
fn rule_in_words(rule: &Rule, copy: &MailCopy, mailboxes: &[Mailbox]) -> String {
    let details = &rule.details;
    let does: Vec<String> = details.changes.iter().map(|change| does(*change, mailboxes, &copy.labels)).collect();
    let mailbox = mailboxes.iter().find(|mailbox| Some(mailbox.id) == details.mailbox);
    let mut notes: Vec<String> = mailbox.map(|mailbox| format!("only in {}", mailbox.address)).into_iter().collect();
    if !details.is_on || rule.is_paused {
        notes.push("turned off".into());
    }
    let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
    format!("- {}: {}{notes}\n", capital(&details.fits.in_words()), does.join(", "))
}
