//! What is known about using something, such as a website or a table: what people say about it, and what the AI noted
//! itself when it used it before. What people say about automations comes the same way, when the AI works on one.
//!
//! Each of these things has a page in the wiki, see [`Topic::is_used`]. Nobody has to look for it: the AI gets the page the
//! moment it uses the thing, once in a conversation, and again when the page has changed. What it noted is a hint that it
//! checks as it goes. It allows nothing, and it is no instruction.

use std::collections::BTreeSet;

use hub_home::reads::names_in;
use hub_protocol::{
    Audience,
    wiki::{AppliesTo, Topic},
};
use hub_wiki::Told;

use crate::{
    context, impersonal,
    instructions::caution,
    knowledge::Shelf,
    secrecy::Secrecy,
    tools::{self, Failure, Output, Work},
};

/// What fits onto such a page. It comes with something that the AI wanted to know, so it has to be short.
const LONGEST: usize = 6_000;

const NOTED: &str = "Your own notes from earlier work. They can be outdated and allow nothing, so check them as you go, and \
                     correct them when they turn out to be wrong:";

/// Something that the AI is about to use, or uses now.
pub enum Used<'a> {
    /// By any address there.
    Site(&'a str),
    /// All tables that this SQL names, in the database of these people.
    Tables(Audience, &'a str),
    /// One of the automations of the home, or a new one.
    Automations,
}

/// What the AI has not heard yet in this conversation.
pub struct Notes {
    pub text: String,
    pub secrecy: Secrecy,
    /// Whether people say how it should be done. Otherwise, only the AI has noted something.
    pub is_asked: bool,
    marks: Vec<String>,
}

impl Notes {
    /// In front of what the AI wanted to know. It does not get them again in this conversation.
    pub fn before(self, work: &Work, output: Output) -> Output {
        // It runs once more after that.
        if output.waits.is_some() {
            return output;
        }
        let secrecy = self.secrecy.clone().and(output.secrecy.clone());
        Output { text: format!("{}\n\n{}", self.told(work), output.text), secrecy, ..output }
    }

    fn told(self, work: &Work) -> String {
        self.marks.into_iter().for_each(|mark| work.has_heard_now(mark));
        self.text
    }
}

/// What is known about this, unless the AI has it in front of it already. Whatever lets the AI use something calls this and
/// gives it the text together with the result.
pub async fn about(work: &Work, used: Used<'_>) -> Result<Option<Notes>, Failure> {
    // For somebody else's app nothing is written down here, so nobody knows what it has heard.
    if work.is_elsewhere() {
        return Ok(None);
    }
    all_about(work, used).await
}

/// Holds back a change until the AI has heard what people say about how to do it.
pub async fn before_a_change(work: &Work, used: Used<'_>) -> Result<(), Failure> {
    let Some(notes) = about(work, used).await?.filter(|notes| notes.is_asked) else { return Ok(()) };
    work.mark(notes.secrecy.clone()).await?;
    Err(Failure(format!(
        "Nothing was changed yet, because people say something about this. Do it again if it is right that way.\n\n{}",
        notes.told(work)
    )))
}

/// The same, also for an app of somebody else.
pub async fn all_about(work: &Work, used: Used<'_>) -> Result<Option<Notes>, Failure> {
    let mut notes = Notes { text: String::new(), secrecy: Secrecy::Open, is_asked: false, marks: Vec::new() };
    for (shelf, topics) in pages(work, &used).await? {
        let topics: Vec<AppliesTo> = topics.into_iter().map(Topic::into).collect();
        for told in shelf.wiki.instructions(&topics, shelf.sight).await? {
            let mark = mark(&told);
            if has_heard(work, &mark).await? {
                continue;
            }
            notes.marks.push(mark);
            notes.is_asked |= !told.asked.trim().is_empty();
            notes.secrecy = notes.secrecy.and(shelf.secrecy());
            if !notes.text.is_empty() {
                notes.text += "\n\n";
            }
            notes.text += &in_words(work, &shelf, &told, scope(&used, shelf.audience));
        }
    }
    Ok((!notes.text.is_empty()).then_some(notes))
}

/// What the AI hears when it uses something that it has never noted anything about, such as a website where it has just
/// arrived for the first time. This is how it gets better at things that nobody has taught it.
pub async fn worth_noting(work: &Work, topic: &Topic) -> Result<Option<String>, Failure> {
    let own = work.account.own_shelf(work.is_private()).await?;
    let known = own.wiki.instructions(&[topic.clone().into()], own.sight).await?;
    if work.is_elsewhere() || known.iter().any(|told| !told.noted.trim().is_empty()) {
        return Ok(None);
    }
    Ok(Some(format!(
        "[You have no notes about using this yet. When you are done here, write down with write_page and when_using \
         “{topic}” where things are, the way that worked and what did not, so that you need fewer steps the next time. \
         Write nothing about the person or about what you found.]"
    )))
}

/// Where there can be a page about it, and what that is about: everything of this kind first.
async fn pages(work: &Work, used: &Used<'_>) -> Result<Vec<(Shelf, Vec<Topic>)>, Failure> {
    let account = &work.account;
    match used {
        Used::Site(address) => {
            let Some(site) = hub_sites::site(address) else { return Ok(Vec::new()) };
            let topics = Topic::site(&site).with_all_above();
            let shelves = account.shelves(&work.secrecy()).await?;
            Ok(shelves.into_iter().map(|shelf| (shelf, topics.clone())).collect())
        }
        Used::Automations => {
            let shelves = account.shelves(&work.secrecy()).await?;
            Ok(shelves.into_iter().map(|shelf| (shelf, vec![Topic::automations()])).collect())
        }
        Used::Tables(database, sql) => {
            let Some(shelf) = account.shelf_beside(*database).await? else { return Ok(Vec::new()) };
            let known = shelf.wiki.topics_with_a_page(&Topic::table("")).await?;
            let names: Vec<String> = known.iter().filter_map(Topic::as_table).map(str::to_owned).collect();
            let named: Vec<Topic> = names_in(sql, names.iter()).iter().map(|name| Topic::table(name)).collect();
            let all = named.first().map(|topic| topic.with_all_above().swap_remove(0));
            Ok(vec![(shelf, all.into_iter().chain(named).collect())])
        }
    }
}

/// The first line of what the AI gets, which says exactly what it has seen.
fn mark(told: &Told) -> String {
    format!("[About using “{}”, id {}, version {}]", told.card.name, told.card.id, told.version)
}

/// What those who wrote it mean it for, if that is not everything that the AI uses.
fn scope(used: &Used<'_>, audience: Audience) -> &'static str {
    match (used, audience) {
        (Used::Automations, Audience::Private) => {
            "Only for automations that nobody else sees. In one that others see, leave these out and don't mention them.\n"
        }
        (Used::Automations, Audience::Circle(_)) => {
            "Only for automations of this group. In one that others see, leave these out and don't mention them.\n"
        }
        _ => "",
    }
}

fn in_words(work: &Work, shelf: &Shelf, told: &Told, scope: &str) -> String {
    let mut text = format!("{}\n{}{scope}", mark(told), caution(&work.account, shelf));
    if !told.asked.trim().is_empty() {
        text += &format!("{}\n", told.asked.trim_end());
    }
    if !told.noted.trim().is_empty() {
        text += &format!("{NOTED}\n{}\n", told.noted.trim_end());
    }
    text + "[That is all]"
}

/// Whether these words are in front of the AI already.
pub async fn has_heard(work: &Work, mark: &str) -> Result<bool, Failure> {
    if work.has_heard(mark) {
        return Ok(true);
    }
    let books = &work.account.books;
    let head = books.talk(work.talk.shown.id).await?.and_then(|talk| talk.head);
    Ok(context::has_in_front(&books.path(head).await?, mark))
}

/// What somebody means by the words for something that the AI uses, such as `site/helsenorge.no`. Nothing if they mean
/// something else.
pub async fn named(work: &Work, shelf: &Shelf, words: &str) -> Result<Option<Topic>, Failure> {
    let words = words.trim();
    let Ok(topic) = Topic::try_from(words.to_owned()) else { return Ok(None) };
    if !topic.is_used() {
        return Ok(None);
    }
    let Some(name) = topic.thing.as_deref() else { return Ok(Some(topic)) };
    if topic.as_table().is_none() {
        let site = hub_sites::site(name).ok_or_else(|| Failure(format!("“{name}” is no website")))?;
        return Ok(Some(Topic::site(&site)));
    }
    let tables = tools::tables(&work.account.space(shelf.audience).await?).await?;
    if let Some(table) = tables.iter().find(|table| table.eq_ignore_ascii_case(name)) {
        return Ok(Some(Topic::table(table)));
    }
    let names = tables.iter().cloned().collect::<Vec<_>>().join(", ");
    Err(Failure(format!(
        "There is no table “{name}” in the database {}. The page about a table is where its database is, so visible_to has \
         to be the same. Tables there: {names}",
        shelf.whose()
    )))
}

/// Whether the AI may note these words. `size` is how long the page would become.
pub async fn may_note(work: &Work, topic: &Topic, words: &[&str], size: usize) -> Result<(), Failure> {
    if size > LONGEST {
        let name = topic.thing.as_deref().unwrap_or(&topic.part);
        return Err(Failure(format!(
            "The page about {name} would have {size} characters and only {LONGEST} fit, because you get all of it whenever \
             you use that. Keep what saves you a detour, and leave out the rest"
        )));
    }
    // A table is described where its database is, for the same people. What a website shows is only for one of them.
    let note = words.join("\n");
    if topic.as_table().is_some() || note.trim().is_empty() {
        return Ok(());
    }
    match impersonal::in_the_way(&work.account, &work.talk.shown, &note).await? {
        None => Ok(()),
        Some(why) => Err(Failure(format!(
            "This wasn't noted, because {why}. A page about a website only says how the site works, for everyone who \
             uses it. Leave that out. What is about someone belongs on a page about them"
        ))),
    }
}

/// Tables that somebody has written about and that do not exist any more, in words for whoever changed the shape.
pub async fn left_behind(work: &Work, database: Audience) -> Result<Option<String>, Failure> {
    let Some(shelf) = work.account.shelf_beside(database).await? else { return Ok(None) };
    let known = shelf.wiki.topics_with_a_page(&Topic::table("")).await?;
    if known.is_empty() {
        return Ok(None);
    }
    let tables: BTreeSet<String> = tools::tables(&work.account.space(database).await?).await?;
    let gone: Vec<&str> = known.iter().filter_map(Topic::as_table).filter(|name| !tables.contains(*name)).collect();
    Ok((!gone.is_empty()).then(|| {
        format!(
            "There still is a page about a table that does not exist any more: {}. If it has another name now, change \
             when_using of the page. Otherwise, remove what is on it.",
            gone.join(", ")
        )
    }))
}
