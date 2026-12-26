//! What a step of the AI saved, changed or deleted, and who can see it. People see that under the answer, so that nobody
//! has to open anything to know.
//!
//! No tool has to do anything for it. The databases of the family and of each person write down what changes, see
//! [`hub_home::changes`], and whatever keeps books of its own says what it touches, see [`hub_index::touched`].

use std::collections::{HashMap, HashSet};

use hub_home::Home;
use hub_index::{Audience as Shelf, HomeSource, Key, Touch, Touched};
use hub_protocol::{Audience, access::Saved, changes::How};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    books::Books,
    finds::CONVERSATIONS,
    hidden,
    tools::{Work, first_words},
};

/// Nobody reads more than that, and Activity has all of it.
const MOST: usize = 60;

const LONGEST_NAME: usize = 120;

/// What was told already, by the thing and what happened to it.
pub type Told = HashSet<(String, Uuid, How, Audience)>;

/// What a call has just done. Several calls are one deed, and each of them only tells what no other one has told.
pub async fn by(work: &Work, touched: Vec<Touched>) -> Vec<Saved> {
    match find(work, touched).await {
        Ok(saved) => work.not_told_yet(saved),
        Err(error) => {
            tracing::error!("What the AI saved could not be shown: {error:#}");
            Vec::new()
        }
    }
}

/// What came of everything that was done in these conversations.
pub async fn in_all(books: &Books, talks: &[Uuid]) -> sqlx::Result<HashMap<Uuid, Vec<Saved>>> {
    let steps: Vec<(Uuid, Json<Vec<Saved>>)> = sqlx::query_as(
        "select conversation_id, body->'saved' from entries
         where conversation_id = any($1) and kind = 'result' and body->'saved' is not null order by id",
    )
    .bind(talks)
    .fetch_all(&books.pool)
    .await?;
    let mut all: HashMap<Uuid, Vec<Saved>> = HashMap::new();
    for (talk, Json(saved)) in steps {
        let known = all.entry(talk).or_default();
        hidden::saved(&saved).into_iter().for_each(|one| one.add_to(known));
    }
    Ok(all)
}

async fn find(work: &Work, mut touched: Vec<Touched>) -> anyhow::Result<Vec<Saved>> {
    let account = &work.account;
    // Every step makes the conversation another one.
    touched.retain(|one| one.key.source != CONVERSATIONS);
    let homes = databases(account).await?;
    let done = hub_changes::done(&homes, work.doer.deed, &account.zone().await?).await?;
    let mut saved = Vec::with_capacity(done.len() + touched.len());
    for one in done {
        let Some(id) = one.thing.id else { continue };
        saved.push(Saved {
            source: HomeSource::NAME.into(),
            id,
            kind: one.thing.kind,
            name: one.thing.name,
            within: String::new(),
            how: one.thing.how,
            audience: one.audience,
            before: one.before,
        });
    }
    let own = account.audience();
    saved.extend(touched.into_iter().map(|one| {
        let (kind, name) = one.was.unwrap_or_default();
        Saved {
            source: one.key.source.into_owned(),
            id: one.key.id,
            kind,
            name,
            within: String::new(),
            how: match one.how {
                Touch::Added => How::Added,
                Touch::Changed => How::Changed,
                Touch::Deleted => How::Deleted,
            },
            audience: seen_as(account, one.on.last().copied().unwrap_or(own)),
            before: one.on.first().map(|first| seen_as(account, *first)),
        }
    }));
    saved.truncate(MOST);
    look_up(account, &mut saved).await?;
    for one in &mut saved {
        one.name = first_words(&one.name, LONGEST_NAME);
        one.before = one.before.filter(|before| *before != one.audience);
    }
    // A page has a part for others and one that is only for its owner, and both are the same page for people.
    let mut known = HashSet::new();
    saved.retain(|one| {
        !one.name.is_empty() && known.insert((one.kind.clone(), one.name.clone(), one.audience, one.how))
    });
    Ok(saved)
}

/// Gives all of them their names and says who can see them now.
async fn look_up(account: &Account, saved: &mut [Saved]) -> anyhow::Result<()> {
    let keys = saved.iter().filter(|one| one.how != How::Deleted).map(|one| Key::new(one.source.clone(), one.id));
    let there = account.hub.index.things(&account.reader(), &keys.collect::<Vec<_>>()).await?;
    for one in saved.iter_mut().filter(|one| one.how != How::Deleted) {
        if let Some((shelf, thing)) =
            there.iter().find(|(_, thing)| thing.key.source == one.source && thing.key.id == one.id)
        {
            one.audience = seen_as(account, *shelf);
            (one.kind, one.name, one.within) = (thing.kind.to_string(), thing.title.clone(), thing.within.clone());
        } else if one.source != HomeSource::NAME {
            // It has not stayed.
            one.how = How::Deleted;
        }
    }
    Ok(())
}

/// Who sees what is on a shelf. In a chat, private means those who are in it.
fn seen_as(account: &Account, shelf: Shelf) -> Audience {
    let own = match &account.works_for {
        WorksFor::Person { user, .. } => Some(*user),
        WorksFor::Chat(chat) => Some(chat.memory()),
        WorksFor::Home | WorksFor::Group(_) => None,
    };
    match shelf {
        Shelf::Home => Audience::Home,
        Shelf::Own(id) if Some(id) == own => Audience::Private,
        Shelf::Own(id) => Audience::Circle(id),
    }
}

/// Every database that this account can write to, with who sees what is in there.
async fn databases(account: &Account) -> anyhow::Result<Vec<(Audience, Home)>> {
    let mut all = vec![(Audience::Home, account.home.home.clone())];
    match &account.works_for {
        WorksFor::Home => {}
        WorksFor::Group(group) => all.push((Audience::Circle(group.id()), account.private.home.clone())),
        WorksFor::Person { .. } | WorksFor::Chat(_) => all.push((Audience::Private, account.private.home.clone())),
    }
    for group in account.groups.all() {
        all.push((Audience::Circle(group.id), account.groups.open(group.id).await?.home));
    }
    Ok(all)
}
