//! The wiki in the [Open Knowledge Format](https://github.com/open-knowledge-format/open-knowledge-format), version 0.3.
//!
//! That is a folder of Markdown files, so any editor can open them, and note apps such as Obsidian show them as a wiki. AI
//! agents find out from the first lines of a file what it is about, who wrote it, and what it rests on. A footnote leads
//! from each line to its source.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    iter,
    path::{Path, PathBuf},
};

use hub_client::{
    Error,
    protocol::{
        Audience, Bytes,
        wiki::{AppliesTo, LinePart, WikiCard, WikiFileCopy, WikiPage, WikiSource, WikiValueNow, with_notes},
    },
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use uuid::Uuid;

use crate::{Export, Part, names::Names, texts::day};

const FORMAT: &str = "0.3";
/// Files with these names say something about the others.
const RESERVED: [&str; 2] = ["index.md", "log.md"];
/// What the assistant is called as an author, together with the version of the app.
const ASSISTANT: &str = concat!("private-home-hub/", env!("CARGO_PKG_VERSION"));
const NOTES: &str = "Notes of the assistant";
/// The name of a source is read by people too, where a line refers to it.
const LONGEST_NAME: usize = 40;
const IN_A_LINK: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

impl Export<'_> {
    /// Every page as Markdown, with an index. `notes` are files that are there already.
    /// Returns the pages as the hub knows them, with what is in their files.
    pub async fn wiki(&mut self, to: &Path, notes: &[Place]) -> Result<Vec<(WikiPage, Vec<WikiFileCopy>)>, Error> {
        let mut cards = self.session.wiki().await?;
        cards.retain(|card| card.of != Audience::Home || self.wanted.shared);
        if cards.is_empty() && notes.is_empty() {
            return Ok(Vec::new());
        }
        let mut pages = Vec::new();
        let places = Places::new(&cards, &self.tops().await?, notes);
        for (done, card) in cards.iter().enumerate() {
            self.tell(Part::Wiki, done, cards.len());
            let page = self.session.wiki_page_as_text(card.of, card.id).await?;
            let Some(place) = places.of(card.of, card.id) else { continue };
            self.write(to.join(place.path()), markdown(&page, place, &places)).await?;
            // Beside the page, in a folder with its name.
            let mut files = Vec::new();
            for file in &page.files {
                let mut path = to.join(place.path()).with_extension("");
                path.extend(file.path.split('/').map(|step| Names::default().folder(step)));
                let content = self.session.wiki_file(card.of, card.id, &file.path).await?;
                self.write(path, &content).await?;
                files.push(WikiFileCopy { path: file.path.clone(), content: Bytes(content) });
            }
            pages.push((page, files));
        }
        self.write(to.join(RESERVED[0]), index(&cards, &places, notes)).await?;
        Ok(pages)
    }

    /// What the assistant noted down for the pages of the wiki. Says where the files are.
    pub async fn memos(&mut self, to: &Path) -> Result<Vec<Place>, Error> {
        let mut places = Vec::new();
        for (of, top) in self.tops().await? {
            let mut lines = String::new();
            let mut before = None;
            loop {
                let memos = self.session.wiki_memos(of, before).await?;
                let Some(last) = memos.last() else { break };
                before = Some(last.id);
                memos
                    .iter()
                    .for_each(|memo| lines.push_str(&format!("- {}: {}\n", day(memo.at), one_line(&memo.text))));
            }
            if !lines.is_empty() {
                let place = Place(vec![top, format!("{NOTES}.md")]);
                let head = format!("---\ntype: Notes\ntitle: {}\n---\n", quoted(NOTES));
                self.write(to.join(place.path()), format!("{head}\n{lines}")).await?;
                places.push(place);
            }
        }
        Ok(places)
    }
}

/// The folders to a file and its name, from the top of the wiki.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place(Vec<String>);

impl Place {
    fn path(&self) -> PathBuf {
        self.0.iter().collect()
    }

    fn folders(&self) -> &[String] {
        self.0.split_last().map_or(&[], |(_, folders)| folders)
    }

