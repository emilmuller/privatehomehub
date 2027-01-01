//! Pages that say what the AI should do, instead of what is known.
//!
//! They are pages like any others: people read and change them, every version is kept, and whoever sees a page is up to the
//! wiki that it is in. What is different is what a line can rest on. The AI does what is on them, so nobody may get a line
//! there who could not tell it to do that themselves.
//!
//! - **Only people give instructions.** A line is written by a person, or rests on a memo of what one of them said. In
//!   somebody's own wiki, that is only this person. A letter, a file, a web page and a guest cannot be a source, whoever
//!   asks for it. That is looked at when a line is written, and once more when the AI gets it.
//! - **The AI notes what it finds out about its work.** Such a line has no source, and the AI hears apart from the rest that
//!   nobody has asked for it. Pages about somebody's mail and projects have no such lines, see
//!   [`AppliesTo::is_only_by_people`].
//!
//! Some of it has to happen by itself, such as at a time. The AI finds out which lines those are ([`Wiki::orders_of`]) and
//! makes a task for each. The line and its task are the same thing, so what changes one of them changes the other.

use std::collections::{HashMap, HashSet};

use futures::future::{BoxFuture, join_all};
use hub_index::Audience;
use hub_protocol::wiki::{AppliesTo, Instruction, Topic, WikiCard, WikiPage, WikiTopic};
use uuid::Uuid;

use crate::{
    MEMOS, Person, Result, Wiki, WikiError, Wikis,
    edit::{Draft, NewLine, Why},
    mind::in_one_text,
    page::{Cited, Cover, Line, PAGE, PageRow, Seen, Sight, Source, without_empty_headings},
    person::again,
    refused, sources,
    text::{Written, heading, is_code, marker, plain, read},
};

/// Where a new page with instructions goes, if nobody says anything else.
pub const FOLDER: &str = "Instructions";
/// The same for what the AI found out about using something. People find that among the pages with what is known.
const FOLDER_OF_USED: &str = "Websites and tables";
/// What applies to everything is there, unless somebody makes another page for it.
const GENERAL: &str = "General";

/// If two begin the same page at once, the second one finds it when it looks again.
const TRIES: usize = 5;

/// So many bytes of what a thing is called go into the name of its page. That leaves room for a word more.
const LONGEST: usize = 100;

/// Why a page went together with the thing that it was about.
const NOTHING_LEFT: &str = "There is nothing left that it applies to";

/// The folder of a new page that applies to this.
pub fn folder_for(applies_to: &AppliesTo) -> &'static str {
    match applies_to {
        AppliesTo::Topic(topic) if topic.is_used() => FOLDER_OF_USED,
        _ => FOLDER,
    }
}

/// A part of the hub that people can give instructions for.
pub trait Topics: Send + Sync {
    /// Those of one person, in the order in which they choose between them. `user` is their account.
    fn topics(&self, user: Uuid, person: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<WikiTopic>>>;
}

/// What a page tells the AI to do.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub card: WikiCard,
    pub version: u32,
    /// What people want.
    pub asked: String,
    /// What the AI found out itself.
    pub noted: String,
}

/// How a line came to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Ended {
    /// The change in Activity. None if that has none, such as when somebody undoes another one.
    pub change: Option<Uuid>,
    pub is_assistant: bool,
}

/// A page on which somebody has written what they want.
#[derive(Debug, Clone, PartialEq)]
pub struct Orders {
    pub page: Uuid,
    pub name: String,
    pub applies_to: AppliesTo,
    /// All of its lines, because one can mean something else without those above it.
    pub lines: Vec<Order>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub line: u32,
    /// What it was called on the page before somebody changed its words, put it elsewhere, or deleted it for a while.
    pub before: Vec<u32>,
    /// In their words, without any signs.
    pub text: String,
    /// It only says what the lines below it are about.
    pub is_heading: bool,
    /// Whether it says what this person wants, and they wrote it themselves.
    pub is_own: bool,
    /// Whether only a private conversation may know it.
    pub private: bool,
}

impl Wikis {
    /// From now on, people can give instructions for these as well.
    pub fn add_topics(&self, topics: std::sync::Arc<dyn Topics>) {
        self.0.topics.write().push(topics);
    }

