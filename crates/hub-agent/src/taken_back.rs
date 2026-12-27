//! What the AI forgets when somebody takes back what others could see.
//!
//! Somebody shares something by mistake and makes it private again, or deletes a post, or another home no longer shares a
//! calendar. From then on, nobody else can open or find it. But the AI of the household has read it meanwhile, and everyone at home can look at what the AI does for
//! them, word for word. So it forgets everything about it that they could still read: what models were asked, and its own
//! conversations in which the thing comes up.
//!
//! What it has not used yet, it never uses: before it reads any news, it looks whether the thing is still there for those
//! it works for, see [`Account::still_sees`]. What it wrote into the wiki rests on the thing, and is hidden together with
//! it. What the AI of a person has already told them stays in their own chats and their own Activity, which nobody else
//! can read.

use std::{collections::HashSet, sync::Arc};

use hub_index::{Audience, Change, HomeSource, How, Key};
use hub_protocol::ai::AiEvent;
use uuid::Uuid;

use crate::{Agents, account::Account, finds::CONVERSATIONS, ideas};

/// What somebody says to others. Deleting it is how they take it back. Everything else that they delete was no secret.
const SAID: &[&str] = &["post"];

/// A shorter name could be a part of any word.
const SHORTEST_NAME: usize = 3;

impl Agents {
    /// Sees to what is gone for these people. Returns what they should not hear of: what somebody else still has, and what
    /// was only lent to them.
    pub(crate) async fn see_to_what_is_gone(&self, audience: Audience, changes: &[Change]) -> HashSet<Key> {
        let gone: Vec<&Change> = changes.iter().filter(|change| change.how == How::Gone).collect();
        if gone.is_empty() {
            return HashSet::new();
        }
        let keys: Vec<Key> = gone.iter().map(|change| change.thing.key.clone()).collect();
        let who = self.0.shared.index.who_has(&keys).await;
        let forgotten = self.forgotten(audience, &keys).await.unwrap_or_else(|error| {
            tracing::error!("The AI could not look what is only gone for some people: {error:#}");
            keys.clone()
        });
        let is_taken_back = |change: &&Change| match who.get(&change.thing.key) {
            None => SAID.contains(&&*change.thing.kind) || forgotten.contains(&change.thing.key),
            Some(who) => !who.contains(&audience) && !who.contains(&Audience::Home),
        };
        let taken_back: Vec<(Uuid, &str)> = gone
            .into_iter()
            .filter(is_taken_back)
            .map(|change| (change.thing.key.id, change.thing.title.as_str()))
            .collect();
        if let Err(error) = self.forget_what_is_taken_back(audience, &taken_back).await {
            tracing::error!("The AI could not forget something that is private again: {error:#}");
        }
        who.into_keys().chain(forgotten).collect()
    }

    /// What these people should not see any more, as far as the database of the home knows.
    async fn forgotten(&self, audience: Audience, keys: &[Key]) -> anyhow::Result<Vec<Key>> {
        let keys: Vec<&Key> = keys.iter().filter(|key| key.source == HomeSource::NAME).collect();
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let home = match audience {
            Audience::Home => self.0.shared.home.home.clone(),
            Audience::Own(id) => match self.0.private_homes.open_if_there(id).await? {
                Some(private) => private.home,
                None => return Ok(Vec::new()),
            },
        };
        let forgotten = home.forgotten(&keys.iter().map(|key| key.id).collect::<Vec<_>>()).await?;
        Ok(keys.into_iter().filter(|key| forgotten.contains(&key.id)).cloned().collect())
    }

    async fn forget_what_is_taken_back(&self, audience: Audience, things: &[(Uuid, &str)]) -> anyhow::Result<()> {
        let group = match audience {
            Audience::Home => None,
            Audience::Own(id) if self.0.private_homes.circles().is_there(id) => Some(id),
            // Nobody but them could see it.
            Audience::Own(_) => return Ok(()),
        };
        if things.is_empty() {
            return Ok(());
        }
        let ids: Vec<Uuid> = things.iter().map(|(id, _)| *id).collect();
        self.0.shared.journal.take_back(group, &ids).await?;
        if let Some(keeper) = self.who_looks_after(group).await? {
            keeper.forget_talks_about(things).await?;
        }
        Ok(())
    }

    /// For when so much happened at once that nobody knows what of it was taken back.
    pub(crate) async fn forget_all_requests(&self) {
        let groups = self.0.private_homes.circles().all().into_iter().map(|circle| Some(circle.id));
        for owner in std::iter::once(None).chain(groups) {
            // This one does not say when it was made, so it can have been there all the time.
            if let Err(error) = self.0.shared.journal.take_back(owner, &[Uuid::nil()]).await {
                tracing::error!("What models were asked could not be forgotten: {error}");
            }
        }
    }
}

impl Account {
    /// Which of these are still there for whoever this works for.
    pub async fn still_sees(&self, things: impl IntoIterator<Item = Uuid>) -> HashSet<Uuid> {
        let things: Vec<Uuid> = things.into_iter().collect::<HashSet<_>>().into_iter().collect();
        if things.is_empty() {
            return HashSet::new();
        }
        self.hub.index.seen_by(&self.reader(), &things).await
    }

    /// Deletes the conversations for these people in which one of these comes up, by its id or its name.
    async fn forget_talks_about(self: &Arc<Self>, things: &[(Uuid, &str)]) -> anyhow::Result<()> {
        let mut words: Vec<String> = Vec::new();
        for (id, name) in things {
            words.push(id.to_string());
            let name = name.trim().to_lowercase();
            if name.chars().count() >= SHORTEST_NAME {
                // Most of it is kept as JSON.
                let written = serde_json::to_string(&name)?;
                words.push(written[1..written.len() - 1].to_owned());
                words.push(name);
            }
        }
        let ids: Vec<Uuid> = things.iter().map(|(id, _)| *id).collect();
        let about: Vec<Uuid> = sqlx::query_scalar(
            "with recursive said (talk, words) as (
                 select id, title from conversations
                 union all select conversation_id, text from entries
                 union all select conversation_id, body::text from entries
                 union all select conversation_id, input::text from calls
                 union all select conversation_id, output from calls
                 union all select conversation_id, content::text from inbox
                 union all select conversation_id, lead || ' ' || title from ideas
             ), about (id, parent_id) as (
                 select c.id, c.parent_id from conversations c
                 where ($2::timestamptz is null or c.updated_at >= $2) and exists (
                     select from said, unnest($1::text[]) word where talk = c.id and strpos(lower(words), word) > 0
                 )
                 union select c.id, c.parent_id from conversations c join about on about.parent_id = c.id
             )
             select id from about where parent_id is null",
        )
        .bind(&words)
        .bind(hub_home::there_since(&ids).map(|since| jiff_sqlx::ToSqlx::to_sqlx(since)))
        .fetch_all(&self.books.pool)
        .await?;
        for id in &about {
            let Some(talk) = self.books.talk(*id).await? else { continue };
            // The work on it notices that there is nothing left to work on.
            sqlx::query("delete from conversations where id = $1").bind(id).execute(&self.books.pool).await?;
            self.forget_activity(&talk.shown).await;
            self.nudge(*id);
            self.changed(CONVERSATIONS, *id);
            self.question_is(*id, None);
            self.emit(AiEvent::ConversationDeleted { conversation: *id });
        }
        if !about.is_empty() {
            ideas::changed(self);
        }
        Ok(())
    }
}
