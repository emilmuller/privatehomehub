//! Makes a new version of Private Home Hub.
//!
//! The programs of each system are built on such a system and packed there with `pack`. `describe` writes down what is
//! in all of the packages together, and somebody with the release key signs that with `sign`. Without it, no hub and no
//! app accepts them, whoever hands them out. The description is a small file with the fingerprint of every package, so
//! the packages and the key never have to be on the same computer.

mod news;

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail, ensure};
use clap::{Parser, Subcommand};
use hub_blobs::Key;
use hub_release::{Download, FROM, Fingerprint, Package, Part, Release, ReleaseKey, Sealed, Source, TARGET, Version};
use jiff::Timestamp;

const RELEASE: &str = "release.json";
/// What `describe` writes and `sign` reads.
const UNSIGNED: &str = "unsigned.json";
const ENDING: &str = ".tar.zst";
/// How the packages begin that apps get only when somebody needs them, see `hub-extras`.
const EXTRA: &str = "extra-";

#[derive(Parser)]
#[command(name = "homehub-release", version = hub_release::VERSION)]
/// Makes a new version of Private Home Hub.
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Makes the key that signs releases, and writes it into a file that you keep. Never prints the key itself.
    NewKey { file: PathBuf },
    /// Prints what programs know a key by. This is not a secret, and belongs into `publisher.toml`.
    Fingerprint { key: PathBuf },
    /// Packs the programs of one part, such as the hub, from the folder they were built in.
    Pack {
        #[arg(long, value_parser = part)]
        part: Part,
        /// The system they are for, if it is not this one.
        #[arg(long, default_value = TARGET)]
        target: String,
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        to: PathBuf,
    },
    /// Packs what the app downloads only when somebody needs it. Build the app with `HOMEHUB_EXTRAS` set to where they are
    /// then, so that it knows their fingerprints.
    Extras {
        /// A folder with one for each.
        #[arg(long, default_value = "crates/hub-extras/files")]
        files: PathBuf,
        /// Where the program that draws diagrams was built.
        #[arg(long)]
        programs: PathBuf,
        /// The system it is for, if it is not this one.
        #[arg(long, default_value = TARGET)]
        target: String,
        #[arg(long)]
        to: PathBuf,
    },
    /// Puts the app for browsers into one file, as small as it gets. That goes beside the programs of the hub.
    Site {
        /// What crates/hub-in-browser/build.sh has made.
        folder: PathBuf,
        #[arg(long)]
        to: PathBuf,
    },
    /// Writes unsigned.json for all packages in a folder.
    Describe {
        folder: PathBuf,
        #[arg(long)]
        version: Version,
        /// The release notes of all versions.
        #[arg(long, default_value = "NEWS.md")]
        news: PathBuf,
    },
    /// Signs the unsigned.json in a folder and writes release.json. The packages can be somewhere else.
    Sign {
        folder: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// Checks a signed version and its packages the way a hub does.
    Check {
        folder: PathBuf,
        /// Who has to have signed it.
        #[arg(long)]
        fingerprint: Fingerprint,
    },
}

fn main() -> anyhow::Result<()> {
    match Arguments::parse().command {
        Command::NewKey { file } => new_key(&file),
        Command::Fingerprint { key } => {
            println!("{}", read_key(&key)?.fingerprint());
            Ok(())
        }
        Command::Pack { part, target, from, to } => pack(part, &target, &from, &to),
        Command::Extras { files, programs, target, to } => extras(&files, &programs, &target, &to),
        Command::Site { folder, to } => {
            fs::create_dir_all(&to)?;
            let file = to.join(hub_keeper::SITE);
            hub_web_pages::pack(&folder, &file).with_context(|| format!("couldn't pack {}", folder.display()))?;
            println!("{:.1} MB  {}", fs::metadata(&file)?.len() as f64 / 1e6, file.display());
            Ok(())
        }
        Command::Describe { folder, version, news } => describe(&folder, version, &news),
        Command::Sign { folder, key } => sign(&folder, &read_key(&key)?),
        Command::Check { folder, fingerprint } => check(&folder, fingerprint),
    }
}