    /// Everything that this person can give instructions for.
    pub async fn topics(&self, user: Uuid, person: Uuid) -> Vec<WikiTopic> {
        let parts = self.0.topics.read().clone();
        let topics = join_all(parts.iter().map(|part| part.topics(user, person))).await;
        let there = topics.into_iter().filter_map(|topics| {
            topics.inspect_err(|error| tracing::error!("Some topics for instructions are missing: {error:#}")).ok()
        });
        there.flatten().collect()
    }
}

impl Wiki {
    /// Whether the AI does what this source says. Only what people say whose AI it is, and never what comes from elsewhere.
    pub(crate) fn may_instruct(&self, source: &Source) -> bool {
        matches!(source.kind.as_str(), "memo" | "hand" | "shared")
            && !source.outside
            && source.said_by.is_some_and(|by| self.is_one_of_its_people(by))
    }

    fn is_one_of_its_people(&self, account: Uuid) -> bool {
        self.is_shared || self.audience == Audience::Own(account)
    }

    /// What the AI should do about any of these. The pages come in the order of `about`.
    pub async fn instructions(&self, about: &[AppliesTo], sight: Sight) -> Result<Vec<Told>> {
        self.instructions_but(about, sight, &HashSet::new()).await
    }

    /// The same without some lines, such as those that a task takes care of.
    pub async fn instructions_but(
        &self,
        about: &[AppliesTo],
        sight: Sight,
        but: &HashSet<Instruction>,
    ) -> Result<Vec<Told>> {
        let words: Vec<String> = about.iter().map(AppliesTo::to_string).collect();
        let query = format!(
            "select {PAGE} from pages where gone_at is null and applies_to = any($1)
             order by array_position($1, applies_to), lower(folder), known_as"
        );
        let rows: Vec<PageRow> = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(words).fetch_all(&self.pool).await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let mut lines = self.lines_on(&ids).await?;
        lines.retain(|line| !but.contains(&Instruction { page: line.page, line: line.number as u32 }));
        let seen = self.seen(lines, sight, false).await?;
        let told = rows.iter().map(|row| self.told(row, &seen));
        Ok(told.filter(|told| !told.asked.is_empty() || !told.noted.is_empty()).collect())
    }

    /// The pages on which this person has written what they want, apart from how the AI does something when it does it.
    pub async fn orders_of(&self, user: Uuid) -> Result<Vec<Orders>> {
        if !self.is_one_of_its_people(user) {
            return Ok(Vec::new());
        }
        let query = format!(
            "select {PAGE} from pages where gone_at is null and applies_to is not null
                 and exists (select from lines where page = pages.id and gone_in is null and by_person = $1)
             order by id"
        );
        let rows: Vec<PageRow> = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(user).fetch_all(&self.pool).await?;
        let rows = rows.into_iter().filter_map(|row| Some((row.cover.applies_to()?, row)));
        let rows: Vec<(AppliesTo, PageRow)> = rows.filter(|(applies_to, _)| applies_to.is_instruction()).collect();
        let ids: Vec<Uuid> = rows.iter().map(|(_, row)| row.id).collect();
        let seen = self.seen(self.lines_on(&ids).await?, Sight::All, false).await?;
        let earlier: Vec<(Uuid, i32, Option<Uuid>)> =
            sqlx::query_as("select id, number, instead_of from lines where page = any($1)")
                .bind(&ids)
                .fetch_all(&self.pool)
                .await?;
        let earlier: HashMap<Uuid, (u32, Option<Uuid>)> =
            earlier.into_iter().map(|(id, number, before)| (id, (number as u32, before))).collect();
        let before = |line: &Line| {
            // A line is always newer than the one it stands for, so this ends.
            let all = std::iter::successors(earlier.get(&line.id), |(_, before)| earlier.get(&(*before)?));
            all.skip(1).map(|(number, _)| *number).collect()
        };
        let order = |line: &Line| Order {
            line: line.number as u32,
            before: before(line),
            text: plain(&line.text),
            is_heading: heading(&line.text).is_some(),
            is_own: line.by_person == Some(user)
                && heading(&line.text).is_none()
                && !is_code(&line.text)
                && line.text.contains(char::is_alphanumeric),
            private: line.private,
        };
        let orders = rows.into_iter().map(|(applies_to, row)| Orders {
            page: row.id,
            applies_to,
            lines: seen.lines.iter().filter(|line| line.page == row.id && !line.about).map(order).collect(),
            name: row.cover.name,
        });
        Ok(orders.collect())
    }