    /// The way to another file, as a link says it.
    fn link_to(&self, other: &Self) -> String {
        let here = self.folders();
        let shared = here.iter().zip(other.folders()).take_while(|(one, other)| one == other).count();
        let up = iter::repeat_n("..".to_owned(), here.len() - shared);
        let down = other.0[shared..].iter().map(|step| utf8_percent_encode(step, IN_A_LINK).to_string());
        up.chain(down).collect::<Vec<_>>().join("/")
    }
}

/// Where each page is.
struct Places(HashMap<(Audience, Uuid), Place>);

impl Places {
    fn new(cards: &[WikiCard], tops: &[(Audience, String)], notes: &[Place]) -> Self {
        // Two folders whose names differ only in capital letters are one on Windows.
        let mut spelled: HashMap<String, String> = HashMap::new();
        let mut taken: HashMap<Vec<String>, Names> = HashMap::new();
        let mut places = HashMap::new();
        for card in cards {
            let top = tops.iter().find(|(of, _)| *of == card.of).map_or("Private", |(_, top)| top);
            // Such as `House/Kitchen`.
            let below = card.folder.split('/').filter(|part| !part.is_empty());
            let mut folder: Vec<String> = Vec::new();
            for step in iter::once(top.to_owned()).chain(below.map(|part| Names::default().folder(part))) {
                let path = format!("{}/{step}", folder.join("/")).to_lowercase();
                folder.push(spelled.entry(path).or_insert(step).clone());
            }
            let names = taken.entry(folder.clone()).or_insert_with(|| {
                let mut names = Names::default();
                RESERVED.iter().for_each(|name| names.reserve(name));
                let notes = notes.iter().filter(|note| note.folders() == folder);
                notes.filter_map(|note| note.0.last()).for_each(|name| names.reserve(name));
                names
            });
            folder.push(names.file(&format!("{}.md", card.name)));
            places.insert((card.of, card.id), Place(folder));
        }
        Self(places)
    }

    fn of(&self, of: Audience, page: Uuid) -> Option<&Place> {
        self.0.get(&(of, page))
    }
}

/// The page, with what is known about it at the top.
fn markdown(page: &WikiPage, place: &Place, places: &Places) -> String {
    let card = &page.card;
    let sources = names_of(&page.sources);
    let in_words = in_words(page);
    let mut text = head(page, &sources, &in_words);
    text += &format!("\n# {}\n\n", one_line(&card.name));
    let mut is_code = false;
    // What code rests on stands under it.
    let mut later = Vec::new();
    for (n, line) in page.lines.iter().enumerate() {
        let is_fence = line.text.trim_start().starts_with("```");
        if line.gap && n > 0 {
            text.push('\n');
        }
        let cited = line.sources.iter().filter_map(|cite| sources.get((cite.source as usize).checked_sub(1)?));
        if is_code || is_fence {
            text += &line.text;
            later.extend(cited);
        } else {
            text += &with_notes(&with_links(page, n, place, places), cited);
        }
        text.push('\n');
        is_code ^= is_fence;
        if (!is_code || n + 1 == page.lines.len()) && !later.is_empty() {
            text += &format!("\n{}\n", with_notes("", later.drain(..)).trim());
            if page.lines.get(n + 1).is_some_and(|next| !next.gap) {
                text.push('\n');
            }
        }
    }
    text.push('\n');
    for (name, words) in sources.iter().zip(in_words) {
        text += &format!("[^{name}]: {words}\n");
    }
    text
}

/// What the page says about each of its sources, in the footnotes at the end.
fn in_words(page: &WikiPage) -> Vec<&str> {
    let mut words = Vec::new();
    for (n, source) in page.sources.iter().enumerate() {
        let number = format!("[^{}]: ", n + 1);
        let footnote = page.text.lines().rev().find_map(|line| line.strip_prefix(&number));
        words.push(footnote.unwrap_or(&source.title));
    }
    words
}

