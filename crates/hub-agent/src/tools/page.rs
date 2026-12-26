//! The wiki, as the AI reads and writes it.

use std::fmt::Write as _;

use hub_protocol::{
    Audience,
    ai::SkillName,
    wiki::{WikiPage, WikiSource},
    wiki_data::{LiveBlock, fence},
};
use hub_screens::{Reach, Task};
use hub_wiki::{Ask, Cite, Evidence, Place, Sight, Step, WikiError, Write, has_id};
use jiff::{civil::Date, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Map;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Work, element,
    open::{As, Asked, Opened},
    reading, screen, sharing, web,
};
use crate::{
    account::{Account, WorksFor},
    clock,
    knowledge::{self, Shelf},
    presses::Presses,
    secrecy::Secrecy,
    skills,
};

/// Earlier versions in one answer.
const MOST_EDITS: u32 = 30;

/// How somebody names a page.
#[derive(Clone, Copy)]
enum Which<'a> {
    Id(Uuid),
    /// With or without its folder. Skills have one too.
    Name(&'a str),
}

impl Which<'_> {
    async fn on(self, shelf: &Shelf) -> hub_wiki::Result<Option<WikiPage>> {
        let page = match self {
            Self::Id(id) => shelf.wiki.page(id, None, shelf.sight).await,
            Self::Name(name) => shelf.wiki.page_called(name, shelf.sight).await,
        };
        match page {
            Err(WikiError::NotFound) => Ok(None),
            page => page.map(Some),
        }
    }
}

/// A page of the wiki or a skill, by its name. Several people can have one with the same.
pub(super) async fn read(work: &Work, name: &str, asked: &Asked<'_>) -> Result<Opened, Failure> {
    let opened = find(work, Which::Name(name), asked).await?;
    opened.ok_or_else(|| Failure(format!("There is no page called “{name}”. search finds all of them")))
}

pub(super) async fn read_by_id(work: &Work, id: Uuid, asked: &Asked<'_>) -> Result<Option<Opened>, Failure> {
    find(work, Which::Id(id), asked).await
}

async fn find(work: &Work, which: Which<'_>, asked: &Asked<'_>) -> Result<Option<Opened>, Failure> {
    let account = &work.account;
    let zone = account.zone().await?;
    // What was said openly is put in order apart from the rest.
    let sees = if asked.private && !work.is_tidying() { Secrecy::Own } else { work.secrecy() };
    let mut secrecy = Secrecy::Open;
    let (mut texts, mut called) = (Vec::new(), None);
    for shelf in account.shelves(&sees).await? {
        let Some(page) = which.on(&shelf).await? else { continue };
        texts.push(match asked.r#as {
            As::History => history(&shelf, &page, &zone).await?,
            _ => shown(account, &shelf, &page, &zone).await,
        });
        called.get_or_insert(("Reading a wiki page", page.card.name));
        secrecy = secrecy.and(match shelf.audience {
            // Of the person's own, there is what everyone may hear of.
            Audience::Private => (shelf.sight == Sight::All).into(),
            audience => audience.into(),
        });
    }
    if let Which::Name(name) = which
        && let Some(text) = skill(work, name, asked, &sees, &zone).await?
    {
        texts.push(text);
        called.get_or_insert(("Reading a skill", name.to_owned()));
        secrecy = secrecy.and((sees == Secrecy::Own).into());
    }
    let Some((doing, name)) = called else {
        for shelf in account.shelves(&Secrecy::Own).await? {
            if which.on(&shelf).await?.is_some() {
                return Err(Failure("This page isn't for everyone at home. Set private to read it".into()));
            }
        }
        return Ok(None);
    };
    let text = texts.join("\n\n");
    let text = match asked.find {
        Some(_) => reading::shown(&reading::one_page(text), asked, 0),
        None => part(&text, asked)?,
    };
    Ok(Some(Opened::new(text, secrecy).titled(doing, name)))
}

