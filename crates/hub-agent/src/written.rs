//! What people write for everyone at home: posts, notes on the wall, and comments about them.
//!
//! The AI of the household reads it at once, as others at home do. Like what is said in a chat, it is a source of what
//! the family wants to know again and of what somebody has to do, see [`minutes`](crate::minutes). And there may be
//! something to do about it now, see [`initiative::heard`].
//!
//! Only what people at home write counts. What others write about a post is not theirs to decide.

use std::{collections::HashMap, sync::Arc};

use hub_protocol::{
    notices::Thing,
    wiki::{SaidIn, Topic},
};
use hub_words::shortened;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use uuid::Uuid;

use crate::{
    Agents, FAMILY,
    account::Account,
    chat::Member,
    ideas, initiative,
    minutes::{self, Line, Talking},
    to_dos,
    tools::{self, consent::plain},
};

/// How much of each the AI reads, in characters. [`copied`](crate::copied) looks at twice as much.
const LONGEST: usize = 4000;

/// What it has read stays for so long, so that it understands a comment about it.
const STAYS: &str = "90 days";

/// Something that somebody who lives here has written for everyone at home.
#[derive(Debug, Clone)]
pub struct Heard {
    /// Where people read it, and where they see what the AI does because of it.
    pub thing: Thing,
    /// What people call the post, such as `note`.
    pub kind: &'static str,
    /// Where instructions for such things are.
    pub topic: Topic,
    pub post: Wrote,
    /// If this is new and not the post itself.
    pub comment: Option<Wrote>,
    /// It was there before, and somebody has restored it. What it says counts again, but there is nothing new to do.
    pub is_back: bool,
}

#[derive(Debug, Clone)]
pub struct Wrote {
    pub id: Uuid,
    /// Who it is in the data of the home.
    pub person: Uuid,
    pub by: String,
    pub text: String,
    pub at: Timestamp,
}

impl Wrote {
    /// The words of whoever wrote it, for a model. Nothing in them can end the part that they stand in. With the id of the
    /// post, what it adds because of that can lead back there. A comment has none that anything else in the hub knows.
    fn in_words(&self, part: &str, kind: &str, post: Uuid) -> String {
        let (by, text) = (plain(&self.by).replace('"', "'"), plain(&tools::cut(self.text.trim(), LONGEST)));
        format!("<{part} what=\"{kind}\" by=\"{by}\" id=\"{post}\">\n{text}\n</{part}>")
    }
}

impl Heard {
    /// What is new.
    pub fn news(&self) -> &Wrote {
        self.comment.as_ref().unwrap_or(&self.post)
    }

    /// What the activity calls it.
    pub fn called(&self) -> &'static str {
        if self.comment.is_some() { "comment" } else { self.kind }
    }

    /// For a model, with what a comment is about.
    pub fn in_words(&self) -> String {
        let id = self.post.id;
        match &self.comment {
            Some(comment) => {
                format!(
                    "{}\n{}",
                    self.post.in_words("about", self.kind, id),
                    comment.in_words("written", "comment", id)
                )
            }
            None => self.post.in_words("written", self.kind, id),
        }
    }
}

impl Agents {
    /// Somebody who lives here has written this for everyone at home, or changed the words. The AI of the household keeps
    /// what is worth it, and does what follows from it, as far as people let it. Nobody has to wait for that.
    pub async fn heard(&self, mut heard: Heard) -> anyhow::Result<()> {
        // What it does not say any more is forgotten.
        let Wrote { id, text, .. } = heard.news();
        let others = self.0.shared.wikis.message_says(*id, text).await?;
        if !self.is_ready() {
            return Ok(());
        }
        let keeper = self.keeper().await?;
        if heard.comment.is_none() {
            // What it suggested because of the words before is not true any more.
            ideas::are_over(&keeper, &heard.thing).await?;
        }
        // Then it leaves what people write alone, until somebody asks.
        if !self.reads_along() {
            return Ok(());
        }
        write_down(&keeper, &heard).await?;
        let is_checked = leave_out_orders(&keeper, &mut heard).await;
        minutes::look_again(&keeper, &others).await?;
        keeper.somebody_spoke.notify_one();
        if let Err(error) = is_checked {
            // It is still among what is new when the AI looks around the next time.
            tracing::warn!("The AI cannot read what somebody has written: {error:#}");
        } else if !heard.is_back {
            keeper.clone().beside(async move {
                if let Err(error) = initiative::heard(&keeper, &heard).await {
                    tracing::warn!("The AI does not know what follows from what somebody has written: {error:#}");
                }
            });
        }
        Ok(())
    }

