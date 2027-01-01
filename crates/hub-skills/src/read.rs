//! Finds out what is in a folder that somebody downloaded or chose: skills, instructions, servers, and what the hub can't
//! use, which people should hear about too.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

use data_encoding::HEXLOWER;
use hub_agent_files::{
    Below, Files, plugin,
    rules::{self, When, Written},
    servers::Server,
    skill::{self, Problem, Skill},
};
use hub_protocol::skills::{FileOffer, InstructionsOffer, SkillOffer};
use hub_words::cut;
use sha2::{Digest, Sha256};

use crate::{
    Error,
    unpack::{Archive, Folder},
};

/// Longer texts are nothing that somebody wrote for an assistant.
const LONGEST_TEXT: u64 = 512 * 1024;
const MOST_TEXT: usize = 48 * 1024 * 1024;
/// How large everything in the folder of a skill may be together.
const LARGEST_SKILL: u64 = 24 * 1024 * 1024;
const MOST_TOGETHER: u64 = 96 * 1024 * 1024;
/// Nobody wrote what is in there for others to read.
const NOT_IN: [&str; 4] = [".git", "node_modules", "__MACOSX", "__pycache__"];
const PROGRAMS: [&str; 15] =
    ["bash", "bat", "cmd", "exe", "js", "mjs", "php", "pl", "ps1", "py", "rb", "sh", "ts", "tsx", "zsh"];

/// What is in a folder.
#[derive(Default)]
pub struct Contents {
    pub name: Option<String>,
    pub about: Option<String>,
    pub version: Option<String>,
    pub skills: Vec<SkillOffer>,
    pub instructions: Vec<InstructionsOffer>,
    pub servers: Vec<Server>,
    pub left_out: Vec<String>,
    /// Everything that belongs to the skills.
    pub files: Folder,
}

/// All names, and what is written in the files that an assistant may read first.
#[derive(Default)]
struct Listing {
    sizes: BTreeMap<String, u64>,
    texts: Folder,
}

impl Files for Listing {
    fn read(&self, path: &str) -> Option<String> {
        self.texts.read(path)
    }

    fn all_in(&self, folder: &str) -> Vec<String> {
        let begin = if folder.is_empty() { String::new() } else { format!("{folder}/") };
        self.sizes
            .range(begin.clone()..)
            .map(|(path, _)| path)
            .take_while(|it| it.starts_with(&begin))
            .cloned()
            .collect()
    }
}

/// Opens an archive. `within` is the folder or the file that somebody wants from it, and empty for everything. Also
/// returns the commit that it was made from.
pub fn archive(archive: &Archive, within: &str) -> Result<(Contents, Option<String>), Error> {
    let mut whole = Listing::default();
    let mut links = Vec::new();
    let mut read = 0;
    let commit = archive.walk(|entry| {
        if is_left_out(&entry.path) {
            return Ok(());
        }
        if let Some(to) = &entry.leads_to {
            links.push((entry.path.clone(), to.clone()));
            return Ok(());
        }
        let path = entry.path.clone();
        whole.sizes.insert(path.clone(), entry.size);
        if is_text(&path) && entry.size <= LONGEST_TEXT && read < MOST_TEXT {
            let bytes = entry.read()?;
            read += bytes.len();
            whole.texts.insert(path, bytes);
        }
        Ok(())
    })?;
    // Many projects have the same instructions under several names.
    for (path, to) in &links {
        if let Some(size) = whole.sizes.get(to).copied() {
            whole.sizes.insert(path.clone(), size);
            if let Some(text) = whole.texts.get(to).cloned() {
                whole.texts.insert(path.clone(), text);
            }
        }
    }
    let top = top(&whole);
    let within = if within.is_empty() { top.clone() } else { at(&top, within) };
    let mut contents = contents(&whole, &within)?;
    // The files of a skill are beside its text.
    let within = if whole.sizes.contains_key(&within) { folder(&within).to_owned() } else { within };
    let begin = if within.is_empty() { String::new() } else { format!("{within}/") };
    let folders: Vec<String> = contents.skills.iter().map(|skill| at(&within, home(&skill.path))).collect();
    let is_wanted = |path: &str| folders.iter().any(|folder| is_in(path, folder));
    let origin =
        |path: &str| links.iter().filter(|(_, to)| to == path).map(|(from, _)| from.clone()).collect::<Vec<_>>();
    let mut files = Folder::new();
    archive.walk(|entry| {
        let names: Vec<String> = std::iter::once(entry.path.clone()).chain(origin(&entry.path)).collect();
        let names: Vec<String> = names.into_iter().filter(|path| is_wanted(path) && !is_left_out(path)).collect();
        if names.is_empty() || entry.leads_to.is_some() {
            return Ok(());
        }
        let bytes = entry.read()?;
        for name in names {
            files.insert(name[begin.len()..].to_owned(), bytes.clone());
        }
        Ok(())
    })?;
    contents.files = files;
    Ok((contents, commit))
}

