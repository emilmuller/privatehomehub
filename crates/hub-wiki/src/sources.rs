//! Where things are known from: what was kept from talks, and everything that lines name.
//!
//! A source is added and taken away, and never changed. When it goes, everything goes that rests on it, in every version
//! of every page.

use std::collections::{BTreeSet, HashMap, HashSet};

use hub_index::Audience;
use hub_postgres::trash;
use hub_protocol::wiki::{AppliesTo, SaidIn, WikiMemo};
use jiff::{Timestamp, tz::TimeZone};
use jiff_sqlx::ToSqlx;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    MEMOS, PAGES, Person, Result, Wiki, Wikis,
    check::{Ground, proven, says},
    finds::with_private_lines,
    page::{SOURCE, Sight, Source},
    refused,
};

const LONGEST_MEMO: usize = 2000;

/// Longer texts are not said, they are pasted.
const LONGEST: usize = 20_000;

/// Somebody said what the AI should do, and it is among the instructions. There people read, change and delete it, so it is
/// no memory besides, also when they have changed or deleted it since. `$1` is what the instructions are about.
const IS_NO_INSTRUCTION: &str = "not exists (
    select from line_sources s join lines l on l.id = s.line join pages p on p.id = l.page
    where s.source = sources.id
    having bool_or(p.applies_to = any($1))
        and not coalesce(bool_or(l.gone_in is null and p.gone_at is null and p.applies_to is null), false))";

/// The place where something was said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Origin {
    /// The chat between people, the conversation with the AI, or the post.
    pub talk: Uuid,
    /// The message or the comment, or the post again.
    pub message: Uuid,
    pub said_in: SaidIn,
}

/// A wiki that gets a memo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct For {
    pub whose: Audience,
    /// Others must not hear of it through the AI of this person, because not everybody at home was there when it was said.
    /// Never so for the family.
    pub private: bool,
}

/// Something worth keeping that somebody said.
#[derive(Debug, Clone, PartialEq)]
pub struct NewMemo {
    /// The fact in one sentence that can be understood without the talk.
    pub text: String,
    /// The words that say so. The caller has made sure that they were said. If they come from several messages, each of them
    /// is one line, with the name of whoever wrote it in front.
    pub quote: String,
    pub by: Option<Uuid>,
    pub by_name: String,
    pub at: Timestamp,
    pub origin: Option<Origin>,
    /// Other messages there that it takes to understand it, such as the question.
    pub also_from: Vec<Uuid>,
    /// Whoever said it does not live here.
    pub outside: bool,
}

/// What was kept, with the same id wherever it was kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub id: Uuid,
    pub memo: NewMemo,
}

/// Where a memo is, and the messages that it rests on.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct KeptFrom {
    pub memo: Uuid,
    /// The accounts and chats in whose wiki it is. Nobody for that of the family.
    pub whose: Vec<Option<Uuid>>,
    pub messages: Vec<Uuid>,
}

impl Wikis {
    /// Keeps something in each of these wikis: in the one of the family if everybody at home was there, otherwise in those
    /// of the people who were. From then on it is found, and it is [in mind](Wiki::in_mind) until a page has it.
    ///
    /// `zone` is the one of whoever said it, for the day on which they did.
    pub async fn remember(&self, memo: NewMemo, whose: &[For], zone: &TimeZone) -> Result<Kept> {
        let text = memo.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() || text.len() > LONGEST_MEMO || memo.quote.len() > LONGEST {
            return Err(refused("A memo is one sentence, with the words that say so"));
        }
        let on = Some(zone.to_datetime(memo.at).date());
        proven(&text, &[Ground { says: &memo.quote, quote: &memo.quote, on }]).map_err(refused)?;
        let kept = Kept { id: Uuid::now_v7(), memo: NewMemo { text, ..memo } };
        if let Some(known) = self.known(&kept.memo, whose).await? {
            return Ok(Kept { id: known, ..kept });
        }
        for For { whose: audience, private } in whose {
            let wiki = match audience {
                Audience::Home if *private => return Err(refused("What the family knows is not private")),
                Audience::Home => self.home(),
                Audience::Own(whose) => self.wiki_of(self.own(*whose).await?),
            };
            // First where to find it again, so that it can never be there without anybody being able to take it back.
            let own = if let Audience::Own(whose) = audience { Some(whose) } else { None };
            let message = kept.memo.origin.map(|origin| origin.message);
            let messages: Vec<_> =
                std::iter::once(message).chain(kept.memo.also_from.iter().copied().map(Some)).collect();
            sqlx::query(
                "insert into kept (memo, talk, message, whose) select $1, $2, message, $4 from unnest($3::uuid[]) message
                 on conflict do nothing",
            )
            .bind(kept.id)
            .bind(kept.memo.origin.map(|origin| origin.talk))
            .bind(messages)
            .bind(own)
            .execute(&self.0.home)
            .await?;
            wiki.keep(&kept, *private).await?;
            self.changed(*audience, MEMOS, [kept.id]);
        }
        self.tell_talks([kept.memo.origin.map(|origin| origin.talk)]);
        Ok(kept)
    }

