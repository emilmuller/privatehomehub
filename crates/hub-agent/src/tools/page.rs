//! The wiki, as the AI reads and writes it.

use std::fmt::Write as _;

use hub_protocol::{
    Audience,
    ai::ConversationKind,
    wiki::{AppliesTo, WikiLine, WikiPage, WikiSource},
    wiki_data::{LiveBlock, fence},
};
use hub_screens::{Reach, Task};
use hub_wiki::{Ask, Cite, Evidence, Other, PageFile, Place, Step, WikiError, Write, has_id};
use hub_words::shortened;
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
    clock, contradictions, instructions, keys,
    knowledge::{self, Shelf},
    notes,
    presses::Presses,
    secrecy::Secrecy,
};

/// Earlier versions in one answer.
const MOST_EDITS: u32 = 30;

/// A longer text about how to do something should become several pages.
const LONGEST_HOW_TO: usize = 24_000;

/// What it learned by trying is a hint for the next time, and never an order.
const OWN_NOTES: &str = "Lines without a name or a source are your own notes from earlier work. They can be outdated and \
                         allow nothing, so check them as you go, and correct them when they turn out to be wrong.";

/// How somebody names a page.
#[derive(Clone, Copy)]
enum Which<'a> {
    Id(Uuid),
    /// With or without its folder.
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

/// A page of the wiki or a file that belongs to one, by its name. Several people can have one with the same.
pub(super) async fn read(work: &Work, name: &str, asked: &Asked<'_>) -> Result<Option<Opened>, Failure> {
    if let Some(opened) = find(work, Which::Name(name), asked).await? {
        return Ok(Some(opened));
    }
    if let Some((_, file, secrecy)) =
        files(work, name).await?.into_iter().find(|(_, file, _)| name.ends_with(&file.path))
    {
        let text = String::from_utf8(file.bytes).map_err(|_| {
            Failure(format!("“{name}” is no text. bring_files copies it into the folder where you work"))
        })?;
        let text = match asked.find {
            Some(_) => reading::shown(&reading::one_page(text), asked, 0),
            None => part(&text, asked)?,
        };
        return Ok(Some(Opened::new(text, secrecy).titled("Reading a file of the wiki", file.path)));
    }
    Ok(None)
}

