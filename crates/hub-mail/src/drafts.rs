//! Keeps the drafts the same here and at the service, so that somebody can begin a mail here and go on with it on their
//! phone, or the other way round.
//!
//! No service can change a mail that it has. Whoever changes a draft puts a new one there and removes the one before, and
//! so does the hub. It knows which mail there is which draft here (`draft_copies`), and which version of it that was. So
//! it can tell who changed what:
//!
//! - Something is new there, and one that the hub knows is gone: somebody went on with it in another program.
//! - One is gone and nothing took its place: it was deleted there, or sent.
//! - The draft here is another version than the one there: somebody went on with it here.
//! - Both at once: nobody can say which one is right, so both stay, as two drafts.
//!
//! Nothing at the service is removed before the hub has seen that the new version is there.

use std::collections::{HashMap, HashSet};

use hub_protocol::mail::{DRAFTS, FolderRole, Party};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Mail, MailError, Result,
    content::is_passed_on,
    server::{PATIENCE, Trouble},
    store::{FolderRow, MailboxRow, Store},
    sync::{Stopped, Visit, groups, set},
    typed::{self, Typed},
    write::{As, signature_page},
};

/// The hub no longer insists on something that went wrong this often.
const TRIES: u32 = 3;

/// Whether somebody wrote anything. What is there by itself, such as the receivers of an answer, does not count.
const IS_BEGUN: &str =
    "(btrim(d.body) <> '' or d.passes_on is null and exists (select from draft_files where draft = d.id)
    or d.answers is null and d.receivers <> '[]'
    or d.answers is null and d.passes_on is null and btrim(d.subject) <> '')";

/// Whether drafts of the mailbox `b` are at its service as well. A few have no folder for them.
const SYNCS: &str = "b.syncs_drafts and exists
    (select from folders where mailbox = b.id and role = 'drafts' and path is not null)";

/// What went wrong with a draft or a copy of one, and how often. It counts anew once somebody changes the draft.
#[derive(Default)]
pub struct Tries(HashMap<Uuid, (Timestamp, u32)>);

impl Tries {
    fn is_over(&self, id: Uuid, version: Timestamp) -> bool {
        self.0.get(&id).is_some_and(|(of, tries)| *of == version && *tries >= TRIES)
    }

    fn failed(&mut self, id: Uuid, version: Timestamp) {
        let known = self.0.entry(id).or_insert((version, 0));
        *known = (version, if known.0 == version { known.1 + 1 } else { 1 });
    }
}

/// A draft that the service does not have like this yet.
#[derive(Debug, FromRow)]
struct Waiting {
    id: Uuid,
    changed_at: SqlTimestamp,
    /// In so many seconds. As long as somebody writes, it can wait.
    due: f64,
}

/// One that is at the service.
#[derive(Debug, Clone, FromRow)]
struct Copy {
    id: Uuid,
    uid: Option<i64>,
    message_id: String,
    subject: Option<String>,
    /// The id of the mail that it answers.
    answers: Option<String>,
    receivers: Option<Json<Vec<Party>>>,
    body: Option<String>,
}

impl Copy {
    /// How likely it is that somebody went on with this in what they found, if it is gone now. Whatever this says, no word
    /// gets lost: at worst, one draft is deleted and another one is new.
    fn goes_on_in(&self, found: &Found) -> u8 {
        let is_same =
            |one: Option<&str>, other: Option<&str>| one.is_some_and(|one| !one.is_empty() && Some(one) == other);
        let about = &found.typed.about;
        if self.message_id == found.message_id
            || own(&self.message_id).is_some_and(|(id, _)| own(&found.message_id).is_some_and(|(other, _)| id == other))
        {
            3
        } else if is_same(self.answers.as_deref(), about.refs.last().map(String::as_str)) {
            2
        } else {
            let to = |all: &[Party]| all.iter().map(|party| party.address.to_lowercase()).collect::<Vec<_>>().join(" ");
            let begins = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).take(30).collect::<String>();
            [
                is_same(self.subject.as_deref().map(str::trim), Some(about.subject.trim())),
                is_same(self.receivers.as_ref().map(|all| to(all)).as_deref(), Some(&to(&about.to))),
                is_same(self.body.as_deref().map(begins).as_deref(), Some(&begins(&found.typed.own))),
            ]
            .contains(&true)
            .into()
        }
    }
}