fn head(page: &WikiPage, names: &[String], in_words: &[&str]) -> String {
    let card = &page.card;
    let kind = match card.applies_to {
        None => "Wiki page",
        Some(AppliesTo::WhenItFits) => "Skill",
        Some(_) => "Instructions",
    };
    let mut head = format!("---\ntype: {kind}\n");
    let mut put = |name: &str, value: &str| head += &format!("{name}: {value}\n");
    put("title", &quoted(&card.name));
    if !card.about.is_empty() {
        put("description", &quoted(&one_line(&card.about)));
    }
    let tags: Vec<String> = card.folder.split('/').filter(|part| !part.is_empty()).map(quoted).collect();
    if !tags.is_empty() {
        put("tags", &format!("[{}]", tags.join(", ")));
    }
    if let Some(AppliesTo::Topic(topic)) = &card.applies_to {
        put("applies_to", &quoted(topic.to_string()));
    }
    if let Some(origin) = &page.origin {
        put("origin", &quoted(&origin.from));
        put("version", &quoted(&origin.version));
        if let Some(license) = &origin.license {
            put("license", &quoted(license));
        }
    }
    let by = card.changed_by.as_deref().map_or_else(|| ASSISTANT.to_owned(), human);
    put("generated", &format!("{{ by: {}, at: \"{}\" }}", quoted(&by), card.changed_at));
    if let Some(day) = page.lines.iter().filter_map(|line| line.check_on).min() {
        put("stale_after", &format!("\"{day}\""));
    }
    if !page.sources.is_empty() {
        head += "sources:\n";
    }
    for ((source, name), in_words) in page.sources.iter().zip(names).zip(in_words) {
        // A file has the same number wherever somebody moves it.
        let resource = source.address.clone();
        let resource = resource.unwrap_or_else(|| format!("urn:uuid:{}", source.thing.unwrap_or(source.id)));
        let _ = writeln!(head, "  - id: {}\n    resource: {}", quoted(name), quoted(&resource));
        // What somebody said has no title.
        let title = if source.title.is_empty() { in_words } else { &source.title[..] };
        let _ = writeln!(head, "    title: {}", quoted(one_line(title)));
        if let Some(by) = &source.by {
            let _ = writeln!(head, "    author: {}", quoted(&human(by)));
        }
        // When the hub has read a page on the web says nothing about when it was changed.
        if let Some(at) = source.at.filter(|_| source.address.is_none()) {
            let _ = writeln!(head, "    last_modified: \"{at}\"");
        }
    }
    head + "---\n"
}

/// The line with links to other files instead of names in brackets. Where there is no such file, only the words stay.
fn with_links(page: &WikiPage, line: usize, place: &Place, places: &Places) -> String {
    let in_markdown = |part: LinePart<'_>| match part {
        LinePart::Text(text) => text.to_owned(),
        LinePart::Link { words, to, .. } => match to.and_then(|(of, page)| places.of(of, page)) {
            Some(other) => {
                let words = words.replace('[', "\\[").replace(']', "\\]");
                format!("[{words}]({})", place.link_to(other))
            }
            None => words.to_owned(),
        },
        LinePart::Value { is: Some(WikiValueNow::Text(now)), .. } => now.clone(),
        LinePart::Value { asks, .. } => format!("`= {asks}`"),
    };
    page.parts(&page.lines[line]).into_iter().map(in_markdown).collect()
}

/// What the lines call each source: its title in short, or who said it, and no two the same.
fn names_of(sources: &[WikiSource]) -> Vec<String> {
    let mut taken = HashSet::new();
    let mut names = Vec::new();
    for source in sources {
        let said_by = source.by.as_deref().unwrap_or(&source.kind);
        let title = if source.title.is_empty() { said_by } else { &source.title };
        let words = title.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty());
        let mut name = String::new();
        for word in words {
            if !name.is_empty() && name.chars().count() + word.chars().count() > LONGEST_NAME {
                break;
            }
            if !name.is_empty() {
                name.push('-');
            }
            name.extend(word.to_lowercase().chars().take(LONGEST_NAME));
        }
        if name.is_empty() {
            name = "source".into();
        }
        let numbered = iter::once(name.clone()).chain((2..).map(|n: usize| format!("{name}-{n}")));
        names.extend(numbered.into_iter().find(|name| taken.insert(name.clone())));
    }
    names
}

