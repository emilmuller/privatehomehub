//! One search for everything the hub knows, as far as whoever the AI works for may see it.

use hub_index::{Key, Reader};
use hub_protocol::{
    Audience,
    search::{Find, Found},
};
use hub_wiki::MEMOS;
use hub_words::shortened;
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work, mail, reading};
use crate::{account::WorksFor, clock, finds::CONVERSATIONS, groups::Names, secrecy::Secrecy};

/// What fits on one page. More of them would hide the good ones.
const USUALLY: u32 = 8;
const MOST: u32 = 200;
/// With more of them, a line about each has to do.
const LONG: u32 = 20;
/// So many are enough to see where to look instead.
const ELSEWHERE: u32 = 4;
/// Letters that are left for what is said below the hits.
const NOTES: usize = 1500;
/// What the index calls a mail.
const MAIL: &str = "mail";

#[derive(Deserialize, JsonSchema)]
pub struct SearchInput {
    /// Such as: warranty of the dishwasher.
    query: String,
    /// Only event, person, conversation, memo, wiki, mail, file, photo, video, album, picture (in a document) or any other kind
    /// or table. Usually left out.
    #[serde(default)]
    kinds: Vec<String>,
    /// Ids of people, albums, projects or anything else that it has to do with, all of them.
    #[serde(default)]
    with: Vec<Uuid>,
    /// The first day, such as 2026-12-24.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    from: Option<Date>,
    /// The last day.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    until: Option<Date>,
    /// The newest first, instead of the best.
    #[serde(default)]
    newest_first: bool,
    /// Up to 200, usually 8.
    #[serde(default)]
    most: Option<u32>,
    /// Hits to skip.
    #[serde(default)]
    after: u32,
}

pub struct Search;

impl Job for Search {
    type Input = SearchInput;
    const NAME: &'static str = "search";
    const ABOUT: &'static str = "Finds anything you may know, by its words and by its meaning: all data, the wiki with your skills, what \
        was kept or said earlier, mail, posts, what is written in files and scans, and who and what is in photos. The best \
        comes first, with the passage that fits and its id. If nothing fits, nothing comes back, so try other words. What a \
        photo shows is a guess. An empty query with other fields shows the newest.";

