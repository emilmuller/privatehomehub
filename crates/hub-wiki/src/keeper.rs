//! What the AI can do with the pages. It keeps them in order for everybody, and nobody has to trust it for that: each line
//! needs the words of a source, and what people wrote themselves stays as it is.

use std::collections::{HashMap, HashSet};

use hub_index::{Audience, Key, OUTSIDE, is_private};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use uuid::Uuid;

use crate::{
    MEMOS, PAGES, Result, Wiki, WikiError,
    check::{Ground, doubt, proven},
    edit::{Draft, NewLine, Why},
    page::{Cited, Line, Sight, Source, sources_by_id, text_of},
    refused, sources,
    text::heading,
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
}

/// One change to one line.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Add {
        /// Behind the line with this number, at the end if there is none, and in front of everything if it is 0.
        after: Option<u32>,
        text: String,
        /// There is an empty line before it.
        gap: bool,
        cites: Vec<Cite>,
        /// The line that says something else. A person decides then.
        against: Option<u32>,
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
}

/// What is done to a page in one go. If one thing of it is not possible, nothing is done.
#[derive(Debug, Clone, PartialEq)]
pub struct Write {
    /// Nothing for a new one.
    pub page: Option<Uuid>,
    /// Nothing leaves it as it is, for these four.
    pub name: Option<String>,
    pub folder: Option<String>,
    pub always: Option<bool>,
    pub about: Option<(String, Vec<Cite>)>,
    pub steps: Vec<Step>,
    pub why: String,
    /// The AI knows private things while it does this. Nothing of it gets anywhere else.
    pub private: bool,
    /// Where the family is, for the day on which something was said.
    pub zone: TimeZone,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub page: Uuid,
    pub version: u32,
    /// The numbers of the new lines, in the order of the steps.
    pub lines: Vec<u32>,
    /// What it should look at once more.
    pub notes: Vec<String>,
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

/// Parts of the hub that say what the AI wrote or said. If that were a source, it would prove itself right.
const OWN_WORDS: [&str; 3] = [PAGES, "skills", "conversations"];

/// Nobody reads the end of a longer page on the web either.
const LONGEST_WEB_PAGE: usize = 200_000;

/// Something that a line can rest on.
struct Known {
    source: Source,
    /// The wiki has it already. If it is gone by the time somebody writes, it must not come back.
    is_there: bool,
    says: String,
    version: Option<i64>,
}

impl Wiki {
    /// Changes single lines of a page. Whoever gets an error reads there what is wrong, in words for the AI.
    pub async fn write(&self, write: Write) -> Result<Written> {
        if write.private && self.audience == Audience::Home {
            return Err(refused(
                "Everybody reads this wiki, and this conversation is private. Write into the person's own",
            ));
        }
        let sight = if write.private { Sight::All } else { Sight::Open };
        let known = self.look_up(&write, sight).await?;
        let mut draft = match write.page {
            Some(page) => Draft::of(&self.pool, page).await?,
            None => {
                let name = write.name.as_deref().unwrap_or_default();
                let folder = write.folder.as_deref().unwrap_or_default();
                Draft::new(&self.pool, folder, name, write.always.unwrap_or(false)).await?
            }
        };
        // What it cannot see is not there for it.
        let visible = self.seen_by(&mut draft.tx, draft.lines.clone(), sight, false).await?;
        if write.page.is_some() && visible.lines.is_empty() {
            return Err(WikiError::NotFound);
        }
        let mut pen = Pen { visible: visible.lines, write: &write, sources: Vec::new(), known, notes: Vec::new() };
        pen.hold(&mut draft).await?;

        let mut behind: HashMap<u32, String> = HashMap::new();
        let mut lines = Vec::new();
        for step in &write.steps {
            match step {
                Step::Add { after, text, gap, cites, against, check_on } => {
                    let after = after.unwrap_or(u32::MAX);
                    let place = match behind.get(&after) {
                        Some(place) => Some(place.clone()),
                        None => match after {
                            0 => None,
                            u32::MAX => draft.last_place().map(str::to_owned),
                            number => Some(pen.line(&draft, number)?.place.clone()),
                        },
                    };
                    let place = draft.place_after(place.as_deref());
                    behind.insert(after, place.clone());
                    let against = against.map(|number| pen.line(&draft, number)).transpose()?.map(|line| line.id);
                    let line = pen.new_line(&draft, text, cites, None)?;
                    let line = NewLine { gap: *gap, against, check_on: *check_on, ..line };
                    lines.push(draft.add(place, line).await? as u32);
                }
                Step::Replace { number, text, cites, check_on } => {
                    let before = pen.own_line(&draft, *number, cites)?.clone();
                    let line = pen.new_line(&draft, text, cites, Some(&before))?;
                    let line = NewLine {
                        gap: before.gap,
                        instead_of: Some(before.id),
                        against: before.against,
                        check_on: *check_on,
                        ..line
                    };
                    draft.end(before.id).await?;
                    behind.insert(*number, before.place.clone());
                    lines.push(draft.add(before.place, line).await? as u32);
                }
                Step::Remove { number, cites } => {
                    let line = pen.own_line(&draft, *number, cites)?.clone();
                    behind.insert(*number, line.place.clone());
                    draft.end(line.id).await?;
                }
            }
        }
        if let Some((about, cites)) = &write.about {
            pen.tell(&mut draft, about, cites).await?;
        }
        if write.page.is_some() {
            draft.move_to(write.folder.as_deref(), write.name.as_deref(), write.always).await?;
        }
        if draft.about().is_none() && !draft.lines.is_empty() {
            pen.notes.push("The page does not say what it is about".into());
        }
        let (page, notes, sources) = (draft.page.id, pen.notes, pen.sources);
        if draft.lines.is_empty() {
            if write.page.is_none() {
                return Err(refused("A new page needs a line"));
            }
            draft.end_all().await?;
        }
        let why = Why { says: &write.why, private: write.private, sources: &sources };
        let version = draft.finish(self, None, why).await? as u32;
        Ok(Written { page, version, lines, notes })
    }

