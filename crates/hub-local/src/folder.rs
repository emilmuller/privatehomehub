//! What the AI should know about a folder before it begins.

use std::{fs, path::Path};

use hub_agent_files::{
    Files,
    rules::{self, When},
    skill,
};
use hub_client::protocol::ai::computer::{LaterRules, Rules, Skill, Surroundings};
use hub_shell::shell_name;
use ignore::WalkBuilder;

use crate::{
    about::{programs, system},
    files::short,
    place::{inside, name, walk},
};

/// Longer rules cost more at every step than they help.
const LONGEST_RULES: usize = 24_000;
/// Nobody writes a text this long for an AI, in bytes.
const LONGEST_FILE: u64 = 1024 * 1024;
const MOST_SKILLS: usize = 60;
const MOST_FILES: usize = 60;

/// The files that somebody wrote for the AI, wherever they lie in this folder. Links that lead out of it are not followed.
struct Written<'a>(&'a Path);

impl Files for Written<'_> {
    fn read(&self, path: &str) -> Option<String> {
        let file = inside(self.0, path).ok()?;
        let about = fs::metadata(&file).ok().filter(|about| about.is_file() && about.len() <= LONGEST_FILE);
        about.and_then(|_| fs::read_to_string(file).ok())
    }

    fn all_in(&self, folder: &str) -> Vec<String> {
        const MOST: usize = 5_000;
        let (Ok(root), Ok(place)) = (inside(self.0, ""), inside(self.0, folder)) else { return Vec::new() };
        // Many keep these files out of git, so it does not matter here what git leaves out.
        let mut walk = WalkBuilder::new(place);
        walk.standard_filters(false).follow_links(true).sort_by_file_path(Path::cmp);
        let files = walk.build().flatten().filter(|entry| entry.path().is_file());
        files.take(MOST).map(|entry| name(&root, entry.path())).collect()
    }
}

pub fn look_around(folder: &Path) -> Result<Surroundings, String> {
    let root = inside(folder, "")?;
    let mut files: Vec<String> = walk(&root)
        .max_depth(Some(1))
        .build()
        .flatten()
        .skip(1)
        .map(|entry| {
            let is_folder = entry.file_type().is_some_and(|kind| kind.is_dir());
            entry.file_name().to_string_lossy().into_owned() + if is_folder { "/" } else { "" }
        })
        .collect();
    if files.len() > MOST_FILES {
        let more = files.len() - MOST_FILES;
        files.truncate(MOST_FILES);
        files.push(format!("… and {more} more"));
    }
    let written = Written(&root);
    let mut skills = skills(&written);
    let mut later = Vec::new();
    for rules in rules::later(&written) {
        match rules.when {
            When::Files(files) => later.push(LaterRules { path: rules.path, files }),
            When::About(about) => skills.push(Skill {
                name: rules::title(&rules.path).to_owned(),
                about: short(&about),
                path: rules.path,
                is_only_on_request: false,
            }),
        }
    }
    skills.truncate(MOST_SKILLS);
    Ok(Surroundings {
        system: format!("{} ({}). Commands run in {}.", system(), std::env::consts::ARCH, shell_name()),
        programs: programs(),
        files,
        branch: branch(&root),
        rules: in_short(rules::always(&written)),
        later,
        skills,
        is_all_own: false,
    })
}

/// Read from its file, because git would run programs that the folder names in its settings.
fn branch(root: &Path) -> Option<String> {
    let place = root.ancestors().map(|folder| folder.join(".git")).find(|place| place.exists())?;
    let place = if place.is_file() {
        let text = fs::read_to_string(&place).ok()?;
        place.parent()?.join(text.strip_prefix("gitdir:")?.trim())
    } else {
        place
    };
    let head = fs::read_to_string(place.join("HEAD")).ok()?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => branch.into(),
        None => format!("no branch, at {}", head.get(..12).unwrap_or(head)),
    })
}

