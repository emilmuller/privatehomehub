//! How to do one kind of work: a folder with a `SKILL.md` and whatever that needs, see <https://agentskills.io>.
//!
//! The format is strict, and what people write is not. So a skill is only left out if nobody could know when to use it.

use std::{collections::HashSet, iter};

use hub_words::search_key;
use serde_json::{Map, Value};

use crate::{Below, Files, at, folder_of, front, name_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// In lower case, with hyphens, such as `write-tests`.
    pub name: String,
    /// What it does and when to use it.
    pub about: String,
    pub text: String,
    pub license: Option<String>,
    /// What it needs, in the words of whoever wrote it.
    pub needs: Option<String>,
    /// Which one of several it is, if it says so.
    pub version: Option<String>,
    /// Whoever wrote it wants people to ask for it, and nothing that uses it unasked.
    pub is_only_on_request: bool,
    /// The file to read.
    pub path: String,
    /// What else is in its folder. The paths begin there.
    pub files: Vec<String>,
    /// All that stands at its top besides what it is called, what it is about and how it is used. Other programs may know
    /// more of it than the hub.
    pub head: Map<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// Without that, nobody knows when to use it.
    NoAbout,
    NoText,
}

pub const FILE: &str = "SKILL.md";
/// Where projects have them. If two have the same name, the first one counts.
const PLACES: [&str; 4] = [".agents/skills", ".claude/skills", ".github/skills", ".cursor/skills"];
/// What was there before skills: one file for each, and people ask for it by its name.
const COMMANDS: [(&str, &str); 2] = [(".claude/commands", ".md"), (".github/prompts", ".prompt.md")];
/// What [`write`] says itself.
const OWN: [&str; 4] = ["name", "description", WHEN, ON_REQUEST];
/// The rest of what the format knows, in its order.
const IN_ORDER: [&str; 4] = ["license", "compatibility", "metadata", "allowed-tools"];
const WHEN: &str = "when_to_use";
const ON_REQUEST: &str = "disable-model-invocation";
/// The format allows no more characters.
const LONGEST_NAME: usize = 64;
/// Nobody writes a skill there.
const NOT_IN: [&str; 3] = ["node_modules", ".git", "__MACOSX"];

/// The skills of a project, sorted by their names.
pub fn of_project(files: &(impl Files + ?Sized)) -> Vec<Skill> {
    let mut all: Vec<Skill> = Vec::new();
    let skills = PLACES.iter().flat_map(|place| found(files, place)).filter_map(Result::ok);
    let commands = COMMANDS.iter().flat_map(|(place, end)| commands(files, place, end));
    for skill in skills.chain(commands) {
        if all.iter().all(|other| other.name != skill.name) {
            all.push(skill);
        }
    }
    all.sort_by(|one, other| one.name.cmp(&other.name));
    all
}

/// All skills in a folder, however deep they are. A skill that is in the folder of another one belongs to that.
pub fn found(files: &(impl Files + ?Sized), folder: &str) -> Vec<Result<Skill, (String, Problem)>> {
    let is_one =
        |path: &String| name_of(path).eq_ignore_ascii_case(FILE) && !path.split('/').any(|part| NOT_IN.contains(&part));
    let mut there: Vec<String> = files.all_in(folder).into_iter().filter(is_one).collect();
    there.sort_by_key(|path| (path.matches('/').count(), path.clone()));
    let mut folders: Vec<String> = Vec::new();
    for path in there {
        let folder = folder_of(&path);
        let is_in = |other: &String| other.is_empty() || folder.starts_with(&format!("{other}/"));
        if !folders.iter().any(is_in) {
            folders.push(folder.to_owned());
        }
    }
    folders.sort();
    folders.into_iter().map(|folder| in_folder(files, &folder).map_err(|problem| (folder, problem))).collect()
}

/// The skill of exactly this folder.
pub fn in_folder(files: &(impl Files + ?Sized), folder: &str) -> Result<Skill, Problem> {
    let inside = Below(files, folder);
    let mut others = inside.all_in("");
    let file = others.iter().position(|path| path.eq_ignore_ascii_case(FILE)).map(|at| others.remove(at));
    let file = file.ok_or(Problem::NoText)?;
    let text = inside.read(&file).ok_or(Problem::NoText)?;
    let skill = read(&text, name_of(folder))?;
    Ok(Skill { path: at(folder, &file), files: others, ..skill })
}

