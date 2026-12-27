//! Labels, newsletters and templates.
//!
//! A label can be on conversations of all mailboxes. Gmail and some others let a mail be in several folders, so there a
//! label is a folder and shows in every other program as well. Elsewhere only the hub knows it.

use std::collections::HashMap;

use hub_changes::who_deletes;
use hub_postgres::trash::{self, By, Thrown, Unwanted};
use hub_protocol::{
    changes::CHANGES,
    colors,
    mail::{
        Change, FolderRole, Label, MAIL, NewLabel, Party, StopSubscription, Subscription, Template, TemplateContent,
    },
};
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde_json::Value;
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Mail, MailError, Reader, Result,
    content::Stop,
    deleted::{LABEL, TEMPLATE},
    invalid,
    logos::TRUSTED,
    store::{Errand, FINDABLE, Store, add_errand, lock_mailboxes, refresh, tidy_up},
};

const LONGEST_NAME: usize = 60;

/// The one that is easiest to tell from those of the other labels.
async fn free_color(tx: &mut PgConnection) -> Result<&'static str> {
    let used: Vec<String> = sqlx::query_scalar("select color from labels").fetch_all(tx).await?;
    Ok(colors::free(used.iter().map(String::as_str)))
}

fn is_color(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()))
}

fn name_of(new: &NewLabel) -> Result<&str> {
    let name = new.name.trim().trim_matches('/');
    if name.is_empty() {
        return invalid("Enter a name");
    }
    if name.chars().count() > LONGEST_NAME || name.contains(char::is_control) {
        return invalid(format!("Names of labels can have up to {LONGEST_NAME} characters"));
    }
    if new.color.as_deref().is_some_and(|color| !is_color(color)) {
        return invalid("This isn't a color");
    }
    Ok(name)
}

/// Every folder that somebody made at a service with labels is one here as well.
pub async fn labels_of_service(tx: &mut PgConnection, mailbox: Uuid) -> Result<()> {
    let new: Vec<(Uuid, String)> = sqlx::query_as(
        "select id, name from folders where mailbox = $1 and role is null and not has_all and label is null",
    )
    .bind(mailbox)
    .fetch_all(&mut *tx)
    .await?;
    for (folder, name) in new {
        let color = free_color(tx).await?;
        sqlx::query(
            "with made as (
                 insert into labels (name, color, by_service) values ($1, $2, true)
                 on conflict (lower(name)) do update set name = labels.name returning id
             )
             update folders set label = made.id from made where folders.id = $3",
        )
        .bind(name)
        .bind(color)
        .bind(folder)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "delete from labels l where by_service and not exists (select from folders where label = l.id)
             and not exists (select from thread_labels where label = l.id)",
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// Puts a label on conversations, or takes it off, here and at the services that know labels.
pub async fn put_label(tx: &mut PgConnection, threads: &[Uuid], label: Uuid, on: bool) -> Result<()> {
    let name: Option<String> =
        sqlx::query_scalar("select name from labels where id = $1").bind(label).fetch_optional(&mut *tx).await?;
    let name = name.ok_or(MailError::NotFound)?;
    lock_mailboxes(tx, threads).await?;
    // With the folder that has everything, where there is one.
    let mailboxes: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "select distinct on (t.mailbox) t.mailbox, f.id from threads t
         left join folders f on f.mailbox = t.mailbox and f.has_all where t.id = any($1)",
    )
    .bind(threads)
    .fetch_all(&mut *tx)
    .await?;
    for (mailbox, has_all) in mailboxes {
        let Some(everything) = has_all else {
            let query = match on {
                true => {
                    "insert into thread_labels (thread, label) select id, $2 from threads
                     where id = any($1) and mailbox = $3 on conflict do nothing"
                }
                false => {
                    "delete from thread_labels where label = $2
                         and thread in (select id from threads where id = any($1) and mailbox = $3)"
                }
            };
            sqlx::query(query).bind(threads).bind(label).bind(mailbox).execute(&mut *tx).await?;
            continue;
        };
        let known: Option<(Uuid, Option<String>)> =
            sqlx::query_as("select id, path from folders where mailbox = $1 and label = $2")
                .bind(mailbox)
                .bind(label)
                .fetch_optional(&mut *tx)
                .await?;
        if !on {
            let Some((folder, path)) = known else { continue };
            let gone: Vec<(Option<i64>, String)> = sqlx::query_as(
                "delete from copies c using mails m where c.folder = $2 and m.id = c.mail and m.thread = any($1)
                 returning c.uid, m.message_id",
            )
            .bind(threads)
            .bind(folder)
            .fetch_all(&mut *tx)
            .await?;
            for (uid, message_id) in gone {
                let Some(from) = path.clone() else { continue };
                // Where it is anyway, so it only leaves the other one.
                let errand = Errand::Move { from, uid, message_id, to: everything, keep: false };
                add_errand(tx, mailbox, &errand, None).await?;
            }
            continue;
        }
        let folder = match known {
            Some((folder, _)) => folder,
            None => {
                sqlx::query_scalar("insert into folders (mailbox, name, label) values ($1, $2, $3) returning id")
                    .bind(mailbox)
                    .bind(&name)
                    .bind(label)
                    .fetch_one(&mut *tx)
                    .await?
            }
        };
        let new: Vec<(Option<String>, Option<i64>, String)> = sqlx::query_as(
            "with chosen as (
                 select distinct on (m.id) m.id, m.message_id, f.path, c.uid, c.seen, c.flagged
                 from mails m join copies c on c.mail = m.id join folders f on f.id = c.folder
                 where m.thread = any($1) and m.mailbox = $3 and coalesce(f.role, '') not in ('trash', 'spam')
                     and not exists (select from copies where mail = m.id and folder = $2)
                 order by m.id, c.uid is null, f.has_all desc
             ), added as (
                 insert into copies (folder, mail, uid, seen, flagged)
                 select $2, id, null, seen, flagged from chosen
             )
             select path, uid, message_id from chosen",
        )
        .bind(threads)
        .bind(folder)
        .bind(mailbox)
        .fetch_all(&mut *tx)
        .await?;
        for (path, uid, message_id) in new {
            let Some(from) = path else { continue };
            add_errand(tx, mailbox, &Errand::Move { from, uid, message_id, to: folder, keep: true }, None).await?;
        }
    }
    Ok(())
}