/// Long pages come in parts.
fn part(text: &str, asked: &Asked<'_>) -> Result<String, Failure> {
    let parts = parts(text, asked.room());
    let (number, count) = (asked.page.unwrap_or(1).max(1) as usize, parts.len());
    let part = parts.get(number - 1).ok_or_else(|| Failure(format!("There are only {count} pages")))?;
    Ok(if count > 1 { format!("[Page {number} of {count}]\n{part}") } else { part.clone() })
}

/// Cut between two lines.
fn parts(text: &str, room: usize) -> Vec<String> {
    let mut parts = vec![String::new()];
    for line in text.lines() {
        if parts.last().is_some_and(|part| !part.is_empty() && part.len() + line.len() > room) {
            parts.push(String::new());
        }
        if let Some(part) = parts.last_mut() {
            part.push_str(line);
            part.push('\n');
        }
    }
    parts
}

/// A page with the numbers of its lines, and everything that is worth knowing about them.
async fn shown(account: &Account, shelf: &Shelf, page: &WikiPage, zone: &TimeZone) -> String {
    let card = &page.card;
    let mut text = format!("“{}” ({}", card.name, shelf.whose());
    if !card.folder.is_empty() {
        let _ = write!(text, ", in {}", card.folder);
    }
    let _ = writeln!(text, "{}, id {})", if card.always { ", always in mind" } else { "" }, card.id);
    if !card.about.is_empty() {
        let _ = writeln!(text, "{}", card.about);
    }
    text.push('\n');
    let now = shelf.wiki.lines_with_data(page).await;
    for line in &page.lines {
        if line.gap {
            text.push('\n');
        }
        let marks: String = line.sources.iter().map(|cite| format!("[{}]", cite.source)).collect();
        let _ = write!(text, "{}: {} {marks}", line.number, line.text);
        if let Some(now) = now.get(&line.number) {
            let _ = write!(text, "\nShows now: {now}");
        }
        let mut notes = Vec::new();
        notes.extend(line.by.as_ref().map(|by| format!("written by {by}")));
        notes.extend(line.against.map(|other| format!("line {other} says something else, and nobody has decided yet")));
        notes.extend(line.check_on.map(|day| format!("look again on {day}")));
        if line.sources.iter().any(|cite| cite.changed) {
            notes.push("its source says something else by now".into());
        }
        if line.private {
            notes.push("private".into());
        }
        if !notes.is_empty() {
            let _ = write!(text, " ({})", notes.join("; "));
        }
        text.push('\n');
    }
    if !page.sources.is_empty() {
        text += "\nSources:\n";
        for (n, source) in page.sources.iter().enumerate() {
            let _ = writeln!(text, "[{}] {}", n + 1, in_words(source, zone));
        }
    }
    let links: Vec<String> = page.lines.iter().flat_map(|line| hub_wiki::links(&line.text)).collect();
    let things = known_things(account, &links).await;
    if !things.is_empty() {
        let things = things.iter().map(|(id, kind, name)| format!("{name} ({kind} {id})")).collect::<Vec<_>>();
        let _ = writeln!(text, "\nIn the home database: {}", things.join(", "));
    }
    if !page.linked_from.is_empty() {
        let from: Vec<&str> = page.linked_from.iter().map(|card| card.name.as_str()).collect();
        let _ = writeln!(text, "\nPages that link here: {}", from.join(", "));
    }
    text.trim_end().to_owned()
}

/// Where a line is known from, with the id to look at it.
fn in_words(source: &WikiSource, zone: &TimeZone) -> String {
    const LONGEST: usize = 300;
    let words = |text: &str| super::first_words(text, LONGEST);
    let mut about = vec![match source.kind.as_str() {
        "memo" => format!("“{}”", words(&source.text)),
        "hand" => "written here".into(),
        "shared" => "shared by someone who knows where it is from".into(),
        kind => format!("{kind} “{}”", words(&source.title)),
    }];
    about.extend(source.by.clone());
    about.extend(source.at.map(|at| zone.to_datetime(at).strftime("%-d %B %Y").to_string()));
    if source.outside {
        about.push("by someone from outside".into());
    }
    about.extend(source.address.clone());
    // What another part of the hub keeps is read there, and that part knows it by its own id.
    about.push(format!("id {}", source.thing.unwrap_or(source.id)));
    about.join(", ")
}