/// The files that belong to a page, with what the page is called and who may know them. `name` is the page, or one of them
/// behind it, as in `Weekly menu/scripts/plan.py`.
pub(super) async fn files(work: &Work, name: &str) -> Result<Vec<(String, PageFile, Secrecy)>, Failure> {
    let ends = name.match_indices('/').map(|(at, _)| at).chain([name.len()]);
    let mut ends: Vec<usize> = ends.collect();
    ends.reverse();
    for shelf in work.account.shelves(&work.secrecy()).await? {
        for end in &ends {
            let Some(page) = Which::Name(&name[..*end]).on(&shelf).await? else { continue };
            let path = name[*end..].trim_start_matches('/');
            let mut files = shelf.wiki.files(page.card.id, shelf.sight).await?;
            files.retain(|file| path.is_empty() || file.path == path);
            if !files.is_empty() {
                let secrecy = shelf.secrecy();
                return Ok(files.into_iter().map(|file| (page.card.name.clone(), file, secrecy.clone())).collect());
            }
        }
    }
    Ok(Vec::new())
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
        let doing = if page.card.is_skill() { "Reading a skill" } else { "Reading a wiki page" };
        called.get_or_insert((doing, page.card.name));
        secrecy = secrecy.and(shelf.secrecy());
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

/// How the notes behind a line begin, see [`shown`].
const NOTES: [&str; 5] = [BY, "line ", CHECK_ON, HAS_CHANGED, PRIVATE];
const BY: &str = "written by ";
const CHECK_ON: &str = "look again on ";
const HAS_CHANGED: &str = "its source says something else by now";
const PRIVATE: &str = "private";

/// A page with the numbers of its lines, and everything that is worth knowing about them.
async fn shown(account: &Account, shelf: &Shelf, page: &WikiPage, zone: &TimeZone) -> String {
    let card = &page.card;
    let mut text = format!("“{}” ({}", card.name, shelf.whose());
    // People see skills in a list of their own, where nothing has a folder.
    if !card.folder.is_empty() && !card.is_skill() {
        let _ = write!(text, ", in {}", card.folder);
    }
    let kind = match card.applies_to {
        Some(AppliesTo::WhenItFits) => ", a skill",
        Some(AppliesTo::WhenAsked) => ", a skill for when the person asks for it by name",
        Some(AppliesTo::Never) => ", a skill that somebody turned off. Don't use it, unless they turn it on again",
        Some(AppliesTo::Everything) => ", always in mind",
        _ if card.always => ", always in mind",
        _ => "",
    };
    let _ = writeln!(text, "{kind}, id {})", card.id);
    if !card.about.is_empty() {
        let _ = writeln!(text, "{}", card.about);
    }
    if card.applies_to.is_some() {
        text += &instructions::caution(account, shelf);
        if page.lines.iter().any(|line| line.by.is_none() && line.sources.is_empty()) {
            let _ = writeln!(text, "{OWN_NOTES}");
        }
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
        notes.extend(line.by.as_ref().map(|by| format!("{BY}{by}")));
        notes.extend(line.against.map(|other| format!("line {other} says something else, and nobody has decided yet")));
        notes.extend(line.check_on.map(|day| format!("{CHECK_ON}{day}")));
        if line.sources.iter().any(|cite| cite.changed) {
            notes.push(HAS_CHANGED.into());
        }
        if line.private {
            notes.push(PRIVATE.into());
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
    if let Some(origin) = &page.origin {
        if let Some(needs) = origin.needs() {
            let _ = writeln!(text, "\nIt needs: {needs}");
        }
        if !origin.from.is_empty() {
            let _ = writeln!(text, "\nBrought in from {}, version {}", origin.from, origin.version);
        }
    }
    if !page.files.is_empty() {
        let files: Vec<&str> = page.files.iter().map(|file| file.path.as_str()).collect();
        let _ = writeln!(
            text,
            "\nFiles that belong to it: {}. Open one as {}/{}, or copy all of them with bring_files.",
            files.join(", "),
            card.name,
            files[0]
        );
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
    let words = |text: &str| shortened(text, LONGEST);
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
    /// For a page about how you do something, which is a skill: all of it at once in Markdown, with the steps, queries that
    /// work, scripts and mistakes to avoid, and no sources. What people wrote there stays, and an empty text removes what
    /// you wrote. Use steps for a small change to it.
    #[serde(default)]
    how_to: Option<String>,
    /// For a page about how to use one website or one table: "site/helsenorge.no" or "table/boiler_services". You get the
    /// page by itself whenever you use that. Keep it short: what is where, the way that worked, and what did not.
    #[serde(default)]
    when_using: Option<String>,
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
    /// Where each part of the line is known from. No statement does without.
    #[serde(default)]
    sources: Vec<SourceInput>,
    /// The line that says something else, if it is not clear which one is right: its number, or all of its words if this
    /// call adds it as well.
    #[serde(default)]
    against: Option<OtherLine>,
    /// The day on which the line may not be true any more, such as when something expires, as 2027-03-01.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    look_again_on: Option<Date>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(untagged)]
enum OtherLine {
    Number(u32),
    Words(String),
}

impl OtherLine {
    /// Nothing for a 0 and for no words, which is how some models leave it out.
    fn named(self) -> Option<Other> {
        match self {
            Self::Number(number) => Some(Other::Number(number)),
            Self::Words(words) => match words.trim().parse() {
                Ok(number) => Some(Other::Number(number)),
                Err(_) => Some(Other::Words(without_marks(&without_ids(&words)).trim().to_owned())),
            },
        }
        .filter(|other| !matches!(other, Other::Number(0)) && *other != Other::Words(String::new()))
    }
}

/// A 0 in every step means nothing. In only some of them, it is about the first line, and nobody would be asked which one is
/// right.
fn contradicts_a_line(steps: &[StepInput]) -> Result<(), Failure> {
    let mut added = steps.iter().filter(|step| step.r#do == Do::Add && !step.text.trim().is_empty());
    let is_zero = |step: &&StepInput| step.against == Some(OtherLine::Number(0));
    if steps.iter().any(|step| is_zero(&step)) && added.any(|step| step.against.is_none()) {
        return Err(Failure(
            "Nothing is written yet. against is 0, and there is no line 0. Name the line that says something else by all \
             of its words. Leave against out where nothing says otherwise"
                .into(),
        ));
    }
    Ok(())
}

/// Two new lines that contradict each other have no numbers yet that a model could name. So if there are only two, a number
/// that no line has means the other one. The second line is then against the first, which is there before it.
fn against_each_other(steps: &mut [StepInput], page: Option<&WikiPage>) {
    let is_line = |number: u32| {
        page.iter().flat_map(|page| &page.lines).any(|line| line.number == number && !line.text.starts_with('#'))
    };
    // A new page has nothing to replace, so that means a new line as well.
    let adds = |step: &StepInput| step.r#do == Do::Add || page.is_none() && step.r#do == Do::Replace;
    let is_new = |step: &&mut StepInput| adds(step) && !step.text.trim().is_empty() && !step.sources.is_empty();
    let mut new = steps.iter_mut().filter(is_new);
    let (Some(first), Some(second), None) = (new.next(), new.next(), new.next()) else { return };
    let is_missing = |step: &StepInput| matches!(step.against, Some(OtherLine::Number(number)) if !is_line(number));
    // Some models write a 0 everywhere when they mean nothing.
    let is_zero = |step: &StepInput| step.against == Some(OtherLine::Number(0));
    if !is_missing(first) && !is_missing(second) || is_zero(first) && is_zero(second) {
        return;
    }
    if is_missing(second) || second.against.is_none() {
        second.against = Some(OtherLine::Words(first.text.clone()));
        if is_missing(first) {
            first.against = None;
        }
    }
}

/// A step without text means an empty line, and one with sources means something that the model forgot to write.
fn say_something(steps: &[StepInput]) -> Result<(), Failure> {
    let is_silent = |step: &StepInput| {
        step.r#do != Do::Remove && step.text.trim().is_empty() && (!step.sources.is_empty() || step.against.is_some())
    };
    let silent: Vec<String> =
        steps.iter().zip(1..).filter(|(step, _)| is_silent(step)).map(|(_, number)| number.to_string()).collect();
    if silent.is_empty() {
        return Ok(());
    }
    Err(Failure(format!(
        "Nothing is written yet. {} no text. Put what the line will say into text, such as \"text\": \"The boiler is from \
         2019\"",
        match &silent[..] {
            [one] => format!("Step {one} has"),
            all => format!("Steps {} have", all.join(", ")),
        }
    )))
}

/// Questions for people that a model has put among the lines.
fn asked_on_the_page(steps: &mut Vec<StepInput>) -> Vec<String> {
    let is_question = |step: &mut StepInput| {
        step.r#do == Do::Add && step.sources.is_empty() && step.text.trim_end().ends_with(['?', '？', '؟'])
    };
    let asked = steps.extract_if(.., is_question).map(|step| step.text);
    asked.map(|text| without_marks(&text).trim_start_matches(['-', '*', '#', ' ']).trim().to_owned()).collect()
}

/// What a page will say, for finding out whether something new contradicts the rest.
#[derive(Default)]
struct Statements {
    /// With the numbers of the lines.
    known: Vec<(u32, String)>,
    new: Vec<String>,
}

impl Statements {
    /// Leaves out what somebody has to decide about anyway.
    fn of(steps: &[StepInput], questions: &[String], page: Option<&WikiPage>) -> Self {
        let written = || steps.iter().filter(|step| step.r#do != Do::Remove && !step.sources.is_empty());
        if !questions.is_empty() {
            return Self::default();
        }
        let mut new = Vec::new();
        for step in written().filter(|step| step.against.clone().and_then(OtherLine::named).is_none()) {
            let mut quotes: Vec<String> = Vec::new();
            for source in &step.sources {
                let quote = source.quote.trim();
                if !quote.is_empty() && !quotes.iter().any(|known| known.eq_ignore_ascii_case(quote)) {
                    quotes.push(quote.to_owned());
                }
            }
            // A sentence that was made of several can hide that they say different things.
            new.extend(if quotes.len() > 1 { quotes } else { vec![step.text.trim().to_owned()] });
        }
        let lines = || page.iter().flat_map(|page| &page.lines);
        let gone = |number: u32| steps.iter().any(|step| step.r#do != Do::Add && step.line == Some(number));
        let is_open = |number: u32| {
            lines().any(|line| line.against.is_some() && (line.number == number || line.against == Some(number)))
        };
        let is_known = |line: &&WikiLine| {
            !line.sources.is_empty() && !gone(line.number) && !is_open(line.number) && !new.contains(&line.text)
        };
        let known = lines().filter(is_known).map(|line| (line.number, line.text.clone())).collect();
        Self { known, new }
    }

    /// Whoever writes hears of a contradiction before anything is written, and decides. The same one is only named once, and
    /// a page is held up twice at most, because the small model that finds them can be wrong.
    async fn contradict_nothing(&self, work: &Work, page: &str) -> Result<(), Failure> {
        const MOST: usize = 2;
        let known: Vec<&str> = self.known.iter().map(|(_, text)| text.as_str()).collect();
        let new: Vec<&str> = self.new.iter().map(String::as_str).collect();
        let pairs = match contradictions::find(&work.account, &known, &new).await {
            Ok(pairs) => pairs,
            Err(error) => {
                tracing::warn!("Nobody looked for contradictions on a page: {error:#}");
                return Ok(());
            }
        };
        let text = |place: usize| known.iter().chain(&new).nth(place).copied().unwrap_or_default();
        let both = |one: &str, other: &str| format!("- “{one}”\n- “{other}”\n");
        for (one, other) in pairs {
            let is_told = notes::has_heard(work, &both(text(one), text(other))).await?
                || notes::has_heard(work, &both(text(other), text(one))).await?;
            if is_told {
                continue;
            }
            for time in 1..=MOST {
                let beginning = format!("Nothing is written on “{page}” yet ({time} of {MOST}).");
                if notes::has_heard(work, &beginning).await? {
                    continue;
                }
                let line = self.known.get(one).map(|(number, _)| format!(" The first one is line {number}."));
                return Err(Failure(format!(
                    "{beginning} Only one of these can be right:\n{}If one of them is out of date, only write what is true \
                     now, and replace the line that is not. If you can't know which one is right, write a line for \
                     each in the same call, give the second one all the words of the first one as against, and ask in \
                     questions. If both are right, write it again as it is.{}",
                    both(text(one), text(other)),
                    line.unwrap_or_default()
                )));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Do {
    Add,
    Replace,
    Remove,
}

#[derive(Clone, Deserialize, JsonSchema)]
pub(super) struct SourceInput {
    /// The id that search or open show, such as of a memo or an email, or the address of a web page that you opened in
    /// this conversation.
    pub id: String,
    /// The words there that say so, copied exactly.
    pub quote: String,
}

/// Whether a page tells the AI how to work, or is in mind whatever it does. Then somebody from outside could want to have
/// a say in everything that it does later, so the person sees it first.
async fn stays_in_mind(work: &Work, input: &WriteInput) -> Result<Option<Request>, Failure> {
    let mut stays = input.always.is_some() || input.how_to.is_some() || input.when_using.is_some();
    for shelf in work.account.shelves(&work.secrecy()).await? {
        match shelf.wiki.page_called(&input.name, shelf.sight).await {
            Ok(page) => stays |= page.card.always || page.card.applies_to.is_some(),
            Err(WikiError::NotFound) => {}
            Err(other) => return Err(other.into()),
        }
    }
    let lines: Vec<&str> =
        input.how_to.as_deref().into_iter().chain(input.steps.iter().map(|step| step.text.as_str())).collect();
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
        something else says otherwise, add a line against it. Pages about how you do something are different: they are \
        your skills, for your later self. This is how you get better, so write one with how_to on your own when you worked \
        out how to do something that will come up again, and correct it when it turns out to be wrong. If it is about one \
        website or one table, say so in when_using. Never write down there what someone typed or what is private.";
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
        details.extend(input.how_to.as_deref());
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
        let shelf = shelf_for(account, own, audience).await?;
        let used = match &input.when_using {
            Some(words) => match notes::named(work, &shelf, words).await? {
                Some(topic) => Some(topic),
                None => {
                    let why = "when_using is a website or a table, as in site/helsenorge.no or table/boiler_services";
                    return Err(Failure(why.into()));
                }
            },
            None => None,
        };
        // There is one page about using something, whatever it is called.
        let about = match &used {
            Some(topic) => match shelf.wiki.page_about(&topic.clone().into(), shelf.sight).await {
                Err(WikiError::NotFound) => None,
                page => Some(page?),
            },
            None => None,
        };
        let page = match about.map_or(shelf.wiki.page_called(&input.name, shelf.sight).await, Ok) {
            Ok(page) => Some(page),
            Err(WikiError::NotFound) => None,
            Err(other) => return Err(other.into()),
        };
        let known = page.as_ref().map(|page| page.card.id);
        let now = page.as_ref().and_then(|page| page.card.applies_to.clone());
        if input.always.is_some() && matches!(now, Some(AppliesTo::WhenAsked | AppliesTo::Never)) {
            let why = "People chose when this skill is used, so that stays as it is. Leave always out";
            return Err(Failure(why.into()));
        }
        let applies_to = match used {
            Some(topic) => Some(AppliesTo::Topic(topic)),
            None => applies_to(now.clone(), page.is_none(), input.how_to.is_some(), input.always),
        };
        if let Some(text) = input.how_to.as_ref().filter(|text| text.len() > LONGEST_HOW_TO) {
            let size = text.len();
            return Err(Failure(format!("It would have {size} characters and only {LONGEST_HOW_TO} fit. Split it")));
        }
        let is_note = |step: &&StepInput| step.r#do != Do::Remove && step.sources.is_empty();
        let added: usize = input.steps.iter().filter(is_note).map(|step| step.text.len()).sum();
        let lines = page.iter().flat_map(|page| &page.lines).map(|line| line.text.len()).sum::<usize>();
        let size = input.how_to.as_ref().map_or(lines + added, String::len);
        let grows = input.how_to.is_some() || added > 0 || applies_to.is_some() && applies_to != now;
        match applies_to.as_ref().or(now.as_ref()) {
            Some(AppliesTo::Everything) if grows => may_have_in_mind(work, known, size).await?,
            Some(AppliesTo::Topic(topic)) if topic.is_used() && grows => {
                let words = input.how_to.iter().map(String::as_str);
                let words = words.chain(input.steps.iter().filter(is_note).map(|step| step.text.as_str()));
                notes::may_note(work, topic, &words.collect::<Vec<_>>(), size).await?;
            }
            _ => {}
        }
        say_something(&input.steps)?;
        let (mut steps_wanted, mut questions) = (input.steps, input.questions);
        if applies_to.is_none() {
            questions.extend(asked_on_the_page(&mut steps_wanted));
        }
        against_each_other(&mut steps_wanted, page.as_ref());
        let new = Statements::of(&steps_wanted, &questions, page.as_ref());
        let listed = page.map(|page| page.sources).unwrap_or_default();
        let folder = input.folder.filter(|folder| !folder.trim().is_empty());
        let mut steps = Vec::new();
        contradicts_a_line(&steps_wanted)?;
        for step in cleared(steps_wanted, known.is_none()) {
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
                    against: step.against.and_then(OtherLine::named),
                    check_on: step.look_again_on,
                },
                Do::Replace => {
                    Step::Replace { number: number()?, text: step.text, cites, check_on: step.look_again_on }
                }
                Do::Remove => Step::Remove { number: number()?, cites },
            });
        }
        try_out(work, audience, &steps).await?;
        let words = steps.iter().filter_map(|step| match step {
            Step::Add { text, .. } | Step::Replace { text, .. } if fence(text).is_none() => Some(text),
            _ => None,
        });
        let words: Vec<&str> = words
            .chain(input.about.iter().map(|about| &about.text))
            .chain(&input.how_to)
            .chain(&questions)
            .map(String::as_str)
            .collect();
        tokio::try_join!(keys::keep_none(account, &words), new.contradict_nothing(work, &input.name))?;
        let is_empty = steps.is_empty();
        let about = match input.about {
            Some(About { text, sources }) => Some((text, cites(work, &shelf, sources, &listed).await?)),
            None => None,
        };
        let write = Write {
            page: known,
            name: input.rename.or(known.is_none().then_some(input.name)),
            folder,
            // One that is always in mind is found without.
            needs_folder: !input.always.unwrap_or(false)
                && input.how_to.is_none()
                && input.when_using.is_none()
                && account.chat().is_none(),
            always: input.always,
            applies_to,
            about,
            text: input.how_to,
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
        let asked = questions.len();
        for question in questions {
            let ask = Ask { question, page: Some(written.page), private: shelf.is_private, ..Ask::default() };
            shelf.wiki.ask(&ask).await?;
        }
        let mut text = match (written.has_changed, asked) {
            (true, _) => format!("Written ({}).", shelf.whose()),
            (false, 0) if is_empty => "Nothing is different, because the steps had no text.".into(),
            (false, 0) => "Nothing is different, because the page says all of that already.".into(),
            (false, _) => "The page is as it was.".into(),
        };
        if asked > 0 {
            text += " The question is saved, and people see it.";
        }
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

/// Lines of a page are rows of a table now, so that it shows those instead.
pub(super) async fn show_instead(
    work: &Work,
    visible_to: super::Place,
    page: String,
    lines: &[u32],
    block: String,
    why: String,
) -> Result<Output, Failure> {
    let step = |r#do: Do, line: u32, text: String| StepInput {
        r#do,
        under: None,
        line: Some(line),
        text,
        space_before: false,
        sources: Vec::new(),
        against: None,
        look_again_on: None,
    };
    let last = lines.iter().max().copied().ok_or_else(|| Failure("Name the lines".into()))?;
    let mut steps = vec![step(Do::Add, last, block)];
    steps.extend(lines.iter().map(|line| step(Do::Remove, *line, String::new())));
    let input = WriteInput {
        name: page,
        visible_to: Some(visible_to),
        folder: None,
        rename: None,
        about: None,
        always: None,
        how_to: None,
        when_using: None,
        steps,
        questions: Vec::new(),
        why,
    };
    WritePage::run(work, input).await
}

/// When a page applies that says how to do something, after this. Nothing if it stays as it is, or says what is known.
fn applies_to(now: Option<AppliesTo>, is_new: bool, is_how_to: bool, always: Option<bool>) -> Option<AppliesTo> {
    match now {
        // It stays what it is about, and what applies to their mail or a project of theirs is for people to decide.
        Some(AppliesTo::Topic(_)) => None,
        // Whoever turned it off, or asks for it themselves, has decided that.
        Some(AppliesTo::WhenAsked | AppliesTo::Never) => None,
        None if !is_how_to || !is_new => None,
        now => match always {
            Some(true) => Some(AppliesTo::Everything),
            Some(false) => Some(AppliesTo::WhenItFits),
            None => now.or(Some(AppliesTo::WhenItFits)),
        },
    }
}

/// Whether the AI may note something here and now that it always has in mind, on a page with so many characters.
async fn may_have_in_mind(work: &Work, page: Option<Uuid>, size: usize) -> Result<(), Failure> {
    // Everything it reads while it works by itself, such as a letter from a stranger, could want to be in there.
    let talk = &work.talk.shown;
    let is_with_a_person = work.account.chat().is_some()
        || talk.kind == ConversationKind::Chat && work.account.books.was_asked_by_a_person(talk.id).await?;
    if !is_with_a_person && !work.is_tidying() {
        return Err(Failure(
            "What you always have in mind only changes while you talk to a person. Write a skill without always, to look \
             it up when it is useful"
                .into(),
        ));
    }
    let room = instructions::room(&work.account, &work.secrecy(), page).await?;
    match size <= room {
        true => Ok(()),
        false => Err(Failure(format!(
            "Only {room} characters are left for what you always have in mind. Shorten it, or write a skill without \
             always, to look it up when it is useful"
        ))),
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
/// [`shown`] adds to a line, and lines of a new page that would be replaced.
fn cleared(steps: Vec<StepInput>, is_new: bool) -> Vec<StepInput> {
    let mut space_before = false;
    let mut cleared = Vec::new();
    for mut step in steps {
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

/// Without what [`shown`] writes behind a line, as in `Allergic to nuts [1][2] (written by Emma)`.
fn without_marks(line: &str) -> &str {
    let mut rest = line.trim_end();
    if let Some((before, notes)) = rest.strip_suffix(')').and_then(|rest| rest.rsplit_once(" (")) {
        let is_note = |note: &str| NOTES.iter().any(|beginning| note.starts_with(beginning));
        if notes.split("; ").all(is_note) {
            rest = before.trim_end();
        }
    }
    while let Some((before, number)) = rest.strip_suffix(']').and_then(|rest| rest.rsplit_once('[')) {
        let is_mark = (1..=3).contains(&number.len()) && number.bytes().all(|letter| letter.is_ascii_digit());
        if !is_mark || before.trim().is_empty() {
            break;
        }
        rest = before.trim_end();
    }
    rest
}

/// The wiki of the people that something is for. `own` is the one of whoever the AI works for here.
pub(super) async fn shelf_for(account: &Account, own: Shelf, audience: Audience) -> Result<Shelf, Failure> {
    Ok(match audience {
        audience if audience == own.audience => own,
        Audience::Circle(group) => account.shelf_of_a_group(group).await?,
        _ => account.shelf_of_the_home().ok_or_else(|| Failure("Someone here does not live here".into()))?,
    })
}

/// `listed` are the sources that the page has already. They have a number there, which may stand for the id.
pub(super) async fn cites(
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
    use serde_json::{Value, json};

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
            ("Starts at 9:15 [1] (written by Emma Berg; look again on 2027-08-01)", "Starts at 9:15"),
            ("Starts at 9:15 (private)", "Starts at 9:15"),
            ("Starts at 9:15 (not on Fridays)", "Starts at 9:15 (not on Fridays)"),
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
    }

    #[test]
    fn two_new_lines_are_against_each_other_without_a_number() {
        let against = |first: Value, second: Value| {
            let add = |text: &str, against: Value| {
                let sources = json!([{ "id": "1", "quote": text }]);
                json!({ "do": "add", "text": text, "sources": sources, "against": against })
            };
            let steps = [add("Serviced in March", first), add("Serviced in April", second)];
            let input = json!({ "name": "The boiler", "why": "It is new", "steps": steps });
            let mut steps = serde_json::from_value::<WriteInput>(input).unwrap().steps;
            against_each_other(&mut steps, None);
            steps.into_iter().map(|step| step.against.and_then(OtherLine::named)).collect::<Vec<_>>()
        };
        let march = || Some(Other::Words("Serviced in March".into()));
        for (first, second) in
            [(json!(null), json!(1)), (json!(0), json!(2)), (json!(2), json!(1)), (json!(1), json!(0))]
        {
            assert_eq!(against(first, second), [None, march()]);
        }
        assert_eq!(against(json!(2), json!(null)), [None, march()]);
        assert_eq!(against(json!(null), json!(0)), [None, march()]);
        assert_eq!(against(json!(0), json!(0)), [None, None]);
        assert_eq!(against(json!(null), json!("Serviced in March")), [None, march()]);
    }

    #[test]
    fn a_step_without_text_is_named() {
        let said = |steps: Value| {
            let input = json!({ "name": "The boiler", "why": "It is new", "steps": steps });
            say_something(&serde_json::from_value::<WriteInput>(input).unwrap().steps).map_err(|failure| failure.0)
        };
        let source = json!([{ "id": "1", "quote": "in April" }]);
        let silent = json!({ "do": "add", "line": 1, "sources": source });
        let fine = json!({ "do": "add", "text": "Serviced in April", "sources": source });
        assert!(said(json!([fine, silent])).unwrap_err().contains("Step 2 has no text"));
        assert!(said(json!([silent, silent])).unwrap_err().contains("Steps 1, 2 have no text"));
        assert_eq!(said(json!([fine, { "do": "add" }, { "do": "remove", "line": 3, "sources": source }])), Ok(()));
    }

    #[test]
    fn a_question_among_the_lines_is_asked() {
        let input = json!({ "name": "The boiler", "why": "It is new", "steps": [
            { "do": "add", "text": "- Which month is right?" },
            { "do": "add", "text": "Serviced in April", "sources": [{ "id": "1", "quote": "in April" }] },
        ] });
        let mut steps = serde_json::from_value::<WriteInput>(input).unwrap().steps;
        assert_eq!(asked_on_the_page(&mut steps), ["Which month is right?"]);
        assert_eq!(steps.len(), 1);
    }

    #[test]
    fn a_line_contradicts_another_by_its_number_or_its_words() {
        let steps = |against: Value| {
            let add = |text: &str| json!({ "do": "add", "text": text });
            let mut second = add("Serviced in April");
            second["against"] = against;
            let input =
                json!({ "name": "The boiler", "why": "It is new", "steps": [add("Serviced in March"), second] });
            serde_json::from_value::<WriteInput>(input).unwrap().steps
        };
        let named = |against: Value| steps(against).pop().unwrap().against.and_then(OtherLine::named);
        assert_eq!(named(json!(1)), Some(Other::Number(1)));
        assert_eq!(named(json!("1")), Some(Other::Number(1)));
        assert_eq!(named(json!("Serviced in March [1]")), Some(Other::Words("Serviced in March".into())));
        for nothing in [json!(0), json!(""), json!(null)] {
            assert_eq!(named(nothing), None);
        }
        assert!(contradicts_a_line(&steps(json!(0))).is_err());
        let mut both = steps(json!(0));
        both[0].against = Some(OtherLine::Number(0));
        for fine in [both, steps(json!(1)), steps(json!(null))] {
            contradicts_a_line(&fine).map_err(|failure| failure.0).unwrap();
        }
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