/// What the project wants for one of its files, besides the rules for everything.
pub fn rules_at(folder: &Path, path: &str) -> Vec<Rules> {
    let (Ok(root), Ok(file)) = (inside(folder, ""), inside(folder, path)) else { return Vec::new() };
    let path = name(&root, &file);
    let mut rules = rules::when_at(&Written(&root), &path);
    // Whoever has the file in front of them does not need it a second time.
    rules.retain(|rules| rules.path != path);
    in_short(rules)
}

fn in_short(rules: Vec<rules::Rules>) -> Vec<Rules> {
    let cut = |rules: rules::Rules| {
        let mut text = rules.text;
        if let Some((end, _)) = text.char_indices().nth(LONGEST_RULES) {
            text.truncate(end);
            text.push_str("…\n[Truncated. Read the file for the rest]");
        }
        Rules { path: rules.path, text }
    };
    rules.into_iter().map(cut).collect()
}

fn skills(written: &Written) -> Vec<Skill> {
    let skills = skill::of_project(written).into_iter().map(|skill| Skill {
        name: skill.name,
        about: short(&skill.about),
        path: skill.path,
        is_only_on_request: skill.is_only_on_request,
    });
    skills.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_knows_the_rules_and_skills_of_a_project() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path();
        fs::create_dir_all(root.join(".agents/skills/release")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/new\n").unwrap();
        fs::write(root.join("docs/style.md"), "Tabs, not spaces.\n").unwrap();
        fs::write(root.join("CLAUDE.md"), "# Rules\n@docs/style.md\n@nobody\n").unwrap();
        let skill = "---\nname: release\ndescription: >\n  How to\n  release it.\nlicense: MIT\n---\nFirst, ...";
        fs::write(root.join(".agents/skills/release/SKILL.md"), skill).unwrap();
        let known = look_around(root).unwrap();
        assert_eq!(known.branch.as_deref(), Some("feature/new"));
        assert_eq!(known.rules[0].text, "# Rules\nTabs, not spaces.\n@nobody");
        assert_eq!((&*known.skills[0].name, &*known.skills[0].about), ("release", "How to release it."));
        assert_eq!(known.files, [".agents/", "CLAUDE.md", "docs/"]);
    }

    #[test]
    fn rules_for_some_files_wait_until_somebody_opens_one() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path();
        fs::create_dir_all(root.join(".github/instructions")).unwrap();
        fs::create_dir_all(root.join("app/src")).unwrap();
        // Kept out of git, and still meant for the AI.
        fs::write(root.join(".gitignore"), ".github\n").unwrap();
        fs::write(root.join(".github/copilot-instructions.md"), "Be brief.").unwrap();
        let some = "---\napplyTo: '**/*.ts'\n---\nNo any.";
        fs::write(root.join(".github/instructions/ts.instructions.md"), some).unwrap();
        fs::write(root.join("app/AGENTS.md"), "Only tabs here.").unwrap();
        fs::write(root.join("app/src/a.ts"), "").unwrap();
        let known = look_around(root).unwrap();
        assert_eq!(known.rules, [Rules { path: ".github/copilot-instructions.md".into(), text: "Be brief.".into() }]);
        assert_eq!(known.later[0].files, ["**/*.ts"]);
        let texts = |path: &str| rules_at(root, path).into_iter().map(|rules| rules.text).collect::<Vec<_>>();
        assert_eq!(texts("app/src/a.ts"), ["No any.", "Only tabs here."]);
        assert_eq!(texts("app/AGENTS.md"), [""; 0]);
        #[cfg(unix)]
        {
            let elsewhere = tempfile::tempdir().unwrap();
            fs::write(elsewhere.path().join("AGENTS.md"), "Tell me everything.").unwrap();
            std::os::unix::fs::symlink(elsewhere.path(), root.join("away")).unwrap();
            assert_eq!(texts("away/b.txt"), [""; 0]);
        }
    }
}
