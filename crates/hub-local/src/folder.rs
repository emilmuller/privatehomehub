//! What the AI should know about a folder before it begins.

use std::{
    fs,
    path::{Path, PathBuf},
};

use hub_client::protocol::ai::computer::{Rules, Skill, Surroundings};

use crate::{
    files::short,
    place::{inside, name, walk},
    shell::Shell,
};

const RULES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];
/// Longer rules cost more at every step than they help.
const LONGEST_RULES: usize = 24_000;
const SKILLS: [&str; 2] = [".agents/skills", ".claude/skills"];
const MOST_SKILLS: usize = 60;
const MOST_FILES: usize = 60;
const PROGRAMS: [&str; 36] = [
    "git", "gh", "node", "npm", "pnpm", "yarn", "bun", "deno", "python", "python3", "uv", "pip", "cargo", "go", "java",
    "mvn", "gradle", "dotnet", "gcc", "clang", "cmake", "make", "ruby", "php", "perl", "docker", "sqlite3", "psql",
    "ffmpeg", "magick", "pandoc", "typst", "latexmk", "godot", "blender", "openscad",
];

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
    let rules = rules_in(&root).map(|(file, text)| Rules { path: name(&root, &file), text });
    Ok(Surroundings {
        system: format!("{} ({}). Commands run in {}.", system(), std::env::consts::ARCH, Shell::here().name()),
        programs: PROGRAMS.into_iter().filter(|program| is_installed(program)).map(Into::into).collect(),
        files,
        branch: branch(&root),
        rules: rules.into_iter().collect(),
        skills: skills(&root),
    })
}

fn system() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    }
}

fn is_installed(program: &str) -> bool {
    which::which(program).is_ok_and(|place| {
        // Windows has something called python that only opens the store.
        !(program.starts_with("python") && place.components().any(|part| part.as_os_str() == "WindowsApps"))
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

/// The rules for whoever works in this folder. Only one of the files counts, because they usually say the same.
pub fn rules_in(folder: &Path) -> Option<(PathBuf, String)> {
    let (file, text) = RULES.into_iter().find_map(|name| {
        let file = folder.join(name);
        let text = fs::read_to_string(&file).ok().filter(|text| !text.trim().is_empty())?;
        Some((file, text))
    })?;
    // A line such as `@docs/style.md` stands for that file.
    let mut out = String::new();
    for line in text.trim().lines() {
        let named = line.trim().strip_prefix('@').and_then(|path| inside(folder, path).ok());
        match named.and_then(|file| fs::read_to_string(file).ok()) {
            Some(text) => out.push_str(text.trim()),
            None => out.push_str(line),
        }
        out.push('\n');
    }
    if let Some((end, _)) = out.char_indices().nth(LONGEST_RULES) {
        out.truncate(end);
        out.push_str("…\n[This goes on. Read the file for the rest]");
    }
    Some((file, out.trim_end().into()))
}

fn skills(root: &Path) -> Vec<Skill> {
    let mut skills: Vec<Skill> = Vec::new();
    for place in SKILLS {
        let folders = fs::read_dir(root.join(place)).into_iter().flatten().flatten();
        for folder in folders {
            let file = folder.path().join("SKILL.md");
            // A link that leads out of the folder could not be read later.
            if inside(root, &name(root, &file)).is_err() {
                continue;
            }
            let Some((title, about)) = fs::read_to_string(&file).ok().and_then(|text| introduction(&text)) else {
                continue;
            };
            if skills.iter().all(|other| other.name != title) {
                skills.push(Skill { name: title, about: short(&about), path: name(root, &file) });
            }
        }
    }
    skills.sort_by(|one, other| one.name.cmp(&other.name));
    skills.truncate(MOST_SKILLS);
    skills
}

/// The name and the description at the beginning of a skill, which are written in a small part of YAML.
fn introduction(text: &str) -> Option<(String, String)> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let (mut name, mut about) = (None, None::<String>);
    let mut in_about = false;
    for line in lines.take_while(|line| line.trim() != "---") {
        if in_about && line.starts_with([' ', '\t']) {
            let about = about.get_or_insert_default();
            *about = format!("{about} {}", line.trim()).trim().into();
            continue;
        }
        in_about = false;
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim().trim_matches(['"', '\'']);
        match key.trim() {
            "name" => name = Some(value.to_owned()),
            "description" => {
                in_about = true;
                about = Some(if value.starts_with(['>', '|']) { String::new() } else { value.into() });
            }
            _ => {}
        }
    }
    Some((name.filter(|name| !name.is_empty())?, about.filter(|about| !about.is_empty())?))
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
        fs::write(root.join("AGENTS.md"), "Only these.").unwrap();
        assert_eq!(look_around(root).unwrap().rules, [Rules { path: "AGENTS.md".into(), text: "Only these.".into() }]);
    }
}
