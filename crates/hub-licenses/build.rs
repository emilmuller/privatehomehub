//! Collects the licenses of everything that others made and that gets into our programs. Cargo knows the packages, and a
//! file `LICENSES.md` beside our own code tells about everything else.

#[path = "../hub-release/publisher.rs"]
mod publisher;
#[path = "src/shape.rs"]
mod shape;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use serde::Deserialize;
use shape::{Licenses, Work};
use spdx::{Expression, ParseMode};

/// All programs that people get are called this, or this and something behind it.
const PROGRAMS: &str = "homehub";
/// What we use something under that has several licenses, the simplest first. Only for works that come without a text.
const PREFERRED: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-3-Clause",
    "BSD-2-Clause",
    "ISC",
    "Zlib",
    "Unlicense",
    "CC0-1.0",
    "MPL-2.0",
    "CC-BY-4.0",
];
/// No license is shorter. A file that is only says which one it is.
const SHORTEST: usize = 500;
/// Folders in a package that don't get into a program.
const NOT_IN_IT: &[&str] = &["tests", "test", "testdata", "examples", "benches", "fuzz", "tools", "resources"];
/// A file with one of these endings is about something else, such as a script that writes licenses.
const CODE: &[&str] =
    &["rs", "c", "h", "cc", "cpp", "hpp", "py", "js", "ts", "sh", "go", "json", "toml", "html", "svg"];

fn main() {
    let here = PathBuf::from(var("CARGO_MANIFEST_DIR"));
    let root = here.ancestors().nth(2).expect("this is one of the crates of the hub").to_owned();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/shape.rs");
    println!("cargo:rerun-if-changed={}", root.join("Cargo.lock").display());
    println!("cargo:rerun-if-env-changed=HOMEHUB_VERSION");

    let mut collected = Collected::default();
    let ours = root.join("LICENSE");
    println!("cargo:rerun-if-changed={}", ours.display());
    let texts = collected.text(&read(&ours)).into_iter().collect();
    match ask_cargo(&root) {
        Ok(packages) => collected.add_all(&packages),
        // Somebody can still work without the internet, but a version for others has to have them.
        Err(error) if env::var_os("HOMEHUB_VERSION").is_none() => {
            println!(
                "cargo:warning=The licenses are missing in this build: {}",
                error.lines().last().unwrap_or(&error)
            );
        }
        Err(error) => panic!("couldn't collect the licenses: {error}"),
    }
    let mut all = collected.finish();
    all.works.insert(
        0,
        Work {
            name: "Private Home Hub".into(),
            version: None,
            by: None,
            license: "AGPL-3.0-only".into(),
            // The license asks that people get the source of the very version that they use.
            source: Some(publisher::publisher(&root, "repository")),
            texts,
        },
    );
    let packed = zstd::encode_all(&*serde_json::to_vec(&all).expect("plain data"), 19);
    let into = Path::new(&var("OUT_DIR")).join("licenses.json.zst");
    fs::write(into, packed.expect("memory can always be written")).expect("the folder to build in can be written");
}

fn var(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("cargo sets {name}"))
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: HashSet<String>,
    resolve: Resolve,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    version: String,
    authors: Vec<String>,
    license: Option<String>,
    license_file: Option<PathBuf>,
    repository: Option<String>,
    homepage: Option<String>,
    manifest_path: PathBuf,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    kind: Vec<String>,
    name: String,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    pkg: String,
    dep_kinds: Vec<DependencyKind>,
}

#[derive(Deserialize)]
struct DependencyKind {
    /// Nothing for what gets into the program, otherwise `build` or `dev`.
    kind: Option<String>,
}

/// Every package there is for the system this is built for. Those that the build itself needs are here already. Others
/// may be missing, because one program doesn't need what another one does.
fn ask_cargo(root: &Path) -> Result<Metadata, String> {
    let ask = |more: &[&str]| {
        let output = Command::new(var("CARGO"))
            .current_dir(root)
            .args(["metadata", "--format-version=1", "--locked", "--filter-platform", &var("TARGET")])
            .args(more)
            .output()
            .map_err(|error| error.to_string())?;
        match output.status.success() {
            true => serde_json::from_slice(&output.stdout).map_err(|error| error.to_string()),
            false => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
        }
    };
    ask(&["--offline"]).or_else(|_| ask(&[]))
}

#[derive(Default)]
struct Collected {
    works: Vec<Work>,
    texts: Vec<String>,
    places: HashMap<String, usize>,
}

impl Collected {
    fn add_all(&mut self, all: &Metadata) {
        let packages: HashMap<&str, &Package> = all.packages.iter().map(|it| (it.id.as_str(), it)).collect();
        let nodes: HashMap<&str, &Node> = all.resolve.nodes.iter().map(|it| (it.id.as_str(), it)).collect();
        let is_program =
            |target: &Target| target.name.starts_with(PROGRAMS) && target.kind.iter().any(|it| it == "bin");
        let mut inside: BTreeMap<&str, &Package> = BTreeMap::new();
        let mut next: Vec<&str> = all.workspace_members.iter().map(String::as_str).collect();
        next.retain(|id| packages[id].targets.iter().any(is_program));
        while let Some(id) = next.pop() {
            if inside.insert(id, packages[id]).is_none() {
                let gets_in = |it: &&Dependency| it.dep_kinds.iter().any(|it| it.kind.is_none());
                next.extend(nodes[id].deps.iter().filter(gets_in).map(|it| it.pkg.as_str()));
            }
        }
        for (id, package) in inside {
            let folder = package.manifest_path.parent().expect("a file is in a folder");
            if all.workspace_members.contains(id) {
                let list = folder.join("LICENSES.md");
                if list.exists() {
                    println!("cargo:rerun-if-changed={}", list.display());
                    self.add_list(&list);
                }
            } else {
                self.add_package(package, folder);
            }
        }
    }

