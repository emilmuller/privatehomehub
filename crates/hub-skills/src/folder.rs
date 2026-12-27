//! A skill on its way out of the hub, as the folder that every other program takes, see <https://agentskills.io>.

use std::io::{Cursor, Write};

use hub_agent_files::skill::{self, Skill};
use hub_protocol::{
    Bytes,
    skills::SkillFolder,
    wiki::{AppliesTo, WikiCard, WikiFileCopy, WikiPage},
    wiki_data::as_plain_code,
};
use hub_wiki::PageFile;
use jiff::{Timestamp, tz::TimeZone};
use serde_json::Value;
use uuid::Uuid;
use zip::{CompressionMethod, DateTime, ZipWriter, result::ZipResult, write::SimpleFileOptions};

/// What the folder of this skill is called. In a wiki, there is no other one with this name.
pub fn name(page: Uuid, mut all: Vec<WikiCard>) -> Option<String> {
    all.retain(WikiCard::is_skill);
    // A new one doesn't change what the others are called.
    all.sort_by_key(|card| card.id);
    let names = skill::names_in_files(all.iter().map(|card| card.name.as_str()));
    all.iter().zip(names).find_map(|(card, name)| (card.id == page).then_some(name))
}

/// The skill on this page, whose text has nothing in it any more that only the wiki understands.
pub fn folder(name: String, page: &WikiPage, files: Vec<PageFile>) -> SkillFolder {
    let mut head = page.origin.as_ref().map(|origin| origin.head.clone()).unwrap_or_default();
    // It may only be known from a file that is not in the folder.
    if let Some(license) = page.origin.as_ref().and_then(|origin| origin.license.clone()) {
        head.entry("license").or_insert(Value::String(license));
    }
    let text = skill::write(&Skill {
        name: name.clone(),
        about: as_plain_code(&page.card.about),
        text: page.plain(),
        license: None,
        needs: None,
        version: None,
        is_only_on_request: page.card.applies_to == Some(AppliesTo::WhenAsked),
        path: skill::FILE.into(),
        files: Vec::new(),
        head,
    });
    let written = WikiFileCopy { path: skill::FILE.into(), content: Bytes(text.into_bytes()) };
    let files = files.into_iter().map(|PageFile { path, bytes }| WikiFileCopy { path, content: Bytes(bytes) });
    SkillFolder { name, files: std::iter::once(written).chain(files).collect() }
}

/// The folder in one file. `at` is when somebody has changed the skill the last time.
pub fn zipped(folder: &SkillFolder, at: Timestamp) -> ZipResult<Vec<u8>> {
    let at = TimeZone::UTC.to_datetime(at);
    let part = |part: i8| part.unsigned_abs();
    let at = DateTime::from_date_and_time(
        at.year().unsigned_abs(),
        part(at.month()),
        part(at.day()),
        part(at.hour()),
        part(at.minute()),
        part(at.second()),
    )
    .unwrap_or_default();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for WikiFileCopy { path, content: Bytes(content) } in &folder.files {
        // Computers with Linux and macOS only run what says that it can be run.
        let mode = if content.starts_with(b"#!") { 0o755 } else { 0o644 };
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(at)
            .unix_permissions(mode);
        zip.start_file(format!("{}/{path}", folder.name), options)?;
        zip.write_all(content)?;
    }
    Ok(zip.finish()?.into_inner())
}
