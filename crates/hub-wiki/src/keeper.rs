//! What the AI can do with the pages. It keeps them in order for everybody, and nobody has to trust it for that: each line
//! needs the words of a source, and what people wrote themselves stays as it is.

use std::collections::{BTreeSet, HashMap, HashSet};

use hub_index::{Audience, Key, OUTSIDE, Thing, is_private};
use hub_protocol::{wiki::AppliesTo, wiki_data::LiveBlock};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use uuid::Uuid;

use crate::{
    MEMOS, Result, Wiki, WikiError,
    check::{Doubt, Ground, doubt, proven},
    data::has_data,
    edit::{Draft, MOST_LINES, NewLine, Why},
    filing::repeats,
    instructions::folder_for,
    overtaken::Since,
    page::{Cited, Cover, Line, Sight, Source, is_the_end_of, known_as, sources_by_id, text_of},
    refused, sources,
    text::{self, Change, heading, is_code, without_values},
};

/// What a line rests on, and the words that say so.
#[derive(Debug, Clone, PartialEq)]
pub struct Cite {
    pub evidence: Evidence,
    pub quote: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Evidence {
    /// The wiki has it already, such as a memo or what another line rests on.
    Source(Uuid),
    /// Something that another part of the hub keeps, as the search calls it.
    Thing(Key),
    /// A page on the web, with what it says now. The wiki keeps that, because it may say something else tomorrow.
    Web { address: String, title: String, text: String },
    /// Whoever writes named something that is not there.
    Unknown(String),
}

/// Where a new line stands.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    Top,
    End,
    /// Behind the line with this number.
    Behind(u32),
    /// The last one under the heading with this text. If the page has none, it gets one at its end.
    Under(String),
}

/// Another line of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Other {
    Number(u32),
    /// What it says. A line that is new in the same go has no number yet that anyone could know.
    Words(String),
}

/// One change to one line.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// If the page has this line already, that one only gets the sources that it does not have yet.
    Add {
        at: Place,
        text: String,
        /// There is an empty line before it.
        gap: bool,
        cites: Vec<Cite>,
        /// The line that says something else. A person decides then.
        against: Option<Other>,
        check_on: Option<Date>,
    },
    Replace {
        number: u32,
        text: String,
        cites: Vec<Cite>,
        check_on: Option<Date>,
    },
    /// It only needs a source if a person wrote the line.
    Remove {
        number: u32,
        cites: Vec<Cite>,
    },
    /// All lines that can be seen. The page goes with the last one, unless other steps add new ones.
    RemoveAll {
        cites: Vec<Cite>,
    },
}

/// What is done to a page in one go. If one thing of it is not possible, nothing is done, and the error names everything
/// that is wrong, so that it can be right the next time.
#[derive(Debug, Clone, PartialEq)]
pub struct Write {
    /// Nothing for a new one.
    pub page: Option<Uuid>,
    /// Nothing leaves it as it is, for these four. The folder may stand before the name, as lists of pages show it.
    pub name: Option<String>,
    pub folder: Option<String>,
    /// A new page has to be in a folder.
    pub needs_folder: bool,
    pub always: Option<bool>,
    /// For a page that says what the AI should do. One that says what is known never becomes one.
    pub applies_to: Option<AppliesTo>,
    /// Without a source of its own, it rests on the lines of the page.
    pub about: Option<(String, Vec<Cite>)>,
    /// Everything that the AI has to say on a page about how it does something, instead of what it said there before. What
    /// people wrote or asked for stays.
    pub text: Option<String>,
    pub steps: Vec<Step>,
    pub why: String,
    /// The AI knows private things while it does this. Nothing of it gets anywhere else.
    pub private: bool,
    /// The account whose AI does this. Nobody for a keeper.
    pub for_whom: Option<Uuid>,
    /// Where the family is, for the day on which something was said.
    pub zone: TimeZone,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub page: Uuid,
    pub version: u32,
    /// Whether anything is different now.
    pub has_changed: bool,
    /// The numbers of the new lines, in the order of the steps.
    pub lines: Vec<u32>,
    /// What it should know about that, or look at once more, in whole sentences.
    pub notes: Vec<String>,
}

/// A source that says something, see [`Wiki::vouch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voucher {
    /// What it is, such as a memo.
    pub kind: String,
    /// When it was said, if anybody knows.
    pub at: Option<Timestamp>,
}

/// A line that somebody has to look at again.
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub page: Uuid,
    pub name: String,
    pub number: u32,
    pub text: String,
    pub on: Date,
}

/// How much of a source is repeated to whoever should look at it once more, in characters.
const LONGEST_REMINDER: usize = 200;

/// So many lines of other pages are named that may be wrong after a change.
const MOST_OTHERS: usize = 5;

/// Nobody reads the end of a longer page on the web either.
const LONGEST_WEB_PAGE: usize = 200_000;

/// Something that a line can rest on.
pub(crate) struct Known {
    pub source: Source,
    /// The wiki has it already. If it is gone by the time somebody writes, it must not come back.
    pub is_there: bool,
    pub says: String,
    version: Option<i64>,
}

