//! What people want from whoever works in a folder.
//!
//! Most assistants read a file of their own, and projects that are used with several have the same text in several files.
//! So a text that says what another one says already is left out, and files that only one assistant reads count only where
//! there is none for all.
//!
//! Some rules are for a folder further down or for some files. Nobody needs them before they get there: [`always`] and
//! [`later`] are for the beginning, and [`when_at`] is for the moment when somebody opens a file.

use globset::GlobBuilder;
use serde_json::{Map, Value};

use crate::{Files, at, folder_of, front, join, name_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    pub path: String,
    pub text: String,
}

/// Rules that do not apply to everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Later {
    pub path: String,
    pub when: When,
}

/// Rules on their own, away from the folder that they are from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub path: String,
    pub text: String,
    /// What they are about, if they say so.
    pub about: Option<String>,
    /// Always, if there is nothing.
    pub when: Option<When>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    /// Somebody works on a file whose path fits one of these.
    Files(Vec<String>),
    /// The work is about this.
    About(String),
}

/// The first one that is there counts, because each replaces the ones after it.
const GENERAL: [&[&str]; 4] = [
    &["AGENTS.override.md", "AGENTS.md"],
    &["CLAUDE.md", ".claude/CLAUDE.md"],
    &["CLAUDE.local.md"],
    &[".github/copilot-instructions.md"],
];
/// For one assistant each. They count where nobody has written anything for all of them.
const FOR_ONE: [&str; 5] = ["GEMINI.md", ".cursorrules", ".windsurfrules", ".clinerules", "AGENT.md"];
/// Folders with a file for each rule, and how the names of those end.
const EACH: [(&str, &str); 4] = [
    (".claude/rules", ".md"),
    (".github/instructions", ".instructions.md"),
    (".cursor/rules", ".mdc"),
    (".windsurf/rules", ".md"),
];
/// How far a file may name another one that names another one.
const HOPS: usize = 4;
/// A text is a copy of another one if it has this share of its lines, in tenths.
const COPY: usize = 9;

/// What applies to all work in this folder.
pub fn always(files: &(impl Files + ?Sized)) -> Vec<Rules> {
    in_folder(files, "")
}

/// What there is besides, so that somebody knows about it.
pub fn later(files: &(impl Files + ?Sized)) -> Vec<Later> {
    let all = each(files, "").into_iter();
    all.filter_map(|rule| Some(Later { path: rule.path, when: rule.when? })).collect()
}

/// What applies to a file and to nothing that somebody was told in the beginning. The nearest rules come last, because
/// those count if two of them disagree.
pub fn when_at(files: &(impl Files + ?Sized), path: &str) -> Vec<Rules> {
    let Some(path) = join("", path) else { return Vec::new() };
    let mut all = Vec::new();
    let ends = path.match_indices('/').map(|(end, _)| end);
    for folder in std::iter::once("").chain(ends.map(|end| &path[..end])) {
        if !folder.is_empty() {
            all.extend(in_folder(files, folder));
        }
        let inside = path[folder.len()..].trim_start_matches('/');
        let fits = |when: &Option<When>| matches!(when, Some(When::Files(patterns)) if fits(patterns, inside));
        let some = each(files, folder).into_iter().filter(|rule| fits(&rule.when));
        all.extend(some.map(|rule| Rules { path: rule.path, text: rule.text }));
    }
    all
}

/// All rules for the whole folder and when they apply, for people who look at them before they use them somewhere else.
pub fn written(files: &(impl Files + ?Sized)) -> Vec<Written> {
    let always = always(files).into_iter().filter_map(|rules| one(files, &rules.path));
    always.chain(later(files).into_iter().filter_map(|later| one(files, &later.path))).collect()
}

/// The rules of one file, whatever it is called.
pub fn one(files: &(impl Files + ?Sized), path: &str) -> Option<Written> {
    let text = complete(files, path)?;
    let whole = files.read(path)?;
    let (front, _) = front::split(&whole);
    let about = front::text(&front, "description");
    let when = match when(&front) {
        None if !is_for_everything(&front) => about.clone().map(When::About),
        when => when,
    };
    Some(Written { path: path.to_owned(), text, about, when })
}

