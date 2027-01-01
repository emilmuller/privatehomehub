//! What the family and each person know, in pages whose every line says where it is known from.

use std::{
    fmt::{Display, Formatter},
    ops::Range,
    str::FromStr,
};

use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{
    Audience, Bytes,
    posts::POSTS,
    wiki_data::{as_plain_code, fence, live_values},
};

/// What the private lines of a page go by in the search and among attachments, because fewer people see them than the rest
/// of the page. A page without any others only goes by this.
pub fn private_lines(page: Uuid) -> Uuid {
    let hash = blake3::derive_key("Private Home Hub: the private lines of a page of the wiki", page.as_bytes());
    let bytes = hash.first_chunk().copied().unwrap_or_default();
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// A page in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiCard {
    pub of: Audience,
    pub id: Uuid,
    /// Such as `House/Kitchen`, or empty.
    pub folder: String,
    pub name: String,
    /// What it is about, in one sentence.
    pub about: String,
    pub changed_at: Timestamp,
    /// Nobody if the keeper did it.
    pub changed_by: Option<String>,
    /// The AI has it in mind in every conversation.
    pub always: bool,
    /// The page says what the AI should do, and when. Otherwise it says what is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_to: Option<AppliesTo>,
    /// How many lines there are.
    pub lines: u32,
    /// How many lines somebody has to decide about, because another one says something else.
    pub open: u32,
}

/// When the AI goes by the instructions on a page.
///
/// It is written as one word, which also works in an address.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum AppliesTo {
    /// Whatever it does.
    Everything,
    /// It knows the name of the page and what that is about, and reads the rest when it does something like that.
    WhenItFits,
    /// It knows the same, and reads the rest when a person asks for it.
    WhenAsked,
    /// It doesn't know the page, until somebody turns it on again.
    Never,
    /// Only for this, and always then.
    Topic(Topic),
}

/// Something that there is a way to go about, such as all mail, one project, one website or one table of a database. It is
/// written as one word, too.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Topic {
    /// Such as `mail`.
    pub part: String,
    /// Which one, if only one is meant: its id, or the name that it goes by. All of them otherwise.
    pub thing: Option<String>,
}

const MAIL: &str = "mail";
const FILES: &str = "files";
const PROJECT: &str = "project";
const AUTOMATIONS: &str = "automations";
const TABLE: &str = "table";
const SITE: &str = "site";
/// Those that go by an id.
const WITH_ID: [&str; 2] = [MAIL, PROJECT];
/// Those that the AI uses for its work.
const USED: [&str; 2] = [TABLE, SITE];
/// The longest name of something, in bytes.
const LONGEST_NAME: usize = 200;
const EVERYTHING: &str = "everything";
const WHEN_IT_FITS: &str = "when_it_fits";
const WHEN_ASKED: &str = "when_asked";
const NEVER: &str = "never";

impl Topic {
    pub fn mail() -> Self {
        Self { part: MAIL.into(), thing: None }
    }

    /// `id` is the one of the mailbox.
    pub fn mail_account(id: Uuid) -> Self {
        Self { part: MAIL.into(), thing: Some(id.to_string()) }
    }

    /// Everything that people at home write for everyone there.
    pub fn posts() -> Self {
        Self { part: POSTS.into(), thing: None }
    }

    /// All that people upload without saying where it belongs.
    pub fn files() -> Self {
        Self::all(FILES)
    }

    /// Everything that the home does by itself, for when the AI writes or changes some of it.
    pub fn automations() -> Self {
        Self::all(AUTOMATIONS)
    }

    pub fn project(id: Uuid) -> Self {
        Self { part: PROJECT.into(), thing: Some(id.to_string()) }
    }

    /// All of one part of what the hub does.
    pub fn all(part: &str) -> Self {
        Self { part: part.into(), thing: None }
    }

    /// A table of the database that belongs to the same people as the wiki.
    pub fn table(name: &str) -> Self {
        Self { part: TABLE.into(), thing: Some(name.into()) }
    }

    /// A website, by the part of its address that somebody owns, such as `helsenorge.no`.
    pub fn site(name: &str) -> Self {
        Self { part: SITE.into(), thing: Some(name.into()) }
    }