/// A draft that the hub did not know.
struct Found {
    uid: i64,
    message_id: String,
    at: Timestamp,
    typed: Typed,
}

/// The id of a draft at the service. It says which one it is, and which version.
fn id_of(draft: Uuid, version: Timestamp, mailbox: &MailboxRow) -> String {
    let domain = mailbox.address.rsplit('@').next().unwrap_or("homehub.invalid");
    format!("{}.{}@{domain}", draft.simple(), version.as_microsecond())
}

/// What an id from [`id_of`] says.
fn own(message_id: &str) -> Option<(Uuid, Timestamp)> {
    let (draft, version) = message_id.split_once('@')?.0.split_once('.')?;
    let draft = Uuid::try_parse(draft).ok().filter(|_| draft.len() == 32)?;
    Some((draft, Timestamp::from_microsecond(version.parse().ok()?).ok()?))
}

/// What a draft from another program is here.
#[derive(Debug, PartialEq)]
struct Read {
    to: Vec<Party>,
    cc: Vec<Party>,
    bcc: Vec<Party>,
    subject: String,
    text: String,
    page: Option<String>,
    signs: bool,
    quotes: bool,
    answers: Option<Uuid>,
    passes_on: Option<Uuid>,
}

/// A mail that a draft may answer or pass on.
#[derive(Debug, FromRow)]
struct Below {
    id: Uuid,
    body: String,
    quoted: String,
    /// What it looks like, or what the hub has put below the draft itself.
    page: Option<String>,
}

/// Takes apart what somebody wrote. What the hub puts below by itself is not in the text any more, unless somebody changed it.
fn read(typed: &Typed, mailbox: &MailboxRow, original: Option<&Below>) -> Read {
    let about = &typed.about;
    let repeats = |mail: &Below| {
        let known = [mail.quoted.clone(), mail.page.as_deref().map(typed::whole).unwrap_or_default()].join("\n");
        typed::repeats(&typed.repeated, &mail.body, &known)
    };
    let quotes = !typed.repeated.is_empty() && original.is_some_and(repeats);
    let bare = match typed.repeated.is_empty() || quotes {
        true if mailbox.signature.is_empty() => Some(typed.own.clone()),
        true => typed::without_signature(&typed.own, &signature_page(mailbox)),
        // The signature stands above what it repeats, and stays there.
        false => None,
    };
    let signs = bare.is_some();
    let mut text = bare.unwrap_or_else(|| typed.own.clone());
    if !quotes && !typed.repeated.is_empty() {
        text = [text.trim_end(), &typed.repeated].join("\n\n").trim().to_owned();
    }
    let is_passed_on = is_passed_on(&about.subject);
    let mail = original.map(|mail| mail.id);
    Read {
        to: about.to.clone(),
        cc: about.cc.clone(),
        bcc: typed.hidden.clone(),
        subject: about.subject.clone(),
        text,
        // The hub makes the same by itself if there is nothing special about it.
        page: typed.page.clone().filter(|_| typed.is_styled || !signs || !quotes && !typed.repeated.is_empty()),
        signs,
        // Without an answer, there is nothing to put below.
        quotes: quotes || original.is_none(),
        answers: mail.filter(|_| !is_passed_on),
        passes_on: mail.filter(|_| is_passed_on),
    }
}