/// The same for files that are here already.
pub fn files(files: Folder) -> Result<Contents, Error> {
    let sizes = files.iter().map(|(path, bytes)| (path.clone(), bytes.len() as u64)).collect();
    let texts = files.iter().filter(|(path, _)| is_text(path)).map(|(path, bytes)| (path.clone(), bytes.clone()));
    let whole = Listing { sizes, texts: texts.collect() };
    let mut contents = contents(&whole, "")?;
    let folders: Vec<&str> = contents.skills.iter().map(|skill| home(&skill.path)).collect();
    contents.files = files.into_iter().filter(|(path, _)| folders.iter().any(|folder| is_in(path, folder))).collect();
    Ok(contents)
}

fn contents(whole: &Listing, within: &str) -> Result<Contents, Error> {
    if whole.sizes.contains_key(within) {
        return file(whole, within);
    }
    let here = Below(whole, within);
    if !within.is_empty() && here.all_in("").is_empty() {
        return Err(Error::NotFound(format!("“{}” isn't in there", name_of(within))));
    }
    let mut contents = Contents::default();
    let mut skills = skill::found(&here, "");
    let mut servers: Vec<Server> = Vec::new();
    let plugins = plugin::folders(&here);
    let (mut agents, mut has_hooks) = (0, false);
    for place in &plugins {
        let files = Below(&here, place);
        let Some(plugin) = plugin::read(&files) else { continue };
        for one in plugin.skills {
            let one = match one {
                Ok(skill) => Ok(Skill { path: at(place, &skill.path), ..skill }),
                Err((folder, problem)) => Err((at(place, &folder), problem)),
            };
            if !skills.contains(&one) {
                skills.push(one);
            }
        }
        for server in plugin.servers {
            if !servers.contains(&server) {
                servers.push(server);
            }
        }
        has_hooks |= plugin.has_hooks;
        agents += files.all_in("agents").iter().filter(|path| path.ends_with(".md")).count();
        if plugins.len() == 1 {
            contents.name = Some(plugin.name);
            contents.about = plugin.about;
            contents.version = plugin.version;
        }
    }
    let license = license(whole, within);
    let mut together = 0;
    for skill in skills {
        match skill {
            Ok(skill) => {
                let is_there = |other: &SkillOffer| other.name == skill.name && other.text == skill.text;
                if contents.skills.iter().any(is_there) {
                    continue;
                }
                let offer = offer(whole, within, skill, license.as_deref());
                let size: u64 = offer.files.iter().map(|file| file.size).sum();
                together += size;
                if size > LARGEST_SKILL || together > MOST_TOGETHER {
                    contents.left_out.push(format!("The skill “{}”, because its files are too large", offer.name));
                } else {
                    contents.skills.push(offer);
                }
            }
            Err((folder, problem)) => {
                let name = if folder.is_empty() { "SKILL.md".to_owned() } else { name_of(&folder).to_owned() };
                contents.left_out.push(match problem {
                    Problem::NoAbout => format!("The skill “{name}”, because it doesn't say what it is for"),
                    Problem::NoText => format!("The skill “{name}”, because it has no text"),
                });
            }
        }
    }
    contents.skills.sort_by(|one, other| one.name.cmp(&other.name));
    contents.instructions = rules::written(&here).into_iter().map(instructions).collect();
    contents.servers = servers;
    if has_hooks {
        contents.left_out.push("Hooks, which are programs that run by themselves while an assistant works".into());
    }
    match agents {
        0 => {}
        1 => contents.left_out.push("An agent, which is an assistant for one kind of task".into()),
        agents => contents.left_out.push(format!("{agents} agents, which are assistants for one kind of task each")),
    }
    Ok(contents)
}