    /// Who ended a line, and with which change in Activity. Nothing if it is still there.
    pub async fn who_ended(&self, line: Instruction) -> Result<Option<Ended>> {
        // Whoever does something again that was undone makes the same change once more.
        let query = "select coalesce(e.change, again.change) as change, e.is_assistant
            from lines l
            join edits e on e.page = l.page and e.version = l.gone_in
            left join edits again on again.page = e.page and again.redone_in = e.version
            where l.page = $1 and l.number = $2 limit 1";
        let ended = sqlx::query_as(query).bind(line.page).bind(line.line as i32);
        Ok(ended.fetch_optional(&self.pool).await?)
    }

    /// The page about a topic, as somebody reads it.
    pub async fn page_about(&self, applies_to: &AppliesTo, sight: Sight) -> Result<WikiPage> {
        let row = self.row_about(applies_to).await?.ok_or(WikiError::NotFound)?;
        self.page(row.id, None, sight).await
    }

    /// Everything of this part that there is a page about, such as all websites that the AI knows its way around.
    pub async fn topics_with_a_page(&self, part: &Topic) -> Result<Vec<Topic>> {
        let query = "select distinct applies_to from pages where gone_at is null and starts_with(applies_to, $1)";
        let words: Vec<String> =
            sqlx::query_scalar(query).bind(format!("{}/", part.part)).fetch_all(&self.pool).await?;
        Ok(words.into_iter().filter_map(|word| Topic::try_from(word).ok()).collect())
    }

    fn told(&self, row: &PageRow, seen: &Seen) -> Told {
        let lines = seen.lines.iter().filter(|line| line.page == row.id);
        let about = lines.clone().find(|line| line.about).map(|line| line.text.clone()).unwrap_or_default();
        let (mut asked, mut noted) = (Vec::new(), Vec::new());
        let mut was_asked = true;
        for line in lines.filter(|line| !line.about) {
            if heading(&line.text).is_some() {
                asked.push(line.clone());
                noted.push(line.clone());
                continue;
            }
            let is_noted = line.by_person.is_none() && line.cites.is_empty();
            // What only holds other lines together, such as the rule of a table, belongs to the line before it.
            if !is_noted || line.text.contains(char::is_alphanumeric) {
                was_asked = !is_noted;
            }
            if !was_asked {
                noted.push(line.clone());
            } else if is_noted || self.is_asked(line, seen) {
                asked.push(line.clone());
            }
        }
        let in_one_text = |lines: Vec<Line>| in_one_text(&without_empty_headings(lines));
        Told {
            card: WikiCard { about, ..self.empty_card(row) },
            version: row.version as u32,
            asked: in_one_text(asked),
            noted: in_one_text(noted),
        }
    }

    /// Whether somebody wants this who can tell the AI what to do. A page can have said what is known before.
    fn is_asked(&self, line: &Line, seen: &Seen) -> bool {
        match line.by_person {
            Some(by) => self.is_one_of_its_people(by),
            None => {
                line.cites.iter().all(|cite| seen.sources.get(&cite.source).is_some_and(|it| self.may_instruct(it)))
            }
        }
    }

    /// The page that new instructions go to. What somebody else has written stays as it came.
    async fn row_about(&self, applies_to: &AppliesTo) -> Result<Option<PageRow>> {
        let query = format!(
            "select {PAGE} from pages where gone_at is null and applies_to = $1 and origin is null
             order by known_as = $2 desc, made_at limit 1"
        );
        let row = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(applies_to.to_string()).bind(GENERAL.to_lowercase());
        Ok(row.fetch_optional(&self.pool).await?)
    }

    /// Adds something that this person wants from now on, in their own words. The page is made if there is none yet.
    pub async fn instruct(&self, who: &Person, applies_to: &AppliesTo, words: &str) -> Result<Instruction> {
        self.add_instruction(who, applies_to, &in_one_line(words), None).await
    }

    /// The same for everything that they wrote about it at once, with its lists and headings.
    pub async fn instruct_at_length(&self, who: &Person, applies_to: &AppliesTo, text: &str) -> Result<Instruction> {
        self.add_instruction(who, applies_to, &read(text), None).await
    }

