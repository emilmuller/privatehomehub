//! A folder that brings skills, MCP servers and commands together, see <https://agent-plugins.org>. Claude Code and Cursor
//! had the same idea first, with the description in a folder of its own and a few more places.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::{
    Files, front, join,
    servers::{self, Server},
    skill::{self, Problem, Skill},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugin {
    pub name: String,
    pub about: Option<String>,
    pub version: Option<String>,
    pub license: Option<String>,
    pub skills: Vec<Result<Skill, (String, Problem)>>,
    pub servers: Vec<Server>,
    /// Programs that run when something happens. Nothing here runs them, so people should hear that they are missing.
    pub has_hooks: bool,
}

const DESCRIPTIONS: [&str; 4] =
    ["plugin.json", ".claude-plugin/plugin.json", ".cursor-plugin/plugin.json", ".codex-plugin/plugin.json"];

/// The plugin that this folder is. `None` if it is none.
pub fn read(files: &(impl Files + ?Sized)) -> Option<Plugin> {
    let about: Map<String, Value> = DESCRIPTIONS.iter().find_map(|path| json5::from_str(&files.read(path)?).ok())?;
    let name = front::text(&about, "name")?;
    // The first ones could say where their parts are.
    let places = |key: &str, usual: &str| {
        let own = front::list(&about, key).into_iter().filter_map(|path| join("", &path));
        std::iter::once(usual.to_owned()).chain(own).collect::<Vec<_>>()
    };
    let mut skills = Vec::new();
    for place in places("skills", "skills") {
        for skill in skill::found(files, &place) {
            if !skills.contains(&skill) {
                skills.push(skill);
            }
        }
    }
    let commands = skill::commands(files, "commands", ".md").into_iter().map(Ok);
    skills.extend(commands);
    let lists = places("mcpServers", "mcp.json").into_iter().chain([".mcp.json".to_owned()]);
    let lists: BTreeMap<_, _> = lists.filter_map(|path| Some((path.clone(), files.read(&path)?))).collect();
    let inside = about.get("mcpServers").filter(|servers| servers.is_object());
    let inside = inside.map(|servers| serde_json::json!({ "mcpServers": servers }).to_string());
    Some(Plugin {
        name,
        about: front::text(&about, "description"),
        version: front::text(&about, "version"),
        license: front::text(&about, "license"),
        skills,
        servers: lists.values().chain(&inside).flat_map(|text| servers::read(text)).collect(),
        has_hooks: files.read("hooks.json").is_some()
            || files.read("hooks/hooks.json").is_some()
            || about.contains_key("hooks"),
    })
}

/// The folders of the plugins in a collection. Each has its own description.
pub fn folders(files: &(impl Files + ?Sized)) -> Vec<String> {
    let mut all: Vec<String> = files
        .all_in("")
        .into_iter()
        .filter_map(|path| {
            // The first one is the end of the others.
            let places = DESCRIPTIONS.iter().filter_map(|end| path.strip_suffix(end));
            let place = places.min_by_key(|place| place.len())?;
            (place.is_empty() || place.ends_with('/')).then(|| place.trim_end_matches('/').to_owned())
        })
        .collect();
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Below, folder};

    #[test]
    fn it_reads_a_plugin_with_everything_in_it() {
        let skill = "---\nname: tidy\ndescription: Tidies\n---\nDo it.";
        let all = folder([
            (
                "tools/plugin.json",
                r#"{ "$schema": "https://agent-plugins.org/1.0/plugin.json", "name": "tools", "version": "1.0.0" }"#,
            ),
            ("tools/skills/tidy/SKILL.md", skill),
            (
                "tools/mcp.json",
                r#"{ "mcpServers": { "a": { "type": "stdio", "command": "node", "args": ["${PLUGIN_ROOT}/a.js"] } } }"#,
            ),
            (
                "older/.claude-plugin/plugin.json",
                r#"{ "name": "older", "skills": "./more/", "mcpServers": { "b": { "url": "https://b.example" } } }"#,
            ),
            ("older/more/tidy/SKILL.md", skill),
            ("older/commands/go.md", "Go on."),
            ("older/hooks/hooks.json", "{}"),
        ]);
        assert_eq!(folders(&all), ["older", "tools"]);
        let plugin = read(&Below(&all, "tools")).unwrap();
        assert_eq!((plugin.skills.len(), plugin.servers.len(), plugin.has_hooks), (1, 1, false));
        assert_eq!(plugin.servers[0].blanks, []);
        let plugin = read(&Below(&all, "older")).unwrap();
        let names: Vec<_> = plugin.skills.iter().map(|skill| &*skill.as_ref().unwrap().name).collect();
        assert_eq!((names, &*plugin.servers[0].name, plugin.has_hooks), (vec!["tidy", "go"], "b", true));
        assert_eq!(read(&all), None);
    }
}