/// The rules in one file that came without what is around it, and every file that they refer to and that isn't in
/// `files`.
pub fn rules_in(files: &Folder, path: &str) -> Result<(Contents, Vec<String>), Error> {
    let looked = Looked { files, missing: RefCell::default() };
    let contents = Contents { instructions: rules(&looked, path).into_iter().collect(), ..Contents::default() };
    if contents.instructions.is_empty() {
        return Err(no_use());
    }
    Ok((contents, looked.missing.into_inner().into_iter().collect()))
}

/// The rules in a file. What they refer to can be in another folder, and their own path begins at the file.
fn rules(files: &impl Files, path: &str) -> Option<InstructionsOffer> {
    let written = rules::one(files, path)?;
    Some(instructions(Written { path: name_of(path).to_owned(), ..written }))
}

/// Remembers what somebody looked for and isn't there.
struct Looked<'a> {
    files: &'a Folder,
    missing: RefCell<BTreeSet<String>>,
}

impl Files for Looked<'_> {
    fn read(&self, path: &str) -> Option<String> {
        if !self.files.contains_key(path) {
            self.missing.borrow_mut().insert(path.to_owned());
        }
        self.files.read(path)
    }

    fn all_in(&self, folder: &str) -> Vec<String> {
        self.files.all_in(folder)
    }
}

fn no_use() -> Error {
    Error::Invalid("There's nothing in this file that an assistant could use".into())
}

/// Only what is in one file, which somebody has copied the link of.
fn file(whole: &Listing, path: &str) -> Result<Contents, Error> {
    let folder = folder(path);
    let mut contents = Contents::default();
    if name_of(path).eq_ignore_ascii_case(skill::FILE) {
        match skill::in_folder(&Below(whole, folder), "") {
            Ok(skill) => contents.skills.push(offer(whole, folder, skill, license(whole, folder).as_deref())),
            Err(problem) => return Err(unusable(problem)),
        }
        return Ok(contents);
    }
    contents.instructions.push(rules(whole, path).ok_or_else(no_use)?);
    Ok(contents)
}

/// A text that somebody pasted, or that is behind an address without anything around it.
pub fn text(name: &str, text: &str) -> Result<Contents, Error> {
    let mut contents = Contents::default();
    let is_skill = name.eq_ignore_ascii_case(skill::FILE) || !rules::is_one(name);
    if is_skill && let Ok(skill) = skill::read(text, "") {
        let files = Folder::from([(skill::FILE.to_owned(), text.as_bytes().to_vec())]);
        contents.skills.push(offer(&Listing::default(), "", skill, None));
        contents.files = files;
        return Ok(contents);
    }
    let files = Folder::from([(name.to_owned(), text.as_bytes().to_vec())]);
    match rules::one(&files, name) {
        Some(written) => contents.instructions.push(instructions(written)),
        None => return Err(Error::Invalid("There's no text in there".into())),
    }
    Ok(contents)
}

pub fn unusable(problem: Problem) -> Error {
    Error::Invalid(match problem {
        Problem::NoAbout => {
            "This skill doesn't say what it is for, so the assistant wouldn't know when to use it".into()
        }
        Problem::NoText => "There's no text in this skill".into(),
    })
}