impl Wiki {
    /// Changes single lines of a page. Whoever gets an error reads there what is wrong, in words for the AI.
    pub async fn write(&self, mut write: Write) -> Result<Written> {
        if write.private && self.audience == Audience::Home {
            return Err(refused(
                "Everyone reads this wiki, and this conversation is private. Write into the person's own",
            ));
        }
        let sight = if write.private { Sight::All } else { Sight::Open };
        if let Some(path) = write.name.take_if(|name| name.contains('/')) {
            let folders = self.folders(sight).await?;
            let (folder, name) = apart(&path, write.folder.as_deref(), &folders);
            (write.folder, write.name) = (folder.map(str::to_owned), Some(name.to_owned()));
        }
        let before = match write.page {
            Some(page) => Some(self.page_row(page).await?.cover),
            None => None,
        };
        let mut wrong = Vec::new();
        if write.applies_to.is_some() && before.as_ref().is_some_and(|before| !before.is_instructions()) {
            wrong.push(
                "This page says what is known. What should be done belongs on a page with another name".to_owned(),
            );
        }
        let applies_to = write.applies_to.clone().or(before.as_ref().and_then(Cover::applies_to));
        let text = write.text.take().map(|text| text::read(&text));
        if text.is_some() && applies_to.as_ref().is_none_or(AppliesTo::is_only_by_people) {
            wrong.push(
                "Only a page about how you do something is written as one text. Everything else needs steps".into(),
            );
        }
        if let Some(applies_to) = &applies_to {
            write.steps = line_by_line(write.steps);
            if write.page.is_none() && write.folder.as_deref().is_none_or(str::is_empty) {
                write.folder = Some(folder_for(applies_to).into());
            }
        }
        let mut notes = Vec::new();
        if let Some((page, before)) = write.page.zip(before.as_ref())
            && write.for_whom.is_none()
            && write.folder.as_deref().is_some_and(|folder| known_as(folder) != known_as(&before.folder))
            && self.put_by_hand().await?.contains(&page)
        {
            write.folder = None;
            notes.push("It stays in the folder that it is in, because someone put it there.".into());
        }
        let known = self.look_up(&write, sight).await?;
        let new = write.steps.iter().filter_map(|step| match step {
            Step::Add { text, .. } | Step::Replace { text, .. } => Some(text.as_str()),
            Step::Remove { .. } | Step::RemoveAll { .. } => None,
        });
        let new = new.chain(text.iter().flatten().map(|line| line.text.as_str()));
        if let Err(WikiError::Refused(why)) = self.can_show(&new.collect::<Vec<_>>(), write.for_whom.is_some()).await {
            wrong.push(why);
        }
        if write.needs_folder && write.page.is_none() {
            wrong.extend(self.which_folder(&write, sight).await?);
        }
        let mut draft = match write.page {
            Some(page) => Draft::of(&self.pool, page).await?,
            None => {
                let cover = covered(&Cover::default(), &write, applies_to.as_ref());
                Draft::new(&self.pool, &cover, write.for_whom).await?
            }
        };
        // What it cannot see is not there for it.
        let visible = self.seen_by(&mut draft.tx, draft.lines.clone(), sight, false).await?;
        if write.page.is_some() && visible.lines.is_empty() {
            return Err(WikiError::NotFound);
        }
        let applied = before.as_ref().and_then(Cover::applies_to);
        if applied.is_some() && applied != applies_to && visible.lines.iter().any(is_wanted) {
            wrong.push("People wrote or asked for what is on this page, so only they decide when it applies".into());
        }
        let mut pen = Pen {
            wiki: self,
            applies_to: applies_to.clone(),
            visible: visible.lines,
            write: &write,
            known,
            sources: HashMap::new(),
            behind: HashMap::new(),
            notes,
            wrong,
        };
        pen.hold(&mut draft).await?;

        if let Some(text) = text {
            match pen.rewrite(&mut draft, text).await {
                Err(WikiError::Refused(why)) => pen.wrong.push(why),
                rewritten => rewritten?,
            }
        }
        let mut lines = Vec::new();
        for step in &write.steps {
            match pen.step(&mut draft, step).await {
                Ok(number) => lines.extend(number.map(|number| number as u32)),
                Err(WikiError::Refused(why)) => pen.wrong.push(why),
                Err(other) => return Err(other),
            }
        }
        if let Some((about, cites)) = &write.about {
            match pen.tell(&mut draft, about, cites).await {
                Err(WikiError::Refused(why)) => pen.wrong.push(why),
                told => told?,
            }
        }
        match pen.wrong.as_slice() {
            [] => {}
            [why] => return Err(refused(format!("Nothing is written yet. {why}"))),
            all => {
                let all: String = all.iter().map(|why| format!("\n- {why}")).collect();
                return Err(refused(format!("Nothing is written yet. All of this has to be right first:{all}")));
            }
        }
        if write.page.is_some() {
            draft.cover_with(covered(&draft.page.cover, &write, applies_to.as_ref())).await?;
        }
        let is_listed = applies_to.as_ref().is_none_or(AppliesTo::is_skill);
        if draft.about().is_none() && !draft.lines.is_empty() && is_listed {
            pen.notes.push("The page does not say yet what someone finds there. Add that with about.".into());
        }
        let (page, mut notes, sources) = (draft.page.id, pen.notes, pen.sources.into_values().collect::<Vec<_>>());
        if draft.lines.iter().all(|line| line.about) {
            if write.page.is_none() {
                return Err(refused("A new page needs a line. Add one, with what it says in text"));
            }
            draft.end_all().await?;
        }
        let why = Why { says: &write.why, private: write.private, sources: &sources, ..Why::default() };
        let has_changed = draft.is_changed();
        let version = draft.finish(self, None, why).await?;
        if has_changed && applies_to.is_none() {
            let others = self.overtaken_by(self, Since::Version(page, version), sight).await?;
            notes.extend(others.iter().take(MOST_OTHERS).map(|other| {
                format!(
                    "Line {} of “{}” still says “{}”. If that is wrong now, change it there as well, or remove it if one \
                     page is enough.",
                    other.number,
                    other.name,
                    begin(&other.text)
                )
            }));
        }
        Ok(Written { page, version: version as u32, has_changed, lines, notes })
    }

    async fn folders(&self, sight: Sight) -> Result<BTreeSet<String>> {
        let folders = self.cards(sight).await?.into_iter().map(|card| card.folder);
        Ok(folders.filter(|folder| !folder.is_empty()).collect())
    }

    /// What is wrong with the folder of a new page. One that is called like the page says nothing, unless others are in it.
    async fn which_folder(&self, write: &Write, sight: Sight) -> Result<Option<String>> {
        const WIDE: &str = "take a name that fits more pages to come, such as People, House or Trips";
        let folder = write.folder.as_deref().unwrap_or_default();
        let folders = self.folders(sight).await?;
        let is_there = folders.iter().any(|there| known_as(there) == known_as(folder));
        let repeats = !is_there && write.name.as_deref().is_some_and(|name| repeats(folder, name));
        if !folder.is_empty() && !repeats {
            return Ok(None);
        }
        let which = if repeats { "The folder is called like the page" } else { "A new page needs a folder" };
        Ok(Some(match folders.is_empty() {
            true => format!("{which}. There are none yet, so {WIDE}"),
            false => {
                let folders = folders.into_iter().collect::<Vec<_>>().join(", ");
                format!("{which}. There are {folders}. If none of them fits, {WIDE}")
            }
        }))
    }

