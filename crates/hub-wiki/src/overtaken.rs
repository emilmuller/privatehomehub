//! Lines that still say what was changed on another page.
//!
//! Every fact has one place, but people and models repeat themselves, and whoever corrects a fact rarely knows where else it
//! stands. A line that was changed stays in the history next to the one that took its place. So a program can look for
//! others that agree with the earlier one and do not have what is new. Whether they are wrong is up to the keeper.

use std::collections::{BTreeSet, HashMap, HashSet};

use hub_index::Audience;
use hub_search::{Folded, is_common};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use uuid::Uuid;

use crate::{
    Result, Wiki,
    page::{LINE, Line, Sight},
    text::{heading, without_links},
};

/// How much of what the earlier line said another one has to say, from 0 to 1. The words that few lines have count more.
/// One that says something else in the same words is named too now and then. That is better than to miss one.
const ENOUGH: f64 = 0.5;

/// Numbers are what mostly changes, and what two lines rarely share by chance.
const NUMBERS_COUNT: f64 = 2.0;

/// Shorter words are parts of too many others.
const LONG_ENOUGH: usize = 4;

/// A line that may not be true any more, because another one was changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Overtaken {
    pub page: Uuid,
    pub name: String,
    pub number: u32,
    pub text: String,
    /// The person who wrote it. The AI only adds lines against those of people.
    pub written_by: Option<String>,
    /// What the changed line names and this one doesn't, by the name of its page. So this one can be about something else.
    pub does_not_name: Option<String>,
    pub by: Changed,
}

/// A line that says something else than before.
#[derive(Debug, Clone, PartialEq)]
pub struct Changed {
    /// The page it is on.
    pub name: String,
    pub before: String,
    pub after: String,
    /// What it rests on now, with the words there that say so.
    pub source: Option<(Uuid, String)>,
}

/// Which changes count.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Since {
    Then(Timestamp),
    /// Only what people changed. Whatever writes for the AI hears of the others as soon as it has changed something.
    ByPeople(Timestamp),
    /// Only those that made this version of a page.
    Version(Uuid, i32),
}

/// A line with everything that says what it is about.
struct Said<'a> {
    line: &'a Line,
    page: &'a str,
    words: BTreeSet<String>,
    /// Those of the headings above it.
    above: BTreeSet<String>,
    /// Those of the name of its page.
    named: BTreeSet<String>,
}

impl Wiki {
    /// What was changed since then, here or in the wiki of the family, and stands in other lines of this wiki as it was.
    pub async fn overtaken(&self, since: Timestamp, sight: Sight) -> Result<Vec<Overtaken>> {
        let mut found = self.overtaken_by(self, Since::ByPeople(since), sight).await?;
        if self.sees_home && self.audience != Audience::Home {
            found.extend(self.overtaken_by(&self.all.home(), Since::Then(since), sight).await?);
        }
        Ok(found)
    }

    pub(crate) async fn overtaken_by(&self, other: &Self, since: Since, sight: Sight) -> Result<Vec<Overtaken>> {
        let pairs = other.changes(since).await?;
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let query = format!("select {LINE} from lines where id = any($1) order by page, place, number");
        let earlier: Vec<Uuid> = pairs.iter().map(|(_, before)| *before).collect();
        let earlier = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(earlier).fetch_all(&other.pool).await?;
        let earlier = other.seen(earlier, sight, false).await?.lines;
        let there = other.seen(other.all_lines().await?, sight, false).await?.lines;
        let names = |rows: Vec<crate::page::PageRow>| -> HashMap<Uuid, String> {
            // What the AI should do is not a fact that can be wrong by now.
            let facts = rows.into_iter().filter(|row| !row.cover.is_instructions());
            facts.map(|row| (row.id, row.cover.name)).collect()
        };
        let there_names = names(other.rows().await?);
        let there = in_their_place(&there, &there_names);
        let here_names = names(self.rows().await?);
        let here = self.seen(self.all_lines().await?, sight, false).await?.lines;
        let here = in_their_place(&here, &here_names);
        let rarity = Rarity::of(&here);
        let pages: BTreeSet<&String> = there_names.values().chain(here_names.values()).collect();

        let mut found: Vec<Overtaken> = Vec::new();
        let mut told = HashSet::new();
        for (now, before) in pairs {
            let now = there.iter().find(|said| said.line.id == now);
            let (Some(now), Some(before)) = (now, earlier.iter().find(|line| line.id == before)) else { continue };
            let change = Change::between(before, now);
            for said in here.iter().filter(|said| said.line.page != now.line.page) {
                if !change.overtakes(said, &rarity) || !told.insert(said.line.id) {
                    continue;
                }
                found.push(Overtaken {
                    page: said.line.page,
                    name: said.page.to_owned(),
                    number: said.line.number as u32,
                    text: said.line.text.clone(),
                    written_by: said.line.by_person.map(|_| said.line.by_name.clone()),
                    does_not_name: pages.iter().find(|page| change.alone_names(page, said)).map(|page| (*page).clone()),
                    by: Changed {
                        name: now.page.to_owned(),
                        before: before.text.clone(),
                        after: now.line.text.clone(),
                        source: change.newest_source(),
                    },
                });
            }
        }
        Ok(found)
    }