/// What the hub knows about a draft when it finds another version of it.
#[derive(FromRow)]
struct Here {
    receivers: Json<Vec<Party>>,
    copied: Json<Vec<Party>>,
    hidden: Json<Vec<Party>>,
    subject: String,
    body: String,
    page: Option<String>,
    /// The names and sizes of its files.
    files: Json<Vec<(String, u64)>>,
    changed_at: SqlTimestamp,
    /// Whether nobody works with it, so that it can change.
    is_open: bool,
    /// Whether nobody changed it since it was the same there.
    is_current: Option<bool>,
}

impl Here {
    fn is_like(&self, read: &Read, typed: &Typed) -> bool {
        let who = |all: &[Party]| all.iter().map(|party| party.address.to_lowercase()).collect::<Vec<_>>();
        let files = typed.files.iter().filter(|file| !file.is_below);
        let files = files.map(|file| (file.name.as_str(), file.content.len() as u64));
        [(&self.receivers.0, &read.to), (&self.copied.0, &read.cc), (&self.hidden.0, &read.bcc)]
            .iter()
            .all(|(here, there)| who(here) == who(there))
            && self.subject.trim() == read.subject.trim()
            && hub_format::to_page(&self.body) == hub_format::to_page(&read.text)
            && self.page == read.page
            && self.files.iter().map(|(name, size)| (name.as_str(), *size)).eq(files)
    }
}

/// Puts a draft from another program in the place of `id`, or makes a new one. Answers which one, and its version.
async fn put(
    tx: &mut PgConnection,
    id: Option<Uuid>,
    mailbox: Uuid,
    read: &Read,
    found: &Found,
) -> Result<(Uuid, SqlTimestamp)> {
    // It can answer something else now.
    sqlx::query(
        "delete from draft_originals o using drafts d
         where d.id = $1 and o.draft = d.id and coalesce(d.answers, d.passes_on) is distinct from $2",
    )
    .bind(id)
    .bind(read.answers.or(read.passes_on))
    .execute(&mut *tx)
    .await?;
    let (id, version): (Uuid, SqlTimestamp) = sqlx::query_as(
        "insert into drafts (id, mailbox, receivers, copied, hidden, subject, body, answers, passes_on, page, styled, signs,
             quotes, changed_at)
         values (coalesce($1, uuidv7()), $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, least($14, now()))
         on conflict (id) do update set receivers = excluded.receivers, copied = excluded.copied, hidden = excluded.hidden,
             subject = excluded.subject, body = excluded.body, answers = excluded.answers, passes_on = excluded.passes_on,
             page = excluded.page, styled = excluded.styled, signs = excluded.signs, quotes = excluded.quotes,
             state = 'writing', problem = null, by_ai = false,
             changed_at = greatest(excluded.changed_at, drafts.changed_at + interval '1 microsecond')
         returning id, changed_at",
    )
    .bind(id)
    .bind(mailbox)
    .bind(Json(&read.to))
    .bind(Json(&read.cc))
    .bind(Json(&read.bcc))
    .bind(&read.subject)
    .bind(&read.text)
    .bind(read.answers)
    .bind(read.passes_on)
    .bind(&read.page)
    .bind(found.typed.is_styled)
    .bind(read.signs)
    .bind(read.quotes)
    .bind(found.at.to_sqlx())
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("delete from draft_files where draft = $1").bind(id).execute(&mut *tx).await?;
    // The hub puts the mail below by itself, with its pictures.
    for file in found.typed.files.iter().filter(|file| !file.is_below || read.page.is_some()) {
        sqlx::query("insert into draft_files (draft, name, mime, content, cid, below) values ($1, $2, $3, $4, $5, $6)")
            .bind(id)
            .bind(&file.name)
            .bind(&file.mime)
            .bind(&file.content)
            .bind(&file.cid)
            .bind(file.is_below)
            .execute(&mut *tx)
            .await?;
    }
    Ok((id, version))
}

