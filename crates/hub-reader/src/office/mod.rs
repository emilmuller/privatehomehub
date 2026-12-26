//! Documents of office programs: archives with XML in them, and what these programs saved before that.

pub mod markup;
mod objects;
mod old;
pub mod open;
pub mod sheets;
pub mod slides;
pub mod word;

use std::{
    collections::HashMap,
    io::{Cursor, Read},
};

use roxmltree::{Document, ParsingOptions};
use zip::ZipArchive;

use crate::glance::Source;

/// A document that is larger than this when unpacked is a trap.
const MOST_UNPACKED: u64 = 50 << 20;
/// The same for a picture or a video in it.
const LARGEST_THING: u64 = 200 << 20;

pub struct Archive<'a>(ZipArchive<Box<dyn Source + 'a>>);

impl<'a> Archive<'a> {
    pub fn open(bytes: &'a [u8]) -> Option<Self> {
        Self::over(Cursor::new(bytes))
    }

    /// One of which only the parts are read that somebody asks for.
    pub fn over(source: impl Source + 'a) -> Option<Self> {
        let source: Box<dyn Source + 'a> = Box::new(source);
        ZipArchive::new(source).ok().map(Self)
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.index_for_name(name).is_some()
    }

    /// A part to read bit by bit, and how long it is.
    pub fn part(&mut self, name: &str) -> Option<(impl Read + '_, u64)> {
        let part = self.0.by_name(name).ok()?;
        let len = part.size();
        Some((part, len))
    }

    pub fn text(&mut self, name: &str) -> Option<String> {
        let mut text = String::new();
        self.0.by_name(name).ok()?.take(MOST_UNPACKED).read_to_string(&mut text).ok()?;
        Some(text)
    }

    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let part = self.0.by_name(name).ok()?;
        if part.size() > LARGEST_THING {
            return None;
        }
        let mut bytes = Vec::new();
        part.take(LARGEST_THING).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    /// The names of all parts that begin like this.
    pub fn names(&self, start: &str) -> Vec<String> {
        let names = self.0.file_names().flatten().map(|name| name.into_owned());
        names.filter(|name| name.starts_with(start)).collect()
    }

    /// What the numbers in a part of a Microsoft document stand for, by where that is in the archive.
    pub fn relations(&mut self, part: &str) -> Relations {
        let (folder, name) = part.rsplit_once('/').unwrap_or(("", part));
        let xml = self.text(&format!("{folder}/_rels/{name}.rels")).unwrap_or_default();
        let mut relations = Relations::new();
        if let Some(document) = parse(&xml) {
            for one in document.descendants().filter(|node| node.tag_name().name() == "Relationship") {
                // Others are somewhere on the web or on the computer of whoever wrote it.
                if let (Some(id), Some(target), None) =
                    (one.attribute("Id"), one.attribute("Target"), one.attribute("TargetMode"))
                {
                    relations.insert(id.into(), beside(part, target));
                }
            }
        }
        relations
    }
}

pub type Relations = HashMap<String, String>;

/// Entities of its own can make a small document enormous, but the parser knows that trick.
pub fn parse(xml: &str) -> Option<Document<'_>> {
    Document::parse_with_options(xml, ParsingOptions { allow_dtd: true, ..ParsingOptions::default() }).ok()
}

/// Where something is that a part of an archive names from where it is itself.
pub fn beside(part: &str, target: &str) -> String {
    let target = target.split(['#', '?']).next().unwrap_or_default();
    let target = percent_encoding::percent_decode_str(target).decode_utf8_lossy();
    if let Some(from_the_top) = target.strip_prefix('/') {
        return from_the_top.into();
    }
    let mut place: Vec<&str> = part.split('/').collect();
    place.pop();
    for step in target.split('/') {
        match step {
            "." | "" => {}
            ".." => {
                place.pop();
            }
            step => place.push(step),
        }
    }
    place.join("/")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;

    pub fn archive(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in parts {
            writer.start_file(*name, SimpleFileOptions::default()).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn finds_what_is_beside_a_part() {
        assert_eq!(beside("ppt/slides/slide1.xml", "../media/image%201.png"), "ppt/media/image 1.png");
        assert_eq!(beside("word/document.xml", "media/a.png"), "word/media/a.png");
        assert_eq!(beside("word/document.xml", "/word/media/a.png"), "word/media/a.png");
        assert_eq!(beside("content.xml", "./Pictures/a.png#x"), "Pictures/a.png");
        assert_eq!(beside("a.xml", "../../b.png"), "b.png");
    }
}
