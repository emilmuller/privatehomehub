//! A document as its text flows: headings, paragraphs, and between them whatever is not text.

use std::collections::HashMap;

use crate::{
    enclosed::{Found, Take, tidy},
    pdf::is_caption,
};

/// Nothing people write has parts in parts deeper than this.
pub const DEEPEST: usize = 200;

#[derive(Debug, PartialEq)]
pub enum Block {
    /// A paragraph, or a row of a table. A heading has a level from 1.
    Words {
        text: String,
        level: usize,
        is_caption: bool,
    },
    Thing(Thing),
}

/// A picture or a file, and what the document says about it.
#[derive(Debug, Default, PartialEq)]
pub struct Thing {
    /// Where its content is.
    pub at: String,
    pub is_file: bool,
    pub name: Option<String>,
    pub about: String,
}

#[derive(Debug, Default)]
pub struct Flow {
    pub blocks: Vec<Block>,
    /// The paragraph that is being read.
    text: String,
}

impl Flow {
    /// More of the same paragraph.
    pub fn say(&mut self, text: &str) {
        self.text += text;
    }

    /// The end of a paragraph.
    pub fn end(&mut self, level: usize, is_caption: bool) {
        let text = std::mem::take(&mut self.text);
        // Tabs at the start keep a row of a table in its columns.
        let text = text.trim_end().trim_start_matches([' ', '\n', '\r']);
        if !text.trim().is_empty() {
            self.blocks.push(Block::Words { text: text.into(), level, is_caption });
        }
    }

    /// Something that is no text. The paragraph around it goes on.
    pub fn show(&mut self, thing: Thing) {
        self.blocks.push(Block::Thing(thing));
    }

    /// Begins a paragraph within a paragraph, such as in a box. Give what this returns to [`resume`](Self::resume).
    pub fn pause(&mut self) -> String {
        std::mem::take(&mut self.text)
    }

    pub fn resume(&mut self, text: String) {
        self.text = text;
    }

    /// Takes the paragraphs since `start` back out, as words of one line. Things stay.
    pub fn join(&mut self, start: usize) -> String {
        let mut words = Vec::new();
        for block in self.blocks.split_off(start) {
            match block {
                Block::Words { text, .. } => words.push(text.replace(['\n', '\t'], " ")),
                thing => self.blocks.push(thing),
            }
        }
        words.join(" ")
    }

    /// All of it, a paragraph on each line. Headings are marked like in Markdown, which people and programs understand.
    pub fn text(&self) -> String {
        let mut whole = String::new();
        for block in &self.blocks {
            if let Block::Words { text, level, .. } = block {
                if *level > 0 {
                    whole += &"#".repeat((*level).min(6));
                    whole.push(' ');
                }
                whole += text;
                whole.push('\n');
            }
        }
        whole
    }

    /// The first heading.
    pub fn title(&self) -> Option<&str> {
        self.blocks.iter().find_map(|block| match block {
            Block::Words { text, level: 1.., .. } => Some(text.as_str()),
            _ => None,
        })
    }

    /// Takes everything out that is no text. `under` is what stands over all of it, and `open` gives the content of a
    /// place.
    pub fn take(
        &self,
        page: Option<u32>,
        mut under: Option<String>,
        open: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        taker: &mut impl Take,
    ) {
        // A picture that is in the document many times is only opened once.
        let mut known: HashMap<&str, Option<usize>> = HashMap::new();
        for (nr, block) in self.blocks.iter().enumerate() {
            let thing = match block {
                Block::Words { text, level: 1.., .. } => {
                    under = Some(text.clone());
                    continue;
                }
                Block::Words { .. } => continue,
                Block::Thing(thing) => thing,
            };
            if taker.is_full() {
                return;
            }
            if let Some(before) = known.get(thing.at.as_str()) {
                if let Some(before) = before {
                    taker.again(*before, page);
                }
                continue;
            }
            let taken = open(&thing.at).and_then(|content| {
                let about = match (self.caption(nr), described(&thing.about)) {
                    (Some(caption), about) if caption.contains(&about) => caption.to_owned(),
                    (Some(caption), about) => format!("{caption}\n{about}"),
                    (None, about) => about,
                };
                let mut found =
                    Found { name: thing.name.clone(), page, under: under.clone(), about, ..Found::default() };
                if thing.is_file {
                    let (kind, mime) = hub_media::kind("", found.name.as_deref().unwrap_or(&thing.at));
                    if kind == hub_protocol::FileKind::Photo {
                        return taker.take_picture(content, found);
                    }
                    found.mime = mime;
                    taker.take(content, found)
                } else {
                    taker.take_picture(content, found)
                }
            });
            known.insert(&thing.at, taken);
        }
    }

    /// The words that belong to the thing with this number: those below it, or else above.
    fn caption(&self, nr: usize) -> Option<&str> {
        let words = |block: &&Block| matches!(block, Block::Words { .. });
        let caption = |block: Option<&'_ Block>| match block {
            Some(Block::Words { text, level: 0, is_caption: is }) if *is || is_caption(text) => Some(text.len()),
            _ => None,
        };
        let below = self.blocks[nr..].iter().find(words);
        let above = self.blocks[..nr].iter().rfind(words);
        let found = below.filter(|block| caption(Some(block)).is_some());
        match found.or(above.filter(|block| caption(Some(block)).is_some()))? {
            Block::Words { text, .. } => Some(text),
            Block::Thing(_) => None,
        }
    }
}

/// A description that a person wrote. Programs put the name of a file there, or what they guess.
fn described(text: &str) -> String {
    let mut text = tidy(text);
    for guess in ["Description automatically generated", "AI-generated content may be incorrect."] {
        if let Some(at) = text.find(guess) {
            text.truncate(at);
        }
    }
    let text = text.trim();
    let is_name = text.rsplit_once('.').is_some_and(|(_, ending)| {
        !text.contains(' ') && (2..=4).contains(&ending.len()) && ending.chars().all(char::is_alphanumeric)
    });
    let is_address = text.contains("://") || text.contains(":\\");
    let word = text.trim_end_matches(|letter: char| letter.is_ascii_digit() || letter == ' ').to_lowercase();
    let is_nothing = matches!(word.as_str(), "picture" | "image" | "graphic" | "photo" | "bilde" | "bild" | "imagen");
    if is_name || is_address || is_nothing { String::new() } else { text.into() }
}