fn part(name: &str) -> Result<Part, String> {
    let mut parts = [Part::Hub, Part::App, Part::Helper, Part::Relay].into_iter();
    parts.find(|part| part.name() == name).ok_or_else(|| "hub, app, helper or relay".into())
}

fn new_key(file: &Path) -> anyhow::Result<()> {
    let key = Key::generate()?;
    let fingerprint = ReleaseKey::new(key.as_bytes())?.fingerprint();
    let text = format!(
        "The release key of Private Home Hub\n\n{}\n\nAnyone with this key can install programs on the computers of \
         everyone who uses this Private Home Hub. Keep it private,\nand store a second copy somewhere safe, such as \
         on paper or in a password manager. Without it, nobody can publish\nupdates that existing hubs accept.\n\nIts \
         fingerprint, which isn't secret:\n{fingerprint}\n",
        key.reveal().as_str()
    );
    // Never writes over a key, which could not be brought back.
    let mut options = fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut new = options.open(file).with_context(|| format!("couldn't create {}", file.display()))?;
    std::io::Write::write_all(&mut new, text.as_bytes())?;
    new.sync_all()?;
    println!("{fingerprint}");
    Ok(())
}

/// Reads it from the file that `new-key` made, or from any other text with the key in a line of its own.
fn read_key(file: &Path) -> anyhow::Result<ReleaseKey> {
    let text = fs::read_to_string(file).with_context(|| format!("couldn't read {}", file.display()))?;
    let key = text.lines().find_map(|line| line.trim().parse::<Key>().ok()).context("there is no key in this file")?;
    Ok(ReleaseKey::new(key.as_bytes())?)
}

fn ending(target: &str) -> &'static str {
    if target.contains("windows") { ".exe" } else { "" }
}

fn extras(files: &Path, programs: &Path, target: &str, to: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(to)?;
    let pack = |name: &str, files: &[PathBuf]| -> anyhow::Result<()> {
        let package = to.join(format!("{EXTRA}{name}{ENDING}"));
        hub_release::pack(&files.iter().map(PathBuf::as_path).collect::<Vec<_>>(), &package)
            .with_context(|| format!("couldn't pack {name}"))?;
        println!("{}", package.display());
        Ok(())
    };
    for extra in sorted(files)? {
        let name = extra.file_name().and_then(|name| name.to_str()).context("a name isn't text")?;
        pack(name, &sorted(&extra)?)?;
    }
    let program = programs.join(format!("{}{}", hub_figures::DRAWER, ending(target)));
    pack(&format!("diagrams-{target}"), &[program])
}

/// In the same order everywhere, so that the same files make the same package.
fn sorted(folder: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let files = fs::read_dir(folder).with_context(|| format!("couldn't read {}", folder.display()))?;
    let mut files = files.map(|file| Ok(file?.path())).collect::<anyhow::Result<Vec<_>>>()?;
    files.sort();
    Ok(files)
}

fn pack(part: Part, target: &str, from: &Path, to: &Path) -> anyhow::Result<()> {
    let ending = ending(target);
    let programs = match part {
        Part::Hub => vec![hub_keeper::SERVER, hub_keeper::KEEPER],
        Part::App => vec!["homehub"],
        Part::Helper => vec!["homehub-helper"],
        Part::Relay => vec!["homehub-relay"],
        Part::Other => vec![],
    };
    let mut files: Vec<PathBuf> = programs.iter().map(|program| from.join(format!("{program}{ending}"))).collect();
    if target.contains("windows") && part == Part::Hub {
        files.extend(hub_keeper::LIBRARIES.map(|library| from.join(library)));
    }
    if part == Part::Hub {
        // Built elsewhere, because they are the same for several systems or made with other tools.
        let others = [hub_keeper::FUNNEL, hub_keeper::SMART_HOME].map(|program| format!("{program}{ending}"));
        let others = others.into_iter().chain([hub_keeper::SITE.to_owned()]);
        files.extend(others.map(|file| from.join(file)).filter(|file| file.exists()));
    }
    if let Some(missing) = files.iter().find(|file| !file.exists()) {
        bail!("{} is missing", missing.display());
    }
    fs::create_dir_all(to)?;
    let package = to.join(format!("private-home-hub-{}-{target}{ENDING}", part.name()));
    hub_release::pack(&files.iter().map(PathBuf::as_path).collect::<Vec<_>>(), &package)?;
    println!("{}", package.display());
    Ok(())
}

