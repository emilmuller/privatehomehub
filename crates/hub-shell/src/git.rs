//! What git needs in a sandbox: the memory of the repository, which can lie elsewhere, and how the person has set up git.
//!
//! git runs programs that the settings and the hooks of a repository name, also when the person uses it later on their
//! own. So those stay as they are.

use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use crate::{output_within, person::Person, shell::find};

/// What a sandbox gets for the repository that a folder belongs to, besides the folder itself.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Repository {
    pub reads: Vec<PathBuf>,
    pub writes: Vec<PathBuf>,
    /// What stays as it is.
    pub keeps: Vec<PathBuf>,
}

/// What has to stay as it is for whatever else works in a folder in a sandbox.
pub fn kept_in(folder: &Path) -> Vec<PathBuf> {
    Repository::around(folder, &Person::here()).keeps
}

impl Repository {
    pub fn around(folder: &Path, person: &Person) -> Self {
        let mut found = Self::default();
        // Some people keep the settings in their home in git. That doesn't make their home a project.
        let mut roots = folder.ancestors().take_while(|root| !person.is_personal(root));
        let Some(root) = roots.find(|root| root.join(".git").exists()) else { return found };
        let memory = root.join(".git");
        if root != folder {
            found.reads.push(root.to_owned());
        }
        let memory = if memory.is_dir() {
            if root != folder {
                found.writes.push(memory.clone());
            }
            memory
        } else {
            // The folder is another place to work on a repository, or a part of a larger one.
            let Some(memory) = memory_elsewhere(root) else { return found };
            found.writes.push(memory.clone());
            memory
        };
        let mut repositories = vec![memory.clone()];
        parts(&memory.join("modules"), 0, &mut repositories);
        for repository in repositories {
            // Without the folder, somebody could make one.
            let _ = fs::create_dir(repository.join("hooks"));
            let kept = ["config", "config.worktree", "hooks"].map(|name| repository.join(name));
            found.keeps.extend(kept.into_iter().filter(|kept| kept.exists()));
        }
        found
    }
}

/// Whether git keeps its memory of a repository in a folder.
fn is_memory(folder: &Path) -> bool {
    folder.join("HEAD").is_file() && folder.join("objects").is_dir()
}

/// The repositories in a repository. Their names can have several parts.
fn parts(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    const DEEPEST: usize = 5;
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let place = entry.path();
        if is_memory(&place) {
            parts(&place.join("modules"), 0, found);
            found.push(place);
        } else if depth < DEEPEST && place.is_dir() {
            parts(&place, depth + 1, found);
        }
    }
}

/// A folder can say that its memory is anywhere, so that place has to know the folder as well.
fn memory_elsewhere(root: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(root.join(".git")).ok()?;
    let memory = root.join(text.strip_prefix("gitdir:")?.trim()).canonicalize().ok()?;
    let real = root.canonicalize().ok()?;
    if let Ok(common) = fs::read_to_string(memory.join("commondir")) {
        // Another place to work. Its memory names the file that led here.
        let back = memory.join(fs::read_to_string(memory.join("gitdir")).ok()?.trim());
        let common = memory.join(common.trim()).canonicalize().ok()?;
        let is_known = back.canonicalize().ok()? == real.join(".git") && memory.starts_with(common.join("worktrees"));
        return (is_known && is_memory(&common)).then_some(common);
    }
    // A part of a larger repository. Its settings name the folder.
    let config = fs::read_to_string(memory.join("config")).ok()?;
    let named = config.lines().find_map(|line| line.trim().strip_prefix("worktree")?.trim().strip_prefix('='))?;
    let is_known = memory.join(named.trim().trim_matches('"')).canonicalize().ok()? == real;
    (is_known && is_memory(&memory)).then_some(memory)
}

/// What git may know in a sandbox of how the person has set it up. Everything else could name a program or hold a key.
const HARMLESS: &[&str] = &[
    "user.name",
    "user.email",
    "author.",
    "committer.",
    "branch.autosetupmerge",
    "branch.autosetuprebase",
    "branch.sort",
    "commit.gpgsign",
    "commit.status",
    "commit.verbose",
    "core.abbrev",
    "core.autocrlf",
    "core.eol",
    "core.filemode",
    "core.fscache",
    "core.ignorecase",
    "core.longpaths",
    "core.precomposeunicode",
    "core.quotepath",
    "core.safecrlf",
    "core.symlinks",
    "core.whitespace",
    "diff.algorithm",
    "diff.colormoved",
    "diff.mnemonicprefix",
    "diff.renames",
    "fetch.prune",
    "fetch.prunetags",
    "filter.lfs.",
    "http.sslbackend",
    "init.defaultbranch",
    "merge.conflictstyle",
    "merge.ff",
    "pull.ff",
    "pull.rebase",
    "push.autosetupremote",
    "push.default",
    "rebase.",
    "rerere.",
    "safe.directory",
    "tag.gpgsign",
    "tag.sort",
];

/// The settings of the person for a folder, as a file that git reads. Nothing if they have no git.
pub fn settings(folder: &Path) -> Option<String> {
    let mut git = Command::new(find("git")?);
    // It only reads them, so nothing that a project names is run.
    git.arg("-C").arg(folder).args(["config", "--list", "--includes", "--show-scope", "--null"]);
    git.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git, crate::process::NO_WINDOW);
    Some(written(&output_within(&mut git, Duration::from_secs(10))?))
}