    /// Everything that the lines are to rest on, as far as it can be seen from here, or why it cannot be.
    async fn look_up(&self, write: &Write, sight: Sight) -> Result<Vec<(Evidence, Result<Known, String>)>> {
        let about = write.about.iter().flat_map(|(_, cites)| cites);
        let steps = write.steps.iter().flat_map(|step| match step {
            Step::Add { cites, .. }
            | Step::Replace { cites, .. }
            | Step::Remove { cites, .. }
            | Step::RemoveAll { cites } => cites,
        });
        let mut known: Vec<(Evidence, Result<Known, String>)> = Vec::new();
        for cite in about.chain(steps) {
            if !known.iter().any(|(evidence, _)| *evidence == cite.evidence) {
                let found = match self.evidence(&cite.evidence, sight).await {
                    Err(WikiError::Refused(why)) => Err(why),
                    found => Ok(found?),
                };
                known.push((cite.evidence.clone(), found));
            }
        }
        Ok(known)
    }

    pub(crate) async fn evidence(&self, evidence: &Evidence, sight: Sight) -> Result<Known> {
        match evidence {
            Evidence::Source(id) => self.known_source(*id, sight).await,
            // One of the family can be a source for a page of somebody's own, and is a thing like any other then.
            Evidence::Thing(key) if key.source == MEMOS && self.has_source(key.id).await? => {
                self.known_source(key.id, sight).await
            }
            Evidence::Thing(key) if !self.index().is_evidence(&key.source) => Err(refused(
                "Pages, memories and conversations with you are no source, because you wrote them. Name what the page \
                 rests on, or remember what the person said and name that",
            )),
            Evidence::Thing(key) => self.thing(key, sight).await,
            Evidence::Unknown(id) => Err(refused(format!(
                "There is no source “{id}”. Use the id that search, open or remember shows, or the address of a page \
                 that you opened in this conversation"
            ))),
            Evidence::Web { address, title, text } => {
                let end = text.floor_char_boundary(LONGEST_WEB_PAGE);
                let source = Source {
                    address: Some(address.clone()),
                    title: title.clone(),
                    text: text[..end].to_owned(),
                    said_at: Some(Timestamp::now().to_sqlx()),
                    outside: true,
                    ..Source::new("web")
                };
                Ok(Known { says: source.says(), source, is_there: false, version: None })
            }
        }
    }

    /// Whether a source says something that is to be kept elsewhere in the hub. The same is asked of it as for a line.
    /// Whoever gets an error reads there what is wrong, in words for the AI.
    pub async fn vouch(&self, statement: &str, cite: &Cite, private: bool, zone: &TimeZone) -> Result<Voucher> {
        let sight = if private { Sight::All } else { Sight::Open };
        let Known { source, says, .. } = self.evidence(&cite.evidence, sight).await?;
        if source.outside {
            return Err(refused("Someone from outside wrote this, so it can only stand on a page that says so"));
        }
        let at = source.said_at.map(SqlTimestamp::to_jiff);
        let on = at.map(|at| zone.to_datetime(at).date());
        proven(statement, &[Ground { says: &says, quote: &cite.quote, on }]).map_err(refused)?;
        Ok(Voucher { kind: source.kind, at })
    }

    /// Whether the wiki knows a source by this id.
    pub async fn has_source(&self, id: Uuid) -> Result<bool> {
        let query = sqlx::query_scalar("select exists (select from sources where id = $1)");
        Ok(query.bind(id).fetch_one(&self.pool).await?)
    }

    async fn known_source(&self, id: Uuid, sight: Sight) -> Result<Known> {
        let source = sources_by_id(&[id], &self.pool).await?.remove(&id);
        let is_there = |source: &Source| !source.is_deleted && (sight == Sight::All || !source.private);
        let source = source.filter(is_there).ok_or_else(no_source)?;
        if let Some(key) = source.key() {
            let now = self.thing(&key, sight).await?;
            return Ok(Known { source, is_there: true, ..now });
        }
        let says = match source.kind.as_str() {
            "hand" | "shared" => {
                // Only what can still be seen. The rest may be on a page that is gone.
                let texts: Vec<String> = sqlx::query_scalar(
                    "select l.text from lines l join line_sources s on s.line = l.id
                     where s.source = $1 and l.gone_in is null and ($2 or not l.private)",
                )
                .bind(id)
                .bind(sight == Sight::All)
                .fetch_all(&self.pool)
                .await?;
                texts.join("\n")
            }
            _ => source.says(),
        };
        Ok(Known { source, is_there: true, says, version: None })
    }

    async fn thing(&self, key: &Key, sight: Sight) -> Result<Known> {
        let things = self.index().things(&self.reader, std::slice::from_ref(key)).await.map_err(WikiError::Source)?;
        let is_private = |thing: &Thing| !self.is_shared && is_private(thing);
        let thing = things.into_iter().map(|(_, thing)| thing).find(|thing| sight == Sight::All || !is_private(thing));
        let thing = thing.ok_or_else(no_source)?;
        Ok(Known {
            says: text_of(&thing),
            is_there: false,
            version: Some(thing.version.cast_signed()),
            source: Source {
                part: Some(key.source.to_string()),
                thing: Some(key.id),
                title: thing.title.clone(),
                said_at: thing.at.map(ToSqlx::to_sqlx),
                private: is_private(&thing),
                outside: thing.labels.iter().any(|label| label == OUTSIDE),
                ..Source::new(&thing.kind)
            },
        })
    }