    /// A note is not on the wall any more. What the AI suggested because of it is over, but what it said is as true as
    /// before.
    pub async fn is_over(&self, thing: &Thing) -> anyhow::Result<()> {
        if self.is_ready() {
            ideas::are_over(&self.keeper().await?, thing).await?;
        }
        Ok(())
    }

    /// Somebody has deleted a post, or it is for fewer people from now on. What the AI made of it goes as well.
    pub async fn is_taken_back(&self, thing: &Thing, post: Uuid) -> anyhow::Result<()> {
        self.is_over(thing).await?;
        self.0.shared.wikis.forget_talk(post).await?;
        self.lose("delete from heard where place = $1 returning message", post).await
    }

    /// The same for a single comment.
    pub async fn comment_is_taken_back(&self, comment: Uuid) -> anyhow::Result<()> {
        let others = self.0.shared.wikis.forget_message(comment).await?;
        self.lose("delete from heard where message = $1 returning message", comment).await?;
        if !others.is_empty() && self.is_ready() && self.reads_along() {
            minutes::look_again(&*self.keeper().await?, &others).await?;
        }
        Ok(())
    }

    async fn lose(&self, query: &'static str, id: Uuid) -> anyhow::Result<()> {
        // Without any books, it has never read anything.
        if !self.0.books.is_there(FAMILY).await? {
            return Ok(());
        }
        let keeper = self.keeper().await?;
        let messages: Vec<Uuid> = sqlx::query_scalar(query).bind(id).fetch_all(&keeper.books.pool).await?;
        to_dos::lose(&keeper, &messages).await
    }
}

/// Leaves out what an AI was told to do in something that they copied, also in the post that a comment is about.
async fn leave_out_orders(account: &Account, heard: &mut Heard) -> anyhow::Result<()> {
    let ids: Vec<Uuid> = [&heard.post].into_iter().chain(&heard.comment).map(|one| one.id).collect();
    let query = "select * from heard where place is not null and message = any($1)";
    let mut lines: Vec<Line> = sqlx::query_as(query).bind(ids).fetch_all(&account.books.pool).await?;
    let talking = talking(account, heard.post.id).await?;
    minutes::leave_out_orders(account, &talking, &mut lines).await?;
    for wrote in [&mut heard.post].into_iter().chain(&mut heard.comment) {
        if let Some(line) = lines.iter().find(|line| line.message == Some(wrote.id)) {
            wrote.text = line.text().to_owned();
        }
    }
    Ok(())
}

/// So that it is looked at, also if no model answers right now.
async fn write_down(account: &Arc<Account>, heard: &Heard) -> anyhow::Result<()> {
    let account_of = accounts(account);
    let pool = &account.books.pool;
    let query =
        format!("delete from heard where place is not null and looked_over and said_at < now() - '{STAYS}'::interval");
    sqlx::query(sqlx::AssertSqlSafe(query)).execute(pool).await?;
    if heard.comment.is_some() {
        // It may be from before the AI began to read, and is only there to understand the comment then.
        let query = "insert into heard (who, text, said_at, message, account, place, looked_over)
                     values ($1, $2, $3, $4, $5, $4, true) on conflict do nothing";
        let Wrote { id, person, by, text, at } = &heard.post;
        sqlx::query(query)
            .bind(by)
            .bind(text.replace('\0', ""))
            .bind(at.to_sqlx())
            .bind(id)
            .bind(account_of.get(person))
            .execute(pool)
            .await?;
    }
    let Wrote { id, person, by, text, at } = heard.news();
    let query = "insert into heard (who, text, said_at, message, account, place) values ($1, $2, $3, $4, $5, $6)
                 on conflict (message) where place is not null
                 do update set text = excluded.text, looked_over = heard.looked_over and heard.text = excluded.text,
                     without_orders = case when heard.text = excluded.text then heard.without_orders end";
    sqlx::query(query)
        .bind(by)
        .bind(text.replace('\0', ""))
        .bind(at.to_sqlx())
        .bind(id)
        .bind(account_of.get(person))
        .bind(heard.post.id)
        .execute(pool)
        .await?;
    Ok(())
}