    /// What a page about it is called, if its own name says that.
    pub fn name(&self) -> Option<String> {
        match (self.part.as_str(), &self.thing) {
            (TABLE, None) => Some("All tables".into()),
            (SITE, None) => Some("All websites".into()),
            (AUTOMATIONS, None) => Some("Automations".into()),
            (TABLE, Some(name)) => {
                let words = name.replace('_', " ");
                let mut letters = words.chars();
                letters.next().map(|first| first.to_uppercase().chain(letters).collect())
            }
            (SITE, Some(name)) => Some(name.clone()),
            _ => None,
        }
    }

    pub fn as_table(&self) -> Option<&str> {
        self.thing.as_deref().filter(|_| self.part == TABLE)
    }

    /// Whether it is something that the AI uses. Then it notes there how that works, to know it the next time. What should
    /// happen to somebody's mail is for people alone to say.
    pub fn is_used(&self) -> bool {
        USED.contains(&self.part.as_str())
    }

    /// Whether the AI gets the page by itself, because it works in there or uses it, and does not have to look for it.
    pub fn comes_by_itself(&self) -> bool {
        self.part == PROJECT || self.part == AUTOMATIONS || self.is_used()
    }

    /// This one after everything that it is a part of, so what is said about all mail comes before what is said about one
    /// account.
    pub fn with_all_above(&self) -> Vec<Self> {
        let whole = self.thing.as_ref().map(|_| Self { part: self.part.clone(), thing: None });
        whole.into_iter().chain([self.clone()]).collect()
    }
}

impl Display for Topic {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.thing {
            Some(thing) => write!(f, "{}/{thing}", self.part),
            None => f.write_str(&self.part),
        }
    }
}

impl AppliesTo {
    /// Whether the page is a skill: how to do one kind of work, for when it comes to that. Everything else is what people
    /// want.
    pub fn is_skill(&self) -> bool {
        matches!(self, Self::WhenItFits | Self::WhenAsked | Self::Never)
    }

    /// Whether people find the page with the assistant, because it says how that works. What the AI found out about using a
    /// table or a website is knowledge, like the rest of the wiki.
    pub fn tells_the_assistant(&self) -> bool {
        !matches!(self, Self::Topic(topic) if topic.is_used())
    }

    /// Whether it says what people want the AI to do, and not how to do something or what is known.
    pub fn is_instruction(&self) -> bool {
        self.tells_the_assistant() && !self.is_skill()
    }

    /// Whether only people decide what is on the page. Otherwise, the AI also notes there what it found out itself.
    pub fn is_only_by_people(&self) -> bool {
        matches!(self, Self::Topic(topic) if !topic.is_used())
    }
}

impl Display for AppliesTo {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Everything => f.write_str(EVERYTHING),
            Self::WhenItFits => f.write_str(WHEN_IT_FITS),
            Self::WhenAsked => f.write_str(WHEN_ASKED),
            Self::Never => f.write_str(NEVER),
            Self::Topic(topic) => topic.fmt(f),
        }
    }
}

impl From<Topic> for String {
    fn from(topic: Topic) -> Self {
        topic.to_string()
    }
}

impl TryFrom<String> for Topic {
    type Error = String;

    fn try_from(word: String) -> Result<Self, String> {
        match word.parse()? {
            AppliesTo::Topic(topic) => Ok(topic),
            _ => Err(format!("“{word}” is no topic")),
        }
    }
}

impl From<Topic> for AppliesTo {
    fn from(topic: Topic) -> Self {
        Self::Topic(topic)
    }
}

impl From<AppliesTo> for String {
    fn from(applies_to: AppliesTo) -> Self {
        applies_to.to_string()
    }
}

impl TryFrom<String> for AppliesTo {
    type Error = String;

    fn try_from(word: String) -> Result<Self, String> {
        word.parse()
    }
}

impl FromStr for AppliesTo {
    type Err = String;

    fn from_str(word: &str) -> Result<Self, String> {
        let wrong = || format!("Nothing is called “{word}” that instructions can be for");
        let (part, thing) = match word.split_once('/') {
            Some((part, thing)) => (part, Some(thing)),
            None => (word, None),
        };
        let is_name =
            |name: &str| !name.trim().is_empty() && name.len() <= LONGEST_NAME && !name.contains(char::is_control);
        match (part, thing) {
            (EVERYTHING, None) => Ok(Self::Everything),
            (WHEN_IT_FITS, None) => Ok(Self::WhenItFits),
            (WHEN_ASKED, None) => Ok(Self::WhenAsked),
            (NEVER, None) => Ok(Self::Never),
            (EVERYTHING | WHEN_IT_FITS | WHEN_ASKED | NEVER, Some(_)) => Err(wrong()),
            _ if part.is_empty() || !part.bytes().all(|letter| letter.is_ascii_lowercase() || letter == b'_') => {
                Err(wrong())
            }
            (_, Some(thing)) if WITH_ID.contains(&part) && thing.parse::<Uuid>().is_err() => Err(wrong()),
            (_, Some(thing)) if !is_name(thing) => Err(wrong()),
            _ => Ok(Self::Topic(Topic { part: part.into(), thing: thing.map(str::to_owned) })),
        }
    }
}