    /// The things in the rest of the hub that lines rest on.
    pub async fn named_things(&self, sight: Sight) -> Result<HashSet<Uuid>> {
        let lines = self.seen(self.all_lines().await?, sight, false).await?.lines;
        let sources: BTreeSet<Uuid> = lines.iter().flat_map(|line| line.cites.iter()).map(|cite| cite.source).collect();
        let sources = sources_by_id(&sources.into_iter().collect::<Vec<_>>(), &self.pool).await?;
        Ok(sources.into_values().filter_map(|source| source.thing).collect())
    }

    /// What has to be looked at again by this day.
    pub async fn due(&self, by: Date, sight: Sight) -> Result<Vec<Due>> {
        let mut lines = self.all_lines().await?;
        lines.retain(|line| line.check_on.is_some_and(|on| on.to_jiff() <= by));
        let names: Vec<(Uuid, String)> =
            sqlx::query_as("select id, name from pages where gone_at is null").fetch_all(&self.pool).await?;
        let names: HashMap<Uuid, String> = names.into_iter().collect();
        let seen = self.seen(lines, sight, false).await?;
        let due = seen.lines.into_iter().filter_map(|line| {
            Some(Due {
                page: line.page,
                name: names.get(&line.page)?.clone(),
                number: line.number as u32,
                text: line.text,
                on: line.check_on?.to_jiff(),
            })
        });
        Ok(due.collect())
    }

    /// Whether this run may put the wiki in order now. Two at once would write the same thing twice. Ask again before the
    /// time is over.
    pub async fn take_turn(&self, run: Uuid, for_at_most: SignedDuration) -> Result<bool> {
        let until = Timestamp::now() + for_at_most;
        let taken = sqlx::query(
            "update this_wiki set keeper = $1, until = $2 where keeper is null or keeper = $1 or until < now()",
        )
        .bind(run)
        .bind(until.to_sqlx())
        .execute(&self.pool)
        .await?;
        Ok(taken.rows_affected() > 0)
    }

    /// When somebody has put it in order the last time.
    pub async fn tidied_at(&self) -> Result<Option<Timestamp>> {
        let at: Option<SqlTimestamp> =
            sqlx::query_scalar("select tidied_at from this_wiki").fetch_one(&self.pool).await?;
        Ok(at.map(SqlTimestamp::to_jiff))
    }

    /// The next one can begin.
    pub async fn end_turn(&self, run: Uuid) -> Result<()> {
        let query = "update this_wiki set keeper = null, until = null, tidied_at = now() where keeper = $1";
        sqlx::query(query).bind(run).execute(&self.pool).await?;
        Ok(())
    }
}

fn no_source() -> WikiError {
    refused("There is no such source, or it is private and this is not")
}

/// The one who writes, with everything they may write about.
struct Pen<'a> {
    wiki: &'a Wiki,
    /// If the page says what the AI should do.
    applies_to: Option<AppliesTo>,
    visible: Vec<Line>,
    write: &'a Write,
    known: Vec<(Evidence, Result<Known, String>)>,
    /// What the wiki calls each of these that are there.
    sources: HashMap<usize, Uuid>,
    /// Where the last line stands that was added at each of these places, so that the next one comes behind it.
    behind: HashMap<Place, String>,
    notes: Vec<String>,
    /// Why nothing of it can be written. The rest is looked at all the same.
    wrong: Vec<String>,
}