    /// Everything that the lines are to rest on, as far as it can be seen from here.
    async fn look_up(&self, write: &Write, sight: Sight) -> Result<Vec<(Evidence, Known)>> {
        let about = write.about.iter().flat_map(|(_, cites)| cites);
        let steps = write.steps.iter().flat_map(|step| match step {
            Step::Add { cites, .. } | Step::Replace { cites, .. } | Step::Remove { cites, .. } => cites,
        });
        let mut known: Vec<(Evidence, Known)> = Vec::new();
        for cite in about.chain(steps) {
            if !known.iter().any(|(evidence, _)| *evidence == cite.evidence) {
                known.push((cite.evidence.clone(), self.evidence(&cite.evidence, sight).await?));
            }
        }
        Ok(known)
    }

    async fn evidence(&self, evidence: &Evidence, sight: Sight) -> Result<Known> {
        match evidence {
            Evidence::Source(id) => self.known_source(*id, sight).await,
            // One of the family can be a source for a page of somebody's own, and is a thing like any other then.
            Evidence::Thing(key) if key.source == MEMOS && self.has_source(key.id).await? => {
                self.known_source(key.id, sight).await
            }
            Evidence::Thing(key) if OWN_WORDS.contains(&&*key.source) => Err(refused(
                "Pages, memories and conversations with you are no source, because you wrote them. Name what the page \
                 rests on, or remember what the person said and name that",
            )),
            Evidence::Thing(key) => self.thing(key, sight).await,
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

    /// Whether the wiki knows a source by this id.
    pub async fn has_source(&self, id: Uuid) -> Result<bool> {
        let query = sqlx::query_scalar("select exists (select from sources where id = $1)");
        Ok(query.bind(id).fetch_one(&self.pool).await?)
    }

    async fn known_source(&self, id: Uuid, sight: Sight) -> Result<Known> {
        let source = sources_by_id(&[id], &self.pool).await?.remove(&id);
        let source = source.filter(|source| sight == Sight::All || !source.private).ok_or_else(no_source)?;
        if let Some(key) = source.key() {
            let now = self.thing(&key, sight).await?;
            return Ok(Known { source, is_there: true, ..now });
        }
        let says = match source.kind.as_str() {
            "hand" => {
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
    visible: Vec<Line>,
    write: &'a Write,
    known: Vec<(Evidence, Known)>,
    /// What the wiki calls each of these.
    sources: Vec<Uuid>,
    notes: Vec<String>,
}

impl Pen<'_> {
    async fn hold(&mut self, draft: &mut Draft) -> Result<()> {
        for (_, known) in &self.known {
            self.sources.push(match known.is_there {
                true => known.source.id,
                false => sources::add(&mut draft.tx, &known.source).await?,
            });
        }
        let there: HashSet<Uuid> = sources::hold(&mut draft.tx, &self.sources).await?;
        if self.sources.iter().all(|source| there.contains(source)) { Ok(()) } else { Err(no_source()) }
    }

    fn line<'d>(&self, draft: &'d Draft, number: u32) -> Result<&'d Line> {
        let line = draft.lines.iter().find(|line| line.number == number as i32 && !line.about);
        let line = line.filter(|line| self.is_visible(line) || draft.is_new(line));
        line.ok_or_else(|| refused(format!("There is no line {number} any more. Read the page again")))
    }

    /// One that the keeper may change.
    fn own_line<'d>(&self, draft: &'d Draft, number: u32, cites: &[Cite]) -> Result<&'d Line> {
        let line = self.line(draft, number)?;
        self.may_change(line, &format!("Line {number}"), cites)?;
        Ok(line)
    }

