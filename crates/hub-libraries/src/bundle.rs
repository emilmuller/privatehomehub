//! Makes a few files that a browser can load out of a folder full of libraries.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    path::Path,
    process::Stdio,
};

use hub_sealed::Import;
use serde::Deserialize;
use tokio::process::Command;

use crate::{LARGEST, LONGEST, LibraryError, Result};

/// Pictures, fonts and such become a part of the script, because a program can't load them.
const KINDS: [(&str, &str); 14] = [
    (".css", "text"),
    (".glsl", "text"),
    (".vert", "text"),
    (".frag", "text"),
    (".html", "text"),
    (".txt", "text"),
    (".wasm", "binary"),
    (".svg", "dataurl"),
    (".png", "dataurl"),
    (".jpg", "dataurl"),
    (".gif", "dataurl"),
    (".woff", "dataurl"),
    (".woff2", "dataurl"),
    (".ttf", "dataurl"),
];

type Files = BTreeMap<String, String>;

/// Which file is for which name, and the files.
pub async fn bundle(
    tool: &Path,
    wanted: &BTreeSet<Import>,
    folder: &Path,
) -> Result<(BTreeMap<String, String>, Files)> {
    let names: BTreeMap<&Import, String> =
        wanted.iter().enumerate().map(|(number, one)| (one, file_name(number, one))).collect();
    let mut old_ones = BTreeMap::new();
    let made = loop {
        for (one, name) in &names {
            tokio::fs::write(folder.join(format!("{name}.js")), door(one, old_ones.get(name))).await?;
        }
        let made = run(tool, names.values(), folder).await?;
        // esbuild can't say which names an old module gives out, because that only shows when it runs. So they are looked
        // up in what it consists of, and then written into the door to it.
        let is_first = old_ones.is_empty();
        for name in names.values() {
            if is_first && made.is_old(name) {
                old_ones.insert(name.clone(), made.names_in(name, folder).await);
            }
        }
        if !is_first || old_ones.is_empty() {
            break made;
        }
    };
    let mut files = Files::new();
    for path in made.outputs.keys() {
        let name = path.rsplit('/').next().unwrap_or(path);
        files.insert(name.to_owned(), tokio::fs::read_to_string(folder.join(path)).await?);
    }
    if files.values().map(String::len).sum::<usize>() > LARGEST {
        let all: Vec<_> = wanted.iter().map(|one| &*one.name).collect();
        return Err(LibraryError::TooLarge(all.join(", ")));
    }
    let places = names.into_iter().map(|(one, name)| (one.written.clone(), format!("{name}.js"))).collect();
    Ok((places, files))
}

/// The file that a program loads for a library. Many people write `import name from` for one that gives out nothing under
/// that name, so they get all of it.
fn door(one: &Import, old: Option<&BTreeSet<String>>) -> String {
    let from = one.file.as_ref().map_or_else(|| one.name.clone(), |file| format!("{}/{file}", one.name));
    let mut door =
        format!("import * as all from '{from}';\nexport default ('default' in all ? all['default'] : all);\n");
    match old {
        None => writeln!(door, "export * from '{from}';"),
        Some(names) => names.iter().enumerate().try_for_each(|(number, name)| {
            writeln!(door, "const _{number} = all.{name};\nexport {{ _{number} as {name} }};")
        }),
    }
    .expect("texts can always be written to");
    door
}

/// Such as `three-addons-controls-orbitcontrols-2`.
fn file_name(number: usize, one: &Import) -> String {
    let words: String = one.written.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    format!("{}-{number}", words.trim_matches('-').to_ascii_lowercase())
}

/// What esbuild says about what it has read and written.
#[derive(Debug, Deserialize)]
struct Made {
    inputs: BTreeMap<String, Input>,
    outputs: BTreeMap<String, serde::de::IgnoredAny>,
}

#[derive(Debug, Deserialize)]
struct Input {
    #[serde(default)]
    imports: Vec<Other>,
    #[serde(default)]
    format: String,
}

#[derive(Debug, Deserialize)]
struct Other {
    path: String,
}

impl Made {
    /// The module behind a door.
    fn behind(&self, name: &str) -> Option<&str> {
        Some(&self.inputs.get(&format!("{name}.js"))?.imports.first()?.path)
    }

    fn is_old(&self, name: &str) -> bool {
        self.behind(name).and_then(|path| self.inputs.get(path)).is_some_and(|input| input.format == "cjs")
    }