    /// Lines as they are now, each with an earlier one that it took the place of. Also with one that somebody decided
    /// against.
    async fn changes(&self, since: Since) -> Result<Vec<(Uuid, Uuid)>> {
        let (then, by_people, page, version) = match since {
            Since::Then(then) => (Some(then.to_sqlx()), false, None, None),
            Since::ByPeople(then) => (Some(then.to_sqlx()), true, None, None),
            Since::Version(page, version) => (None, false, Some(page), Some(version)),
        };
        let pairs = sqlx::query_as(
            "with recursive earlier (now, before, at, page, version, by_person) as (
                 select id, instead_of, made_at, page, made_in, by_person from lines
                 where gone_in is null and instead_of is not null and not about
                 union all
                 select e.now, l.instead_of, l.made_at, l.page, l.made_in, l.by_person
                 from earlier e join lines l on l.id = e.before where l.instead_of is not null
             ), wrong as (
                 select e.now, w.id, e.at, e.page, e.version, e.by_person
                 from earlier e join lines r on r.id = e.before
                 join lines w on w.page = r.page and w.gone_in = r.gone_in and (w.against = r.id or r.against = w.id)
             )
             select now, before from (select * from earlier union all select * from wrong) change
             where ($1 is null or at > $1) and ($2 is null or (page = $2 and version = $3))
               and (by_person is not null or not $4)
             order by at, now, before",
        );
        Ok(pairs.bind(then).bind(page).bind(version).bind(by_people).fetch_all(&self.pool).await?)
    }
}

/// The lines that say something, each with the headings above it. They come in the order of their pages.
fn in_their_place<'a>(lines: &'a [Line], names: &'a HashMap<Uuid, String>) -> Vec<Said<'a>> {
    let mut all = Vec::new();
    let mut above: Vec<(usize, BTreeSet<String>)> = Vec::new();
    let mut page = None;
    for line in lines {
        if page.replace(line.page) != Some(line.page) {
            above.clear();
        }
        let words = words_of(&line.text);
        if let Some(level) = heading(&line.text) {
            above.retain(|(other, _)| *other < level);
            above.push((level, words));
        } else if let Some(name) = names.get(&line.page) {
            let above = above.iter().flat_map(|(_, words)| words.iter().cloned()).collect();
            all.push(Said { line, page: name, words, above, named: words_of(name) });
        }
    }
    all
}

fn words_of(text: &str) -> BTreeSet<String> {
    let folded = Folded::new(&without_links(text)).text;
    folded.split(' ').filter(|word| !word.is_empty()).map(str::to_owned).collect()
}

fn is_number(word: &str) -> bool {
    word.contains(|letter: char| letter.is_ascii_digit())
}

/// Whether a word is there, also as a part of another one or the other way round, as in “size” and “sizes”.
fn has(words: &BTreeSet<String>, word: &str) -> bool {
    let is_part = |one: &str, other: &str| one.len() >= LONG_ENOUGH && !is_number(one) && other.contains(one);
    words.contains(word) || words.iter().any(|other| is_part(word, other) || is_part(other, word))
}

/// In how many lines a word is.
struct Rarity {
    lines: f64,
    with: HashMap<String, f64>,
}

impl Rarity {
    fn of(all: &[Said<'_>]) -> Self {
        let mut with = HashMap::new();
        for word in all.iter().flat_map(|said| &said.words) {
            *with.entry(word.clone()).or_default() += 1.0;
        }
        Self { lines: all.len() as f64, with }
    }

    fn weight(&self, word: &str) -> f64 {
        let with = self.with.get(word).copied().unwrap_or(1.0);
        let weight = (1.0 + self.lines / with).ln();
        if is_number(word) { weight * NUMBERS_COUNT } else { weight }
    }
}

struct Change<'a> {
    before: &'a Line,
    now: &'a Said<'a>,
    said: BTreeSet<String>,
    /// What only the earlier line says, and what only the later one does.
    old: BTreeSet<String>,
    new: BTreeSet<String>,
}