    fn add_package(&mut self, package: &Package, folder: &Path) {
        let mut files = Vec::new();
        find(folder, &mut files).unwrap_or_else(|error| panic!("{}: {error}", folder.display()));
        files.extend(package.license_file.as_ref().map(|file| folder.join(file)));
        files.sort();
        files.dedup();
        let license = package.license.clone().unwrap_or_else(|| "See the text".into());
        let found: Vec<String> = files.iter().map(|file| read(file)).filter(|text| !is_gpl(text)).collect();
        let mut texts: Vec<usize> = found.iter().filter_map(|text| self.text(text)).collect();
        // Many packages say which license they have, but don't bring its text.
        if found.iter().all(|text| text.len() < SHORTEST) {
            texts.extend(usual_texts(&license).iter().filter_map(|text| self.text(text)));
        }
        if texts.is_empty() {
            println!("cargo:warning={} has no text for its license, {license}", package.name);
        }
        texts.sort();
        texts.dedup();
        // Without the addresses that some of them wrote behind their names.
        let by: Vec<&str> = package.authors.iter().filter_map(|it| it.split('<').next()).map(str::trim).collect();
        let by = by.into_iter().filter(|it| !it.is_empty() && !it.contains('@')).collect::<Vec<_>>().join(", ");
        self.works.push(Work {
            name: package.name.clone(),
            version: Some(package.version.clone()),
            by: (!by.is_empty()).then_some(by),
            license,
            source: package.repository.clone().or_else(|| package.homepage.clone()),
            texts,
        });
    }

    /// Reads one of our own lists: a heading for each work, lines with what there is to know about it, and its text or a
    /// link to it.
    fn add_list(&mut self, list: &Path) {
        let words = read(list);
        for part in words.split("\n## ").skip(1) {
            let (name, about) = part.split_once('\n').unwrap_or((part, ""));
            let field = |name: &str| {
                about.lines().find_map(|line| line.strip_prefix(&format!("- {name}: "))).map(str::to_owned)
            };
            let license = field("License");
            let license = license.unwrap_or_else(|| panic!("{}: {name} has no license", list.display()));
            let mut texts = Vec::new();
            for file in about.split("](").skip(1).filter_map(|it| it.split(')').next()).filter(|it| !it.contains(':')) {
                let file = list.with_file_name(file);
                println!("cargo:rerun-if-changed={}", file.display());
                texts.extend(self.text(&read(&file)));
            }
            let quoted: Vec<&str> = about.lines().filter_map(|line| line.strip_prefix('>')).collect();
            let quoted: Vec<&str> = quoted.iter().map(|line| line.strip_prefix(' ').unwrap_or(line)).collect();
            texts.extend(self.text(&quoted.join("\n")));
            if texts.is_empty() {
                texts.extend(usual_texts(&license).iter().filter_map(|text| self.text(text)));
            }
            let (by, source) = (field("By"), field("Source"));
            self.works.push(Work { name: name.trim().into(), version: None, by, license, source, texts });
        }
    }

    /// Where this text is from now on.
    fn text(&mut self, text: &str) -> Option<usize> {
        let text = text.trim_matches(['\u{feff}', '\n', '\r']).trim_end();
        if text.is_empty() {
            return None;
        }
        let place = *self.places.entry(text.to_owned()).or_insert_with(|| {
            self.texts.push(text.to_owned());
            self.texts.len() - 1
        });
        Some(place)
    }

    fn finish(self) -> Licenses {
        let Self { mut works, texts, .. } = self;
        works.sort_by_cached_key(|work| (work.name.to_lowercase(), work.version.clone()));
        Licenses { works, texts }
    }
}

/// The files with licenses in a package. Some have more than one, because there is something of others in them.
fn find(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if entry.file_type()?.is_dir() {
            if !NOT_IN_IT.contains(&&*name) && !name.starts_with('.') {
                find(&entry.path(), files)?;
            }
        } else if is_license(&name) {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn is_license(name: &str) -> bool {
    let mut words = name.split(['.', '-', '_']);
    let is_code = name.rsplit_once('.').is_some_and(|(_, ending)| CODE.contains(&ending));
    let is_gpl = words.clone().any(|word| word.starts_with("gpl") || word.starts_with("lgpl"));
    let says_so =
        |word| matches!(word, "license" | "licence" | "licenses" | "copying" | "copyright" | "notice" | "unlicense");
    !is_code && !is_gpl && words.any(says_so)
}

/// We use nothing that is only under the GPL, which a test makes sure of. A few packages have its text because it is their other
/// license, or that of a program in them that isn't built. It would only mislead.
fn is_gpl(text: &str) -> bool {
    text.trim_start().starts_with("GNU GENERAL PUBLIC LICENSE")
}

fn read(file: &Path) -> String {
    let bytes = fs::read(file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
    String::from_utf8_lossy(&bytes).replace("\r\n", "\n")
}

/// The texts of a license the way everybody uses it, of those that are enough.
fn usual_texts(license: &str) -> Vec<&'static str> {
    let preferred: Vec<spdx::Licensee> =
        PREFERRED.iter().map(|name| spdx::Licensee::parse(name).expect("we name them the way SPDX does")).collect();
    let Ok(license) = Expression::parse_mode(license, ParseMode::LAX) else { return Vec::new() };
    let enough = license.minimized_requirements(&preferred).unwrap_or_default();
    enough.iter().filter_map(|it| Some(it.license.id()?.text())).collect()
}