/// A list of all pages by folder, to find out what there is.
fn index(cards: &[WikiCard], places: &Places, notes: &[Place]) -> String {
    let mut text = format!(
        "---\nokf_version: \"{FORMAT}\"\ntitle: Wiki\n\
         description: Facts about the home and the people in it, each with its source.\n---\n"
    );
    let top = Place(vec![RESERVED[0].to_owned()]);
    let pages = cards.iter().filter_map(|card| Some((places.of(card.of, card.id)?, &card.name[..], &card.about[..])));
    let notes = notes.iter().map(|place| (place, NOTES, "What came up in conversations"));
    let mut entries: Vec<_> = pages.chain(notes).collect();
    entries.sort_by_cached_key(|(place, name, _)| (place.folders().join("/").to_lowercase(), name.to_lowercase()));
    let mut folder: &[String] = &[];
    for (place, name, about) in entries {
        if place.folders() != folder {
            folder = place.folders();
            text += &format!("\n# {}\n\n", folder.join(" / "));
        }
        let name = one_line(name).replace('[', "\\[").replace(']', "\\]");
        text += &format!("* [{name}]({})", top.link_to(place));
        if !about.is_empty() {
            text += &format!(" - {}", one_line(about));
        }
        text.push('\n');
    }
    text
}

/// A person as the format names them, which is without spaces.
fn human(name: &str) -> String {
    format!("human:{}", name.split_whitespace().collect::<Vec<_>>().join("-"))
}