    /// The memo that says the same, if all of them have one, because people repeat themselves. When somebody else says so, or
    /// the same person at another time, that is worth more than the one there is. What a post says goes away with it, so
    /// another post or a chat that says the same has a memo of its own.
    async fn known(&self, memo: &NewMemo, whose: &[For]) -> Result<Option<Uuid>> {
        let post = memo.origin.filter(|origin| origin.said_in == SaidIn::Post).map(|origin| origin.talk);
        let mut known = None;
        for For { whose, private } in whose {
            let Some(wiki) = self.if_there(*whose).await? else { return Ok(None) };
            let query = "select id from sources
                         where kind = 'memo' and deleted_at is null and lower(text) = lower($1) and (not private or $2)
                             and said_by is not distinct from $3 and said_by_name = $4
                             and said_at between $5 - interval '1 day' and $5 + interval '1 day'
                             and case said_in when 'post' then talk end is not distinct from $6
                         limit 1";
            let there: Option<Uuid> = sqlx::query_scalar(query)
                .bind(&memo.text)
                .bind(private)
                .bind(memo.by)
                .bind(&memo.by_name)
                .bind(memo.at.to_sqlx())
                .bind(post)
                .fetch_optional(&wiki.pool)
                .await?;
            if there.is_none() {
                return Ok(None);
            }
            known = known.or(there);
        }
        Ok(known)
    }

    /// Takes a memo back, wherever it was kept, with everything that rests on it. Whoever was there when it was said may do
    /// that.
    pub async fn forget_memo(&self, memo: Uuid) -> Result<()> {
        self.forget_where("select distinct memo, whose from kept where memo = $1", memo).await
    }

    /// The same for everything that was kept from a message, because that is gone. Returns the other messages that it rested
    /// on, because they may still say something.
    pub async fn forget_message(&self, message: Uuid) -> Result<Vec<Uuid>> {
        let query = "select distinct memo from kept where message = $1";
        let memos: Vec<Uuid> = sqlx::query_scalar(query).bind(message).fetch_all(&self.0.home).await?;
        let others = self.beside(message, &memos).await?;
        self.forget_where("select distinct memo, whose from kept where message = $1", message).await?;
        Ok(others)
    }

    /// The messages besides this one that some memos rest on. Nobody has deleted these memos.
    async fn beside(&self, message: Uuid, memos: &[Uuid]) -> Result<Vec<Uuid>> {
        let query = "select distinct message from kept where memo = any($1) and message <> $2 and deleted_at is null";
        Ok(sqlx::query_scalar(query).bind(memos).bind(message).fetch_all(&self.0.home).await?)
    }

    /// And from a whole chat or conversation.
    pub async fn forget_talk(&self, talk: Uuid) -> Result<()> {
        self.forget_where("select distinct memo, whose from kept where talk = $1", talk).await
    }

    /// Somebody has changed what they wrote. What it does not say any more is forgotten. Returns the other messages that this
    /// rested on, such as the answer to a question, because they may still say something.
    pub async fn message_says(&self, message: Uuid, text: &str) -> Result<Vec<Uuid>> {
        let mut forgotten = Vec::new();
        let query = "select distinct memo, whose from kept where message = $1";
        let kept: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(query).bind(message).fetch_all(&self.0.home).await?;
        for (memo, whose) in kept {
            let Some(wiki) = self.if_there(whose.map_or(Audience::Home, Audience::Own)).await? else { continue };
            let Some(WikiMemo { quote, .. }) = wiki.memo(memo).await? else { continue };
            // With several messages, every line is one of them, after the name of whoever wrote it.
            let mut lines = quote.lines().filter_map(|line| line.split_once(": "));
            if !says(text, &quote) && !lines.any(|(_, words)| says(text, words)) {
                forgotten.push((wiki, memo));
            }
        }
        let others = self.beside(message, &forgotten.iter().map(|(_, memo)| *memo).collect::<Vec<_>>()).await?;
        for (wiki, memo) in forgotten {
            wiki.forget(memo).await?;
        }
        Ok(others)
    }