#[derive(FromRow)]
struct SubscriptionRow {
    sender: Json<Party>,
    is_trusted: bool,
    mails: i64,
    read: i64,
    last_at: SqlTimestamp,
    mailbox: Uuid,
    thread: Uuid,
    how: Json<Stop>,
    stopped_at: Option<SqlTimestamp>,
}

impl Store {
    pub async fn labels(&self) -> Result<Vec<Label>> {
        let rows: Vec<(Uuid, String, String, i64)> = sqlx::query_as(
            "select id, name, color, (
                 select count(*) from threads t where t.labels @> array[l.id] and t.unread and not t.is_gone
                     and ($1::uuid[] is null or t.mailbox = any($1)))
             from labels l
             -- One that only a closed mailbox has says something about that.
             where $1::uuid[] is null or not by_service
                 or exists (select from folders where label = l.id and mailbox = any($1))
             order by lower(name)",
        )
        .bind(&self.only)
        .fetch_all(&self.pool)
        .await?;
        let labels = rows.into_iter().map(|(id, name, color, unread)| Label { id, name, color, unread: unread as u32 });
        Ok(labels.collect())
    }

    /// The label with this name, which is new if there was none.
    pub async fn add_label(&self, new: &NewLabel) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        let color = match &new.color {
            Some(color) => color,
            None => free_color(&mut tx).await?,
        };
        let id = sqlx::query_scalar(
            "insert into labels (name, color) values ($1, $2)
             on conflict (lower(name)) do update set by_service = false returning id",
        )
        .bind(name_of(new)?)
        .bind(color)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Answers the mailboxes whose services have to hear of it.
    pub async fn change_label(&self, id: Uuid, new: &NewLabel) -> Result<Vec<Uuid>> {
        let name = name_of(new)?;
        let mut tx = self.pool.begin().await?;
        let before: Option<String> = sqlx::query_scalar("select name from labels where id = $1 for update")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        let before = before.ok_or(MailError::NotFound)?;
        let is_taken: bool =
            sqlx::query_scalar("select exists (select from labels where lower(name) = lower($1) and id <> $2)")
                .bind(name)
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if is_taken {
            return invalid(format!("There is already a label “{name}”"));
        }
        sqlx::query("update labels set name = $2, color = coalesce($3, color) where id = $1")
            .bind(id)
            .bind(name)
            .bind(&new.color)
            .execute(&mut *tx)
            .await?;
        let mut told = vec![];
        if before != name {
            let folders: Vec<(Uuid, Option<String>)> =
                sqlx::query_as("update folders set name = $2 where label = $1 returning mailbox, path")
                    .bind(id)
                    .bind(name)
                    .fetch_all(&mut *tx)
                    .await?;
            for (mailbox, path) in folders {
                let Some(folder) = path else { continue };
                add_errand(&mut tx, mailbox, &Errand::Rename { folder, name: name.into() }, None).await?;
                told.push(mailbox);
            }
        }
        tx.commit().await?;
        Ok(told)
    }

    /// The conversations stay where they are. The trash knows which ones had the label, also those at services where the
    /// label is a folder. Returns the mailboxes that have something to do.
    pub async fn remove_label(&self, id: Uuid, by: By) -> Result<Vec<Uuid>> {
        let mut tx = self.pool.begin().await?;
        let name: Option<String> =
            sqlx::query_scalar("select name from labels where id = $1").bind(id).fetch_optional(&mut *tx).await?;
        let name = name.ok_or(MailError::NotFound)?;
        let touched: Vec<Uuid> =
            sqlx::query_scalar("select id from threads where labels @> array[$1]").bind(id).fetch_all(&mut *tx).await?;
        lock_mailboxes(&mut tx, &touched).await?;
        let folders: Vec<(Uuid, Uuid, Option<String>)> =
            sqlx::query_as("select id, mailbox, path from folders where label = $1")
                .bind(id)
                .fetch_all(&mut *tx)
                .await?;
        let mut told = vec![];
        for (folder, mailbox, path) in folders {
            let mails: Vec<Uuid> = sqlx::query_scalar("delete from copies where folder = $1 returning mail")
                .bind(folder)
                .fetch_all(&mut *tx)
                .await?;
            sqlx::query("delete from folders where id = $1").bind(folder).execute(&mut *tx).await?;
            tidy_up(&mut tx, &mails).await?;
            if let Some(folder) = path {
                add_errand(&mut tx, mailbox, &Errand::RemoveLabel { folder }, None).await?;
                told.push(mailbox);
            }
        }
        let about = serde_json::json!(touched);
        let unwanted = Unwanted { table: Some("labels"), id, kind: LABEL, name: &name, about: &about };
        if !trash::throw_away(&mut tx, by, unwanted).await? {
            return Err(MailError::NotFound);
        }
        refresh(&mut tx, &touched).await?;
        tx.commit().await?;
        Ok(told)
    }

    /// Restores a label on the conversations that had it. None if it is not in the trash any more, or if there is another
    /// one with its name by now.
    pub async fn restore_label(&self, label: &Thrown, by: Uuid) -> Result<Option<Vec<Uuid>>> {
        let mut tx = self.pool.begin().await?;
        match trash::restore(&mut tx, label.id, by).await {
            Ok(Some(_)) => {}
            Ok(None) | Err(sqlx::Error::RowNotFound) => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        // The service does not have it now, and would take it away again.
        sqlx::query("update labels set by_service = false where id = $1").bind(label.id).execute(&mut *tx).await?;
        let had_it: Vec<Uuid> = serde_json::from_value(label.about.0.clone()).unwrap_or_default();
        let had_it: Vec<Uuid> =
            sqlx::query_scalar("select id from threads where id = any($1)").bind(had_it).fetch_all(&mut *tx).await?;
        put_label(&mut tx, &had_it, label.id, true).await?;
        refresh(&mut tx, &had_it).await?;
        tx.commit().await?;
        Ok(Some(self.mailboxes_of(&had_it).await?))
    }

    /// Everybody whose mail says how to stop it, those who send the most first.
    pub async fn subscriptions(&self) -> Result<Vec<Subscription>> {
        let query = format!(
            "select (array_agg(m.sender order by m.at desc))[1] as sender, count(*) as mails,
                 (array_agg({TRUSTED} order by m.at desc))[1] as is_trusted,
                 count(*) filter (where m.seen) as read, max(m.at) as last_at,
                 (array_agg(m.mailbox order by m.at desc))[1] as mailbox,
                 (array_agg(m.thread order by m.at desc))[1] as thread,
                 (array_agg(m.unsubscribe order by m.at desc))[1] as how, max(u.at) as stopped_at
             from mails m left join unsubscribed u on u.address = lower(m.sender ->> 'address')
             where m.unsubscribe is not null and not m.is_mine and m.at > now() - interval '180 days'
                 and ($1::uuid[] is null or m.mailbox = any($1)) and {FINDABLE}
             group by lower(m.sender ->> 'address') order by mails desc, last_at desc"
        );
        let mut rows: Vec<SubscriptionRow> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&self.only).fetch_all(&self.pool).await?;
        let logos = self.logos().await?;
        rows.iter_mut().for_each(|row| logos.show_sender(&mut row.sender, true, row.is_trusted));
        Ok(rows
            .into_iter()
            .map(|row| Subscription {
                from: row.sender.0,
                mails: row.mails as u32,
                read: row.read as u32,
                last_at: row.last_at.to_jiff(),
                mailbox: row.mailbox,
                thread: row.thread,
                how: row.how.for_people(),
                stopped_at: row.stopped_at.map(|at| at.to_jiff()),
            })
            .collect())
    }

    pub async fn unsubscribed(&self, address: &str) -> Result<()> {
        sqlx::query(
            "insert into unsubscribed (address) values (lower($1)) on conflict (address) do update set at = now()",
        )
        .bind(address)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The conversations that somebody began, wherever they are except for spam and the trash.
    pub async fn threads_from(&self, address: &str) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select t.id from threads t where not t.is_gone and ($2::uuid[] is null or t.mailbox = any($2))
                 and exists (select from mails m where m.thread = t.id and lower(m.sender ->> 'address') = lower($1))
                 and not exists (select from mails m where m.thread = t.id
                     and (m.is_mine or lower(m.sender ->> 'address') <> lower($1)))",
        )
        .bind(address)
        .bind(&self.only)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn templates(&self) -> Result<Vec<Template>> {
        let rows: Vec<(Uuid, String, String, String)> =
            sqlx::query_as("select id, name, subject, body from templates order by lower(name)")
                .fetch_all(&self.pool)
                .await?;
        let shown = |(id, name, subject, text)| Template { id, content: TemplateContent { name, subject, text } };
        Ok(rows.into_iter().map(shown).collect())
    }

    /// A new one without an id.
    pub async fn save_template(&self, id: Option<Uuid>, content: &TemplateContent) -> Result<Uuid> {
        let saved: Option<Uuid> = sqlx::query_scalar(match id {
            Some(_) => {
                "update templates set name = $2, subject = $3, body = $4, changed_at = now() where id = $1 returning id"
            }
            None => {
                "insert into templates (id, name, subject, body)
                 values (coalesce($1, uuidv7()), $2, $3, $4) returning id"
            }
        })
        .bind(id)
        .bind(content.name.trim())
        .bind(content.subject.trim())
        .bind(content.text.trim_end())
        .fetch_optional(&self.pool)
        .await?;
        saved.ok_or(MailError::NotFound)
    }

    pub async fn remove_template(&self, id: Uuid, by: By) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let name: Option<String> =
            sqlx::query_scalar("select name from templates where id = $1").bind(id).fetch_optional(&mut *tx).await?;
        let name = name.ok_or(MailError::NotFound)?;
        let unwanted = Unwanted { table: Some("templates"), id, kind: TEMPLATE, name: &name, about: &Value::Null };
        if !trash::throw_away(&mut tx, by, unwanted).await? {
            return Err(MailError::NotFound);
        }
        Ok(tx.commit().await?)
    }
}