/// Writes down again what `git config --list --show-scope --null` says.
fn written(listed: &[u8]) -> String {
    let listed = String::from_utf8_lossy(listed);
    let mut parts = listed.split('\0');
    let mut text = String::new();
    while let (Some(scope), Some(setting)) = (parts.next(), parts.next()) {
        // What the repository says, git reads there.
        if !["system", "global"].contains(&scope) {
            continue;
        }
        // Without a value it is only turned on.
        let (name, value) = setting.split_once('\n').unwrap_or((setting, "true"));
        let is_harmless = |known: &&str| match known.ends_with('.') {
            true => name.starts_with(*known),
            false => name == *known,
        };
        let Some((section, key)) = name.rsplit_once('.').filter(|_| HARMLESS.iter().any(|known| is_harmless(&known)))
        else {
            continue;
        };
        let escaped = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        let section = match section.split_once('.') {
            Some((section, part)) => format!("{section} \"{}\"", escaped(part)),
            None => section.into(),
        };
        let _ = writeln!(text, "[{section}]\n\t{key} = \"{}\"", escaped(value));
    }
    text
}

/// What git leaves out everywhere, because the person wants that.
pub fn left_out(person: &Person) -> Option<String> {
    let home = person.folder("XDG_CONFIG_HOME").unwrap_or_else(|| person.home.join(".config"));
    let usual = [home.join("git/ignore"), person.home.join(".gitignore_global"), person.home.join(".gitignore")];
    usual.into_iter().find_map(|file| fs::read_to_string(file).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(folder: &Path, args: &[&str]) {
        let mut git = Command::new("git");
        git.args(["-c", "user.name=Kim", "-c", "user.email=kim@example.com", "-c", "protocol.file.allow=always"]);
        assert!(git.args(args).current_dir(folder).output().unwrap().status.success(), "{args:?}");
    }

    #[test]
    fn the_memory_of_a_repository_is_found() {
        let place = tempfile::tempdir().unwrap();
        let place = place.path().canonicalize().unwrap();
        // git doesn't understand this way to write it, which Windows prefers.
        let place = PathBuf::from(place.to_str().unwrap().trim_start_matches(r"\\?\"));
        let person = Person { home: place.join("home"), ..Person::default() };
        let (first, other) = (place.join("home/first"), place.join("home/other"));
        fs::create_dir_all(first.join("app/src")).unwrap();
        assert_eq!(Repository::around(&first, &person), Repository::default());
        git(&first, &["init"]);
        git(&first, &["commit", "--allow-empty", "-m", "First"]);
        let memory = first.join(".git");
        let kept = vec![memory.join("config"), memory.join("hooks")];

        let found = Repository::around(&first, &person);
        assert_eq!(found, Repository { keeps: kept.clone(), ..Repository::default() });
        let found = Repository::around(&first.join("app/src"), &person);
        let wanted = Repository { reads: vec![first.clone()], writes: vec![memory.clone()], keeps: kept.clone() };
        assert_eq!(found, wanted);

        // Another place to work on it.
        git(&first, &["worktree", "add", "../other"]);
        let found = Repository::around(&other, &person);
        assert_eq!(found, Repository { reads: vec![], writes: vec![memory.clone()], keeps: kept.clone() });
        // Whoever only says so gets nothing.
        let liar = place.join("home/liar");
        fs::create_dir(&liar).unwrap();
        fs::copy(other.join(".git"), liar.join(".git")).unwrap();
        assert_eq!(Repository::around(&liar, &person), Repository::default());
        fs::write(liar.join(".git"), format!("gitdir: {}", memory.display())).unwrap();
        assert_eq!(Repository::around(&liar, &person), Repository::default());

        // One in another one.
        git(&first, &["submodule", "add", other.to_str().unwrap(), "parts/other"]);
        let part = memory.join("modules/parts/other");
        let found = Repository::around(&first.join("parts/other"), &person);
        assert_eq!(found.writes, [part.clone()]);
        assert!(Repository::around(&first, &person).keeps.contains(&part.join("config")));

        // Settings that somebody keeps in git.
        git(&place.join("home"), &["init"]);
        let new = place.join("home/new");
        fs::create_dir(&new).unwrap();
        assert_eq!(Repository::around(&new, &person), Repository::default());
    }

    #[test]
    fn only_harmless_settings_come_along() {
        let listed = "system\0core.autocrlf\ninput\0global\0user.name\nKim \"K\" \\ Lee\0global\0credential.helper\n\
                      store\0global\0core.sshcommand\nevil\0global\0filter.lfs.clean\ngit-lfs clean -- %f\0local\0\
                      user.name\nOther\0global\0rebase.autostash\0global\0url.git@a:.insteadof\nhttps://a/\0";
        let wanted = "[core]\n\tautocrlf = \"input\"\n[user]\n\tname = \"Kim \\\"K\\\" \\\\ Lee\"\n\
                      [filter \"lfs\"]\n\tclean = \"git-lfs clean -- %f\"\n[rebase]\n\tautostash = \"true\"\n";
        assert_eq!(written(listed.as_bytes()), wanted);
    }
}