/// Whether a file with this name has rules in it.
pub fn is_one(path: &str) -> bool {
    let is_named = |name: &&str| path == *name || path.ends_with(&format!("/{name}"));
    let is_general = GENERAL.iter().flat_map(|names| names.iter()).any(|name| is_named(name));
    let is_in_place = |place: &str| path.starts_with(&format!("{place}/")) || path.contains(&format!("/{place}/"));
    is_general
        || FOR_ONE.iter().any(|name| is_named(name))
        || [".instructions.md", ".mdc"].iter().any(|end| path.ends_with(end))
        || EACH.iter().any(|(place, end)| path.ends_with(end) && is_in_place(place))
}

/// Whether a path fits one of these patterns. One without a folder in it means files in all of them, as everywhere.
pub fn fits(patterns: &[String], path: &str) -> bool {
    patterns.iter().any(|pattern| {
        let pattern = pattern.trim_start_matches("./");
        let pattern = match pattern.strip_prefix('/') {
            Some(from_here) => from_here.to_owned(),
            None if !pattern.trim_end_matches('/').contains('/') => format!("**/{pattern}"),
            None => pattern.to_owned(),
        };
        // A folder stands for everything in it.
        let pattern = if pattern.ends_with('/') { pattern + "**" } else { pattern };
        let glob = GlobBuilder::new(&pattern).literal_separator(true).empty_alternates(true).build();
        glob.is_ok_and(|glob| glob.compile_matcher().is_match(path))
    })
}

/// What applies to everything in this folder, whoever it was written for.
fn in_folder(files: &(impl Files + ?Sized), folder: &str) -> Vec<Rules> {
    let there = |name: &str| {
        let path = at(folder, name);
        let text = complete(files, &path)?;
        Some(Rules { path, text })
    };
    let mut all: Vec<Rules> = GENERAL.iter().filter_map(|names| names.iter().copied().find_map(there)).collect();
    if all.is_empty() {
        all.extend(FOR_ONE.into_iter().find_map(there));
    }
    all.extend(
        each(files, folder)
            .into_iter()
            .filter(|rule| rule.when.is_none())
            .map(|rule| Rules { path: rule.path, text: rule.text }),
    );
    without_copies(all)
}

struct Rule {
    path: String,
    text: String,
    /// Always, if it does not say.
    when: Option<When>,
}

/// The rules that have a file each.
fn each(files: &(impl Files + ?Sized), folder: &str) -> Vec<Rule> {
    let mut all = Vec::new();
    for (place, end) in EACH {
        for path in files.all_in(&at(folder, place)) {
            if !path.ends_with(end) {
                continue;
            }
            let Some(whole) = files.read(&path) else { continue };
            let (front, _) = front::split(&whole);
            let Some(text) = complete(files, &path) else { continue };
            let when = when(&front);
            // These two say what a rule without files is for. In the others it applies to everything then.
            let says_what_for = matches!(place, ".cursor/rules" | ".github/instructions");
            if says_what_for && when.is_none() && !is_for_everything(&front) {
                // Only for people who ask for it by its name, unless it says.
                let Some(about) = front::text(&front, "description") else { continue };
                all.push(Rule { path, text, when: Some(When::About(about)) });
            } else {
                all.push(Rule { path, text, when });
            }
        }
    }
    all
}

/// Whether a rule says itself that it applies to everything.
fn is_for_everything(front: &Map<String, Value>) -> bool {
    front::is_on(front, "alwaysApply") == Some(true)
        || patterns(front).iter().any(|pattern| matches!(pattern.as_str(), "**" | "*" | "**/*"))
}

/// The files that a rule says it is for.
fn when(front: &Map<String, Value>) -> Option<When> {
    let patterns = patterns(front);
    (!patterns.is_empty() && !is_for_everything(front)).then_some(When::Files(patterns))
}

fn patterns(front: &Map<String, Value>) -> Vec<String> {
    ["paths", "applyTo", "globs"].iter().flat_map(|name| front::list(front, name)).collect()
}