/// A topic that somebody can choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiTopic {
    pub applies_to: AppliesTo,
    /// Such as `Mail to emil@example.org`. A new page about it is called that.
    pub name: String,
    /// Whose wiki says what to do about it, such as that of the group whose project it is. The AI passes over a page about
    /// it that is in another one.
    pub audience: Audience,
    /// Any other wiki can say something about it as well, for what only the people of that wiki see. So somebody can want
    /// something for their own automations that nobody else has to know.
    #[serde(default)]
    pub is_in_every_wiki: bool,
}

/// One thing that a person wants the AI to do from now on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewInstruction {
    pub of: Audience,
    pub applies_to: AppliesTo,
    /// In their words.
    pub text: String,
}

/// The line that says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Instruction {
    pub page: Uuid,
    pub line: u32,
}

/// The same, with whose wiki it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InstructionIn {
    pub of: Audience,
    #[serde(flatten)]
    pub at: Instruction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiPage {
    pub card: WikiCard,
    /// Send it along with a change, so that nothing gets lost that somebody else does meanwhile.
    pub version: u32,
    pub lines: Vec<WikiLine>,
    /// In the order in which the lines name them.
    pub sources: Vec<WikiSource>,
    /// The page as Markdown, for whoever wants to change it. `[^1]` is the first of the sources.
    pub text: String,
    /// Where `[[name]]` leads, as far as there is such a page.
    pub links: Vec<WikiLink>,
    pub linked_from: Vec<WikiCard>,
    /// What the values between the words are now, see [`live_values`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<WikiValue>,
    /// What belongs to the page, such as the scripts of a skill, in the order of their paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<WikiFile>,
    /// Where the page was brought in from, if it was written elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<WikiOrigin>,
}

/// A file that belongs to a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiFile {
    /// Such as `scripts/plan.py`. The text of the page names it like that.
    pub path: String,
    /// In bytes.
    pub size: u64,
}

/// Where a page was brought in from, such as a skill that somebody else shares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiOrigin {
    /// A web address, or the name of a file or folder.
    pub from: String,
    /// What its author calls the version, such as `1.4`. For people to read.
    pub version: String,
    /// The SHA-256 of everything that was there. It tells whether there is something newer, also when the author keeps the
    /// name of the version and when somebody has changed the page here since.
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// What else the author wrote at the top of a `SKILL.md`, for the programs that this skill goes to from here.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub head: Map<String, Value>,
}

impl WikiOrigin {
    /// What a skill needs to work, in the words of whoever wrote it.
    pub fn needs(&self) -> Option<&str> {
        self.head.get("compatibility")?.as_str()
    }
}

impl WikiCard {
    /// See [`AppliesTo::is_skill`].
    pub fn is_skill(&self) -> bool {
        self.applies_to.as_ref().is_some_and(AppliesTo::is_skill)
    }

    /// See [`AppliesTo::tells_the_assistant`].
    pub fn tells_the_assistant(&self) -> bool {
        self.applies_to.as_ref().is_some_and(AppliesTo::tells_the_assistant)
    }
}

/// Something from the databases that a page shows between its words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiValue {
    /// What the page asks for, as it is written there.
    pub asks: String,
    /// As somebody reads it, or what is wrong with it.
    #[serde(flatten)]
    pub is: WikiValueNow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WikiValueNow {
    Text(String),
    Problem(String),
}

impl WikiPage {
    /// A change of it that changes nothing yet.
    pub fn unchanged(&self) -> SaveWikiPage {
        SaveWikiPage {
            of: self.card.of,
            id: Some(self.card.id),
            folder: self.card.folder.clone(),
            name: self.card.name.clone(),
            about: self.card.about.clone(),
            always: self.card.always,
            applies_to: self.card.applies_to.clone(),
            private: false,
            text: self.text.clone(),
            version: self.version,
            shown: self.lines.iter().map(|line| line.number).collect(),
            sources: self.sources.iter().map(|source| source.id).collect(),
        }
    }