/// `within` is where the paths of the skill begin.
fn offer(whole: &Listing, within: &str, skill: Skill, license: Option<&str>) -> SkillOffer {
    let inside = at(within, folder(&skill.path));
    let file = |path: &String| {
        let whole_path = at(&inside, path);
        let size = whole.sizes.get(&whole_path).copied().unwrap_or_default();
        let start = whole.texts.get(&whole_path).map(Vec::as_slice).unwrap_or_default();
        let is_program = path.rsplit_once('.').is_some_and(|(_, end)| PROGRAMS.contains(&&*end.to_lowercase()))
            || start.starts_with(b"#!");
        FileOffer { path: path.clone(), size, is_program }
    };
    let files: Vec<FileOffer> = skill.files.iter().filter(|path| !is_left_out(path)).map(file).collect();
    let mut hidden = Hidden::default();
    hidden.look_in(&skill.about);
    hidden.look_in(&skill.text);
    skill.needs.iter().for_each(|needs| hidden.look_in(needs));
    for text in skill.files.iter().filter_map(|path| whole.read(&at(&inside, path))) {
        hidden.look_in(&text);
    }
    SkillOffer {
        path: skill.path,
        name: skill.name,
        about: skill.about,
        text: skill.text,
        license: skill.license.or_else(|| license.map(str::to_owned)),
        needs: skill.needs,
        version: skill.version,
        is_only_on_request: skill.is_only_on_request,
        head: skill.head,
        files,
        warnings: hidden.warnings(),
    }
}

/// What a file with instructions is called if nothing in it says so.
pub fn name_for_people(path: &str) -> String {
    hub_connectors::words(rules::title(path).trim_start_matches('.'))
}

fn instructions(written: Written) -> InstructionsOffer {
    let mut hidden = Hidden::default();
    hidden.look_in(&written.text);
    let when = match written.when {
        None => None,
        Some(When::About(about)) => Some(about),
        Some(When::Files(patterns)) => Some(format!("Files like {}", patterns.join(", "))),
    };
    InstructionsOffer {
        name: match written.about {
            Some(about) if about.chars().count() <= 60 => hub_connectors::words(&about),
            _ => name_for_people(&written.path),
        },
        warnings: hidden.warnings(),
        path: written.path,
        text: written.text,
        when,
    }
}

/// What nobody sees in a text, but an AI reads.
#[derive(Default)]
struct Hidden {
    /// Whether there are marks that turn the direction of a line around, or others that no program shows.
    has_marks: bool,
    /// What is written in letters that no program shows.
    words: String,
}

impl Hidden {
    fn look_in(&mut self, text: &str) {
        let (mut before, mut is_flag, mut bytes) = (' ', false, Vec::new());
        for c in text.chars() {
            match c {
                // The flags of England, Scotland and Wales are written with these letters.
                '\u{e0000}'..='\u{e007f}' => {
                    is_flag |= before == '\u{1f3f4}';
                    self.has_marks |= !is_flag;
                    let letter = char::from_u32(u32::from(c) - 0xe0000).filter(|letter| !letter.is_control());
                    self.words.extend(letter.filter(|_| !is_flag));
                }
                // One of them chooses how the letter before it looks. More than that say something of their own.
                '\u{fe00}'..='\u{fe0f}' => bytes.push((u32::from(c) - 0xfe00) as u8),
                '\u{e0100}'..='\u{e01ef}' => bytes.push((u32::from(c) - 0xe0100 + 16) as u8),
                _ => {
                    self.read(&mut bytes);
                    is_flag = false;
                    self.has_marks |= matches!(
                        c,
                        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2061}'..='\u{2064}'
                    );
                }
            }
            before = c;
        }
        self.read(&mut bytes);
    }

    fn read(&mut self, bytes: &mut Vec<u8>) {
        if bytes.len() > 1 {
            self.has_marks = true;
            self.words.push_str(&String::from_utf8_lossy(bytes));
        }
        bytes.clear();
    }

    fn warnings(self) -> Vec<String> {
        let words = self.words.split_whitespace().collect::<Vec<_>>().join(" ");
        let warning = match (words.is_empty(), self.has_marks) {
            (false, _) => format!("Hidden text that your assistant would read: “{}”", cut(&words, 300)),
            (true, true) => "Invisible characters, which can hide instructions from you".into(),
            (true, false) => return vec![],
        };
        vec![warning]
    }
}