/// What a package is follows from its name, see [`pack`].
fn read_package(path: &Path) -> anyhow::Result<Option<Package>> {
    let Some(file) = path.file_name().and_then(|name| name.to_str()) else { return Ok(None) };
    let name = file.strip_prefix("private-home-hub-").and_then(|name| name.strip_suffix(ENDING));
    let Some((name, target)) = name.and_then(|name| name.split_once('-')) else { return Ok(None) };
    let part = part(name).map_err(anyhow::Error::msg)?;
    Ok(Some(Package { part, target: target.into(), download: download(path, file)? }))
}

fn download(path: &Path, file: &str) -> anyhow::Result<Download> {
    let (fingerprint, size) = hub_release::fingerprint(path)?;
    Ok(Download { file: file.into(), size, fingerprint })
}

fn describe(folder: &Path, version: Version, news: &Path) -> anyhow::Result<()> {
    let source: Version = env!("CARGO_PKG_VERSION").parse()?;
    ensure!(version > source, "programs built from source have version {source}, so a release needs a higher one");
    let news = news::of(&version, &fs::read_to_string(news).with_context(|| format!("{}", news.display()))?);
    ensure!(!news.is_empty(), "the release notes for version {version} are missing");
    let (mut packages, mut extras) = (Vec::new(), Vec::new());
    for path in sorted(folder)? {
        match path.file_name().and_then(|name| name.to_str()) {
            Some(file) if file.starts_with(EXTRA) && file.ends_with(ENDING) || file == Source::CARD_FILE => {
                extras.push(download(&path, file)?);
            }
            _ => packages.extend(read_package(&path)?),
        }
    }
    ensure!(!packages.is_empty(), "there are no packages in {}", folder.display());
    let from = FROM.map(str::parse::<Version>).transpose()?;
    ensure!(
        from.as_ref().is_none_or(|from| *from < version),
        "version {version} can't need itself or a later one first"
    );
    let release = Release { version, made: Timestamp::now(), from, news, packages, extras };
    fs::write(folder.join(UNSIGNED), serde_json::to_vec_pretty(&release)?)?;
    print(&release);
    Ok(())
}

fn sign(folder: &Path, key: &ReleaseKey) -> anyhow::Result<()> {
    let unsigned = folder.join(UNSIGNED);
    let text = fs::read(&unsigned).with_context(|| format!("couldn't read {}", unsigned.display()))?;
    let release: Release = serde_json::from_slice(&text)?;
    let sealed = release.seal(key)?;
    fs::write(folder.join(RELEASE), serde_json::to_vec_pretty(&sealed)?)?;
    // What a hub will read, and not what was meant.
    print(&sealed.open_from(&[key.fingerprint()])?);
    Ok(())
}

fn check(folder: &Path, fingerprint: Fingerprint) -> anyhow::Result<()> {
    let sealed: Sealed = serde_json::from_slice(&fs::read(folder.join(RELEASE))?)?;
    let release = sealed.open_from(&[fingerprint])?;
    for Download { file, size, fingerprint } in downloads(&release) {
        ensure!(
            hub_release::fingerprint(&folder.join(file))? == (fingerprint.clone(), *size),
            "{file} is another file"
        );
    }
    print(&release);
    Ok(())
}

fn downloads(release: &Release) -> impl Iterator<Item = &Download> {
    release.packages.iter().map(|package| &package.download).chain(&release.extras)
}