/// Reads the text of a `SKILL.md`. `folder` is what its folder is called, for one that does not say its name.
pub fn read(whole: &str, folder: &str) -> Result<Skill, Problem> {
    let (front, text) = front::split(whole);
    if text.trim().is_empty() {
        return Err(Problem::NoText);
    }
    let about = front::text(&front, "description").ok_or(Problem::NoAbout)?;
    let about = match front::text(&front, WHEN) {
        Some(when) => format!("{about} {when}"),
        None => about,
    };
    let version = front.get("metadata").and_then(Value::as_object).and_then(|more| front::text(more, "version"));
    let name = front::text(&front, "name").unwrap_or_else(|| folder.to_owned());
    Ok(Skill {
        name: named(&name).or_else(|| named(folder)).ok_or(Problem::NoText)?,
        about,
        text: text.trim().to_owned(),
        license: front::text(&front, "license"),
        needs: front::text(&front, "compatibility"),
        version: version.or_else(|| front::text(&front, "version")),
        is_only_on_request: front::is_on(&front, ON_REQUEST) == Some(true),
        path: FILE.into(),
        files: Vec::new(),
        head: front.into_iter().filter(|(name, _)| !OWN.contains(&name.as_str())).collect(),
    })
}

/// The text of a `SKILL.md`, the way every other program reads it.
pub fn write(skill: &Skill) -> String {
    let mut head = format!("name: {}\ndescription: {}\n", skill.name, Value::from(skill.about.as_str()));
    if skill.is_only_on_request {
        head += &format!("{ON_REQUEST}: true\n");
    }
    // Everything in JSON is YAML, too. The hub's database doesn't keep the order that the author chose.
    let place = |name: &str| IN_ORDER.iter().position(|known| *known == name).unwrap_or(IN_ORDER.len());
    let mut all: Vec<(&String, &Value)> = skill.head.iter().collect();
    all.sort_by_key(|(name, _)| (place(name), *name));
    for (name, value) in all {
        head += &match value {
            Value::Object(all) if !all.is_empty() => {
                let mut all: Vec<(&String, &Value)> = all.iter().collect();
                all.sort_by_key(|(name, _)| *name);
                let all: String = all.iter().map(|(name, value)| format!("  {}: {value}\n", key(name))).collect();
                format!("{}:\n{all}", key(name))
            }
            value => format!("{}: {value}\n", key(name)),
        };
    }
    format!("---\n{head}---\n\n{}\n", skill.text.trim())
}

/// A name that needs no quotes, and any other with them.
fn key(name: &str) -> String {
    let is_plain = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if is_plain { name.to_owned() } else { Value::from(name).to_string() }
}

/// What the skills with these names are called in their `SKILL.md`, and their folders. All programs take only these letters,
/// and no two may be the same.
pub fn names_in_files<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut taken = HashSet::new();
    let mut free = |name: &str| {
        let plain: String = search_key(name).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let name = named(&plain).unwrap_or_else(|| "skill".into());
        let numbered = (2..).map(|number: usize| {
            let end = format!("-{number}");
            let start = &name[..name.len().min(LONGEST_NAME - end.len())];
            format!("{}{end}", start.trim_end_matches('-'))
        });
        let name = iter::once(name.clone()).chain(numbered).find(|name| !taken.contains(name)).unwrap_or_default();
        taken.insert(name.clone());
        name
    };
    names.into_iter().map(&mut free).collect()
}

/// The commands in a folder, which have a file each.
pub fn commands(files: &(impl Files + ?Sized), place: &str, end: &str) -> Vec<Skill> {
    let all = files.all_in(place).into_iter().filter(|path| path.ends_with(end));
    all.filter_map(|path| command(files, &path, end)).collect()
}

fn command(files: &(impl Files + ?Sized), path: &str, end: &str) -> Option<Skill> {
    let whole = files.read(path)?;
    let (front, text) = front::split(&whole);
    let first = text.lines().map(|line| line.trim().trim_start_matches(['#', ' '])).find(|line| !line.is_empty())?;
    Some(Skill {
        name: named(name_of(path).strip_suffix(end)?)?,
        about: front::text(&front, "description").unwrap_or_else(|| first.to_owned()),
        text: text.trim().to_owned(),
        license: None,
        needs: None,
        version: None,
        is_only_on_request: front::is_on(&front, ON_REQUEST) == Some(true),
        path: path.to_owned(),
        files: Vec::new(),
        head: Map::new(),
    })
}