    /// The same for something that they said to the AI, in the words of the AI. `memo` is where this wiki has kept what they
    /// said. If they take that back, the instruction goes as well.
    pub async fn instruct_as_said(&self, applies_to: &AppliesTo, words: &str, memo: Uuid) -> Result<Instruction> {
        let said = self.memo_rows(Some(&[memo])).await?.pop().ok_or(WikiError::NotFound)?;
        let Some(who) = said.said_by.filter(|_| self.may_instruct(&said)) else {
            return Err(refused("Only someone whose assistant you are can tell you what to do"));
        };
        let who = Person { id: who, name: said.said_by_name.clone() };
        let instruction = self.add_instruction(&who, applies_to, &in_one_line(words), Some(&said)).await?;
        // The page has it, so nobody has to look for another place for it, and it is no memory besides.
        self.worked_in(&[memo]).await?;
        self.all.changed(self.audience, MEMOS, [memo]);
        Ok(instruction)
    }

    async fn add_instruction(
        &self,
        who: &Person,
        applies_to: &AppliesTo,
        lines: &[Written],
        said: Option<&Source>,
    ) -> Result<Instruction> {
        let [first, ..] = lines else { return Err(refused("Enter an instruction")) };
        let mut tries = 1..=TRIES;
        loop {
            let is_last = tries.next().is_none_or(|now| now == TRIES);
            let mut draft = match self.draft_about(who, applies_to).await {
                Err(WikiError::NotFound | WikiError::Refused(_)) if !is_last => continue,
                draft => draft?,
            };
            let is_there = |new: &Written| draft.lines.iter().find(|line| line.text == new.text && !line.about);
            if let Some(same) = is_there(first).filter(|_| lines.iter().all(|new| is_there(new).is_some())) {
                return Ok(Instruction { page: draft.page.id, line: same.number as u32 });
            }
            let line = match said {
                Some(said) => NewLine {
                    private: said.private,
                    cites: vec![Cited { source: said.id, quote: said.quote.clone(), version: None }],
                    ..NewLine::default()
                },
                None => {
                    let hand = sources::add(&mut draft.tx, &sources::by_hand(who, false)).await?;
                    let cites = vec![Cited { source: hand, quote: String::new(), version: None }];
                    NewLine { by: Some(who.clone()), cites, ..NewLine::default() }
                }
            };
            let private = line.private;
            let (page, mut number) = (draft.page.id, None);
            for Written { text, gap, .. } in lines {
                let place = draft.place_after(draft.last_place());
                let new = draft.add(place, NewLine { text: text.clone(), gap: *gap, ..line.clone() }).await?;
                number.get_or_insert(new as u32);
            }
            let line = number.unwrap_or_default();
            let sources = said.map(|said| said.id);
            let why = Why { says: "Added an instruction", private, sources: sources.as_slice(), ..Why::default() };
            draft.finish(self, said.is_none().then_some(who), why).await?;
            return Ok(Instruction { page, line });
        }
    }

    async fn draft_about(&self, who: &Person, applies_to: &AppliesTo) -> Result<Draft> {
        if let Some(row) = self.row_about(applies_to).await? {
            return Draft::of(&self.pool, row.id).await;
        }
        let name = match applies_to {
            AppliesTo::Everything => GENERAL.to_owned(),
            AppliesTo::WhenItFits | AppliesTo::WhenAsked | AppliesTo::Never => {
                return Err(refused("Give the skill a name first"));
            }
            AppliesTo::Topic(topic) => self.name_of(who.id, topic).await?,
        };
        let name = as_a_name(&name);
        let cover = |name: &str| Cover::new(folder_for(applies_to), name).with(false, Some(applies_to));
        match Draft::new(&self.pool, &cover(&name), Some(who.id)).await {
            // Another page is called that, and says what is known.
            Err(WikiError::Refused(_)) => {
                Draft::new(&self.pool, &cover(&format!("{name} ({})", FOLDER.to_lowercase())), Some(who.id)).await
            }
            draft => draft,
        }
    }

    async fn name_of(&self, user: Uuid, topic: &Topic) -> Result<String> {
        if let Some(name) = topic.name() {
            return Ok(name);
        }
        let topics = self.all.topics(user, self.person.unwrap_or_default()).await;
        let known = topics.into_iter().find(|known| known.applies_to == AppliesTo::Topic(topic.clone()));
        known.map(|known| known.name).ok_or(WikiError::NotFound)
    }