    /// The names that an old module and the ones it hands on give out, as far as they are written there.
    async fn names_in(&self, name: &str, folder: &Path) -> BTreeSet<String> {
        const MOST: usize = 40;
        let (mut names, mut seen) = (BTreeSet::new(), BTreeSet::new());
        let mut next: Vec<&str> = self.behind(name).into_iter().collect();
        while let Some(path) = next.pop() {
            if seen.len() == MOST || !seen.insert(path) {
                continue;
            }
            let text = tokio::fs::read(folder.join(path)).await.unwrap_or_default();
            given_out(&String::from_utf8_lossy(&text), &mut names);
            let own = path.rfind("node_modules/").map_or("", |at| &path[..at + "node_modules/".len()]);
            let package = |path: &str| path[own.len()..].split('/').next().map(str::to_owned);
            // Those of other libraries belong to them.
            let nearby = self.inputs.get(path).into_iter().flat_map(|input| &input.imports);
            let nearby = nearby.map(|import| &*import.path).filter(|path| path.starts_with(own));
            next.extend(nearby.filter(|other| package(other) == package(path)));
        }
        names.remove("default");
        names.remove("__esModule");
        names
    }
}

/// Finds `exports.name =` and `Object.defineProperty(exports, "name"`.
fn given_out(text: &str, names: &mut BTreeSet<String>) {
    let is_name = |letter: char| letter.is_ascii_alphanumeric() || letter == '_' || letter == '$';
    let mut add = |name: &str| {
        if !name.is_empty() && !name.starts_with(|first: char| first.is_ascii_digit()) {
            names.insert(name.to_owned());
        }
    };
    for (at, found) in text.match_indices("exports.") {
        let rest = &text[at + found.len()..];
        let name = &rest[..rest.find(|letter| !is_name(letter)).unwrap_or(rest.len())];
        let after = rest[name.len()..].trim_start();
        if after.starts_with('=') && !after.starts_with("==") {
            add(name);
        }
    }
    for (at, found) in text.match_indices("defineProperty(exports,") {
        let rest = text[at + found.len()..].trim_start().trim_start_matches(['"', '\'']);
        add(&rest[..rest.find(|letter| !is_name(letter)).unwrap_or(0)]);
    }
}

async fn run(tool: &Path, doors: impl Iterator<Item = &String>, folder: &Path) -> Result<Made> {
    let mut command = Command::new(tool);
    command
        .current_dir(folder)
        .args(doors.map(|name| format!("{name}.js")))
        .args([
            "--bundle",
            "--splitting",
            "--format=esm",
            "--platform=browser",
            "--target=esnext",
            "--minify",
            // Whoever made a library wants to be named, and most licenses say so.
            "--legal-comments=eof",
            "--define:process.env.NODE_ENV=\"production\"",
            "--define:global=globalThis",
            "--chunk-names=part-[hash]",
            "--outdir=made",
            "--metafile=made.json",
            "--log-level=error",
            "--log-limit=3",
            "--color=false",
        ])
        .args(KINDS.map(|(end, kind)| format!("--loader:{end}={kind}")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // No window flashes up.
    let done = tokio::time::timeout(LONGEST, command.output()).await;
    let done = done.map_err(|_| LibraryError::TooLarge("What the program imports".into()))??;
    if !done.status.success() {
        let said = String::from_utf8_lossy(&done.stderr);
        return Err(problem(&said));
    }
    let made = tokio::fs::read(folder.join("made.json")).await?;
    serde_json::from_slice(&made).map_err(|error| std::io::Error::other(error).into())
}

/// esbuild says what is wrong and where: `✘ [ERROR] Could not resolve "fs"`, and then `    node_modules/x/index.js:1:20:`.
fn problem(said: &str) -> LibraryError {
    let mut lines = said.lines();
    let what = lines.by_ref().find_map(|line| line.split_once("[ERROR] ").map(|(_, what)| what.trim().to_owned()));
    let place = lines.find(|line| !line.trim().is_empty()).unwrap_or_default().trim().to_owned();
    let library = place.rsplit_once("node_modules/").map(|(_, rest)| {
        let parts = if rest.starts_with('@') { 2 } else { 1 };
        rest.split('/').take(parts).collect::<Vec<_>>().join("/")
    });
    tracing::debug!(said, "libraries could not be put together");
    LibraryError::NotForPages(library.unwrap_or_else(|| "It".into()), what.unwrap_or_else(|| "it is broken".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_old_modules_are_found() {
        let text = "exports.useState = function () {}; exports.version='19'; if (exports.a === 1) {}\n\
                    Object.defineProperty(exports, \"Fragment\", { get }); module.exports.x = 1; exports.f(2);";
        let mut names = BTreeSet::new();
        given_out(text, &mut names);
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["Fragment", "useState", "version", "x"]);
    }

    #[test]
    fn a_problem_says_which_library_it_is() {
        let said = "✘ [ERROR] Could not resolve \"fs\"\n\n    node_modules/@some/thing/index.js:1:20:\n      1 │ …";
        assert_eq!(problem(said).to_string(), "@some/thing cannot run in a page: Could not resolve \"fs\"");
    }
}