impl Pen<'_> {
    async fn hold(&mut self, draft: &mut Draft) -> Result<()> {
        let known = self.known.iter().enumerate();
        let mut known: Vec<_> = known.filter_map(|(at, (_, known))| Some((at, known.as_ref().ok()?))).collect();
        // Two who write at once wait for each other to add the same source. In the same order, one of them is always first.
        known.sort_by(|(_, one), (_, other)| {
            let key = |known: &Known| (known.source.part.clone(), known.source.thing);
            key(one).cmp(&key(other))
        });
        for (at, known) in known {
            let source = match known.is_there {
                true => known.source.id,
                false => sources::add(&mut draft.tx, &known.source).await?,
            };
            self.sources.insert(at, source);
        }
        let all: Vec<Uuid> = self.sources.values().copied().collect();
        let there = sources::hold(&mut draft.tx, &all).await?;
        if all.iter().all(|source| there.contains_key(source)) { Ok(()) } else { Err(no_source()) }
    }

    /// Does one step, and says which number the new line has.
    async fn step(&mut self, draft: &mut Draft, step: &Step) -> Result<Option<i32>> {
        match step {
            Step::Add { at, text, gap, cites, against, check_on } => {
                // Steps of the work can well be there twice, such as a line of a script.
                let is_note = self.applies_to.is_some() && cites.is_empty();
                if let Some(there) = self.same(draft, text).filter(|_| !is_note) {
                    return self.say_again(draft, at, &there.clone(), cites, *check_on).await;
                }
                let place = self.place(draft, at).await?;
                if is_table_rule(text)
                    && let Some(end) = self.table_before(draft, &place)
                {
                    self.behind.insert(at.clone(), end);
                    return Ok(None);
                }
                self.behind.insert(at.clone(), place.clone());
                let against = against.as_ref().map(|other| self.other(draft, other)).transpose()?.map(|line| line.id);
                let line = self.new_line(draft, text, cites, None)?;
                let line = NewLine { gap: *gap, against, check_on: *check_on, ..line };
                Ok(Some(draft.add(place, line).await?))
            }
            // What somebody wrote stays, and what is known from elsewhere is a line against it.
            Step::Replace { number, text, cites, check_on }
                if heading(text).is_none() && self.is_theirs(self.line(draft, *number)?, cites) =>
            {
                let by = self.line(draft, *number)?.by_name.clone();
                let (at, against) = (Place::Behind(*number), Some(Other::Number(*number)));
                let (text, cites, check_on) = (text.clone(), cites.clone(), *check_on);
                let add = Step::Add { at, text, gap: false, cites, against, check_on };
                let added = Box::pin(self.step(draft, &add)).await?;
                self.notes.extend(added.map(|new| {
                    format!("{by} wrote line {number}, so it wasn't changed. Line {new} contradicts it, and a person has to decide.")
                }));
                Ok(added)
            }
            Step::Replace { number, text, cites, check_on } => {
                let before = self.own_line(draft, *number, cites)?.clone();
                let line = self.new_line(draft, text, cites, Some(&before))?;
                let line = NewLine {
                    gap: before.gap,
                    instead_of: Some(before.id),
                    against: before.against,
                    check_on: *check_on,
                    ..line
                };
                draft.end(before.id).await?;
                self.behind.insert(Place::Behind(*number), before.place.clone());
                Ok(Some(draft.add(before.place, line).await?))
            }
            Step::Remove { number, cites } => {
                let line = self.own_line(draft, *number, cites)?.clone();
                if let Some(other) = self.undecided(draft, &line, cites) {
                    return Err(refused(format!(
                        "Line {number} contradicts line {}, which {} wrote. Both stay until someone decides which one is \
                         right",
                        other.number, other.by_name
                    )));
                }
                self.behind.insert(Place::Behind(*number), line.place.clone());
                draft.end(line.id).await?;
                Ok(None)
            }
            Step::RemoveAll { cites } => {
                let lines: Vec<u32> =
                    self.visible.iter().filter(|line| !line.about).map(|line| line.number as u32).collect();
                for number in lines {
                    let remove = Step::Remove { number, cites: cites.clone() };
                    Box::pin(self.step(draft, &remove)).await?;
                }
                Ok(None)
            }
        }
    }

    /// Makes the page say this, with the smallest change that does it.
    async fn rewrite(&mut self, draft: &mut Draft, mut after: Vec<text::Written>) -> Result<()> {
        if after.len() > MOST_LINES {
            return Err(refused("The page is too long. Split it into several pages that link to each other"));
        }
        let lines: Vec<Line> = self.visible.iter().filter(|line| !line.about).cloned().collect();
        let plain = |line: &Line| text::Written { text: line.text.clone(), gap: line.gap, notes: Vec::new() };
        let mut before: Vec<text::Written> = lines.iter().map(plain).collect();
        text::begin(&mut before);
        text::begin(&mut after);
        after.iter_mut().for_each(|line| line.notes.clear());
        let private = self.write.private;
        let new = |line: text::Written| NewLine { text: line.text, gap: line.gap, private, ..NewLine::default() };
        // Whoever does not know what is private would see that something is different.
        let is_for_more = |line: &Line| private && !line.private;
        let (mut kept, mut open) = (Vec::new(), Vec::new());
        for change in text::difference(&before, &after) {
            match change {
                Change::Remove(at) | Change::Replace(at, _) if is_wanted(&lines[at]) => {
                    // The empty line before it is no reason to say anything.
                    if !matches!(change, Change::Replace(at, new) if new.text == lines[at].text) {
                        kept.push(lines[at].number.to_string());
                    }
                }
                Change::Remove(at) if is_for_more(&lines[at]) => open.push(lines[at].number.to_string()),
                Change::Replace(at, line) if is_for_more(&lines[at]) => {
                    if line.text != lines[at].text {
                        open.push(lines[at].number.to_string());
                        let place = draft.place_after(Some(&lines[at].place));
                        draft.add(place, new(line)).await?;
                    }
                }
                Change::Remove(at) => {
                    self.may_change(&lines[at], &format!("Line {}", lines[at].number), &[])?;
                    draft.end(lines[at].id).await?;
                }
                Change::Replace(at, line) => {
                    let earlier = &lines[at];
                    self.may_change(earlier, &format!("Line {}", earlier.number), &[])?;
                    draft.end(earlier.id).await?;
                    let line = NewLine { instead_of: Some(earlier.id), ..new(line) };
                    draft.add(earlier.place.clone(), line).await?;
                }
                Change::Add(behind, all) => {
                    let mut place = behind.map(|at| lines[at].place.clone());
                    for line in all {
                        let next = draft.place_after(place.as_deref());
                        draft.add(next.clone(), new(line)).await?;
                        place = Some(next);
                    }
                }
            }
        }
        if !kept.is_empty() {
            self.notes.push(format!(
                "People wrote or asked for these lines, so they stay as they are: {}. See how your text reads together \
                 with them.",
                kept.join(", ")
            ));
        }
        if !open.is_empty() {
            self.notes.push(format!(
                "This conversation is private and these lines are not, so they stay as they are: {}. What you wrote \
                 instead of them stands behind them and is private.",
                open.join(", ")
            ));
        }
        Ok(())
    }

    async fn place(&self, draft: &mut Draft, at: &Place) -> Result<String> {
        if let Some(before) = self.behind.get(at) {
            return Ok(draft.place_after(Some(before)));
        }
        let before = match at {
            Place::Top => None,
            Place::End => draft.last_place().map(str::to_owned),
            Place::Behind(number) => Some(self.line(draft, *number)?.place.clone()),
            Place::Under(name) => {
                let name = name.trim_start_matches('#').trim();
                let seen = draft.lines.iter().filter(|line| self.is_visible(line) || draft.is_new(line));
                match end_of_section(seen, name).map(str::to_owned) {
                    Some(place) => Some(place),
                    None => {
                        let place = draft.place_after(draft.last_place());
                        let text = format!("## {name}");
                        let gap = !draft.lines.is_empty();
                        let heading = NewLine { text, gap, private: self.write.private, ..NewLine::default() };
                        draft.add(place.clone(), heading).await?;
                        Some(place)
                    }
                }
            }
        };
        Ok(draft.place_after(before.as_deref()))
    }

    fn line<'d>(&self, draft: &'d Draft, number: u32) -> Result<&'d Line> {
        let line = draft.lines.iter().find(|line| line.number == number as i32 && !line.about);
        let line = line.filter(|line| self.is_visible(line) || draft.is_new(line));
        line.ok_or_else(|| refused(format!("There is no line {number} any more. Read the page again")))
    }

    /// One that something can contradict.
    fn other<'d>(&self, draft: &'d Draft, other: &Other) -> Result<&'d Line> {
        let line = match other {
            Other::Number(number) => self.line(draft, *number).map_err(|_| {
                refused(format!(
                    "There is no line {number} that against could mean. Name the line that says something else by all of its \
                     words"
                ))
            })?,
            Other::Words(words) => self.same(draft, words).ok_or_else(|| {
                refused(format!(
                    "No line says “{}”. In against, name the line that says something else by its number, or by all of its \
                     words",
                    begin(words)
                ))
            })?,
        };
        match heading(&line.text) {
            None => Ok(line),
            Some(_) => Err(refused(format!(
                "Line {} is only the heading “{}”. In against, name the line under it that says something else",
                line.number,
                begin(&line.text)
            ))),
        }
    }

    /// One that the keeper may change.
    fn own_line<'d>(&self, draft: &'d Draft, number: u32, cites: &[Cite]) -> Result<&'d Line> {
        let line = self.line(draft, number)?;
        self.may_change(line, &format!("Line {number}"), cites)?;
        Ok(line)
    }

    /// Whether a person wrote it who has not said anything else since.
    fn is_theirs(&self, line: &Line, cites: &[Cite]) -> bool {
        line.by_person.is_some() && !self.said_since(line, cites).any(|source| source.said_by == line.by_person)
    }

    /// The memos among these of what somebody said after the line was written.
    fn said_since(&self, line: &Line, cites: &[Cite]) -> impl Iterator<Item = &Source> {
        let named = self.known.iter().filter(|(evidence, _)| cites.iter().any(|cite| cite.evidence == *evidence));
        let sources = named.filter_map(|(_, known)| Some(&known.as_ref().ok()?.source));
        sources.filter(|source| {
            source.kind == "memo" && source.said_at.is_some_and(|at| at.to_jiff() > line.made_at.to_jiff())
        })
    }

    /// The line of a person that this one contradicts, as long as nobody has decided and nothing else says the same.
    fn undecided<'d>(&self, draft: &'d Draft, line: &Line, cites: &[Cite]) -> Option<&'d Line> {
        let other = draft.lines.iter().find(|other| Some(other.id) == line.against && other.by_person.is_some())?;
        let says_the_same = |same: &Line| same.id != line.id && same.against == line.against;
        let is_decided = self.said_since(line, cites).next().is_some() || draft.lines.iter().any(says_the_same);
        (!is_decided && self.is_visible(other)).then_some(other)
    }

    fn may_change(&self, line: &Line, what: &str, cites: &[Cite]) -> Result<()> {
        if self.is_theirs(line, cites) {
            return Err(refused(format!(
                "{what} is by {name}. Only a memo of what {name} said later can change that. If something else says \
                 otherwise, add a line against it",
                name = line.by_name
            )));
        }
        // Others would see that something is different, and what is not there any more. Whoever wants the AI to do something
        // else from now on wants that everywhere.
        let wants_it = self.applies_to.is_some() && !cites.is_empty();
        if self.write.private && !line.private && !wants_it {
            return Err(refused(format!("{what} is not private, and this conversation is. Add a line instead")));
        }
        Ok(())
    }

    /// The line that says this already. Below the top level, headings such as “2026” may well be there more than once.
    fn same<'d>(&self, draft: &'d Draft, text: &str) -> Option<&'d Line> {
        const LOWEST: usize = 2;
        if !text.contains(char::is_alphanumeric) || heading(text).is_some_and(|level| level > LOWEST) {
            return None;
        }
        let known = |text: &str| known_as(text.trim_end().trim_end_matches('.'));
        let mut lines = draft.lines.iter().filter(|line| !line.about && (self.is_visible(line) || draft.is_new(line)));
        lines.find(|line| known(&line.text) == known(text))
    }

    /// Where the table ends that stands before this place, if its header has its rule already. A header that was only added
    /// now still needs one.
    fn table_before(&self, draft: &Draft, place: &str) -> Option<String> {
        let is_seen = |line: &&Line| !line.about && line.place.as_str() < place && self.is_visible(line);
        let mut before: Vec<&Line> = draft.lines.iter().filter(is_seen).collect();
        before.sort_by(|a, b| b.place.cmp(&a.place));
        let last = before.first().filter(|line| is_table_row(&line.text) && !draft.is_new(line))?;
        // Where there is space before a row, another table begins.
        let begins = before.iter().position(|line| line.gap || !is_table_row(&line.text)).unwrap_or(before.len() - 1);
        before[..=begins].iter().any(|line| is_table_rule(&line.text)).then(|| last.place.clone())
    }

    /// Where the table ends that this row is in.
    fn end_of_table(&self, draft: &Draft, row: &Line) -> Option<String> {
        let is_seen = |line: &&Line| !line.about && line.place > row.place && self.is_visible(line);
        let mut behind: Vec<&Line> = draft.lines.iter().filter(is_seen).collect();
        behind.sort_by(|a, b| a.place.cmp(&b.place));
        let rest = behind.into_iter().take_while(|line| is_table_row(&line.text) && !line.gap);
        is_table_row(&row.text).then(|| rest.last().unwrap_or(row).place.clone())
    }

    /// Somebody wants to add a line that is there. If they know it from somewhere else, the line rests on that, too.
    async fn say_again(
        &mut self,
        draft: &mut Draft,
        at: &Place,
        line: &Line,
        cites: &[Cite],
        check_on: Option<Date>,
    ) -> Result<Option<i32>> {
        if heading(&line.text).is_some() {
            // What comes next belongs under it.
            let seen = draft.lines.iter().filter(|line| self.is_visible(line) || draft.is_new(line));
            if let Some(end) = end_of_section(seen, heading_text(&line.text)).map(str::to_owned) {
                self.behind.insert(at.clone(), end);
            }
            return Ok(None);
        }
        // Rows that come next belong into the same table.
        if let Some(end) = self.end_of_table(draft, line) {
            self.behind.insert(at.clone(), end);
        }
        let number = line.number;
        let mut all = line.cites.0.clone();
        // One of the family may write a line without a source, and that is theirs.
        if !draft.is_new(line)
            && line.by_person.is_none()
            && line.private == self.write.private
            && let Ok(Rests { cited, private, .. }) = self.rests_on(&line.text, cites)
            && private == line.private
        {
            all.extend(cited.into_iter().filter(|new| line.cites.iter().all(|cite| cite.source != new.source)));
        }
        if all.len() == line.cites.len() {
            self.notes.push(format!("Line {number} says “{}” already, so it was not added again.", begin(&line.text)));
            return Ok(None);
        }
        draft.end(line.id).await?;
        let with_more = NewLine {
            text: line.text.clone(),
            gap: line.gap,
            private: line.private,
            cites: all,
            instead_of: Some(line.id),
            against: line.against,
            check_on: check_on.or(line.check_on.map(|day| day.to_jiff())),
            ..NewLine::default()
        };
        let now = draft.add(line.place.clone(), with_more).await?;
        self.behind.insert(Place::Behind(number as u32), line.place.clone());
        self.notes.push(format!(
            "Line {number} says “{}” already, so it got the new source instead of a second line. It is line {now} now.",
            begin(&line.text)
        ));
        Ok(Some(now))
    }

    /// What a line rests on, if that says so.
    fn rests_on<'s>(&'s self, text: &str, cites: &'s [Cite]) -> Result<Rests<'s>, String> {
        let mut rests = Rests { cited: Vec::new(), grounds: Vec::new(), private: self.write.private };
        for cite in cites {
            let at = self.known.iter().position(|(evidence, _)| *evidence == cite.evidence);
            let at = at.ok_or_else(|| no_source().to_string())?;
            let known = self.known[at].1.as_ref().map_err(String::clone)?;
            if self.applies_to.is_some() && !self.wiki.may_instruct(&known.source) {
                return Err("Only a memo of what they said themselves can be the source of an instruction. If they \
                            haven't said that they want this, ask them"
                    .into());
            }
            rests.private |= known.source.private;
            let on = known.source.said_at.map(|at| self.write.zone.to_datetime(at.to_jiff()).date());
            rests.grounds.push(Ground { says: &known.says, quote: &cite.quote, on });
            rests.cited.push(Cited { source: self.sources[&at], quote: cite.quote.clone(), version: known.version });
        }
        proven(text, &rests.grounds)?;
        Ok(rests)
    }

    fn new_line(&mut self, draft: &Draft, text: &str, cites: &[Cite], before: Option<&Line>) -> Result<NewLine> {
        let text = text.trim_end();
        let is_block = is_code(text) && matches!(text::read(text).as_slice(), [block] if block.text == text);
        if text.trim().is_empty() || (text.contains('\n') && !is_block) {
            return Err(refused("Every step is about one line. Make several steps of it"));
        }
        let is_statement = heading(text).is_none() && text.contains(char::is_alphanumeric);
        let is_note = match &self.applies_to {
            Some(applies_to) if !applies_to.is_only_by_people() => cites.is_empty(),
            _ => false,
        };
        if is_note || (!is_statement && cites.is_empty()) {
            // It holds other lines together and says nothing, or it is what the AI found out about its own work.
            return Ok(NewLine { text: text.into(), private: self.write.private, ..NewLine::default() });
        }
        if let Some(line) = self.same(draft, text).filter(|line| before.is_some_and(|before| before.id != line.id)) {
            return Err(refused(format!("Line {} says that already: “{}”", line.number, begin(text))));
        }
        if self.applies_to.is_none()
            && is_question(text)
            && !cites.iter().any(|cite| cite.quote.contains(QUESTION_MARKS))
        {
            return Err(refused(format!(
                "“{}” is a question, and a page says what is known. Put it into questions instead. If two sources \
                 contradict each other, write what each of them says, one line against the other",
                begin(text)
            )));
        }
        // What the databases say is there to be seen. Only the words around it have to come from somewhere.
        let words = if LiveBlock::read(text).is_some() { String::new() } else { without_values(text) };
        if cites.is_empty() && has_data(text) {
            if words.contains(char::is_numeric) {
                let why = "The number beside the value needs a source, or it belongs into the query as well";
                return Err(refused(format!("“{}”: {why}", begin(text))));
            }
            return Ok(NewLine { text: text.into(), private: self.write.private, ..NewLine::default() });
        }
        let rests = self.rests_on(&words, cites).map_err(|why| refused(format!("“{}”: {why}", begin(text))))?;
        let Rests { cited, grounds, private } = rests;
        let doubts = grounds.iter().zip(&cited).filter_map(|(ground, cite)| {
            let found = doubt(text, ground)?;
            // Whoever words the line anew has heard of it.
            let is_known = before.is_some_and(|before| {
                before.cites.iter().any(|earlier| earlier.source == cite.source)
                    && doubt(&before.text, ground).as_ref() == Some(&found)
            });
            (!is_known).then_some(found)
        });
        let doubt = doubts.map(|Doubt { word, sentence }| {
            let end = sentence.char_indices().nth(LONGEST_REMINDER).map_or(sentence.len(), |(at, _)| at);
            format!(
                "“{}” is written. Its source says there: “{}”. If “{word}” changes what the line says, replace the line. \
                 If not, leave it.",
                begin(text),
                &sentence[..end]
            )
        });
        let doubt = doubt.take(1).collect::<Vec<_>>();
        self.notes.extend(doubt);
        Ok(NewLine { text: text.into(), private, cites: cited, ..NewLine::default() })
    }

    fn is_visible(&self, line: &Line) -> bool {
        self.visible.iter().any(|seen| seen.id == line.id)
    }

    async fn tell(&mut self, draft: &mut Draft, about: &str, cites: &[Cite]) -> Result<()> {
        let about = about.trim();
        let before = draft.about().cloned();
        if let Some(line) = &before {
            if !self.is_visible(line) || line.text == about {
                return Ok(());
            }
            self.may_change(line, "What the page is about", cites)?;
        }
        let line = if cites.is_empty() {
            if !self.wrong.is_empty() {
                // Whether the lines say so shows once they are right themselves.
                return Ok(());
            }
            self.sums_up(draft, about)?
        } else {
            self.new_line(draft, about, cites, before.as_ref())?
        };
        if let Some(before) = &before {
            draft.end(before.id).await?;
        }
        let line = NewLine { about: true, instead_of: before.map(|before| before.id), ..line };
        draft.add("U".into(), line).await?;
        Ok(())
    }

    /// A sentence about the whole page, which says no more than the lines do. If one of their sources is taken away, so is
    /// the sentence, because nobody knows what of it came from there.
    fn sums_up(&self, draft: &Draft, about: &str) -> Result<NewLine> {
        let says_something = |line: &&Line| line.text.chars().filter(|letter| letter.is_alphanumeric()).count() > 2;
        let lines = draft.lines.iter().filter(|line| !line.about && !line.cites.is_empty()).filter(says_something);
        let lines: Vec<&Line> = lines.filter(|line| self.is_visible(line) || draft.is_new(line)).collect();
        let grounds: Vec<Ground> =
            lines.iter().map(|line| Ground { says: &line.text, quote: &line.text, on: None }).collect();
        if about.contains('\n') || has_data(about) {
            return Err(refused("What the page is about has to be one line of words"));
        }
        if self.applies_to.is_some() {
            // When to read it is up to the AI.
            return Ok(NewLine { text: about.into(), private: self.write.private, ..NewLine::default() });
        }
        proven(about, &grounds).map_err(|why| refused(format!("“{}”: {why}", begin(about))))?;
        let mut cites: Vec<Cited> = Vec::new();
        for cite in lines.iter().flat_map(|line| line.cites.iter()) {
            if cites.iter().all(|known| known.source != cite.source) {
                cites.push(cite.clone());
            }
        }
        let private = self.write.private || lines.iter().any(|line| line.private);
        Ok(NewLine { text: about.into(), private, cites, ..NewLine::default() })
    }
}