/// The text of a file without what is only for people, and with the files that it names. `None` if nothing is left.
fn complete(files: &(impl Files + ?Sized), path: &str) -> Option<String> {
    let text = files.read(path)?;
    let mut seen = vec![path.to_owned()];
    let text = with_named(files, path, front::split(&text).1, &mut seen, HOPS);
    (!text.trim().is_empty()).then(|| text.trim().to_owned())
}

/// Puts the files in that a text names as `@docs/style.md`. A line with nothing else on it is replaced, and what is named
/// in a sentence follows at the end. What is not in this folder stays as it is, so whoever reads it knows that it is
/// missing.
fn with_named(files: &(impl Files + ?Sized), path: &str, text: &str, seen: &mut Vec<String>, hops: usize) -> String {
    let text = without_comments(text);
    if hops == 0 {
        return text;
    }
    let mut out = String::new();
    let mut after = String::new();
    let mut read = |named: &str| -> Option<(String, String)> {
        let file = join(folder_of(path), named)?;
        if seen.contains(&file) {
            return None;
        }
        let text = files.read(&file)?;
        seen.push(file.clone());
        let text = with_named(files, &file, front::split(&text).1, seen, hops - 1);
        Some((file, text.trim().to_owned()))
    };
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|mark| trimmed.starts_with(mark));
        match (fence, mark) {
            (None, Some(mark)) => fence = Some(mark),
            (Some(open), Some(mark)) if open == mark => fence = None,
            _ => {}
        }
        if fence.is_none() && mark.is_none() {
            let alone = line.trim().trim_start_matches(['-', '*', ' ']).strip_prefix('@');
            let alone = alone.filter(|name| !name.contains(char::is_whitespace));
            if let Some((_, text)) = alone.and_then(&mut read) {
                out.push_str(&text);
                out.push('\n');
                continue;
            }
            for named in named_in(line) {
                if let Some((file, text)) = read(named) {
                    after.push_str(&format!("\n\nFrom {file}:\n\n{text}"));
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim_end().to_owned() + &after
}

/// The files that a line names, but not those between backticks, and no email addresses.
fn named_in(line: &str) -> Vec<&str> {
    let outside_of_code = line.split('`').step_by(2);
    let words = outside_of_code.flat_map(str::split_whitespace);
    let named = words.filter_map(|word| word.trim_start_matches(['(', '"', '\'', '[']).strip_prefix('@'));
    named
        .map(|name| name.trim_end_matches(['.', ',', ':', ';', ')', '"', '\'', ']', '?', '!']))
        .filter(|name| !name.is_empty())
        .collect()
}

/// Comments that fill lines of their own are notes for people.
fn without_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        let is_own_line =
            rest[..start].lines().last().is_none_or(|line| line.trim().is_empty()) || rest[..start].ends_with('\n');
        let Some(end) = rest[start..].find("-->").map(|end| start + end + 3) else { break };
        let is_alone = is_own_line && rest[end..].lines().next().is_none_or(|line| line.trim().is_empty());
        let is_in_code = out.matches("```").count() + rest[..start].matches("```").count();
        if is_alone && is_in_code.is_multiple_of(2) {
            out.push_str(rest[..start].trim_end_matches([' ', '\t']));
            rest = rest[end..].trim_start_matches([' ', '\t', '\r']);
            rest = rest.strip_prefix('\n').unwrap_or(rest);
        } else {
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        }
    }
    out + rest
}

/// Leaves out what another of these texts says as well. Of two that are the same, the first stays.
fn without_copies(all: Vec<Rules>) -> Vec<Rules> {
    let lines = |text: &str| -> Vec<String> {
        let lines = text.lines().map(|line| line.trim().to_lowercase());
        lines.filter(|line| line.contains(char::is_alphanumeric)).collect()
    };
    let read: Vec<Vec<String>> = all.iter().map(|rules| lines(&rules.text)).collect();
    let says = |one: usize, other: usize| {
        let shared = read[one].iter().filter(|line| read[other].contains(line)).count();
        shared * 10 >= read[one].len() * COPY
    };
    let is_copy =
        |one: usize| (0..all.len()).any(|other| other != one && says(one, other) && (other < one || !says(other, one)));
    let stay: Vec<bool> = (0..all.len()).map(|one| !is_copy(one)).collect();
    all.into_iter().zip(stay).filter_map(|(rules, stays)| stays.then_some(rules)).collect()
}