impl<'a> Change<'a> {
    fn between(before: &'a Line, now: &'a Said<'a>) -> Self {
        let said = words_of(&before.text);
        let old = said.difference(&now.words).cloned().collect();
        let new = now.words.difference(&said).cloned().collect();
        Self { before, now, said, old, new }
    }

    fn overtakes(&self, other: &Said<'_>, rarity: &Rarity) -> bool {
        let is_older = other.line.made_at.to_jiff() < self.now.line.made_at.to_jiff();
        is_older
            && !self.knows_better(other)
            && self.agrees_with_the_old(other)
            && (self.says_so_too(other) || (self.is_about_the_same(other) && self.shares(other, rarity) >= ENOUGH))
    }

    /// Whether the other line rests on what the change rests on, and is as it is nevertheless.
    fn knows_better(&self, other: &Said<'_>) -> bool {
        self.newer_sources().any(|(source, _)| other.line.cites.iter().any(|cite| cite.source == source))
    }

    fn newer_sources(&self) -> impl Iterator<Item = (Uuid, &str)> {
        let is_newer = |source: Uuid| self.before.cites.iter().all(|cite| cite.source != source);
        let cites = self.now.line.cites.iter().map(|cite| (cite.source, cite.quote.as_str()));
        cites.filter(move |(source, _)| is_newer(*source))
    }

    /// The last one is what somebody named most recently. What a person wrote themselves is on the page.
    fn newest_source(&self) -> Option<(Uuid, String)> {
        let (source, quote) = self.newer_sources().last()?;
        Some((source, if quote.is_empty() { self.now.line.text.clone() } else { quote.to_owned() }))
    }

    /// Whether the other line has what is gone from this one, and not what has come instead.
    fn agrees_with_the_old(&self, other: &Said<'_>) -> bool {
        let numbers = |words: &BTreeSet<String>| words.iter().filter(|word| is_number(word)).cloned().collect();
        let (old_numbers, new_numbers): (BTreeSet<String>, BTreeSet<String>) = (numbers(&self.old), numbers(&self.new));
        // A line can be worded anew at the same time. The numbers in it say what has changed.
        let old = if old_numbers.is_empty() { &self.old } else { &old_numbers };
        let new = if new_numbers.is_empty() { &self.new } else { &new_numbers };
        if old.is_empty() && new.is_empty() {
            return false;
        }
        let has_old = old.is_empty() || old.iter().any(|word| has(&other.words, word));
        let has_new = !new.is_empty() && new.iter().all(|word| has(&other.words, word));
        has_old && !has_new
    }

    /// Whether both were known from the same words.
    fn says_so_too(&self, other: &Said<'_>) -> bool {
        let quote = |text: &str| Folded::new(text).text;
        self.before.cites.iter().filter(|cite| !cite.quote.is_empty()).any(|cite| {
            let said = quote(&cite.quote);
            let others = other.line.cites.iter().filter(|other| other.source == cite.source && !other.quote.is_empty());
            others.map(|other| quote(&other.quote)).any(|other| other.contains(&said) || said.contains(&other))
        })
    }

    /// Emma and Leo can have the same shoe size. So one of the lines has to name what the page of the other one is about.
    fn is_about_the_same(&self, other: &Said<'_>) -> bool {
        let names = |name: &BTreeSet<String>, words: &BTreeSet<String>, above: &BTreeSet<String>| {
            !name.is_empty() && name.iter().all(|word| has(words, word) || has(above, word))
        };
        names(&self.now.named, &other.words, &other.above) || names(&other.named, &self.said, &self.now.above)
    }

    /// Whether the earlier line says something about what this page is about, and the other one names it nowhere.
    fn alone_names(&self, page: &str, other: &Said<'_>) -> bool {
        let name = words_of(page);
        let is_there = |words: &BTreeSet<String>| name.iter().all(|word| words.contains(word));
        let places = [&other.words, &other.above, &other.named];
        !name.is_empty() && is_there(&self.said) && name != self.now.named && !places.into_iter().any(is_there)
    }

    /// How much of what the earlier line said is in the other one, without the names of the two pages and the words that
    /// are in every sentence.
    fn shares(&self, other: &Said<'_>, rarity: &Rarity) -> f64 {
        let is_name = |word: &String| self.now.named.contains(word) || other.named.contains(word);
        let (mut all, mut shared) = (0.0, 0.0);
        for word in self.said.iter().filter(|word| !is_name(word) && !is_common(word)) {
            let weight = rarity.weight(word);
            all += weight;
            if has(&other.words, word) || has(&other.above, word) {
                shared += weight;
            }
        }
        if all == 0.0 { 0.0 } else { shared / all }
    }
}