impl Mail {
    pub async fn labels(&self, reader: Reader) -> Result<Vec<Label>> {
        if !self.is_used_by(reader.user) {
            return Ok(vec![]);
        }
        self.open(reader).await?.labels().await
    }

    async fn label(&self, reader: Reader, store: &Store, id: Uuid) -> Result<Label> {
        self.tell(reader.user, MAIL);
        store.labels().await?.into_iter().find(|label| label.id == id).ok_or(MailError::NotFound)
    }

    pub async fn add_label(&self, reader: Reader, new: &NewLabel) -> Result<Label> {
        let store = self.open(reader).await?;
        self.allow_somewhere(reader, &store).await?;
        let id = store.add_label(new).await?;
        self.label(reader, &store, id).await
    }

    pub async fn change_label(&self, reader: Reader, id: Uuid, new: &NewLabel) -> Result<Label> {
        let store = self.open(reader).await?;
        self.allow_label(reader, &store, id).await?;
        self.wake(&store.change_label(id, new).await?);
        self.label(reader, &store, id).await
    }

    /// Returns the change that restores it.
    pub async fn remove_label(&self, reader: Reader, id: Uuid) -> Result<Uuid> {
        let store = self.open(reader).await?;
        self.allow_label(reader, &store, id).await?;
        let by = who_deletes(reader.person);
        self.wake(&store.remove_label(id, by).await?);
        self.tell(reader.user, MAIL);
        self.tell(reader.user, CHANGES);
        Ok(by.deed)
    }