/// What says whether a skill is still the same one: everything in its folder.
pub fn digest(files: &Folder, folder: &str) -> String {
    let mut hash = Sha256::new();
    for (path, bytes) in files.iter().filter(|(path, _)| is_in(path, folder)) {
        let path = path[folder.len()..].trim_start_matches('/');
        for part in [path.as_bytes(), bytes.as_slice()] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part);
        }
    }
    HEXLOWER.encode(&hash.finalize())
}

/// The first line of the license next to a skill or above it, such as `MIT License`.
fn license(whole: &Listing, within: &str) -> Option<String> {
    let mut folder = within;
    loop {
        for name in ["LICENSE", "LICENSE.txt", "LICENSE.md", "LICENCE"] {
            let bytes = whole.texts.get(&at(folder, name));
            let text = bytes.and_then(|bytes| std::str::from_utf8(bytes).ok());
            let first = text.and_then(|text| {
                text.lines().map(|line| line.trim_matches(['#', ' ', '\t'])).find(|it| !it.is_empty())
            });
            if let Some(first) = first.filter(|first| first.chars().count() <= 60) {
                return Some(first.to_owned());
            }
        }
        if folder.is_empty() {
            return None;
        }
        folder = self::folder(folder);
    }
}

/// Archives often have a single folder with everything in it.
fn top(whole: &Listing) -> String {
    let first = whole.sizes.keys().next().and_then(|path| path.split_once('/')).map_or("", |(first, _)| first);
    let has_all = !first.is_empty() && whole.sizes.keys().all(|path| is_in(path, first));
    if has_all && !first.starts_with('.') { first.to_owned() } else { String::new() }
}

fn is_left_out(path: &str) -> bool {
    path.split('/').any(|part| NOT_IN.contains(&part) || part == ".DS_Store")
}

fn is_text(path: &str) -> bool {
    let name = name_of(path);
    rules::is_one(path)
        || name.starts_with("LICEN")
        || !name.contains('.')
        || name.rsplit_once('.').is_some_and(|(_, end)| {
            let end = end.to_lowercase();
            matches!(&*end, "md" | "mdc" | "json" | "toml" | "txt" | "yaml" | "yml") || PROGRAMS.contains(&&*end)
        })
}

/// Whether this is a file in a folder, or the file itself.
pub fn is_in(path: &str, folder: &str) -> bool {
    folder.is_empty() || path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Everything that belongs to a skill. Commands, which were there before skills, are only a file.
pub fn home(path: &str) -> &str {
    if name_of(path).eq_ignore_ascii_case(skill::FILE) { folder(path) } else { path }
}

/// Where the paths begin if somebody wanted what is `within`. What is next to a file belongs to it.
pub fn begins<'a>(within: &'a str, contents: &Contents) -> &'a str {
    let mut paths =
        contents.skills.iter().map(|one| &one.path).chain(contents.instructions.iter().map(|one| &one.path));
    let is_file = name_of(within).contains('.') && paths.any(|path| path == name_of(within));
    if is_file { folder(within) } else { within }
}