/// See [`Pen::rests_on`].
struct Rests<'a> {
    cited: Vec<Cited>,
    grounds: Vec<Ground<'a>>,
    private: bool,
}

/// The folder and the name of a page that came as one, as in `House/The cabin`. That is what is meant if there is such a
/// folder, or if it is named besides. Otherwise the name has a slash of its own, as in `AC/DC`.
fn apart<'a>(path: &'a str, folder: Option<&'a str>, folders: &'a BTreeSet<String>) -> (Option<&'a str>, &'a str) {
    let split = path.rsplit_once('/').and_then(|(before, name)| {
        let mut there = folder.into_iter().chain(folders.iter().map(String::as_str));
        Some((there.find(|there| is_the_end_of(there, before))?, name))
    });
    match split {
        Some((there, name)) => (folder.or(Some(there)), name),
        None => (folder, path),
    }
}

/// Whether a line on a page with instructions is what people want, and not what the AI noted itself.
fn is_wanted(line: &Line) -> bool {
    line.by_person.is_some() || !line.cites.is_empty()
}

/// What stands on the outside of a page after this.
fn covered(before: &Cover, write: &Write, applies_to: Option<&AppliesTo>) -> Cover {
    let or = |new: &Option<String>, before: &String| new.as_ref().unwrap_or(before).clone();
    let cover = Cover::new(&or(&write.folder, &before.folder), &or(&write.name, &before.name));
    cover.with(write.always.unwrap_or(before.always), applies_to)
}