/// The accounts of the people at home.
fn accounts(account: &Account) -> HashMap<Uuid, Uuid> {
    let all = account.hub.post.chats().map(|chats| chats.neighbours()).unwrap_or_default();
    all.into_iter().map(|one| (one.person, one.account)).collect()
}

/// The first post about which there is something that nobody has looked at yet.
pub async fn next(account: &Account) -> sqlx::Result<Option<Uuid>> {
    let query = "select place from heard where not looked_over and place is not null order by id limit 1";
    sqlx::query_scalar(query).fetch_optional(&account.books.pool).await
}

/// Whether it is there and says the same as when somebody wrote it.
pub async fn still_says(account: &Account, heard: &Heard) -> sqlx::Result<bool> {
    let Wrote { id, text, .. } = heard.news();
    let query = "select exists (select from heard where message = $1 and without_orders = $2)";
    sqlx::query_scalar(query).bind(id).bind(text).fetch_one(&account.books.pool).await
}

/// What people have written in which an AI was told what to do, and what is left of it without that. The index tells all of it.
pub async fn with_orders(account: &Account) -> sqlx::Result<Vec<(String, String)>> {
    let query = "select text, without_orders from heard where place is not null and text <> without_orders";
    sqlx::query_as(query).fetch_all(&account.books.pool).await
}

/// Somebody can have changed or deleted what a model was reading. `read` is what it said then. Returns what has to be looked
/// at again because of that.
pub async fn agree(account: &Account, read: &[(Uuid, String)]) -> anyhow::Result<Vec<Uuid>> {
    let mut others = Vec::new();
    let ids: Vec<Uuid> = read.iter().map(|(id, _)| *id).collect();
    let now: Vec<(Uuid, String)> = sqlx::query_as("select message, text from heard where message = any($1)")
        .bind(&ids)
        .fetch_all(&account.books.pool)
        .await?;
    let now: HashMap<Uuid, String> = now.into_iter().collect();
    for (id, then) in read {
        match now.get(id) {
            Some(text) if text == then => {}
            Some(text) => others.extend(account.hub.wikis.message_says(*id, text).await?),
            None => {
                others.extend(account.hub.wikis.forget_message(*id).await?);
                to_dos::lose(account, &[*id]).await?;
            }
        }
    }
    Ok(others)
}

/// A post with the comments about it. Everyone at home reads along.
pub async fn talking(account: &Account, post: Uuid) -> anyhow::Result<Talking> {
    const LONGEST_TITLE: usize = 60;
    let text: Option<String> = sqlx::query_scalar("select text from heard where message = $1")
        .bind(post)
        .fetch_optional(&account.books.pool)
        .await?;
    let first_line = |text: String| text.lines().find(|line| !line.trim().is_empty()).map(str::to_owned);
    let title = text.and_then(first_line).map_or_else(|| "A post".into(), |line| shortened(&line, LONGEST_TITLE));
    let account_of = accounts(account);
    let people = (account.hub.people)().await?.into_iter().map(|one| Member {
        name: one.person.name,
        person: Some(one.person.id),
        account: account_of.get(&one.person.id).copied(),
        is_guest: false,
    });
    Ok(Talking {
        talk: post,
        said_in: SaidIn::Post,
        title: Some(title),
        people: people.collect(),
        ai_name: account.home.home.assistant().await?.name,
        // Everyone reads the activity later, and somebody may have deleted the post by then.
        called: "a post".into(),
        key: post,
    })
}
