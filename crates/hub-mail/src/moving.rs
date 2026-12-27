//! What somebody had set up for their email in another hub: labels, rules and templates.
//!
//! All of it keeps its ids, so it only comes once: what somebody has changed or deleted here since then stays that way.

use std::collections::HashMap;

use hub_postgres::trash;
use hub_protocol::{
    data::{BroughtMail, LeftOut, MailCopy, MailboxCopy},
    mail::{Change, Label, MAIL, Mailbox, NewLabel, Rule, RuleDetails, Template, closed_to_the_assistant},
};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Mail, MailError, Reader, Result, care::name_of, store::Store};

impl Store {
    /// Whether something came here before, even if somebody has deleted it since then.
    async fn had(&self, table: &'static str, id: Uuid) -> Result<bool> {
        let query = format!("select exists (select from {table} where id = $1)");
        let is_here: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(query)).bind(id).fetch_one(&self.pool).await?;
        Ok(is_here || trash::deed_of(&self.pool, id).await?.is_some())
    }

    /// What a label is called here, and whether it is new. None if somebody has deleted it.
    async fn bring_label(&self, label: Label) -> Result<Option<(Uuid, bool)>> {
        let new = NewLabel { name: label.name, color: Some(label.color) };
        let name = name_of(&new)?;
        let here: Option<Uuid> = sqlx::query_scalar(
            "update labels set by_service = false where id = (
                 select id from labels where id = $1 or lower(name) = lower($2) order by id = $1 desc limit 1)
             returning id",
        )
        .bind(label.id)
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(here) = here {
            return Ok(Some((here, false)));
        }
        if trash::deed_of(&self.pool, label.id).await?.is_some() {
            return Ok(None);
        }
        sqlx::query("insert into labels (id, name, color) values ($1, $2, $3)")
            .bind(label.id)
            .bind(name)
            .bind(&new.color)
            .execute(&self.pool)
            .await?;
        Ok(Some((label.id, true)))
    }

    async fn bring_template(&self, Template { id, content }: Template) -> Result<()> {
        sqlx::query("insert into templates (id, name, subject, body) values ($1, $2, $3, $4)")
            .bind(id)
            .bind(content.name.trim())
            .bind(content.subject.trim())
            .bind(content.text.trim_end())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn bring_rule(&self, rule: &Rule, details: &RuleDetails) -> Result<()> {
        sqlx::query("insert into rules (id, mailbox, fits, changes, is_on, by_ai) values ($1, $2, $3, $4, $5, $6)")
            .bind(rule.id)
            .bind(details.mailbox)
            .bind(Json(&details.fits))
            .bind(Json(&details.changes))
            .bind(details.is_on)
            .bind(rule.by_ai)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

impl Mail {
    pub async fn bring(&self, reader: Reader, copy: MailCopy) -> Result<BroughtMail> {
        let store = self.open(reader).await?;
        let mailboxes = self.mailboxes(reader).await?;
        let mut brought = BroughtMail::default();
        let mut labels = HashMap::new();
        for label in copy.labels {
            let theirs = label.id;
            if let Some((here, is_new)) = store.bring_label(label).await? {
                labels.insert(theirs, here);
                brought.new += u64::from(is_new);
            }
        }
        for template in copy.templates {
            if !store.had("templates", template.id).await? {
                store.bring_template(template).await?;
                brought.new += 1;
            }
        }
        for rule in &copy.rules {
            if store.had("rules", rule.id).await? {
                continue;
            }
            let details = match rule_here(rule, &copy.mailboxes, &labels, &mailboxes) {
                Ok(details) => self.check(reader, &store, &details).await.map(|()| details),
                Err(why) => Err(MailError::Invalid(why)),
            };
            let why = match details {
                Ok(details) => {
                    store.bring_rule(rule, &details).await?;
                    brought.new += 1;
                    continue;
                }
                Err(MailError::Invalid(why)) => why,
                Err(MailError::NotAllowed { address }) => closed_to_the_assistant(&address),
                Err(error) => return Err(error),
            };
            brought.left_out.push(LeftOut { what: rule.details.fits.in_words(), why });
        }
        self.tell(reader.user, MAIL);
        Ok(brought)
    }
}

/// A rule with the labels, mailboxes and folders of this hub. If one of them isn't here, it says what to do.
fn rule_here(
    rule: &Rule,
    theirs: &[MailboxCopy],
    labels: &HashMap<Uuid, Uuid>,
    mailboxes: &[Mailbox],
) -> std::result::Result<RuleDetails, String> {
    let same = |theirs: &MailboxCopy| {
        let here = mailboxes.iter().find(|here| here.address.eq_ignore_ascii_case(&theirs.address));
        here.ok_or_else(|| format!("Connect {} in Mail, and then import again", theirs.address))
    };
    let mut details = RuleDetails { is_on: rule.details.is_on && !rule.is_paused, ..rule.details.clone() };
    if let Some(id) = details.mailbox {
        let mailbox = theirs.iter().find(|mailbox| mailbox.id == id).ok_or("The mailbox no longer exists")?;
        details.mailbox = Some(same(mailbox)?.id);
    }
    // The assistant only judges what comes to a mailbox that it can read.
    if mailboxes.is_empty() && !details.fits.about.trim().is_empty() {
        return Err("Connect your email in Mail, and then import again".into());
    }
    for change in &mut details.changes {
        match change {
            Change::Label { label, .. } => *label = *labels.get(label).ok_or("The label was deleted")?,
            Change::MoveTo(folder) => {
                let found = theirs.iter().find_map(|mailbox| Some((mailbox, mailbox.folders.get(folder)?)));
                let (mailbox, name) = found.ok_or("The folder no longer exists")?;
                let here = same(mailbox)?;
                let known = here.folders.iter().find(|folder| folder.name.eq_ignore_ascii_case(name));
                *folder = known.ok_or_else(|| format!("There is no folder “{name}” in {}", here.address))?.id;
            }
            _ => {}
        }
    }
    Ok(details)
}