    /// Everything that is kept from a chat or a conversation, wherever it is kept.
    pub async fn kept_from(&self, talk: Uuid) -> Result<Vec<KeptFrom>> {
        let query = "select memo, array_agg(whose) as whose, array_remove(array_agg(message), null) as messages
                     from kept where talk = $1 and deleted_at is null group by memo order by memo";
        Ok(sqlx::query_as(query).bind(talk).fetch_all(&self.0.home).await?)
    }

    async fn forget_where(&self, query: &'static str, id: Uuid) -> Result<()> {
        let kept: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(query).bind(id).fetch_all(&self.0.home).await?;
        for (memo, whose) in kept {
            match self.if_there(whose.map_or(Audience::Home, Audience::Own)).await? {
                Some(wiki) => wiki.forget(memo).await?,
                None => self.no_longer_kept(memo, whose).await?,
            }
        }
        Ok(())
    }

    async fn no_longer_kept(&self, memo: Uuid, whose: Option<Uuid>) -> Result<()> {
        let query = "delete from kept where memo = $1 and whose is not distinct from $2 returning talk";
        let talks: Vec<Option<Uuid>> = sqlx::query_scalar(query).bind(memo).bind(whose).fetch_all(&self.0.home).await?;
        self.tell_talks(talks);
        Ok(())
    }

    /// Something else is kept from these chats and conversations than before.
    pub(crate) fn tell_talks(&self, talks: impl IntoIterator<Item = Option<Uuid>>) {
        for talk in talks.into_iter().flatten().collect::<BTreeSet<_>>() {
            // It is fine if nobody listens.
            let _ = self.0.kept.send(talk);
        }
    }
}

impl Wiki {
    /// Takes a source out of a wiki with every line that rests on it. What else those lines rested on is looked at again,
    /// because it may still say something.
    async fn take_away(&self, source: Uuid) -> Result<()> {
        let resting_on_it = "select id from pages where id in (
                 select l.page from lines l join line_sources s on s.line = l.id where s.source = $1)
             order by id";
        // Whoever changes a page holds the page first and its sources then, and so does this. After that, nobody can name
        // the source any more. If somebody did just before, it starts again with that page as well.
        let (mut tx, pages) = loop {
            let mut tx = self.pool.begin().await?;
            let lock = sqlx::AssertSqlSafe(format!("{resting_on_it} for update"));
            let pages: Vec<Uuid> = sqlx::query_scalar(lock).bind(source).fetch_all(&mut *tx).await?;
            sqlx::query("select from sources where id = $1 for update").bind(source).execute(&mut *tx).await?;
            let now: Vec<Uuid> = sqlx::query_scalar(resting_on_it).bind(source).fetch_all(&mut *tx).await?;
            if now.iter().all(|page| pages.contains(page)) {
                break (tx, pages);
            }
            tx.rollback().await?;
        };
        sqlx::query(
            "update sources set worked_in_at = null where id in (
                 select other.source from line_sources s join line_sources other on other.line = s.line
                 where s.source = $1 and other.source <> $1)",
        )
        .bind(source)
        .execute(&mut *tx)
        .await?;
        // The reason for a change may say what is gone.
        sqlx::query(
            "update edits set why = '' where (page, version) in (
                 select page, version from edit_sources where source = $1
                 union all select l.page, l.made_in from lines l join line_sources s on s.line = l.id where s.source = $1
                 union all select l.page, l.gone_in from lines l join line_sources s on s.line = l.id where s.source = $1)",
        )
        .bind(source)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from lines where id in (select line from line_sources where source = $1)")
            .bind(source)
            .execute(&mut *tx)
            .await?;
        sqlx::query("delete from sources where id = $1").bind(source).execute(&mut *tx).await?;
        for page in &pages {
            tidy_page(&mut tx, *page).await?;
        }
        tx.commit().await?;
        self.all.changed(self.audience, MEMOS, [source]);
        self.all.changed(self.audience, PAGES, with_private_lines(&pages));
        Ok(())
    }
}