/// The name of a rule for people, such as `testing` for `.github/instructions/testing.instructions.md`.
pub fn title(path: &str) -> &str {
    let name = name_of(path);
    [".instructions.md", ".mdc", ".md"].iter().find_map(|end| name.strip_suffix(end)).unwrap_or(name)
}

/// Whether files in many projects are called like this, so that the name says nothing about what is in there.
pub fn has_common_name(path: &str) -> bool {
    let mut common = GENERAL.iter().flat_map(|names| names.iter()).chain(&FOR_ONE);
    common.any(|common| name_of(common).eq_ignore_ascii_case(name_of(path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder;

    #[test]
    fn some_names_are_the_same_everywhere() {
        assert!(has_common_name("docs/CLAUDE.md") && has_common_name(".github/copilot-instructions.md"));
        assert!(!has_common_name(".claude/rules/testing.md"));
    }

    fn rules(path: &str, text: &str) -> Rules {
        Rules { path: path.into(), text: text.into() }
    }

    #[test]
    fn it_reads_what_every_assistant_reads() {
        let all = folder([
            ("AGENTS.md", "Tabs."),
            ("CLAUDE.md", "@AGENTS.md\n\nUse plan mode."),
            (".github/copilot-instructions.md", "Answer in French."),
            ("GEMINI.md", "Nobody needs this."),
        ]);
        // The one that has all of the other stays.
        assert_eq!(
            always(&all),
            [
                rules("CLAUDE.md", "Tabs.\n\nUse plan mode."),
                rules(".github/copilot-instructions.md", "Answer in French.")
            ]
        );
        assert_eq!(always(&folder([("GEMINI.md", "Spaces.")])), [rules("GEMINI.md", "Spaces.")]);
        assert_eq!(always(&folder([("AGENTS.md", "One."), ("CLAUDE.md", "One.\n")])), [rules("AGENTS.md", "One.")]);
        let replaced = folder([("AGENTS.md", "Old."), ("AGENTS.override.md", "New.")]);
        assert_eq!(always(&replaced), [rules("AGENTS.override.md", "New.")]);
        assert_eq!(always(&folder([("CLAUDE.md", " \n<!-- Later -->\n")])), []);
    }

    #[test]
    fn it_brings_the_files_that_a_text_names() {
        let all = folder([
            (
                "CLAUDE.md",
                "See @README.md for more, `@not.md` and ask@me.md.\n- @docs/style.md\n@~/mine.md\n```\n@docs/style.md\n```",
            ),
            ("README.md", "# Read me"),
            ("docs/style.md", "---\ntitle: x\n---\nTabs.\n@more.md\n@../CLAUDE.md"),
            ("docs/more.md", "No semicolons."),
            ("not.md", "Never"),
        ]);
        assert_eq!(
            always(&all)[0].text,
            "See @README.md for more, `@not.md` and ask@me.md.\nTabs.\nNo semicolons.\n@../CLAUDE.md\n@~/mine.md\n```\n\
             @docs/style.md\n```\n\nFrom README.md:\n\n# Read me"
        );
    }

    #[test]
    fn notes_for_people_are_left_out() {
        let text = "One\n<!-- a\nnote -->\nTwo <!-- stays -->\n```html\n<!-- code -->\n```\n<!-- never ends";
        assert_eq!(without_comments(text), "One\nTwo <!-- stays -->\n```html\n<!-- code -->\n```\n<!-- never ends");
    }

    #[test]
    fn some_rules_wait_for_the_files_that_they_are_about() {
        let all = folder([
            ("AGENTS.md", "Tabs."),
            (".claude/rules/all.md", "Always."),
            (".claude/rules/web/api.md", "---\npaths:\n  - \"src/api/**/*.ts\"\n---\nCheck the input."),
            (".github/instructions/py.instructions.md", "---\napplyTo: '**/*.py,**/*.pyi'\n---\nType everything."),
            (".github/instructions/every.instructions.md", "---\napplyTo: \"**\"\n---\nBe kind."),
            (".cursor/rules/ts.mdc", "---\ndescription:\nglobs: *.ts, *.tsx\nalwaysApply: false\n---\nNo any."),
            (".cursor/rules/release.mdc", "---\ndescription: How to release\nalwaysApply: false\n---\nTag it."),
            (".cursor/rules/asked.mdc", "---\nalwaysApply: false\n---\nOnly when asked."),
            ("web/AGENTS.md", "Spaces."),
            ("web/app/CLAUDE.md", "Two of them."),
            ("web/.claude/rules/css.md", "---\npaths: \"styles/*.css\"\n---\nNo floats."),
        ]);
        let texts = |all: Vec<Rules>| all.into_iter().map(|rules| rules.text).collect::<Vec<_>>();
        assert_eq!(texts(always(&all)), ["Tabs.", "Always.", "Be kind."]);
        let files = |patterns: &[&str]| When::Files(patterns.iter().map(|&one| one.to_owned()).collect());
        assert_eq!(
            later(&all).into_iter().map(|later| (title(&later.path).to_owned(), later.when)).collect::<Vec<_>>(),
            [
                ("api".into(), files(&["src/api/**/*.ts"])),
                ("py".into(), files(&["**/*.py", "**/*.pyi"])),
                ("release".into(), When::About("How to release".into())),
                ("ts".into(), files(&["*.ts", "*.tsx"])),
            ]
        );
        assert_eq!(texts(when_at(&all, "src/api/v1/user.ts")), ["Check the input.", "No any."]);
        assert_eq!(texts(when_at(&all, "./src/a.py")), ["Type everything."]);
        assert_eq!(texts(when_at(&all, "web/app/index.html")), ["Spaces.", "Two of them."]);
        assert_eq!(texts(when_at(&all, "web/styles/a.css")), ["Spaces.", "No floats."]);
        assert_eq!(texts(when_at(&all, "../elsewhere.ts")), [""; 0]);
    }

    #[test]
    fn patterns_mean_what_they_mean_elsewhere() {
        let fits = |pattern: &str, path: &str| super::fits(&[pattern.to_owned()], path);
        assert!(fits("*.rs", "a/b.rs") && fits("src/*.rs", "src/a.rs") && fits("src/", "src/a/b.rs"));
        assert!(fits("/Cargo.toml", "Cargo.toml") && fits("**/*.{ts,tsx}", "a.tsx"));
        assert!(!fits("src/*.rs", "src/a/b.rs") && !fits("/Cargo.toml", "a/Cargo.toml") && !fits("[", "a"));
    }

    #[test]
    fn rules_say_when_they_apply_away_from_their_folder() {
        let files = folder([
            ("CLAUDE.md", "Be brief.\n@more.md"),
            ("more.md", "Use metric units."),
            (".cursor/rules/letters.mdc", "---\ndescription: Writing letters\n---\nBegin with the date."),
            ("lists.instructions.md", "---\napplyTo: '**/*.csv'\n---\nSort them."),
        ]);
        let all = written(&files);
        assert_eq!(all.iter().map(|one| &*one.path).collect::<Vec<_>>(), ["CLAUDE.md", ".cursor/rules/letters.mdc"]);
        assert_eq!((&*all[0].text, &all[0].when), ("Be brief.\nUse metric units.", &None));
        assert_eq!(all[1].when, Some(When::About("Writing letters".into())));
        let lists = one(&files, "lists.instructions.md").expect("it has a text");
        assert_eq!(lists.when, Some(When::Files(vec!["**/*.csv".into()])));
        assert!(["a/AGENTS.md", ".cursorrules", "x.mdc", "a/.claude/rules/b.md"].into_iter().all(is_one));
        assert!(!["README.md", "rules/b.md", "MY-AGENTS.md"].into_iter().any(is_one));
    }
}