fn print(release: &Release) {
    println!("Version {} of {}", release.version, release.made);
    release.news.iter().for_each(|line| println!("  {line}"));
    if let Some(from) = &release.from {
        println!("  Hubs older than {from} install that version first");
    }
    for Download { file, size, fingerprint } in downloads(release) {
        println!("{:>8.1} MB  {fingerprint}  {file}", *size as f64 / 1e6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_packed_and_signed() {
        let folder = tempfile::tempdir().unwrap();
        let here = folder.path();
        let (key, news, built, out) =
            (here.join("key.txt"), here.join("NEWS.md"), here.join("built"), here.join("out"));
        new_key(&key).unwrap();
        assert!(new_key(&key).is_err(), "a key is never lost by accident");
        fs::write(&news, "# News\n\n## 2.0.0\n\n- Snow on the\n  first page\n- Faster\n\n## 1.0.0\n\n- Old\n").unwrap();
        fs::create_dir(&built).unwrap();
        for program in ["homehub-server.exe", "homehub-background.exe", "homehub.exe", "homehub", "unrelated.exe"] {
            fs::write(built.join(program), program).unwrap();
        }
        assert!(pack(Part::Hub, "x86_64-pc-windows-msvc", &built, &out).is_err(), "the libraries are missing");
        for library in hub_keeper::LIBRARIES {
            fs::write(built.join(library), library).unwrap();
        }
        let page = here.join("page");
        fs::create_dir(&page).unwrap();
        fs::write(page.join("index.html"), "<p>").unwrap();
        hub_web_pages::pack(&page, &built.join(hub_keeper::SITE)).unwrap();
        fs::write(built.join("homehub-funnel.exe"), "another program").unwrap();
        let windows = "x86_64-pc-windows-msvc";
        pack(Part::Hub, windows, &built, &out).unwrap();
        pack(Part::App, windows, &built, &out).unwrap();
        fs::write(out.join("PrivateHomeHubSetup.exe"), "").unwrap();
        fs::write(out.join(Source::CARD_FILE), "a whole system").unwrap();
        let files = here.join("files");
        fs::create_dir_all(files.join("noise-cancellation")).unwrap();
        fs::write(files.join("noise-cancellation/noise.onnx"), "a model").unwrap();
        fs::write(built.join("homehub-diagrams.exe"), "a program").unwrap();
        extras(&files, &built, windows, &out).unwrap();

        let key = read_key(&key).unwrap();
        describe(&out, Version::new(2, 0, 0), &news).unwrap();
        // The key is on a computer that has none of the packages.
        let elsewhere = here.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::rename(out.join(UNSIGNED), elsewhere.join(UNSIGNED)).unwrap();
        sign(&elsewhere, &key).unwrap();
        fs::rename(elsewhere.join(RELEASE), out.join(RELEASE)).unwrap();
        check(&out, key.fingerprint()).unwrap();
        let sealed: Sealed = serde_json::from_slice(&fs::read(out.join(RELEASE)).unwrap()).unwrap();
        let release = sealed.open_from(&[key.fingerprint()]).unwrap();
        assert_eq!(release.news, ["Snow on the first page", "Faster"]);
        assert_eq!(release.packages.len(), 2);
        let names: Vec<&str> = release.extras.iter().map(|extra| extra.file.as_str()).collect();
        let [diagrams, noise] = ["extra-diagrams-x86_64-pc-windows-msvc.tar.zst", "extra-noise-cancellation.tar.zst"];
        assert_eq!(names, [Source::CARD_FILE, diagrams, noise]);
        let hub = &release.package_for(Part::Hub, windows).unwrap().download;
        hub_release::unpack(&out.join(&hub.file), &here.join("programs")).unwrap();
        assert_eq!(fs::read_dir(here.join("programs")).unwrap().count(), 7);

        assert!(describe(&out, Version::new(3, 0, 0), &news).is_err(), "nobody has said what is new");
        assert!(describe(&out, Version::new(0, 1, 0), &news).is_err(), "programs from source would seem as new");
        fs::write(out.join(&hub.file), "something else").unwrap();
        assert!(check(&out, key.fingerprint()).is_err());
    }
}