/// A name the way the format wants it. `None` if nothing would be left.
fn named(name: &str) -> Option<String> {
    let lower = name.trim().to_lowercase();
    let words = lower.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    let mut name = words.collect::<Vec<_>>().join("-");
    name.truncate(name.floor_char_boundary(LONGEST_NAME));
    let name = name.trim_end_matches('-');
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder;

    #[test]
    fn it_finds_skills_and_what_belongs_to_them() {
        let all = folder([
            ("README.md", "x"),
            (
                "skills/pdf/SKILL.md",
                "---\nname: PDF Forms\ndescription: Fill in: forms\nmetadata:\n  version: 1.2\n---\nDo it.",
            ),
            ("skills/pdf/scripts/fill.py", "print()"),
            ("skills/pdf/examples/SKILL.md", "---\nname: inner\ndescription: d\n---\nNo."),
            ("skills/bad/SKILL.md", "Without a word about it."),
            ("node_modules/x/SKILL.md", "---\nname: x\ndescription: d\n---\nNo."),
        ]);
        let found = found(&all, "");
        assert_eq!(found[0], Err(("skills/bad".into(), Problem::NoAbout)));
        let skill = found[1].as_ref().unwrap();
        assert_eq!((&*skill.name, &*skill.about, &*skill.text), ("pdf-forms", "Fill in: forms", "Do it."));
        assert_eq!((skill.version.as_deref(), &*skill.path), (Some("1.2"), "skills/pdf/SKILL.md"));
        assert_eq!(
            (skill.files.as_slice(), found.len()),
            (&["examples/SKILL.md".into(), "scripts/fill.py".into()][..], 2)
        );
        // The whole folder is one skill.
        let alone = folder([("SKILL.md", "---\nname: a\ndescription: b\n---\nc"), ("more.md", "x")]);
        assert_eq!(super::found(&alone, "")[0].as_ref().unwrap().files, ["more.md"]);
    }

    #[test]
    fn what_it_writes_it_reads_again() {
        let text = "---\nname: weekly-menu\ndescription: |\n  Plans: meals.\n  Use it on \"Sundays\".\nlicense: MIT\n\
                    compatibility: Needs Python\nallowed-tools: Read Bash(git:*)\ndisable-model-invocation: true\n\
                    metadata:\n  version: \"1.10\"\n  \"odd: key\": yes\n---\n# Steps\n\n1. Look.\n---\n2. Ask.\n";
        let skill = read(text, "").unwrap();
        assert_eq!((skill.version.as_deref(), skill.is_only_on_request), (Some("1.10"), true));
        let written = write(&skill);
        assert_eq!(read(&written, "").unwrap(), skill);
        assert_eq!(
            written,
            "---\nname: weekly-menu\ndescription: \"Plans: meals. Use it on \\\"Sundays\\\".\"\n\
             disable-model-invocation: true\nlicense: \"MIT\"\ncompatibility: \"Needs Python\"\nmetadata:\n  \
             \"odd: key\": true\n  version: \"1.10\"\nallowed-tools: \"Read Bash(git:*)\"\n---\n\n# Steps\n\n1. Look.\n---\n\
             2. Ask.\n"
        );
    }

    #[test]
    fn every_name_fits_the_format() {
        let names = ["Orchestrator", "PDF forms (2)", "Påskeøl på hytta", "献立", " - ", "PDF forms", "pdf: forms"];
        assert_eq!(
            names_in_files(names),
            ["orchestrator", "pdf-forms-2", "paskeol-pa-hytta", "skill", "skill-2", "pdf-forms", "pdf-forms-3"]
        );
        let long = "a".repeat(80);
        assert!(names_in_files([&*long, &*long]).iter().all(|name| name.len() == LONGEST_NAME));
    }

    #[test]
    fn it_knows_the_skills_of_a_project() {
        let all = folder([
            (
                ".agents/skills/release/SKILL.md",
                "---\nname: release\ndescription: >\n  How to\n  release it.\n---\nFirst, ...",
            ),
            (".claude/skills/release/SKILL.md", "---\nname: release\ndescription: Another\n---\nx"),
            (".claude/commands/fix.md", "# Fix an issue\nFix $ARGUMENTS."),
            (
                ".github/prompts/plan.prompt.md",
                "---\ndescription: Make a plan\ndisable-model-invocation: true\n---\nPlan it.",
            ),
        ]);
        let all: Vec<_> =
            of_project(&all).into_iter().map(|one| (one.name, one.about, one.is_only_on_request)).collect();
        let expected =
            [("fix", "Fix an issue", false), ("plan", "Make a plan", true), ("release", "How to release it.", false)];
        assert_eq!(all, expected.map(|(name, about, asked)| (name.to_owned(), about.to_owned(), asked)));
    }
}
