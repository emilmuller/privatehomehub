//! How the other parts of the hub ask the AI. None of them knows it: each says what it needs, and gets that from here.

use anyhow::Context;
use futures::future::BoxFuture;
use hub_agent::{Agents, Arrival, AskError, Heard, Occasion, Wrote};
use hub_calendar::Viewer;
use hub_posts::{News, Written};
use hub_protocol::{
    Audience,
    ai::{Absence, Autonomy},
    notices::{Thing, ThingKind},
    wiki::{Topic, WikiSuggestion},
};
use hub_vault::Vault;
use hub_wiki::{Ask, Wikis};
use jiff::Timestamp;
use uuid::Uuid;

/// Whether there is one that can answer now.
pub fn has_ai(agents: &Agents) -> Box<dyn Fn() -> bool + Send + Sync> {
    let agents = agents.clone();
    Box::new(move || agents.is_ready())
}

/// Whether it reads what people write for everyone at home, without being asked.
pub fn reads_along(agents: &Agents) -> Box<dyn Fn() -> bool + Send + Sync> {
    let agents = agents.clone();
    Box::new(move || agents.reads_along())
}

/// The account with this id, and whose it is.
async fn owner(vault: &Vault, user: Uuid) -> anyhow::Result<(Uuid, Uuid)> {
    let owner = vault.owners().await?.into_iter().find(|(known, _)| *known == user);
    owner.context("there is no such account")
}

/// The model that reads letters is the one of the AI chat, but it gets none of its tools.
pub fn letter_reader(agents: Agents) -> Box<hub_papers::AskFor> {
    Box::new(move |reader, system, tools, messages| {
        let agents = agents.clone();
        Box::pin(async move {
            let occasion = Occasion::new(Some(reader.user), "letter", "Read a document from Papers")
                .because("To find the events, reminders and tasks in it");
            let who = (reader.user, reader.person);
            match agents.ask_for(who, false, &occasion, system, tools, messages).await {
                Err(AskError::Ai(error)) => Err(error.into()),
                other => Ok(other?.reply),
            }
        })
    })
}

/// Asks the model that the owner of a mail has chosen. Sorting is a small job that comes up many times a day.
pub fn mail_reader(agents: Agents, vault: Vault, is_small: bool) -> Box<hub_mail::Ask> {
    Box::new(move |user, purpose, system, tools, messages| {
        let (agents, vault) = (agents.clone(), vault.clone());
        Box::pin(async move {
            let owner = owner(&vault, user).await?;
            let occasion = Occasion::new(Some(user), purpose.key(), purpose.title);
            let occasion = match purpose.reason {
                Some(reason) => occasion.because(reason),
                None => occasion,
            };
            match agents.ask_for(owner, is_small, &occasion, system, tools, messages).await {
                Err(AskError::Ai(error)) => Err(error.into()),
                other => {
                    let hub_agent::Answered { reply, by, request, .. } = other?;
                    Ok(hub_mail::Answered { reply, purpose: purpose.title, by, request })
                }
            }
        })
    })
}

pub fn tasks(agents: Agents, vault: Vault) -> Box<hub_mail::AskTask> {
    Box::new(move |user, task| {
        let (agents, vault) = (agents.clone(), vault.clone());
        Box::pin(async move {
            let (user, person) = owner(&vault, user).await?;
            agents.task(user, person, task).await
        })
    })
}

pub fn person(vault: Vault) -> Box<hub_mail::AskPerson> {
    Box::new(move |user| {
        let vault = vault.clone();
        Box::pin(async move { Ok(owner(&vault, user).await?.1) })
    })
}

/// Of an address that the hub puts into a sentence.
const LONGEST_ADDRESS: usize = 100;

/// Lets the AI handle new mail, where people have turned that on.
pub struct MailHandler {
    pub agents: Agents,
    pub vault: Vault,
    pub wikis: Wikis,
}

impl MailHandler {
    async fn owner(&self, user: Uuid) -> anyhow::Result<(Uuid, Uuid)> {
        owner(&self.vault, user).await
    }
}

impl hub_mail::Handler for MailHandler {
    fn autonomy(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<Autonomy>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            self.agents.autonomy(user, person, &Topic::mail_account(mailbox)).await
        })
    }

    fn since(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<Option<Timestamp>>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            self.agents.handles(user, person, &Topic::mail_account(mailbox)).await
        })
    }

    fn take(&self, user: Uuid, mailbox: Uuid, mails: Vec<hub_mail::Handed>) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            let arrivals = mails.into_iter().map(|mail| Arrival {
                id: mail.mail,
                thing: Thing { kind: ThingKind::Mail, id: mail.thread.to_string() },
                from: mail.from,
                address: mail.address,
                written_by: mail.written_by,
                title: mail.subject,
                text: mail.text,
                facts: mail.facts,
                // Nobody else ever hears of it, unless its owner wants that.
                audience: Audience::Private,
                at: mail.at,
                is_doubtful: mail.is_doubtful,
                is_seen: mail.is_seen,
                is_news: mail.is_news,
            });
            self.agents.arrived(user, person, &Topic::mail_account(mailbox), arrivals.collect()).await
        })
    }

    fn marked(&self, user: Uuid, mails: Vec<Uuid>, is_read: bool) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            self.agents.marked(user, person, &mails, is_read).await
        })
    }

    fn wants_unread(&self, user: Uuid, mailbox: Uuid, address: String) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            // Whoever sends mail chooses the address, and a real one has no room for more than that.
            let is_plain = |c: char| c.is_alphanumeric() || ".-_+@".contains(c);
            if address.len() > LONGEST_ADDRESS || !address.chars().all(is_plain) {
                return Ok(());
            }
            let (user, person) = self.owner(user).await?;
            let question = format!(
                "You marked several emails from {address} as unread again. Do you want the assistant to leave them unread?"
            );
            let instruction = WikiSuggestion {
                applies_to: Topic::mail_account(mailbox).into(),
                text: format!("Leave emails from {address} unread."),
            };
            let ask = Ask { question, instruction: Some(instruction), private: true, ..Ask::default() };
            self.wikis.of(Audience::Private, user, person).await?.ask(&ask).await?;
            Ok(())
        })
    }

    fn forget(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            let topic = Topic::mail_account(mailbox);
            self.agents.stop_handling(user, person, &topic).await?;
            Ok(self.wikis.of(Audience::Private, user, person).await?.drop_topic(&topic).await?)
        })
    }
}