/// Instructions can be long, such as the steps of some work with a script. They come as one text.
fn line_by_line(steps: Vec<Step>) -> Vec<Step> {
    let mut all = Vec::new();
    for step in steps {
        match step {
            Step::Add { at, text, gap, cites, against, check_on } => {
                for (n, line) in text::read(&text).into_iter().enumerate() {
                    all.push(Step::Add {
                        at: at.clone(),
                        text: line.text,
                        gap: if n == 0 { gap } else { line.gap },
                        cites: cites.clone(),
                        against: against.clone(),
                        check_on,
                    });
                }
            }
            Step::Replace { number, text, cites, check_on } => {
                let mut lines = text::read(&text).into_iter();
                let Some(first) = lines.next() else { continue };
                all.push(Step::Replace { number, text: first.text, cites: cites.clone(), check_on });
                all.extend(lines.map(|line| Step::Add {
                    at: Place::Behind(number),
                    text: line.text,
                    gap: line.gap,
                    cites: cites.clone(),
                    against: None,
                    check_on,
                }));
            }
            other => all.push(other),
        }
    }
    all
}

/// Enough of a line to know which one it is.
fn begin(text: &str) -> &str {
    text.char_indices().nth(40).map_or(text, |(at, _)| &text[..at])
}

fn is_table_row(line: &str) -> bool {
    line.starts_with('|')
}

