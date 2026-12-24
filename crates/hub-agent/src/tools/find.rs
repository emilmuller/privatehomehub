//! One search for everything the hub knows, as far as whoever the AI works for may see it.

use hub_index::{Key, Reader};
use hub_protocol::{
    ai::ConversationKind,
    search::{Find, Found},
};
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Failure, Job, Output, Work, first_words};
use crate::{
    account::WorksFor,
    clock,
    finds::{CONVERSATIONS, MEMORIES, PAGES, page_id},
    pages,
};

/// What fits on one page. More of them would hide the good ones.
const AT_ONCE: u32 = 8;

/// All there is for putting notes in order.
const LEARNED: [&str; 3] = ["page", "skill", "memory"];

#[derive(Deserialize, JsonSchema)]
pub struct SearchInput {
    /// What you look for, as somebody would say or write it, such as: warranty of the dishwasher.
    query: String,
    /// Only these kinds, such as event, person, conversation, memory, page, file, photo, or any other kind or table.
    /// Usually left out.
    #[serde(default)]
    kinds: Vec<String>,
    /// Only what is from this day or later, such as 2026-12-24.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    from: Option<Date>,
    /// The last day.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    until: Option<Date>,
    /// How many hits of this search you have seen, to get the next ones.
    #[serde(default)]
    after: u32,
}

pub struct Search;

impl Job for Search {
    type Input = SearchInput;
    const NAME: &'static str = "search";
    const ABOUT: &'static str = "Finds anything you may know, by its words and by what it means: data in both databases, \
        what was said in earlier conversations, what you remembered, your pages, and files with what is written in them, \
        photos with who is in them and what they show, and pictures in documents. The best comes first, each with \
        the passage that fits and its id. If nothing fits, nothing comes back, so try other words before you say that \
        there is nothing. An empty query with kinds or days shows the newest. read_conversation, read_page and \
        read_document show the whole of it, and query the data.";

    fn title(input: &Self::Input) -> String {
        match input.query.trim() {
            "" => "Looking at what is new".into(),
            query => format!("Looking for “{}”", first_words(query, 60)),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let zone = clock::zone(&account.time_zone().await?);
        let is_tidying = work.talk.shown.kind == ConversationKind::Tidying;
        let kinds = if is_tidying { LEARNED.map(str::to_owned).to_vec() } else { input.kinds };
        let midnight = |day: Date| Ok::<_, Failure>(zone.to_zoned_datetime(day.at(0, 0, 0, 0))?.timestamp());
        let find = Find {
            text: input.query,
            kinds,
            from: input.from.map(midnight).transpose()?,
            until: input.until.map(|day| midnight(day.checked_add(1.day())?)).transpose()?,
            skip: input.after,
            most: AT_ONCE,
            is_typing: false,
        };
        let finds = account.hub.index.search(&reader(work, is_tidying).await?, &find).await?;

        let mut text = String::new();
        for (n, found) in finds.finds.iter().enumerate() {
            text += &format!("{}. {}\n", input.after as usize + n + 1, line(found, &zone));
            // It has no line breaks, so nothing that somebody wrote can pass for the next hit.
            if !found.text.is_empty() {
                text += &format!("   {}\n", found.text);
            }
        }
        let seen = input.after + finds.finds.len() as u32;
        if finds.finds.is_empty() {
            text += if input.after == 0 { "Nothing found." } else { "That was all." };
        } else if finds.total > seen {
            text += &format!("\n[{} more. Use after: {seen} to see them.]", finds.total - seen);
        }
        if finds.finds.iter().any(|found| found.source == CONVERSATIONS) {
            text += FORGOTTEN;
        }
        Ok(Output { text, private: finds.finds.iter().any(|found| found.private) })
    }
}

/// Without this, an old conversation would bring back what people deleted on purpose.
const FORGOTTEN: &str = "\n[If you said in a conversation that you would remember something and you do not know it any \
    more, it was removed since. That may have been the person, so do not remember it again by yourself.]";

/// What is within reach of this piece of work.
async fn reader(work: &Work, is_tidying: bool) -> Result<Reader, Failure> {
    let account = &work.account;
    let reader = match &account.works_for {
        _ if work.is_outside => return Ok(Reader::home()),
        WorksFor::Person { user, .. } => Reader::who_lives_here(*user),
        WorksFor::Chat(chat) => Reader::chat(chat.room().memory, !chat.has_guests()),
    };
    // Of several pages with the same name, the AI has one.
    let pages = pages::list(account).await?;
    let seen = pages::seen(&pages, work.is_private(), true);
    let hidden = pages.iter().filter(|page| !seen.iter().any(|seen| seen.id == page.id));
    let mut known: Vec<Key> = hidden.map(|page| Key::new(PAGES, page_id(&page.name, page.private))).collect();
    // What it still has in front of it does not have to be found.
    let here = work.talk.shown.id;
    let was_shortened = "select exists (select from entries where conversation_id = $1 and kind = 'summary')";
    if !sqlx::query_scalar::<_, bool>(was_shortened).bind(here).fetch_one(&account.books.pool).await? {
        known.push(Key::new(CONVERSATIONS, here));
    }
    let reader = reader.except(known);
    // What was said openly is put in order apart from the rest, and must not get anything private onto its pages.
    Ok(if is_tidying && !work.is_private() { reader.only_open() } else { reader })
}

fn line(found: &Found, zone: &TimeZone) -> String {
    let title = first_words(&found.title, 120);
    let mut about = vec![found.kind.clone()];
    if !found.within.is_empty() {
        about.push(first_words(&found.within, 120));
    }
    if let Some(at) = found.at {
        about.push(clock::written_briefly(at, zone));
    }
    if let Some(part) = &found.part {
        about.push(format!("“{}”", first_words(part, 60)));
    }
    if let Some(page) = found.page {
        about.push(format!("page {page}"));
    }
    if found.private {
        about.push("private".into());
    }
    // Pages are read by their name.
    if found.source != PAGES {
        about.push(format!("id {}", found.id));
    }
    match title.is_empty() || found.source == MEMORIES {
        true => about.join(", "),
        false => format!("“{title}” ({})", about.join(", ")),
    }
}