/// Lets the AI of the household read what somebody writes for everyone at home, one after the other.
pub fn tell_the_assistant(agents: Agents) -> Box<dyn Fn(News) + Send + Sync> {
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(news) = told.recv().await {
            if let Err(error) = read_by_the_assistant(&agents, news).await {
                tracing::warn!("The AI could not read what somebody has written: {error:#}");
            }
        }
    });
    Box::new(move |news| {
        // Nobody reads it any more while the hub is being switched off.
        let _ = tell.send(news);
    })
}

async fn read_by_the_assistant(agents: &Agents, news: News) -> anyhow::Result<()> {
    let thing = |id| Thing::new(ThingKind::Post, id);
    match news {
        News::Written(Written { post, is_note, comment, is_back }) => {
            let wrote = |hub_posts::Wrote { id, person, name, text, at }| Wrote { id, person, by: name, text, at };
            let heard = Heard {
                thing: thing(post.id),
                kind: if is_note { "note" } else { "post" },
                topic: Topic::posts(),
                post: wrote(post),
                comment: comment.map(wrote),
                is_back,
            };
            agents.heard(heard).await
        }
        News::Over(id) => agents.is_over(&thing(id)).await,
        News::TakenBack(id) => agents.is_taken_back(&thing(id), id).await,
        News::CommentTakenBack(id) => agents.comment_is_taken_back(id).await,
    }
}

/// Finds out from a note on the wall when it is over.
pub fn note_reader(agents: Agents, vault: Vault) -> Box<hub_posts::Ask> {
    Box::new(move |person, system, facts| {
        let (agents, vault) = (agents.clone(), vault.clone());
        Box::pin(async move {
            let owner = vault.owners().await.ok()?.into_iter().find(|(_, known)| *known == person)?;
            let occasion = Occasion::new(Some(owner.0), "wall", "Read a note on the wall")
                .because("To remove it automatically when it's over");
            agents.ask_briefly_for(owner, &occasion, system, facts).await
        })
    })
}

/// Has a few words for a day, and knows what plans are like.
pub fn day_reader(agents: Agents) -> Box<hub_day::Ask> {
    Box::new(move |who: Viewer, purpose, system, facts| {
        let agents = agents.clone();
        Box::pin(async move {
            let hub_day::Purpose { title, reason } = purpose;
            let occasion = Occasion::new(Some(who.user), title, title).because(reason);
            agents.ask_briefly_for((who.user, who.person), &occasion, system, facts).await
        })
    })
}

/// Chooses what is on Home.
pub fn home_arranger(agents: Agents) -> Box<hub_front::Ask> {
    Box::new(move |user, person, system, facts| {
        let agents = agents.clone();
        let occasion =
            Occasion::new(Some(user), "home page", "Arranged the Home page").because("Something on Home changed");
        Box::pin(async move { agents.ask_briefly_for((user, person), &occasion, system, facts).await })
    })
}

/// Sees when two feature requests are the same.
pub fn request_reader(agents: Agents) -> Box<hub_features::Ask> {
    Box::new(move |who, system, question| {
        let agents = agents.clone();
        let occasion = Occasion::new(Some(who.user), "feature requests", "Compared feature requests");
        Box::pin(async move { agents.ask_briefly_for((who.user, who.person), &occasion, system, question).await })
    })
}

/// Whoever runs the hub hears when a model needs money or a new key, also when another one has stepped in for it.
pub async fn tell_about_models(agents: Agents, vault: Vault) {
    let mut troubles = agents.troubles();
    while troubles.changed().await.is_ok() {
        let Some(trouble) = troubles.borrow_and_update().clone() else { continue };
        let provider = trouble.provider.unwrap_or(trouble.model);
        let title = match trouble.why {
            Absence::NoCredit => format!("{provider} is out of credit"),
            _ => format!("{provider} rejected the API key"),
        };
        let text = "To keep the assistant working, allow fallback models in the settings under “AI models”. You can \
                    also enter a new key there or try again.";
        for (user, person) in vault.in_charge().await.unwrap_or_default() {
            if let Err(error) = agents.tell(user, person, &title, text).await {
                tracing::error!("Nobody could be told that a model needs something: {error:#}");
            }
        }
    }
}