async fn history(shelf: &Shelf, page: &WikiPage, zone: &TimeZone) -> hub_wiki::Result<String> {
    let edits = shelf.wiki.history(page.card.id, MOST_EDITS, shelf.sight).await?;
    let lines = edits.iter().map(|edit| {
        let by = edit.by.as_deref().unwrap_or("you");
        format!("- Version {}, {}, by {by}: {}", edit.version, clock::written(edit.at, zone), edit.why)
    });
    let lines: Vec<String> = lines.collect();
    Ok(format!("“{}” ({})\n{}", page.card.name, shelf.whose(), lines.join("\n")))
}

/// One of the skills.
async fn skill(
    work: &Work,
    name: &str,
    asked: &Asked<'_>,
    sees: &Secrecy,
    zone: &TimeZone,
) -> Result<Option<String>, Failure> {
    let account = &work.account;
    let is_private = *sees == Secrecy::Own;
    let known = skills::list(account).await?;
    let is_meant = |skill: &str| skill.to_lowercase() == name.to_lowercase();
    let seen = skills::seen(&known, is_private, is_private);
    let skill = seen.into_iter().find(|skill| is_meant(&skill.name));
    if asked.r#as != As::History {
        return Ok(skill.map(|skill| format!("Your skill “{}”: {}\n\n{}", skill.name, skill.about, skill.text)));
    }
    let mut text = String::new();
    for (shared, private) in [(false, false), (false, true), (true, false)] {
        let name = SkillName { name: name.to_owned(), shared, private };
        for version in skills::versions(account, &name).await?.into_iter().filter(|_| is_private || !private) {
            let owner = if shared { "shared" } else { "personal" };
            let removed = if version.removed { ", removed" } else { "" };
            let (id, skill) = (version.id, version.skill);
            let at = clock::written(skill.changed_at, zone);
            let _ = write!(text, "{id} ({owner}{removed}, {at}): {}\n{}\n\n", version.why, skill.text);
        }
    }
    Ok((!text.is_empty()).then_some(text))
}

/// The entities of the home that have one of these names. A page is as good without them.
pub async fn known_things(account: &Account, names: &[String]) -> Vec<(Uuid, String, String)> {
    let found = async {
        let mut home = account.home.home.connection().await?;
        let query = sqlx::query_as("select id, kind, name from entities where name = any($1) order by name limit 50");
        anyhow::Ok(query.bind(names).fetch_all(&mut *home).await?)
    };
    found.await.unwrap_or_default()
}