    fn title(input: &Self::Input) -> String {
        match input.query.trim() {
            "" => "Checking what's new".into(),
            query => format!("Searching for “{}”", shortened(query, 60)),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let zone = account.zone().await?;
        let midnight = |day: Date| Ok::<_, Failure>(zone.to_zoned_datetime(day.at(0, 0, 0, 0))?.timestamp());
        let most = input.most.unwrap_or(USUALLY).clamp(1, MOST);
        let is_for_mail = input.kinds.is_empty() || input.kinds.iter().any(|kind| kind == MAIL);
        let find = Find {
            text: input.query,
            kinds: input.kinds,
            with: input.with,
            from: input.from.map(midnight).transpose()?,
            until: input.until.map(|day| midnight(day.checked_add(1.day())?)).transpose()?,
            skip: input.after,
            most,
            is_long: most <= LONG,
            is_typing: false,
            is_newest_first: input.newest_first,
            source_for: None,
        };
        let reader = reader(work).await?;
        let mut finds = account.hub.index.search(&reader, &find).await?;
        let mut text = String::new();
        // Where something is kept is easy to guess wrong, and then it would seem not to be there at all.
        let is_elsewhere = finds.finds.is_empty() && input.after == 0 && !find.kinds.is_empty();
        if is_elsewhere {
            let others = Find { kinds: Vec::new(), most: most.min(ELSEWHERE), is_long: false, ..find };
            finds = account.hub.index.search(&reader, &others).await?;
            if !finds.finds.is_empty() {
                text += "No results of these kinds. This is what others have:\n";
            }
        }

        let names = account.groups.names().await?;
        let room = work.room(Self::LONGEST).await?.saturating_sub(NOTES);
        let mut letters = text.chars().count();
        for n in 0..finds.finds.len() {
            let found = &finds.finds[n];
            let mut hit = format!("{}. {}\n", input.after as usize + n + 1, line(found, &names, &zone));
            // It has no line breaks, so nothing that somebody wrote can pass for the next hit.
            if !found.text.is_empty() {
                hit += &format!("   {}\n", found.text);
            }
            letters += hit.chars().count();
            // The rest is for the next page, instead of being cut off in the middle without a word about it.
            if n > 0 && letters > room {
                finds.finds.truncate(n);
                break;
            }
            text += &hit;
        }
        let seen = input.after + finds.finds.len() as u32;
        if finds.finds.is_empty() {
            text += match input.after {
                0 if work.is_tidying() => "No results.",
                0 => {
                    "No results. Nothing at home is about that. What everybody can know, you know yourself or find on the \
                     web. Only how this app works is in source_code, which you open with find."
                }
                _ => "No more results.",
            };
        } else if is_elsewhere && finds.total > seen {
            text += &format!("\n[{} more. Search without kinds to see them.]", finds.total - seen);
        } else if finds.total > seen {
            text += &format!("\n[{} more. Use after: {seen} to see them.]", finds.total - seen);
        }
        let unread = match reading::viewer(work).await {
            Ok(viewer) if input.after == 0 && !work.is_outside => account.hub.files.count_unread(&viewer).await?,
            _ => 0,
        };
        if unread > 0 {
            text += &format!("\n[{unread} new files are still being read, so what is in them is not found yet.]");
        }
        if finds.finds.iter().any(|found| found.source == CONVERSATIONS) {
            text += FORGOTTEN;
        }
        if is_for_mail && input.after == 0 && !work.is_outside {
            for closed in mail::not_searched(work).await? {
                text += &format!("\n[{closed}]");
            }
        }
        let private = finds.finds.iter().filter(|found| found.private);
        Ok(Output::new(text, private.map(|found| found.audience).collect::<Secrecy>()))
    }
}

/// Without this, an old conversation would bring back what people deleted on purpose.
const FORGOTTEN: &str = "\n[If you said in a conversation that you would remember something and you do not know it any \
    more, it was removed since. That may have been the person, so do not remember it again by yourself.]";

/// What is within reach of this piece of work.
pub(super) async fn reader(work: &Work) -> Result<Reader, Failure> {
    let account = &work.account;
    if work.is_outside {
        return Ok(Reader::home());
    }
    let mut known = Vec::new();
    // What it still has in front of it does not have to be found.
    let here = work.talk.shown.id;
    let was_shortened = "select exists (select from entries where conversation_id = $1 and kind = 'summary')";
    if !sqlx::query_scalar::<_, bool>(was_shortened).bind(here).fetch_one(&account.books.pool).await? {
        known.push(Key::new(CONVERSATIONS, here));
    }
    // Nor does it get to another AI in this way what only the one at home should read.
    known.extend(account.stays_out_of(&work.talk.shown).await?.into_iter().map(|talk| Key::new(CONVERSATIONS, talk)));
    let reader = account.reader().except(known);
    // What was said openly is put in order apart from the rest, and must not get anything private onto the pages.
    let is_of_a_person = matches!(account.works_for, WorksFor::Person { .. });
    Ok(if is_of_a_person && work.is_tidying() && !work.is_private() { reader.only_open() } else { reader })
}

/// What comes closest to a name that somebody got a little wrong. Empty if nothing does.
pub(super) async fn closest(work: &Work, name: &str) -> Result<(String, Secrecy), Failure> {
    const FEW: u32 = 3;
    let account = &work.account;
    let zone = account.zone().await?;
    let find = Find { text: name.into(), most: FEW, ..Find::default() };
    let finds = account.hub.index.search(&reader(work).await?, &find).await?.finds;
    let names = account.groups.names().await?;
    let lines: Vec<_> = finds.iter().map(|found| format!("- {}", line(found, &names, &zone))).collect();
    Ok((lines.join("\n"), finds.iter().filter(|found| found.private).map(|found| found.audience).collect()))
}

fn line(found: &Found, names: &Names, zone: &TimeZone) -> String {
    let title = shortened(&found.title, 120);
    let mut about = vec![found.kind.clone()];
    if !found.within.is_empty() {
        about.push(shortened(&found.within, 120));
    }
    if let Some(at) = found.at {
        about.push(clock::written_briefly(at, zone));
    }
    if let Some(part) = &found.part {
        about.push(format!("“{}”", shortened(part, 60)));
    }
    if let Some(page) = found.page {
        about.push(format!("page {page}"));
    }
    if found.private {
        about.push(match found.audience {
            Audience::Circle(_) => format!("only in {}", names.of(found.audience)),
            _ => "private".into(),
        });
    }
    about.push(format!("id {}", found.id));
    match title.is_empty() || found.source == MEMOS {
        true => about.join(", "),
        false => format!("“{title}” ({})", about.join(", ")),
    }
}