/// After lines were taken out: a page of which nothing is left but headings goes too, with its name.
async fn tidy_page(tx: &mut PgConnection, page: Uuid) -> Result<()> {
    let is_empty: bool = sqlx::query_scalar(
        "select not exists (select from lines where page = $1 and not about and text !~ '^#{1,6} ')",
    )
    .bind(page)
    .fetch_one(&mut *tx)
    .await?;
    if is_empty {
        sqlx::query("delete from pages where id = $1").bind(page).execute(tx).await?;
        return Ok(());
    }
    sqlx::query(
        "with new as (update pages set version = version + 1 where id = $1 returning *)
         insert into edits (page, version, folder, name, always, applies_to, why)
         select id, version, folder, name, always, applies_to, 'What it was known from was taken away' from new",
    )
    .bind(page)
    .execute(tx)
    .await?;
    Ok(())
}

impl Wiki {
    async fn keep(&self, Kept { id, memo }: &Kept, private: bool) -> Result<()> {
        sqlx::query(
            "insert into sources (id, kind, text, quote, said_by, said_by_name, said_at, talk, message, said_in, private,
                                  outside)
             values ($1, 'memo', $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(id)
        .bind(&memo.text)
        .bind(memo.quote.trim())
        .bind(memo.by)
        .bind(&memo.by_name)
        .bind(memo.at.to_sqlx())
        .bind(memo.origin.map(|origin| origin.talk))
        .bind(memo.origin.map(|origin| origin.message))
        .bind(memo.origin.map(|origin| origin.said_in).unwrap_or_default().as_str())
        .bind(private)
        .bind(memo.outside)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Takes a source out of this wiki, with what rests on it. If it was kept elsewhere too, it stays there.
    pub async fn forget(&self, source: Uuid) -> Result<()> {
        self.take_away(source).await?;
        self.let_go_in_tables(source).await?;
        trash::lose(&self.pool, &[source]).await?;
        let whose = if let Audience::Own(whose) = self.audience { Some(whose) } else { None };
        self.all.no_longer_kept(source, whose).await
    }

    /// One of them, if it is here.
    pub async fn memo(&self, id: Uuid) -> Result<Option<WikiMemo>> {
        let query = format!("select {SOURCE} from sources where kind = 'memo' and id = $1 and deleted_at is null");
        let memo = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(id).fetch_all(&self.pool).await?;
        Ok(self.with_pages(memo).await?.pop())
    }

    /// Memos, the last first, with the pages that rest on them.
    pub async fn memos(&self, most: u32) -> Result<Vec<WikiMemo>> {
        let query = format!(
            "select {SOURCE} from sources where kind = 'memo' and deleted_at is null order by id desc limit $1"
        );
        let memos = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(i64::from(most));
        self.with_pages(memos.fetch_all(&self.pool).await?).await
    }

    /// The same for the list that people see, without what is among the instructions already. `who` is for only what one
    /// account has said. If there is a `before`, only the ones that are older.
    pub async fn memories(&self, who: Option<Uuid>, most: u32, before: Option<Uuid>) -> Result<Vec<WikiMemo>> {
        let query = format!(
            "select {SOURCE} from sources
             where kind = 'memo' and deleted_at is null and {IS_NO_INSTRUCTION}
                 and ($2::uuid is null or said_by = $2) and ($3::uuid is null or id < $3)
             order by id desc limit $4"
        );
        let memos = sqlx::query_as(sqlx::AssertSqlSafe(query));
        let memos = memos.bind(self.instructed().await?).bind(who).bind(before).bind(i64::from(most));
        self.with_pages(memos.fetch_all(&self.pool).await?).await
    }

    /// What the instructions here are about, for [`IS_NO_INSTRUCTION`].
    async fn instructed(&self) -> Result<Vec<String>> {
        let query = "select distinct applies_to from pages where applies_to is not null";
        let all: Vec<String> = sqlx::query_scalar(query).fetch_all(&self.pool).await?;
        let is_instruction = |words: &String| words.parse().is_ok_and(|about: AppliesTo| about.is_instruction());
        Ok(all.into_iter().filter(is_instruction).collect())
    }

    /// The last ones that come from there, such as from posts, the last first.
    pub async fn memos_from(&self, place: SaidIn, most: u32) -> Result<Vec<WikiMemo>> {
        let query = format!(
            "select {SOURCE} from sources where kind = 'memo' and said_in = $1 and deleted_at is null
             order by id desc limit $2"
        );
        let memos = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(place.as_str()).bind(i64::from(most));
        self.with_pages(memos.fetch_all(&self.pool).await?).await
    }

    /// The last ones that nobody has looked at yet to see whether a page needs them, the first of them first.
    pub async fn waiting_memos(&self, sight: Sight, most: u32) -> Result<Vec<WikiMemo>> {
        let query = format!(
            "select {SOURCE} from sources
             where kind = 'memo' and worked_in_at is null and deleted_at is null and ($1 or not private)
             order by id desc limit $2"
        );
        let memos = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(sight == Sight::All).bind(i64::from(most));
        let mut memos: Vec<Source> = memos.fetch_all(&self.pool).await?;
        memos.reverse();
        self.with_pages(memos).await
    }

    pub(crate) async fn with_pages(&self, memos: Vec<Source>) -> Result<Vec<WikiMemo>> {
        let ids: Vec<Uuid> = memos.iter().map(|memo| memo.id).collect();
        let on: Vec<(Uuid, String)> = sqlx::query_as(
            "select distinct s.source, p.name from line_sources s
             join lines l on l.id = s.line and l.gone_in is null join pages p on p.id = l.page and p.gone_at is null
             where s.source = any($1) order by p.name",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await?;
        let tables = self.tables_resting_on(&ids).await?;
        let on: Vec<(Uuid, String)> = on.into_iter().chain(tables).collect();
        let pages = |id: Uuid| on.iter().filter(|(of, _)| *of == id).map(|(_, name)| name.clone()).collect();
        Ok(memos
            .into_iter()
            .map(|memo| WikiMemo {
                of: self.of(),
                id: memo.id,
                pages: pages(memo.id),
                text: memo.text,
                quote: memo.quote,
                by: Some(memo.said_by_name).filter(|name| !name.is_empty()),
                said_by: memo.said_by,
                at: memo.said_at.unwrap_or(memo.added_at).to_jiff(),
                talk: memo.talk,
                message: memo.message,
                said_in: memo.said_in,
                private: memo.private,
                outside: memo.outside,
            })
            .collect())
    }

    /// Somebody has looked at these and put on the pages what belongs there.
    pub async fn worked_in(&self, memos: &[Uuid]) -> Result<()> {
        let query = "update sources set worked_in_at = now() where id = any($1)";
        sqlx::query(query).bind(memos).execute(&self.pool).await?;
        Ok(())
    }

    /// Lets go of what other parts of the hub do not have any more, and of what somebody deleted here. What is only not
    /// shared for now stays hidden, and comes back when it is.
    pub(crate) async fn forget_what_is_gone(&self) -> Result<()> {
        self.forget_what_was_deleted().await?;
        const PATIENCE: &str = "30 days";
        let query = format!("select {SOURCE} from sources where part is not null");
        let sources: Vec<Source> = sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?;
        let keys: Vec<_> = sources.iter().filter_map(Source::key).collect();
        let there = self.index().are_there(&self.reader, &keys).await;
        let (there, gone): (BTreeSet<Uuid>, BTreeSet<Uuid>) = {
            let (there, gone): (Vec<&Source>, Vec<&Source>) =
                sources.iter().partition(|source| source.key().is_some_and(|key| there.contains(&key)));
            (there.iter().map(|source| source.id).collect(), gone.iter().map(|source| source.id).collect())
        };
        sqlx::query("update sources set missed_since = null where id = any($1)")
            .bind(there.into_iter().collect::<Vec<_>>())
            .execute(&self.pool)
            .await?;
        let long_gone: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "with missed as (
                 update sources set missed_since = coalesce(missed_since, now()) where id = any($1)
                 returning id, missed_since)
             select id from missed where missed_since < now() - interval '{PATIENCE}'"
        )))
        .bind(gone.into_iter().collect::<Vec<_>>())
        .fetch_all(&self.pool)
        .await?;
        for source in long_gone {
            self.forget(source).await?;
        }
        // Nobody can look at these, and nothing rests on them.
        let unused = "kind <> 'memo' and added_at < now() - interval '1 day'
                 and not exists (select from line_sources where source = s.id)
                 and not exists (select from questions where source = s.id)";
        let query = sqlx::AssertSqlSafe(format!("select id from sources s where {unused}"));
        let mut without_lines: Vec<Uuid> = sqlx::query_scalar(query).fetch_all(&self.pool).await?;
        let in_tables = self.tables_resting_on(&without_lines).await?;
        without_lines.retain(|id| !in_tables.iter().any(|(source, _)| source == id));
        let query = sqlx::AssertSqlSafe(format!("delete from sources s where id = any($1) and {unused}"));
        sqlx::query(query).bind(without_lines).execute(&self.pool).await?;
        Ok(())
    }

    /// The memos that the search finds.
    pub(crate) async fn found_memos(&self, only: Option<&[Uuid]>) -> Result<Vec<Source>> {
        let query = format!(
            "select {SOURCE} from sources
             where kind = 'memo' and deleted_at is null and {IS_NO_INSTRUCTION} and ($2::uuid[] is null or id = any($2))
             order by id desc"
        );
        let memos = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(self.instructed().await?).bind(only);
        Ok(memos.fetch_all(&self.pool).await?)
    }

    /// All of these memos, whatever they are used for.
    pub(crate) async fn memo_rows(&self, only: Option<&[Uuid]>) -> Result<Vec<Source>> {
        let query = format!(
            "select {SOURCE} from sources
             where kind = 'memo' and deleted_at is null and ($1::uuid[] is null or id = any($1)) order by id desc"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(only).fetch_all(&self.pool).await?)
    }
}