impl Store {
    async fn draft_copies(&self, mailbox: Uuid) -> Result<Vec<Copy>> {
        Ok(sqlx::query_as(
            "select c.id, c.uid, c.message_id, d.subject, d.receivers, d.body, m.message_id as answers
             from draft_copies c left join drafts d on d.id = c.draft left join mails m on m.id = coalesce(d.answers, d.passes_on)
             where c.mailbox = $1",
        )
        .bind(mailbox)
        .fetch_all(&self.pool)
        .await?)
    }

    /// The service counts from the beginning again.
    async fn forget_draft_numbers(&self, mailbox: Uuid) -> Result<()> {
        sqlx::query("update draft_copies set uid = null where mailbox = $1").bind(mailbox).execute(&self.pool).await?;
        Ok(())
    }

    async fn number_draft_copy(&self, copy: Uuid, uid: i64) -> Result<()> {
        sqlx::query("update draft_copies set uid = $2 where id = $1").bind(copy).bind(uid).execute(&self.pool).await?;
        Ok(())
    }

    async fn add_draft_copy(
        &self,
        mailbox: Uuid,
        draft: Uuid,
        uid: i64,
        id: &str,
        version: SqlTimestamp,
    ) -> Result<()> {
        // It can be gone by now, and then the service has to let go of it.
        sqlx::query(
            "insert into draft_copies (mailbox, draft, uid, message_id, version)
             values ($1, (select id from drafts where id = $2), $3, $4, $5)",
        )
        .bind(mailbox)
        .bind(draft)
        .bind(uid)
        .bind(id)
        .bind(version)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn remove_draft_copies(&self, copies: &[Uuid]) -> Result<()> {
        sqlx::query("delete from draft_copies where id = any($1)").bind(copies).execute(&self.pool).await?;
        Ok(())
    }

    /// One is not there any more, because somebody deleted or sent it in another program. If they did not go on with it here,
    /// it is gone here, too, and still comes back for a day. Answers whether it is.
    async fn draft_left(&self, copy: Uuid) -> Result<bool> {
        let gone = sqlx::query(
            "with gone as (delete from draft_copies where id = $1 returning draft, mailbox, version, uid)
             update drafts d set gone_at = now() from gone
             where d.id = gone.draft and d.mailbox = gone.mailbox and d.changed_at = gone.version and gone.uid is not null
                 and d.state in ('writing', 'failed') and d.gone_at is null",
        )
        .bind(copy)
        .execute(&self.pool)
        .await?;
        Ok(gone.rows_affected() > 0)
    }

    /// Drafts that somebody wrote here and that the service does not have like this.
    async fn waiting_drafts(&self, mailbox: Uuid) -> Result<Vec<Waiting>> {
        // Files take a while each time, so somebody has to stop for longer until they go out again.
        let query = format!(
            "select d.id, d.changed_at,
                 (extract(epoch from d.changed_at - now()) + 5 + least(300, coalesce(
                     (select sum(octet_length(content)) from draft_files where draft = d.id), 0) / 100000))::float8 as due
             from drafts d join mailboxes b on b.id = d.mailbox
             where d.mailbox = $1 and {SYNCS} and d.gone_at is null and d.state in ('writing', 'failed') and d.answer is null and d.tells is null
                 and ({IS_BEGUN} or exists (select from draft_copies where draft = d.id))
                 and not exists (select from draft_copies c
                     where c.draft = d.id and c.mailbox = d.mailbox and c.version = d.changed_at)
             order by d.changed_at"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(mailbox).fetch_all(&self.pool).await?)
    }

    /// Those that the service should not have any more: what was sent, deleted, moved to another mailbox or scheduled, so
    /// that nobody sends it twice, and versions that a newer one took the place of.
    async fn unwanted_draft_copies(&self, mailbox: Uuid) -> Result<Vec<Copy>> {
        let query = format!(
            "select c.id, c.uid, c.message_id, null as subject, null as receivers, null as body, null as answers
             from draft_copies c join mailboxes b on b.id = c.mailbox left join drafts d on d.id = c.draft
             where c.mailbox = $1 and {SYNCS} and (d.id is null or d.gone_at is not null or d.mailbox <> c.mailbox
                 or d.state = 'waiting' and d.scheduled
                 or exists (select from draft_copies n where n.draft = c.draft and n.mailbox = c.mailbox
                     and n.uid is not null and (n.version, n.id) > (c.version, c.id)))"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(mailbox).fetch_all(&self.pool).await?)
    }

    /// Takes over what somebody wrote in another program. `before` is what it was until now, if the hub knows that. Answers
    /// whether anything is different here.
    async fn take_in_draft(&self, mailbox: &MailboxRow, before: Option<&Copy>, found: Found) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let original: Option<Below> = sqlx::query_as(
            "select m.id, m.body, m.quoted, p.html as page from mails m left join pages p on p.mail = m.id
             where m.mailbox = $1 and m.message_id = any($2) order by array_position($2, m.message_id) desc limit 1",
        )
        .bind(mailbox.id)
        .bind(&found.typed.about.refs)
        .fetch_optional(&mut *tx)
        .await?;
        let read = read(&found.typed, mailbox, original.as_ref());

        let known: Option<Uuid> = match before {
            Some(copy) => {
                sqlx::query_scalar("select draft from draft_copies where id = $1")
                    .bind(copy.id)
                    .fetch_one(&mut *tx)
                    .await?
            }
            None => None,
        };
        let by_hub = own(&found.message_id);
        let draft = known.or(by_hub.map(|(draft, _)| draft));
        let here: Option<Here> = sqlx::query_as(
            "select receivers, copied, hidden, subject, body, page, changed_at, state in ('writing', 'failed') as is_open,
                 (select coalesce(jsonb_agg(jsonb_build_array(name, octet_length(content)) order by id), '[]')
                     from draft_files where draft = d.id and not below) as files,
                 (select d.changed_at = version from draft_copies where id = $3) as is_current
             from drafts d where id = $1 and mailbox = $2 and gone_at is null for update",
        )
        .bind(draft)
        .bind(mailbox.id)
        .bind(before.map(|copy| copy.id))
        .fetch_optional(&mut *tx)
        .await?;
        let has_newer = |here: &Here| match (here.is_current, by_hub) {
            (Some(is_current), _) => !is_current,
            (None, Some((_, version))) => here.changed_at.to_jiff() > version,
            (None, None) => true,
        };
        let (draft, version, is_news) = match (draft, here) {
            (Some(draft), Some(here)) if here.is_like(&read, &found.typed) => (draft, here.changed_at, false),
            // The hub put it there itself, and somebody has gone on with it here since then.
            (Some(draft), Some(here)) if before.is_none() && has_newer(&here) => {
                let version = by_hub.map_or(here.changed_at, |(_, version)| version.to_sqlx());
                (draft, version, false)
            }
            (Some(draft), Some(here)) if here.is_open && !has_newer(&here) => {
                let (draft, version) = put(&mut tx, Some(draft), mailbox.id, &read, &found).await?;
                (draft, version, true)
            }
            _ => {
                let (draft, version) = put(&mut tx, None, mailbox.id, &read, &found).await?;
                (draft, version, true)
            }
        };
        sqlx::query("delete from draft_copies where id = $1")
            .bind(before.map(|copy| copy.id))
            .execute(&mut *tx)
            .await?;
        sqlx::query("insert into draft_copies (mailbox, draft, uid, message_id, version) values ($1, $2, $3, $4, $5)")
            .bind(mailbox.id)
            .bind(draft)
            .bind(found.uid)
            .bind(&found.message_id)
            .bind(version)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(is_news)
    }
}

impl Visit {
    /// The numbers of all mails in the open folder.
    async fn numbers(&mut self) -> Result<HashSet<i64>, Stopped> {
        let all = tokio::time::timeout(PATIENCE, self.room.uid_search("UNDELETED")).await??;
        Ok(all.into_iter().map(i64::from).collect())
    }

    /// Takes over what somebody did with their drafts in another program. Answers how many are different here now.
    async fn take_over_drafts(
        &mut self,
        mailbox: &MailboxRow,
        folder: &mut FolderRow,
        path: &str,
    ) -> Result<u64, Stopped> {
        let said = self.enter(path).await?;
        let validity = said.uid_validity.map(i64::from);
        let now = (said.uid_next.map(i64::from), said.exists as i32);
        if folder.validity != validity {
            self.store.forget_draft_numbers(mailbox.id).await?;
            (folder.validity, folder.next_uid) = (validity, None);
        }
        // Nobody can change a mail that is there, so these two say everything.
        if now.0.is_some() && (folder.next_uid, folder.there) == now {
            return Ok(0);
        }
        let there = if now.1 == 0 { HashSet::new() } else { self.numbers().await? };
        let known = self.store.draft_copies(mailbox.id).await?;
        let numbers: HashSet<i64> = known.iter().filter_map(|copy| copy.uid).collect();
        let mut fresh: Vec<i64> = there.difference(&numbers).copied().collect();
        fresh.sort_unstable();
        let mut left: Vec<&Copy> =
            known.iter().filter(|copy| copy.uid.is_none_or(|uid| !there.contains(&uid))).collect();

        let mut news = 0;
        for group in self.heads(&fresh).await? {
            let mut wanted = vec![];
            for (uid, message_id) in group {
                // The service counts anew, and this is one of those from before.
                let same =
                    left.iter().position(|copy| copy.uid.is_none() && Some(&copy.message_id) == message_id.as_ref());
                match same {
                    Some(at) => self.store.number_draft_copy(left.swap_remove(at).id, uid).await?,
                    None => wanted.push(uid),
                }
            }
            for found in self.typed(&wanted).await? {
                let best = left.iter().enumerate().max_by_key(|(_, copy)| copy.goes_on_in(&found));
                let best = best.filter(|(_, copy)| copy.goes_on_in(&found) > 0).map(|(at, _)| at);
                let before = best.map(|at| left.swap_remove(at));
                news += u64::from(self.store.take_in_draft(mailbox, before, found).await?);
            }
        }
        for copy in left {
            news += u64::from(self.store.draft_left(copy.id).await?);
        }
        (folder.next_uid, folder.there) = now;
        self.store.folder_is_current(folder).await?;
        Ok(news)
    }

    /// The ids of some mails in the open folder, in groups that are small enough to get them at once.
    async fn heads(&mut self, uids: &[i64]) -> Result<Vec<Vec<(i64, Option<String>)>>, Stopped> {
        let (mut sizes, mut ids) = (vec![], HashMap::new());
        if !uids.is_empty() {
            self.each(&set(uids.iter().copied()), "(UID RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])", |one| {
                let Some(uid) = one.uid else { return };
                sizes.push((uid, one.size.unwrap_or_default()));
                ids.insert(i64::from(uid), one.header().and_then(crate::content::message_id));
            })
            .await?;
        }
        sizes.sort_unstable();
        let mut with_id = |uid: i64| (uid, ids.remove(&uid).flatten());
        Ok(groups(&sizes).into_iter().map(|uids| uids.into_iter().map(&mut with_id).collect()).collect())
    }

    /// Reads some drafts in the open folder.
    async fn typed(&mut self, uids: &[i64]) -> Result<Vec<Found>, Stopped> {
        let mut found = vec![];
        if uids.is_empty() {
            return Ok(found);
        }
        self.each(&set(uids.iter().copied()), "(UID INTERNALDATE BODY.PEEK[])", |one| {
            let (Some(uid), Some(typed)) = (one.uid, one.body().and_then(typed::read)) else { return };
            let came = one.internal_date().and_then(|date| Timestamp::from_second(date.timestamp()).ok());
            let at = came.or(typed.about.at).unwrap_or_else(Timestamp::now);
            found.push(Found { uid: uid.into(), message_id: typed.about.message_id.clone(), at, typed });
        })
        .await?;
        found.sort_by_key(|found| found.uid);
        Ok(found)
    }

    /// Puts a draft into the open folder. Answers its number and its id there, if the service has it now.
    async fn put_draft(&mut self, path: &str, id: &str, raw: &[u8]) -> Result<Option<(i64, String)>, Stopped> {
        self.be_in(path).await?;
        let before = self.numbers().await?;
        let put = self.room.append(path, Some("(\\Draft \\Seen)"), None, raw);
        tokio::time::timeout(PATIENCE * 5, put).await??;
        self.enter(path).await?;
        let mut new: Vec<i64> = self.numbers().await?.difference(&before).copied().collect();
        new.sort_unstable();
        let found = self.heads(&new).await?.concat();
        if let Some((uid, _)) = found.iter().find(|(_, there)| there.as_deref() == Some(id)) {
            return Ok(Some((*uid, id.to_owned())));
        }
        // A few services give mails an id of their own. But another program can put one there at the same moment, and
        // nobody may take that for this one, or what somebody wrote in it is lost.
        let Some(ours) = crate::content::read(raw) else { return Ok(None) };
        let is_ours = |one: &&Found| one.typed.about.at == ours.at && one.typed.about.subject == ours.subject;
        let new = self.typed(&new).await?;
        Ok(new.iter().find(is_ours).map(|one| (one.uid, one.message_id.clone())))
    }

    /// Has the service let go of drafts, for good.
    async fn remove_drafts(&mut self, path: &str, copies: &[&Copy]) -> Result<(), Stopped> {
        self.be_in(path).await?;
        let uids: Vec<i64> = copies.iter().filter_map(|copy| copy.uid).collect();
        if !uids.is_empty() {
            self.erase(&uids).await?;
        }
        if !self.can.labels {
            return Ok(());
        }
        // Gmail puts drafts into the trash instead, whatever somebody asks for, and there would soon be one for each pause
        // that they made while writing.
        let folders = self.store.folders(self.mailbox.id).await?;
        let trash = folders.into_iter().find(|folder| folder.role() == Some(FolderRole::Trash));
        let Some(trash) = trash.and_then(|folder| folder.path) else { return Ok(()) };
        self.be_in(&trash).await?;
        let mut uids = vec![];
        for copy in copies {
            uids.extend(self.number(None, &copy.message_id).await?);
        }
        if uids.is_empty() { Ok(()) } else { self.erase(&uids).await }
    }
}

impl Mail {
    /// Has the drafts of a mailbox the same here and at its service.
    pub(crate) async fn sync_drafts(&self, user: Uuid, visit: &mut Visit, tries: &mut Tries) -> Result<(), Stopped> {
        let store = visit.store.clone();
        // Somebody may have changed its settings since the visit began.
        let mailbox = store.mailbox(visit.mailbox.id).await?;
        let folders = store.folders(mailbox.id).await?;
        let folder = folders.into_iter().find(|folder| folder.role() == Some(FolderRole::Drafts));
        let folder = folder.filter(|_| mailbox.syncs_drafts);
        let Some((mut folder, path)) = folder.and_then(|folder| folder.path.clone().map(|path| (folder, path))) else {
            return Ok(());
        };
        let taken = visit.take_over_drafts(&mailbox, &mut folder, &path).await?;
        if taken > 0 {
            self.tell(user, DRAFTS);
        }
        let mut given = 0;
        for draft in store.waiting_drafts(mailbox.id).await? {
            let version = draft.changed_at.to_jiff();
            if draft.due > 0. || tries.is_over(draft.id, version) {
                continue;
            }
            match self.give_draft(user, visit, &mailbox, &path, draft.id).await {
                Ok(()) => given += 1,
                Err(Stopped::Here(MailError::NotFound)) => {}
                Err(stopped) => {
                    tries.failed(draft.id, version);
                    if tries.is_over(draft.id, version) {
                        self.cannot_keep_draft(user, &mailbox, &stopped.to_string()).await;
                    }
                    return Err(stopped);
                }
            }
        }
        let unwanted = store.unwanted_draft_copies(mailbox.id).await?;
        let is_open = |copy: &&Copy| !tries.is_over(copy.id, Timestamp::UNIX_EPOCH);
        let unwanted: Vec<&Copy> = unwanted.iter().filter(is_open).collect();
        if !unwanted.is_empty() {
            let ids: Vec<Uuid> = unwanted.iter().map(|copy| copy.id).collect();
            if let Err(stopped) = visit.remove_drafts(&path, &unwanted).await {
                ids.iter().for_each(|id| tries.failed(*id, Timestamp::UNIX_EPOCH));
                return Err(stopped);
            }
            store.remove_draft_copies(&ids).await?;
        }
        if given > 0 {
            self.tell(user, DRAFTS);
        }
        self.has_synced_drafts(user, &mailbox, taken, given);
        Ok(())
    }

    /// Puts a draft from here into the folder at the service.
    async fn give_draft(
        &self,
        user: Uuid,
        visit: &mut Visit,
        mailbox: &MailboxRow,
        path: &str,
        draft: Uuid,
    ) -> Result<(), Stopped> {
        let store = visit.store.clone();
        let row = store.draft_row(draft).await?;
        let id = id_of(draft, row.changed_at.to_jiff(), mailbox);
        let raw = self.compose(user, &store, &row, mailbox, As::Draft(&id)).await?;
        let Some((uid, id)) = visit.put_draft(path, &id, &raw).await? else {
            return Err(Trouble::Later("The provider didn't save the draft".into()).into());
        };
        store.add_draft_copy(mailbox.id, draft, uid, &id, row.changed_at).await?;
        Ok(())
    }

    /// When there is something to do about the drafts of a mailbox, in seconds. `None` if nothing is.
    pub(crate) async fn drafts_due(&self, store: &Store, mailbox: Uuid, tries: &Tries) -> Result<Option<f64>> {
        let unwanted = store.unwanted_draft_copies(mailbox).await?;
        if unwanted.iter().any(|copy| !tries.is_over(copy.id, Timestamp::UNIX_EPOCH)) {
            return Ok(Some(0.));
        }
        let waiting = store.waiting_drafts(mailbox).await?.into_iter();
        let due =
            waiting.filter(|draft| !tries.is_over(draft.id, draft.changed_at.to_jiff())).map(|draft| draft.due.max(0.));
        Ok(due.min_by(f64::total_cmp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_says_which_draft_it_is() {
        let (draft, version) = (Uuid::from_u128(7), "2026-12-26T08:00:00.123456Z".parse::<Timestamp>().unwrap());
        let id = format!("{}.{}@post.example", draft.simple(), version.as_microsecond());
        assert_eq!(own(&id), Some((draft, version)));
        for other in ["CAGk.12@mail.gmail.com", "7.1@post.example", "", "a@b"] {
            assert_eq!(own(other), None);
        }
    }

    #[test]
    fn what_goes_wrong_again_and_again_is_left_alone_until_somebody_changes_it() {
        let (id, first, second) =
            (Uuid::from_u128(1), Timestamp::from_second(1).unwrap(), Timestamp::from_second(2).unwrap());
        let mut tries = Tries::default();
        for _ in 0..TRIES {
            assert!(!tries.is_over(id, first));
            tries.failed(id, first);
        }
        assert!(tries.is_over(id, first) && !tries.is_over(id, second));
        tries.failed(id, second);
        assert!(!tries.is_over(id, second));
    }
}