/// A text as YAML has it. Every text in JSON is one in YAML too.
fn quoted(text: impl AsRef<str>) -> String {
    serde_json::Value::from(text.as_ref()).to_string()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::wiki::{WikiCite, WikiLine, WikiLink, WikiMention};
    use jiff::{Timestamp, civil::date};

    use super::*;

    const HOUSE: Uuid = Uuid::from_u128(1);
    const LEO: Uuid = Uuid::from_u128(2);
    const BILL: Uuid = Uuid::from_u128(3);

    fn card(of: Audience, id: Uuid, folder: &str, name: &str) -> WikiCard {
        WikiCard {
            of,
            id,
            folder: folder.into(),
            name: name.into(),
            about: String::new(),
            changed_at: "2026-12-24T12:00:00Z".parse().unwrap(),
            changed_by: None,
            always: false,
            applies_to: None,
            lines: 0,
            open: 0,
        }
    }

    fn source(title: &str, address: Option<&str>, thing: Option<Uuid>, by: Option<&str>) -> WikiSource {
        WikiSource {
            id: Uuid::nil(),
            kind: "memo".into(),
            title: title.into(),
            part: None,
            thing,
            address: address.map(Into::into),
            text: String::new(),
            by: by.map(Into::into),
            at: Some(Timestamp::UNIX_EPOCH),
            talk: None,
            message: None,
            said_in: Default::default(),
            outside: false,
            version: None,
        }
    }

    fn line(text: &str, sources: &[u32], mentions: Vec<WikiMention>) -> WikiLine {
        WikiLine {
            number: 1,
            text: text.into(),
            mentions,
            gap: false,
            by: None,
            at: Timestamp::UNIX_EPOCH,
            sources: sources.iter().map(|n| WikiCite { source: *n, quote: String::new(), changed: false }).collect(),
            private: false,
            against: None,
            check_on: None,
        }
    }

    #[test]
    fn a_page_is_there_as_other_programs_read_it() {
        let cards = [
            card(Audience::Home, HOUSE, "House/Heating", "Boiler: \"Old\""),
            card(Audience::Home, LEO, "house", "Log"),
            card(Audience::Private, BILL, "", "Notes of the assistant"),
        ];
        let tops = [(Audience::Home, "Everyone at home".to_owned()), (Audience::Private, "Private".to_owned())];
        let notes = [Place(vec!["Private".into(), format!("{NOTES}.md")])];
        let places = Places::new(&cards, &tops, &notes);
        let path = |card: &WikiCard| places.of(card.of, card.id).unwrap().0.join("/");
        assert_eq!(
            cards.each_ref().map(path),
            [
                "Everyone at home/House/Heating/Boiler   Old.md",
                "Everyone at home/House/Log (2).md",
                "Private/Notes of the assistant (2).md"
            ]
        );

        let leo = WikiMention { at: 0..3, of: Audience::Home, page: LEO };
        let mut lines = vec![
            line("## Service", &[], vec![]),
            line("Leo asks [[Bills|the [old] firm]], not [[Nobody]]", &[1, 2], vec![leo]),
            line("| 1.5 | bar |", &[3], vec![]),
            line("```", &[], vec![]),
            line("[[Bills]]", &[3], vec![]),
            line("```", &[], vec![]),
        ];
        lines[1].check_on = Some(date(2027, 3, 1));
        lines[2].check_on = Some(date(2027, 2, 1));
        lines[2].gap = true;
        let page = WikiPage {
            card: cards[0].clone(),
            version: 1,
            lines,
            sources: vec![
                source("Invoice no. 12: the yearly service of the boiler in the cellar", None, Some(BILL), None),
                source("", None, None, Some("Emma Berg")),
                source("", Some("https://boiler.example/a"), None, Some("Emma Berg")),
            ],
            text: "Leo [^1]\n\n[^1]: Invoice no. 12 (file)\n[^2]: “Ask him”, Emma Berg\n[^3]: boiler.example\n".into(),
            links: vec![WikiLink { name: "Bills".into(), of: Audience::Private, page: BILL }],
            linked_from: vec![],
            files: vec![],
            origin: None,
            values: vec![],
        };
        let wanted = r#"---
type: Wiki page
title: "Boiler: \"Old\""
tags: ["House", "Heating"]
generated: { by: "private-home-hub/VERSION", at: "2026-12-24T12:00:00Z" }
stale_after: "2027-02-01"
sources:
  - id: "invoice-no-12-the-yearly-service-of-the"
    resource: "urn:uuid:00000000-0000-0000-0000-000000000003"
    title: "Invoice no. 12: the yearly service of the boiler in the cellar"
    last_modified: "1970-01-01T00:00:00Z"
  - id: "emma-berg"
    resource: "urn:uuid:00000000-0000-0000-0000-000000000000"
    title: "“Ask him”, Emma Berg"
    author: "human:Emma-Berg"
    last_modified: "1970-01-01T00:00:00Z"
  - id: "emma-berg-2"
    resource: "https://boiler.example/a"
    title: "boiler.example"
    author: "human:Emma-Berg"
---

# Boiler: "Old"

## Service
[Leo](../Log%20%282%29.md) asks [the \[old\] firm](../../../Private/Notes%20of%20the%20assistant%20%282%29.md), not Nobody [^invoice-no-12-the-yearly-service-of-the][^emma-berg]

| 1.5 | bar [^emma-berg-2] |
```
[[Bills]]
```

[^emma-berg-2]

[^invoice-no-12-the-yearly-service-of-the]: Invoice no. 12 (file)
[^emma-berg]: “Ask him”, Emma Berg
[^emma-berg-2]: boiler.example
"#;
        let place = places.of(Audience::Home, HOUSE).unwrap();
        assert_eq!(markdown(&page, place, &places), wanted.replace("VERSION", env!("CARGO_PKG_VERSION")));
        assert!(index(&cards, &places, &notes).ends_with(
            "\n# Everyone at home / House\n\n* [Log](Everyone%20at%20home/House/Log%20%282%29.md)\n\n\
             # Everyone at home / House / Heating\n\n\
             * [Boiler: \"Old\"](Everyone%20at%20home/House/Heating/Boiler%20%20%20Old.md)\n\n\
             # Private\n\n\
             * [Notes of the assistant](Private/Notes%20of%20the%20assistant%20%282%29.md)\n\
             * [Notes of the assistant](Private/Notes%20of%20the%20assistant.md) - What came up in conversations\n"
        ));
    }
}