    /// A line of this page as somebody reads it: words, links to other pages, and what comes from the databases.
    pub fn parts<'a>(&'a self, line: &'a WikiLine) -> Vec<LinePart<'a>> {
        if fence(&line.text).is_some() {
            return vec![LinePart::Text(&line.text)];
        }
        let mut parts = Vec::new();
        let mut done = 0;
        for (at, asks) in live_values(&line.text) {
            self.add_named(line, done..at.start, &mut parts);
            parts
                .push(LinePart::Value { asks, is: self.values.iter().find(|value| value.asks == asks).map(|v| &v.is) });
            done = at.end;
        }
        self.add_named(line, done..line.text.len(), &mut parts);
        parts
    }

    /// The page as Markdown for a program that knows nothing else of the wiki: without the sources, with the words of the
    /// links alone, and with what the databases say now.
    pub fn plain(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            if line.gap && !text.is_empty() {
                text.push('\n');
            }
            for part in self.parts(line) {
                match part {
                    LinePart::Text(words) => text += &as_plain_code(words),
                    LinePart::Link { words, .. } => text += words,
                    LinePart::Value { is: Some(WikiValueNow::Text(now)), .. } => text += now,
                    LinePart::Value { .. } => text += "(cannot be shown)",
                }
            }
            text.push('\n');
        }
        text
    }

    /// A text of this page with what comes from the databases in place of what asks for it.
    pub fn in_words(&self, text: &str) -> String {
        let mut words = String::with_capacity(text.len());
        let mut done = 0;
        for (at, asks) in live_values(text) {
            words += &text[done..at.start];
            words += match self.values.iter().find(|value| value.asks == asks).map(|value| &value.is) {
                Some(WikiValueNow::Text(now)) => now,
                Some(WikiValueNow::Problem(_)) | None => "(cannot be shown)",
            };
            done = at.end;
        }
        words + &text[done..]
    }

    /// The names of other pages in this part of the line are links.
    fn add_named<'a>(&'a self, line: &'a WikiLine, within: Range<usize>, parts: &mut Vec<LinePart<'a>>) {
        let mut done = within.start;
        for mention in &line.mentions {
            let is_inside = mention.at.start >= done && mention.at.end <= within.end;
            let Some(words) = line.text.get(mention.at.clone()).filter(|_| is_inside) else { continue };
            self.add_parts(&line.text[done..mention.at.start], parts);
            parts.push(LinePart::Link { name: words, words, to: Some((mention.of, mention.page)) });
            done = mention.at.end;
        }
        self.add_parts(&line.text[done..within.end], parts);
    }

    /// `[[name]]` and `[[name|other words]]` are links.
    fn add_parts<'a>(&'a self, text: &'a str, parts: &mut Vec<LinePart<'a>>) {
        let (mut from, mut rest) = (0, 0);
        while let Some(start) = text[rest..].find("[[").map(|at| rest + at) {
            let inside = start + 2;
            let Some(end) = text[inside..].find("]]").map(|at| inside + at) else { break };
            rest = end + 2;
            let (name, words) = text[inside..end].split_once('|').unwrap_or((&text[inside..end], &text[inside..end]));
            let name = name.trim();
            if start > from {
                parts.push(LinePart::Text(&text[from..start]));
            }
            from = rest;
            if !name.is_empty() {
                let to = self.links.iter().find(|link| link.name == name).map(|link| (link.of, link.page));
                parts.push(LinePart::Link { name, words: words.trim(), to });
            }
        }
        if from < text.len() {
            parts.push(LinePart::Text(&text[from..]));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinePart<'a> {
    Text(&'a str),
    Link {
        /// What it leads to.
        name: &'a str,
        words: &'a str,
        /// Nothing if there is no such page yet.
        to: Option<(Audience, Uuid)>,
    },
    /// Something from the databases.
    Value {
        asks: &'a str,
        /// Nothing if nobody has looked it up.
        is: Option<&'a WikiValueNow>,
    },
}

/// A link in the text of a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiLink {
    /// As it is written in the text.
    pub name: String,
    pub of: Audience,
    pub page: Uuid,
}

/// The name of another page in a line, where nobody has made it a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiMention {
    /// Where it is in the text, in bytes.
    pub at: Range<usize>,
    pub of: Audience,
    pub page: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiLine {
    /// No other line of the page ever gets the same one.
    pub number: u32,
    /// Markdown.
    pub text: String,
    /// In the order of the text.
    pub mentions: Vec<WikiMention>,
    /// There is an empty line before it.
    pub gap: bool,
    /// Who wrote it, or nobody if the keeper did.
    pub by: Option<String>,
    pub at: Timestamp,
    /// Places in the list of sources, counted from 1, with the words that say so.
    pub sources: Vec<WikiCite>,
    /// Only for the person themselves, also when their AI works on something that others will see.
    pub private: bool,
    /// The number of the line that says something else.
    pub against: Option<u32>,
    pub check_on: Option<Date>,
}

impl WikiLine {
    /// The line with its footnotes, as it stands in the text of the page.
    pub fn with_notes(&self) -> String {
        with_notes(&self.text, self.sources.iter().map(|cite| cite.source))
    }
}

/// A line with footnotes behind it. The last bar of a table stays the last, and they stand below a block of code.
pub fn with_notes(text: &str, notes: impl IntoIterator<Item = impl Display>) -> String {
    let marks: String = notes.into_iter().map(|note| format!("[^{note}]")).collect();
    match text.strip_suffix('|').filter(|_| text.trim_start().starts_with('|')) {
        _ if marks.is_empty() => text.to_owned(),
        _ if fence(text).is_some() => format!("{text}\n{marks}"),
        Some(row) => format!("{} {marks} |", row.trim_end()),
        None => format!("{text} {marks}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiCite {
    pub source: u32,
    pub quote: String,
    /// The source has changed since, and does not say so any more.
    pub changed: bool,
}

/// Where something is known from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiSource {
    pub id: Uuid,
    /// `memo`, `hand`, `web`, or the kind of thing that it is in the hub.
    pub kind: String,
    pub title: String,
    /// The part of the hub that keeps it, and what it is called there. It says the same as in a search.
    pub part: Option<String>,
    pub thing: Option<Uuid>,
    pub address: Option<String>,
    /// What was said, or what the web page said when it was read.
    pub text: String,
    pub by: Option<String>,
    pub at: Option<Timestamp>,
    /// Where somebody said it, and the message or comment there.
    pub talk: Option<Uuid>,
    pub message: Option<Uuid>,
    pub said_in: SaidIn,
    /// Somebody who does not live here says so.
    pub outside: bool,
    /// For a `hand`, the version of the page with which somebody wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
}

/// Where people say something that the hub keeps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaidIn {
    /// A conversation with the AI.
    #[default]
    Assistant,
    /// A chat between people.
    Chat,
    /// A post or a note, or a comment about it.
    Post,
}

impl SaidIn {
    const ALL: [Self; 3] = [Self::Assistant, Self::Chat, Self::Post];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assistant => "assistant",
            Self::Chat => "chat",
            Self::Post => "post",
        }
    }
}