    /// The assistant needs a mailbox that it gets to see.
    pub(crate) async fn allow_somewhere(&self, reader: Reader, store: &Store) -> Result<()> {
        if !reader.is_assistant {
            return Ok(());
        }
        let mailboxes = store.mailboxes().await?;
        mailboxes.iter().max_by_key(|mailbox| mailbox.assistant).ok_or(MailError::NotFound)?.allow()
    }

    /// It needs every mailbox in which something has the label.
    async fn allow_label(&self, reader: Reader, store: &Store, label: Uuid) -> Result<()> {
        if !reader.is_assistant {
            return Ok(());
        }
        let mailboxes: Vec<Uuid> = sqlx::query_scalar(
            "select mailbox from threads where labels @> array[$1] union select mailbox from folders where label = $1",
        )
        .bind(label)
        .fetch_all(&store.pool)
        .await?;
        self.allow(reader, store, &mailboxes).await
    }

    pub async fn subscriptions(&self, reader: Reader) -> Result<Vec<Subscription>> {
        if !self.is_used_by(reader.user) {
            return Ok(vec![]);
        }
        self.open(reader).await?.subscriptions().await
    }

    /// Tells somebody to stop, and puts away what came from them.
    pub async fn stop_subscription(&self, reader: Reader, stop: &StopSubscription) -> Result<()> {
        let store = self.open(reader).await?;
        let known: HashMap<String, Uuid> =
            store.subscriptions().await?.into_iter().map(|one| (one.from.address.to_lowercase(), one.thread)).collect();
        let thread = known.get(&stop.address.trim().to_lowercase()).ok_or(MailError::NotFound)?;
        self.unsubscribe(reader, *thread).await?;
        if let Some(role) = stop.moves_old {
            self.move_from(reader, &store, &stop.address, role).await?;
        }
        Ok(())
    }