    fn may_change(&self, line: &Line, what: &str, cites: &[Cite]) -> Result<()> {
        // They have said something else since.
        let is_newer = |known: &Known| {
            let source = &known.source;
            let is_later = source.said_at.is_some_and(|at| at.to_jiff() > line.made_at.to_jiff());
            source.kind == "memo" && source.said_by == line.by_person && is_later
        };
        let mut named = self.known.iter().filter(|(evidence, _)| cites.iter().any(|cite| cite.evidence == *evidence));
        if line.by_person.is_some() && !named.any(|(_, known)| is_newer(known)) {
            return Err(refused(format!(
                "{what} is by {name}. Only a memo of what {name} said later can change that. If something else says \
                 otherwise, add a line against it",
                name = line.by_name
            )));
        }
        // Others would see that something is different, and what is not there any more.
        if self.write.private && !line.private {
            return Err(refused(format!("{what} is not private, and this conversation is. Add a line instead")));
        }
        Ok(())
    }

    fn new_line(&mut self, draft: &Draft, text: &str, cites: &[Cite], before: Option<&Line>) -> Result<NewLine> {
        let text = text.trim_end();
        if text.trim().is_empty() || text.contains('\n') {
            return Err(refused("Every step is about one line. Make several steps of it"));
        }
        let same = |line: &&Line| line.text == text && before.is_none_or(|before| before.id != line.id);
        if heading(text).is_none() && text.contains(char::is_alphanumeric) {
            let mut lines = draft.lines.iter().filter(|line| self.is_visible(line) || draft.is_new(line));
            if let Some(line) = lines.find(same) {
                return Err(refused(format!("Line {} says that already", line.number)));
            }
        } else if cites.is_empty() {
            // It holds other lines together and says nothing.
            return Ok(NewLine { text: text.into(), private: self.write.private, ..NewLine::default() });
        }
        let mut new = Vec::new();
        let mut grounds = Vec::new();
        let mut private = self.write.private;
        for cite in cites {
            let at = self.known.iter().position(|(evidence, _)| *evidence == cite.evidence).ok_or_else(no_source)?;
            let known = &self.known[at].1;
            private |= known.source.private;
            let on = known.source.said_at.map(|at| self.write.zone.to_datetime(at.to_jiff()).date());
            grounds.push(Ground { says: &known.says, quote: &cite.quote, on });
            new.push(Cited { source: self.sources[at], quote: cite.quote.clone(), version: known.version });
        }
        let begin = text.char_indices().nth(40).map_or(text, |(at, _)| &text[..at]);
        proven(text, &grounds).map_err(|wrong| refused(format!("“{begin}”: {wrong}")))?;
        self.notes.extend(doubt(text, &grounds).map(|doubt| format!("“{begin}”: {doubt}")));
        Ok(NewLine { text: text.into(), private, cites: new, ..NewLine::default() })
    }

    fn is_visible(&self, line: &Line) -> bool {
        self.visible.iter().any(|seen| seen.id == line.id)
    }

    async fn tell(&mut self, draft: &mut Draft, about: &str, cites: &[Cite]) -> Result<()> {
        let before = draft.about().cloned();
        if let Some(line) = &before {
            if !self.is_visible(line) || line.text == about.trim() {
                return Ok(());
            }
            self.may_change(line, "What the page is about", cites)?;
        }
        let line = self.new_line(draft, about.trim(), cites, before.as_ref())?;
        if let Some(before) = &before {
            draft.end(before.id).await?;
        }
        let line = NewLine { about: true, instead_of: before.map(|before| before.id), ..line };
        draft.add("U".into(), line).await?;
        Ok(())
    }
}
