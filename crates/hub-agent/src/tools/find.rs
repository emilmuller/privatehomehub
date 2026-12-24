//! One search for everything the hub knows, as far as whoever the AI works for may see it.

use hub_index::{Key, Reader};
use hub_protocol::search::{Find, Found};
use hub_wiki::MEMOS;
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Failure, Job, Output, Work, first_words, reading};
use crate::{
    account::WorksFor,
    clock,
    finds::{CONVERSATIONS, SKILLS, skill_id},
    skills,
};

/// What fits on one page. More of them would hide the good ones.
const AT_ONCE: u32 = 8;

#[derive(Deserialize, JsonSchema)]
pub struct SearchInput {
    /// What you look for, as somebody would say or write it, such as: warranty of the dishwasher.
    query: String,
    /// Only these kinds, such as event, person, conversation, memo, page, file, photo, or any other kind or table.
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
        the pages of the wiki, what was kept from talks, what was said in earlier conversations, your skills, mail, posts, \
        everything that is written in files, scans and photos, who is in photos and what they show, and pictures in \
        documents. The best comes first, each with the passage that fits and its id. If nothing fits, nothing comes \
        back, so try other words before you say that there is nothing. An empty query with kinds or days shows the \
        newest. read_conversation, read_page and read_document show more of it, and query the data.";

    fn title(input: &Self::Input) -> String {
        match input.query.trim() {
            "" => "Looking at what is new".into(),
            query => format!("Looking for “{}”", first_words(query, 60)),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let zone = account.zone().await?;
        let midnight = |day: Date| Ok::<_, Failure>(zone.to_zoned_datetime(day.at(0, 0, 0, 0))?.timestamp());
        let find = Find {
            text: input.query,
            kinds: input.kinds,
            from: input.from.map(midnight).transpose()?,
            until: input.until.map(|day| midnight(day.checked_add(1.day())?)).transpose()?,
            skip: input.after,
            most: AT_ONCE,
            is_long: true,
            is_typing: false,
        };
        let finds = account.hub.index.search(&reader(work).await?, &find).await?;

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
        let unread = match reading::viewer(work).await {
            Ok(viewer) if input.after == 0 && !work.is_outside => account.hub.files.count_unread(&viewer).await?,
            _ => 0,
        };
        if unread > 0 {
            text += &format!("\n[{unread} new files have not been read yet, so what is written in them is not found.]");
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
async fn reader(work: &Work) -> Result<Reader, Failure> {
    let account = &work.account;
    if work.is_outside {
        return Ok(Reader::home());
    }
    // Of several skills with the same name, the AI has one.
    let skills = skills::list(account).await?;
    let seen = skills::seen(&skills, work.is_private(), true);
    let hidden = skills.iter().filter(|skill| !seen.iter().any(|seen| seen.id == skill.id));
    let mut known: Vec<Key> = hidden.map(|skill| Key::new(SKILLS, skill_id(&skill.name, skill.private))).collect();
    // What it still has in front of it does not have to be found.
    let here = work.talk.shown.id;
    let was_shortened = "select exists (select from entries where conversation_id = $1 and kind = 'summary')";
    if !sqlx::query_scalar::<_, bool>(was_shortened).bind(here).fetch_one(&account.books.pool).await? {
        known.push(Key::new(CONVERSATIONS, here));
    }
    let reader = account.reader().except(known);
    // What was said openly is put in order apart from the rest, and must not get anything private onto the pages.
    let is_of_a_person = matches!(account.works_for, WorksFor::Person { .. });
    Ok(if is_of_a_person && work.is_tidying() && !work.is_private() { reader.only_open() } else { reader })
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
    // Skills are read by their name.
    if found.source != SKILLS {
        about.push(format!("id {}", found.id));
    }
    match title.is_empty() || found.source == MEMOS {
        true => about.join(", "),
        false => format!("“{title}” ({})", about.join(", ")),
    }
}