#[derive(Deserialize, JsonSchema)]
pub struct WriteInput {
    /// Short and lasting, such as "Emma", "The car" or "Summer 2027". Makes the page if there is none.
    name: String,
    /// Whose page it is: home for the one that everyone at home reads. Only for whoever you work for when left out.
    #[serde(default)]
    visible_to: Option<super::Place>,
    /// Where it belongs, such as "People" or "House/Kitchen". Every new page needs one, and another one moves a page.
    #[serde(default)]
    folder: Option<String>,
    /// Another name for the page. Links to the earlier one still lead there.
    #[serde(default)]
    rename: Option<String>,
    /// What someone finds on the page, such as "Emma's health, school and sizes". That is what you see before you decide to
    /// read it. The facts themselves belong into steps, because they change.
    #[serde(default)]
    about: Option<About>,
    /// True to have it in mind in every conversation. Only for a short page that matters in most of them.
    #[serde(default)]
    always: Option<bool>,
    #[serde(default)]
    steps: Vec<StepInput>,
    /// What somebody at home should be asked when there is an occasion, because the page needs it and nobody knows it.
    #[serde(default)]
    questions: Vec<String>,
    /// What is new, in one sentence.
    why: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct About {
    text: String,
    /// Only for what none of the steps says.
    #[serde(default)]
    sources: Vec<SourceInput>,
}

/// One change to one line.
#[derive(Deserialize, JsonSchema)]
pub struct StepInput {
    /// "add" is for a new line, "replace" and "remove" for the line with the number in line.
    r#do: Do,
    /// For "add": the heading that the new line stands under, such as "Health". The page gets it if it has none yet, so
    /// headings need no step of their own.
    #[serde(default)]
    under: Option<String>,
    /// The number of a line, as open shows it. "add" without under puts the new line behind it, at the top with 0, and
    /// at the end when left out.
    #[serde(default)]
    line: Option<u32>,
    /// One line of Markdown: one statement, or a row of a table. Link other pages, people and things as [[name]]. What a
    /// table of the database has is never copied. Show it, and it stays up to date: a whole block
    /// "```live\nselect day, done from boiler_services order by day desc\n```" is a table, and `live list`, `live line`,
    /// `live bar` and `live donut` show the rows in that way. Between words, `` `= max(day) from boiler_services` `` is
    /// one value. Instead of the query there can be a program as in show. These need no source.
    #[serde(default)]
    text: String,
    /// True to leave an empty line before it.
    #[serde(default)]
    space_before: bool,
    /// Where the line is known from. No statement does without.
    #[serde(default)]
    sources: Vec<SourceInput>,
    /// The number of a line that says something else, if it is not clear which one is right.
    #[serde(default)]
    against: Option<u32>,
    /// The day on which the line may not be true any more, such as when something expires, as 2027-03-01.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    look_again_on: Option<Date>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Do {
    Add,
    Replace,
    Remove,
}

#[derive(Clone, Deserialize, JsonSchema)]
pub struct SourceInput {
    /// The id of a memo, a document, a mail or anything else that search or open show, or the address of a web page
    /// that you opened in this conversation.
    id: String,
    /// The words there that say so, copied exactly.
    quote: String,
}

/// Whether a page tells the AI how to work, or is in mind whatever it does. Then somebody from outside could want to have
/// a say in everything that it does later, so the person sees it first.
async fn stays_in_mind(work: &Work, input: &WriteInput) -> Result<Option<Request>, Failure> {
    let mut stays = input.always.is_some();
    for shelf in work.account.shelves(&work.secrecy()).await? {
        match shelf.wiki.page_called(&input.name, shelf.sight).await {
            Ok(page) => stays |= page.card.always || page.card.applies_to.is_some(),
            Err(WikiError::NotFound) => {}
            Err(other) => return Err(other.into()),
        }
    }
    let lines: Vec<&str> = input.steps.iter().map(|step| step.text.as_str()).collect();
    Ok(stays.then(|| Request {
        question: format!("Edit the page “{}”, which the assistant always follows?", input.name),
        details: lines.join("\n"),
        ..Request::default()
    }))
}

pub struct WritePage;

impl Job for WritePage {
    type Input = WriteInput;
    const NAME: &'static str = "write_page";
    const ABOUT: &'static str = "Writes a page of the wiki, line by line. It is for what people come back to: who \
        someone is, the house, the car, a school, a trip, a plan. Read the page first if there is one. Every line rests \
        on a source with its own words. So first remember what a person said, and use the id of that memo. Write no more \
        than the source says, with its doubts, and nothing that you only think. What a person wrote on the page stays. If \
        something else says otherwise, add a line against it.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Editing the wiki{}: {}", super::Place::for_whom(input.visible_to.as_ref()), input.name)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        if work.talk.from_outside
            && let Some(request) = stays_in_mind(work, input).await?
        {
            return Ok(Some(request));
        }
        let spot = match &input.visible_to {
            Some(place) if !work.account.is_the_whole_home() => place.find(&work.account).await?,
            _ => return Ok(None),
        };
        let mut details: Vec<&str> = input.about.iter().map(|about| about.text.as_str()).collect();
        details.extend(input.steps.iter().map(|step| step.text.as_str()));
        details.push(&input.why);
        let question = |who: &str| format!("Edit the page “{}”, which {who} can read?", input.name);
        sharing(work, &[spot], question, details.join("\n")).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let own = account.own_shelf(work.is_private()).await?;
        let place = match input.visible_to {
            Some(place) if own.audience != Audience::Home => place.find(account).await?,
            _ => own.audience.into(),
        };
        if place != own.audience.into() && work.is_tidying() {
            return Err(Failure("While tidying up you only change pages of this wiki".into()));
        }
        let audience = place.made(account).await?;
        let shelf = match audience {
            audience if audience == own.audience => own,
            Audience::Circle(group) => account.shelf_of_a_group(group).await?,
            _ => account.shelf_of_the_home().ok_or_else(|| Failure("Someone here does not live here".into()))?,
        };
        let page = match shelf.wiki.page_called(&input.name, shelf.sight).await {
            Ok(page) => Some(page),
            Err(WikiError::NotFound) => None,
            Err(other) => return Err(other.into()),
        };
        let known = page.as_ref().map(|page| page.card.id);
        let listed = page.map(|page| page.sources).unwrap_or_default();
        let folder = input.folder.filter(|folder| !folder.trim().is_empty());
        let mut steps = Vec::new();
        for step in cleared(input.steps, known.is_none()) {
            let cites = cites(work, &shelf, step.sources, &listed).await?;
            let number = || step.line.ok_or_else(|| Failure("Say which line, by its number".into()));
            steps.push(match step.r#do {
                Do::Add => Step::Add {
                    at: match (step.under.filter(|heading| !heading.trim().is_empty()), step.line) {
                        (Some(heading), _) => Place::Under(heading),
                        (None, None) => Place::End,
                        (None, Some(0)) => Place::Top,
                        (None, Some(number)) => Place::Behind(number),
                    },
                    text: step.text,
                    gap: step.space_before,
                    cites,
                    against: step.against,
                    check_on: step.look_again_on,
                },
                Do::Replace => {
                    Step::Replace { number: number()?, text: step.text, cites, check_on: step.look_again_on }
                }
                Do::Remove => Step::Remove { number: number()?, cites },
            });
        }
        try_out(work, audience, &steps).await?;
        let about = match input.about {
            Some(About { text, sources }) => Some((text, cites(work, &shelf, sources, &listed).await?)),
            None => None,
        };
        let write = Write {
            page: known,
            name: input.rename.or(known.is_none().then_some(input.name)),
            folder,
            // One that is always in mind is found without.
            needs_folder: !input.always.unwrap_or(false) && account.chat().is_none(),
            always: input.always,
            applies_to: None,
            about,
            steps,
            why: input.why,
            private: shelf.is_private,
            for_whom: match account.works_for {
                WorksFor::Person { user, .. } if !work.is_tidying() => Some(user),
                _ => None,
            },
            zone: account.zone().await?,
        };
        let written = shelf.wiki.write(write).await?;
        for question in input.questions {
            let ask = Ask { question, page: Some(written.page), source: None, private: shelf.is_private };
            shelf.wiki.ask(&ask).await?;
        }
        let mut text = match written.has_changed {
            true => format!("Written ({}).", shelf.whose()),
            false => "Nothing is different, because the page says all of that already.".into(),
        };
        if !written.lines.is_empty() {
            let lines: Vec<String> = written.lines.iter().map(u32::to_string).collect();
            let _ = write!(text, " New lines: {}.", lines.join(", "));
        }
        for note in written.notes {
            let _ = write!(text, "\n- {note}");
        }
        // In a page that has private lines as well, the numbers and doubts can say something about them.
        Ok(Output::new(text, shelf.is_private))
    }
}