/// Adds a source that another part of the hub keeps, or a page on the web. The same one is only there once.
pub(crate) async fn add(tx: &mut PgConnection, source: &Source) -> Result<Uuid> {
    loop {
        let known: Option<Uuid> = sqlx::query_scalar(
            "select id from sources where (part = $1 and thing = $2) or (kind = 'web' and address = $3 and text = $4)
             order by id limit 1",
        )
        .bind(&source.part)
        .bind(source.thing)
        .bind(&source.address)
        .bind(&source.text)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(known) = known {
            return Ok(known);
        }
        let added: Option<Uuid> = sqlx::query_scalar(
            "insert into sources (id, kind, part, thing, address, title, text, quote, said_by, said_by_name, said_at,
                                  talk, message, private, outside, worked_in_at)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, now())
             on conflict (part, thing) where part is not null do nothing returning id",
        )
        .bind(source.id)
        .bind(&source.kind)
        .bind(&source.part)
        .bind(source.thing)
        .bind(&source.address)
        .bind(&source.title)
        .bind(&source.text)
        .bind(&source.quote)
        .bind(source.said_by)
        .bind(&source.said_by_name)
        .bind(source.said_at)
        .bind(source.talk)
        .bind(source.message)
        .bind(source.private)
        .bind(source.outside)
        .fetch_optional(&mut *tx)
        .await?;
        // Otherwise somebody else has just added it.
        if let Some(added) = added {
            return Ok(added);
        }
    }
}