    async fn move_from(&self, reader: Reader, store: &Store, address: &str, role: FolderRole) -> Result<()> {
        let threads = store.threads_from(address.trim()).await?;
        if threads.is_empty() {
            return Ok(());
        }
        let change = hub_protocol::mail::ChangeThreads { threads, change: Change::Move(role) };
        self.change(reader, &change).await
    }

    pub async fn templates(&self, reader: Reader) -> Result<Vec<Template>> {
        self.store(reader.user).await?.templates().await
    }

    pub async fn save_template(&self, reader: Reader, id: Option<Uuid>, content: &TemplateContent) -> Result<Template> {
        if content.name.trim().is_empty() || content.text.trim().is_empty() {
            return invalid("Enter a name and a text");
        }
        let store = self.store(reader.user).await?;
        let id = store.save_template(id, content).await?;
        self.tell(reader.user, MAIL);
        store.templates().await?.into_iter().find(|one| one.id == id).ok_or(MailError::NotFound)
    }

    /// Returns the change that restores it.
    pub async fn remove_template(&self, reader: Reader, id: Uuid) -> Result<Uuid> {
        let by = who_deletes(reader.person);
        self.store(reader.user).await?.remove_template(id, by).await?;
        self.tell(reader.user, MAIL);
        self.tell(reader.user, CHANGES);
        Ok(by.deed)
    }
}