    /// Puts other words into a line that this person has written. Nothing if it is not there any more.
    pub async fn reword(&self, who: &Person, instruction: Instruction, words: &str) -> Result<Option<Instruction>> {
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            return Err(refused("Enter an instruction"));
        }
        let mut draft = Draft::of(&self.pool, instruction.page).await?;
        let is_it = |line: &&Line| line.number as u32 == instruction.line && !line.about;
        let line = draft.lines.iter().find(is_it).filter(|line| line.by_person == Some(who.id)).cloned();
        let Some(line) = line else { return Ok(None) };
        let text = format!("{}{words}", marker(&line.text));
        if text == line.text {
            return Ok(Some(instruction));
        }
        let private = line.private;
        draft.end(line.id).await?;
        let number = draft.add(line.place.clone(), NewLine { text, ..again(&line) }).await?;
        let why = Why { says: "Changed an instruction", private, ..Why::default() };
        draft.finish(self, Some(who), why).await?;
        Ok(Some(Instruction { line: number as u32, ..instruction }))
    }

    /// Takes back what this person has asked for. If nothing else is on the page, it goes as well.
    pub async fn withdraw(&self, who: &Person, instruction: Instruction) -> Result<()> {
        let mut draft = Draft::of(&self.pool, instruction.page).await?;
        let is_it = |line: &&Line| line.number as u32 == instruction.line && !line.about;
        let line = draft.lines.iter().find(is_it).filter(|line| line.by_person == Some(who.id));
        let Some(line) = line.map(|line| line.id) else { return Ok(()) };
        draft.end(line).await?;
        if !draft.lines.iter().any(|line| !line.about && heading(&line.text).is_none()) {
            draft.end_all().await?;
        }
        draft.finish(self, Some(who), Why { says: "Removed an instruction", ..Why::default() }).await?;
        Ok(())
    }

    /// There is no such thing any more, such as a project. Whoever wants the page back finds it among the changes.
    pub async fn drop_topic(&self, topic: &Topic) -> Result<()> {
        let Some(row) = self.row_about(&topic.clone().into()).await? else { return Ok(()) };
        let mut draft = Draft::of(&self.pool, row.id).await?;
        draft.end_all().await?;
        draft.finish(self, None, Why { says: NOTHING_LEFT, ..Why::default() }).await?;
        Ok(())
    }

    /// It is there again, and so is the page that went with it.
    pub async fn restore_topic(&self, who: &Person, topic: &Topic) -> Result<()> {
        let applies_to = AppliesTo::from(topic.clone());
        if self.row_about(&applies_to).await?.is_some() {
            return Ok(());
        }
        let query = "select p.id, p.version from pages p join edits e on e.page = p.id and e.version = p.version
                     where p.gone_at is not null and p.applies_to = $1 and e.why = $2 order by p.gone_at desc limit 1";
        let gone: Option<(Uuid, i32)> =
            sqlx::query_as(query).bind(applies_to.to_string()).bind(NOTHING_LEFT).fetch_optional(&self.pool).await?;
        if let Some((page, version)) = gone {
            self.go_back(who, page, version as u32 - 1).await?;
        }
        Ok(())
    }

    /// It is called something else from now on. A page that somebody has renamed keeps its name.
    pub async fn rename_topic(&self, who: &Person, topic: &Topic, before: &str, name: &str) -> Result<()> {
        let Some(row) = self.row_about(&topic.clone().into()).await? else { return Ok(()) };
        let mut draft = Draft::of(&self.pool, row.id).await?;
        let mut cover = draft.page.cover.clone();
        if cover.name != as_a_name(before) {
            return Ok(());
        }
        cover.name = as_a_name(name);
        match draft.cover_with(cover).await {
            // Another page is called that.
            Err(WikiError::Refused(_)) => return Ok(()),
            renamed => renamed?,
        }
        if !draft.is_changed() {
            return Ok(());
        }
        draft.finish(self, Some(who), Why { says: "Renamed", ..Why::default() }).await?;
        Ok(())
    }
}

fn in_one_line(words: &str) -> Vec<Written> {
    let text = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() { Vec::new() } else { vec![Written { text, ..Written::default() }] }
}

/// What a thing is called can be longer than the name of a page, and have signs that a link to it can't.
fn as_a_name(name: &str) -> String {
    let name = name.replace(['[', ']', '|'], " ");
    let end = name.char_indices().map(|(at, letter)| at + letter.len_utf8()).take_while(|end| *end <= LONGEST).last();
    name[..end.unwrap_or_default()].split_whitespace().collect::<Vec<_>>().join(" ")
}