/// Runs the programs in new blocks the way people would, so that none of them finds a mistake first. Whatever else is wrong
/// with a block, the wiki says.
async fn try_out(work: &Work, audience: Audience, steps: &[Step]) -> Result<(), Failure> {
    let account = &work.account;
    let mut problems = vec![];
    for step in steps {
        let (Step::Add { text, .. } | Step::Replace { text, .. }) = step else { continue };
        let Some(block) = LiveBlock::read(text).filter(|block| !block.is_query()) else { continue };
        let home = account.space(audience).await?.home;
        let uses = Presses::trial_for(work, "This page", audience);
        let reach = Reach { uses: Some(&uses), ..screen::reach(account, audience, &home) };
        let viewer = screen::viewer(account).await?;
        let ran = hub_screens::run(reach, block.code, &viewer, Map::new(), Task::Look).await;
        if let Some(look) = ran.ok().and_then(|mut ran| ran.looks.pop()) {
            let eyes = element::eyes(work, &look).await;
            problems.extend(account.hub.programs.mistakes(&look, &eyes).await);
        }
    }
    match problems.is_empty() {
        true => Ok(()),
        false => Err(Failure(format!("Nothing was written.{}", screen::correct(&problems)))),
    }
}

/// The steps without what models put into them besides: empty lines, headings that have no step of their own, the signs that
/// [`shown`] adds to a line, and what nothing can stand against or be replaced: a line 0, or any line of a new page.
fn cleared(steps: Vec<StepInput>, is_new: bool) -> Vec<StepInput> {
    let mut space_before = false;
    let mut cleared = Vec::new();
    for mut step in steps {
        step.against = step.against.filter(|line| *line > 0);
        if is_new && matches!(step.r#do, Do::Replace) {
            (step.r#do, step.line) = (Do::Add, None);
        }
        if matches!(step.r#do, Do::Add) && step.text.trim().is_empty() {
            space_before = true;
            continue;
        }
        step.space_before |= std::mem::take(&mut space_before);
        if fence(step.text.trim()).is_some() {
            step.text = step.text.trim().to_owned();
            cleared.push(step);
            continue;
        }
        let mut lines: Vec<&str> = step.text.lines().filter(|line| !line.trim().is_empty()).collect();
        while matches!(step.r#do, Do::Add) && lines.len() > 1 && lines[0].starts_with('#') {
            cleared.push(StepInput {
                r#do: Do::Add,
                under: step.under.clone(),
                line: step.line,
                text: lines.remove(0).to_owned(),
                space_before: std::mem::take(&mut step.space_before),
                sources: Vec::new(),
                against: None,
                look_again_on: None,
            });
        }
        step.text = lines.join("\n");
        if let Some(line) = step.line.filter(|_| matches!(step.r#do, Do::Replace)) {
            step.text = step.text.strip_prefix(&format!("{line}: ")).map(str::to_owned).unwrap_or(step.text);
        }
        step.text = without_marks(&without_ids(&step.text)).to_owned();
        cleared.push(step);
    }
    cleared
}

/// Without the ids of sources in brackets, as in `Allergic to nuts (memo 019b…)`. They belong into the sources of the step.
fn without_ids(line: &str) -> String {
    let mut clean = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(['[', '(']) {
        let (before, group) = rest.split_at(at);
        clean += before;
        let end = group.find(if group.starts_with('[') { ']' } else { ')' }).map_or(group.len(), |end| end + 1);
        // Behind words in brackets, it is the address that they lead to.
        if has_id(&group[..end]) && !clean.ends_with(']') {
            clean.truncate(clean.trim_end().len());
            rest = &group[end..];
        } else {
            clean += &group[..1];
            rest = &group[1..];
        }
    }
    clean + rest
}

/// Without the numbers of sources at the end, as in `Allergic to nuts [1][2]`.
fn without_marks(line: &str) -> &str {
    let mut rest = line.trim_end();
    while let Some((before, number)) = rest.strip_suffix(']').and_then(|rest| rest.rsplit_once('[')) {
        let is_mark = (1..=3).contains(&number.len()) && number.bytes().all(|letter| letter.is_ascii_digit());
        if !is_mark || before.trim().is_empty() {
            break;
        }
        rest = before.trim_end();
    }
    rest
}

/// `listed` are the sources that the page has already. They have a number there, which may stand for the id.
async fn cites(
    work: &Work,
    shelf: &Shelf,
    sources: Vec<SourceInput>,
    listed: &[WikiSource],
) -> Result<Vec<Cite>, Failure> {
    let mut cites = Vec::new();
    for SourceInput { id, quote } in sources {
        let id = id.trim();
        let number = id.trim_start_matches('[').trim_end_matches(']').parse::<usize>().ok();
        if let Some(source) = number.and_then(|number| listed.get(number.checked_sub(1)?)) {
            cites.push(Cite { evidence: Evidence::Source(source.id), quote });
            continue;
        }
        let evidence = match id.parse::<Uuid>() {
            Ok(id) => knowledge::evidence(&work.account, shelf, id).await?,
            Err(_) if id.starts_with("http") => {
                web::opened(work, id).await?.map(|(title, text)| Evidence::Web { address: id.to_owned(), title, text })
            }
            Err(_) => None,
        };
        cites.push(Cite { evidence: evidence.unwrap_or_else(|| Evidence::Unknown(id.to_owned())), quote });
    }
    Ok(cites)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_a_model_copies_from_a_page_does_not_get_into_a_line() {
        for (line, clean) in [
            ("Allergic to nuts [1][2]", "Allergic to nuts"),
            ("Allergic to nuts. [12] ", "Allergic to nuts."),
            ("See [[Emma]]", "See [[Emma]]"),
            ("See [[2027]]", "See [[2027]]"),
            ("The list [a]", "The list [a]"),
            ("[1]", "[1]"),
        ] {
            assert_eq!(without_marks(line), clean);
        }
        let id = "019b3c5e-7a41-7f02-9d3e-5b1c2f4a6e80";
        for (line, clean) in [
            ("Allergic to nuts [ID].", "Allergic to nuts."),
            ("- Allergic (memo ID) to [[nuts]] (all of them)", "- Allergic to [[nuts]] (all of them)"),
            ("Allergic to nuts [ID, ID", "Allergic to nuts"),
            ("See [the form](https://a.example/ID)", "See [the form](https://a.example/ID)"),
            ("The number is ID", "The number is ID"),
        ] {
            assert_eq!(without_ids(&line.replace("ID", id)), clean.replace("ID", id));
        }
        let step = |r#do, line, text: &str| StepInput {
            r#do,
            under: None,
            line,
            text: text.into(),
            space_before: false,
            sources: vec![],
            against: None,
            look_again_on: None,
        };
        let steps = cleared(
            vec![
                step(Do::Add, None, "## Health\n"),
                step(Do::Add, None, " "),
                step(Do::Add, None, "Allergic to nuts [1]"),
                step(Do::Add, None, "## Sizes\n\nWears size 38 [2]"),
                step(Do::Replace, Some(4), "4: Wears size 38"),
                step(Do::Replace, Some(4), "5: the bus that she takes"),
                step(Do::Remove, Some(7), ""),
            ],
            false,
        );
        let steps: Vec<(&str, bool)> = steps.iter().map(|step| (step.text.as_str(), step.space_before)).collect();
        assert_eq!(
            steps,
            [
                ("## Health", false),
                ("Allergic to nuts", true),
                ("## Sizes", false),
                ("Wears size 38", false),
                ("Wears size 38", false),
                ("5: the bus that she takes", false),
                ("", false),
            ]
        );
    }

    #[test]
    fn a_new_page_has_no_lines_to_replace() {
        let input = json!({ "name": "The boiler", "why": "It is new", "steps": [
            { "do": "replace", "line": 0, "text": "Serviced in March", "against": 0 },
            { "do": "add", "text": "Serviced in April", "against": 1 },
        ] });
        let WriteInput { steps, .. } = serde_json::from_value(input).unwrap();
        let steps = cleared(steps, true);
        assert!(steps.iter().all(|step| matches!(step.r#do, Do::Add) && step.line.is_none()));
        assert_eq!(steps.iter().map(|step| step.against).collect::<Vec<_>>(), [None, Some(1)]);
    }

    #[test]
    fn long_pages_come_in_parts() {
        let text = (0..900).map(|n| format!("{n}: {}\n", "word ".repeat(8))).collect::<String>();
        let all = parts(&text, 4_000);
        assert!(all.len() > 1 && all.iter().all(|part| part.len() <= 4_001));
        assert_eq!(all.concat(), text);
        assert_eq!(parts("one\ntwo", 4_000), ["one\ntwo\n"]);
    }
}