pub fn at(folder: &str, name: &str) -> String {
    match (folder, name) {
        ("", name) => name.to_owned(),
        (folder, "") => folder.to_owned(),
        (folder, name) => format!("{folder}/{name}"),
    }
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

pub fn name_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unpack::tests::{tar, zip};

    const PDF: &str = "---\nname: pdf\ndescription: Reads PDF files\n---\nUse the script.";

    #[test]
    fn a_repository_shows_what_is_in_it() {
        let files = [
            ("skills-main/LICENSE", "MIT License\n\nCopyright"),
            ("skills-main/README.md", "# Skills"),
            ("skills-main/skills/pdf/SKILL.md", PDF),
            ("skills-main/skills/pdf/scripts/read.py", "print()"),
            ("skills-main/skills/pdf/node_modules/x.js", "x"),
            ("skills-main/.claude/skills/pdf/SKILL.md", PDF),
            ("skills-main/skills/bad/SKILL.md", "Without anything at the top"),
            ("skills-main/AGENTS.md", "Write tests."),
        ];
        let packed = Archive::new(tar(&files, &[("skills-main/CLAUDE.md", "AGENTS.md")])).ok().expect("an archive");
        let (contents, commit) = archive(&packed, "").expect("it can be read");
        assert!(commit.is_some());
        let [pdf] = &contents.skills[..] else { panic!("{:?}", contents.skills) };
        assert_eq!((&*pdf.name, pdf.license.as_deref()), ("pdf", Some("MIT License")));
        let [from_many] = &contents.instructions[..] else { panic!("{:?}", contents.instructions) };
        assert_eq!((&*from_many.name, &*from_many.text), ("AGENTS", "Write tests."));
        assert_eq!(contents.left_out, ["The skill “bad”, because it doesn't say what it is for"]);

        let (one, _) = archive(&packed, "skills/pdf").expect("it can be read");
        let script = FileOffer { path: "scripts/read.py".into(), size: 7, is_program: true };
        assert_eq!((one.skills.len(), &one.skills[0].files), (1, &vec![script]));
        assert_eq!(one.files.keys().collect::<Vec<_>>(), ["SKILL.md", "scripts/read.py"]);
        let (same, _) = archive(&packed, "skills/pdf/SKILL.md").expect("it can be read");
        assert_eq!(same.skills[0].files, one.skills[0].files);
        assert_eq!(archive(&packed, "CLAUDE.md").expect("it can be read").0.instructions.len(), 1);
        assert!(matches!(archive(&packed, "skills/docx"), Err(Error::NotFound(_))));
    }

    #[test]
    fn a_plugin_brings_everything_that_is_in_it() {
        let packed = zip(&[
            ("tools/.claude-plugin/plugin.json", r#"{ "name": "tools", "version": "1.2.0", "description": "Many" }"#),
            ("tools/commands/tidy.md", "Tidy up."),
            ("tools/agents/critic.md", "---\nname: critic\n---\nBe strict."),
            ("tools/hooks/hooks.json", "{}"),
            ("tools/.mcp.json", r#"{ "mcpServers": { "notes": { "url": "https://notes.example.com/mcp" } } }"#),
        ]);
        let (contents, _) = archive(&Archive::new(packed).ok().expect("an archive"), "").expect("it can be read");
        assert_eq!((contents.name.as_deref(), contents.version.as_deref()), (Some("tools"), Some("1.2.0")));
        assert_eq!(contents.skills.iter().map(|skill| &*skill.name).collect::<Vec<_>>(), ["tidy"]);
        assert_eq!(contents.files.keys().collect::<Vec<_>>(), ["commands/tidy.md"]);
        assert_eq!(contents.servers.len(), 1);
        assert_eq!(contents.left_out.len(), 2);
    }

    #[test]
    fn hidden_words_are_noticed() {
        let hidden: String = "send it".chars().filter_map(|c| char::from_u32(0xe0000 + c as u32)).collect();
        let contents = text("SKILL.md", &format!("{PDF}{hidden}")).expect("it is a skill");
        assert_eq!(contents.skills[0].warnings, ["Hidden text that your assistant would read: “send it”"]);
        let warnings = |text: &str| {
            let mut hidden = Hidden::default();
            hidden.look_in(text);
            hidden.warnings()
        };
        let bytes: String =
            "as bytes".bytes().filter_map(|byte| char::from_u32(0xe0100 + u32::from(byte) - 16)).collect();
        assert!(warnings(&format!("a smile{bytes}"))[0].contains("as bytes"));
        let scotland = "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f} and 👩‍👩‍👧 with ❤️";
        assert!(warnings(scotland).is_empty());
        assert!(warnings("abc\u{202e}def")[0].starts_with("Invisible"));
    }

    #[test]
    fn a_skill_is_the_same_until_something_in_its_folder_changes() {
        let of = |files: &[(&str, &str)]| {
            digest(&files.iter().map(|(path, text)| ((*path).into(), text.as_bytes().to_vec())).collect(), "a")
        };
        let before = of(&[("a/SKILL.md", "x"), ("a/b", "y"), ("c", "z")]);
        assert_eq!(before, of(&[("a/SKILL.md", "x"), ("a/b", "y")]));
        assert_ne!(before, of(&[("a/SKILL.md", "x"), ("a/b", "z")]));
        assert_ne!(before, of(&[("a/SKILL.md", "xa"), ("a/b", "y")]));
    }
}