impl TryFrom<String> for SaidIn {
    type Error = &'static str;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        Self::ALL.into_iter().find(|place| place.as_str() == word).ok_or("nobody says anything there")
    }
}

/// Something that a person wants to name as a source on a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewWikiSource {
    /// Anything that the hub keeps, called as in a search.
    Thing { source: String, id: Uuid },
    /// A page on the web. The hub keeps what it says now.
    Web { address: String },
}

/// A new page, or a change to one. Whatever others did meanwhile stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveWikiPage {
    pub of: Audience,
    /// Nothing for a new one.
    pub id: Option<Uuid>,
    pub folder: String,
    pub name: String,
    pub about: String,
    pub always: bool,
    #[serde(default)]
    pub applies_to: Option<AppliesTo>,
    /// What is new on it stays between the person and their AI, even when it works on something that others will see. That
    /// is only possible on a page of their own.
    pub private: bool,
    /// Markdown. `[^1]` is the first of `sources`.
    pub text: String,
    /// The version that was changed, its lines and its sources, as they were shown.
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub shown: Vec<u32>,
    #[serde(default)]
    pub sources: Vec<Uuid>,
}

/// A [`SaveWikiPage`] with new pictures, which its text shows by their paths: `![Our boiler](boiler.jpg)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveWithPictures {
    #[serde(flatten)]
    pub page: SaveWikiPage,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<WikiFileCopy>,
}