/// Stands for what somebody writes into the wiki themselves. It is known because they say so, and what they say is on the
/// page.
pub(crate) fn by_hand(who: &Person, private: bool) -> Source {
    Source {
        said_by: Some(who.id),
        said_by_name: who.name.clone(),
        said_at: Some(Timestamp::now().to_sqlx()),
        private,
        ..Source::new("hand")
    }
}

/// Which of these sources stand for what this person has written here before.
pub(crate) async fn written_by(tx: &mut PgConnection, who: &Person, ids: &[Uuid]) -> Result<HashSet<Uuid>> {
    let query = sqlx::query_scalar("select id from sources where id = any($1) and kind = 'hand' and said_by = $2");
    Ok(query.bind(ids).bind(who.id).fetch_all(tx).await?.into_iter().collect())
}

impl Source {
    pub fn new(kind: &str) -> Self {
        Self {
            id: Uuid::now_v7(),
            kind: kind.to_owned(),
            part: None,
            thing: None,
            address: None,
            title: String::new(),
            text: String::new(),
            quote: String::new(),
            said_by: None,
            said_by_name: String::new(),
            said_at: None,
            talk: None,
            message: None,
            said_in: SaidIn::default(),
            private: false,
            outside: false,
            added_at: Timestamp::now().to_sqlx(),
            is_deleted: false,
            came_with: None,
        }
    }
}

/// Which of these sources there still are, and whether they are private. They stay until the work is done.
pub(crate) async fn hold(tx: &mut PgConnection, ids: &[Uuid]) -> Result<HashMap<Uuid, bool>> {
    let query = "select id, private from sources where id = any($1) order by id for key share";
    let known: Vec<(Uuid, bool)> = sqlx::query_as(query).bind(ids).fetch_all(tx).await?;
    Ok(known.into_iter().collect())
}