/// The row under the header of a table, such as `|---|:-:|`.
fn is_table_rule(line: &str) -> bool {
    is_table_row(line) && line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

const QUESTION_MARKS: [char; 3] = ['?', '？', '؟'];

/// Whether a line asks something, also with signs around it, as in `*Which one?*`.
fn is_question(line: &str) -> bool {
    let end = line.trim_end_matches(|sign| !char::is_alphanumeric(sign) && !QUESTION_MARKS.contains(&sign));
    end.ends_with(QUESTION_MARKS) && !is_table_row(line)
}

/// What a heading says, without the signs before it.
fn heading_text(line: &str) -> &str {
    line.trim_start_matches('#').trim()
}

/// Where the last line under a heading stands.
fn end_of_section<'a>(lines: impl Iterator<Item = &'a Line>, name: &str) -> Option<&'a str> {
    let mut lines: Vec<&Line> = lines.filter(|line| !line.about).collect();
    lines.sort_by(|a, b| a.place.cmp(&b.place));
    let is_it = |line: &&Line| heading(&line.text).is_some() && known_as(heading_text(&line.text)) == known_as(name);
    let first = lines.iter().position(|line| is_it(line))?;
    let level = heading(&lines[first].text);
    let is_inside = |line: &&&Line| heading(&line.text).is_none_or(|other| Some(other) > level);
    let last = lines[first + 1..].iter().take_while(is_inside).last();
    Some(&last.unwrap_or(&lines[first]).place)
}