/// The pictures that a text shows, as it names them.
pub fn pictures_in(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("![").filter_map(|(at, _)| {
        let (_, rest) = text[at..].split_once("](")?;
        let (inside, _) = rest.split_once(')')?;
        // There can be a title behind it.
        inside.split_whitespace().next()
    })
}

/// A page from another hub, with what belongs to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BringWikiPage {
    pub page: SaveWikiPage,
    pub files: Vec<WikiFileCopy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<WikiOrigin>,
}

/// A [`WikiFile`] with what is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiFileCopy {
    pub path: String,
    pub content: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWikiPage {
    pub page: WikiPage,
    /// Lines that somebody else changed at the same time. Theirs and yours are both there now.
    pub both: Vec<u32>,
}

/// What somebody did to a page. It made this version of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiEdit {
    pub of: Audience,
    pub page: Uuid,
    /// The name of the page now.
    pub name: String,
    /// The first version is the one with which the page began.
    pub version: u32,
    pub by: Option<String>,
    pub why: String,
    pub at: Timestamp,
    /// The page was removed. Going back to an earlier version restores it.
    pub is_gone: bool,
    /// What it was called until then, if this gave it another name, and where it was, if this moved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub former_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub former_folder: Option<String>,
    /// When the assistant uses this skill since then, if this changed that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_use: Option<AppliesTo>,
    /// The first lines that are different since then.
    #[serde(default)]
    pub changes: Vec<WikiChange>,
    /// How many others there are.
    #[serde(default)]
    pub more: u32,
}

/// A line that came, went, or says something else now, as somebody reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Something that the AI kept from a talk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiMemo {
    pub of: Audience,
    pub id: Uuid,
    /// The fact, in one sentence.
    pub text: String,
    /// The words that it was made from.
    pub quote: String,
    pub by: Option<String>,
    /// The account of whoever said it. Only they can change who sees it.
    pub said_by: Option<Uuid>,
    pub at: Timestamp,
    /// Where somebody said it, and the message or comment there.
    pub talk: Option<Uuid>,
    pub message: Option<Uuid>,
    pub said_in: SaidIn,
    /// Pages that rest on it.
    pub pages: Vec<String>,
    /// It comes from a private conversation.
    pub private: bool,
    /// Whoever said it does not live here.
    pub outside: bool,
}

/// Something that a person wants to be kept, in their own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewWikiMemo {
    pub of: Audience,
    pub text: String,
}

/// Says which of two lines is right. The other one goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettleWiki {
    pub of: Audience,
    pub page: Uuid,
    /// The number of the one that stays.
    pub right: u32,
    pub wrong: u32,
}

/// Something that nobody knows yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiQuestion {
    pub of: Audience,
    pub id: Uuid,
    pub question: String,
    pub page: Option<String>,
    /// What the assistant would do from then on if they say yes. Then there is nothing to write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction: Option<WikiSuggestion>,
    pub at: Timestamp,
}

/// An instruction that somebody could give, in the words in which it would stand on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiSuggestion {
    pub applies_to: AppliesTo,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_instructions_are_for_is_one_word() {
        let id = Uuid::from_u128(7);
        for (applies_to, word) in [
            (AppliesTo::Everything, "everything".to_owned()),
            (AppliesTo::WhenItFits, "when_it_fits".to_owned()),
            (AppliesTo::WhenAsked, "when_asked".to_owned()),
            (AppliesTo::Never, "never".to_owned()),
            (Topic::mail().into(), "mail".to_owned()),
            (Topic::mail_account(id).into(), format!("mail/{id}")),
            (Topic::site("helsenorge.no").into(), "site/helsenorge.no".to_owned()),
            (Topic::table("Old list/2").into(), "table/Old list/2".to_owned()),
        ] {
            assert_eq!(serde_json::to_value(&applies_to).unwrap(), word);
            assert_eq!(word.parse(), Ok(applies_to));
        }
        for wrong in ["", "Mail", "mail/", "mail/7", "site/", "table/ ", "site/a\nb", "mail account", "never/7"] {
            assert!(wrong.parse::<AppliesTo>().is_err(), "{wrong}");
        }
        let topic: Topic = serde_json::from_str("\"mail\"").unwrap();
        assert_eq!(topic, Topic::mail());
        assert!(serde_json::from_str::<Topic>("\"everything\"").is_err());
        assert_eq!(Topic::mail_account(id).with_all_above(), [Topic::mail(), Topic::mail_account(id)]);
    }
}
