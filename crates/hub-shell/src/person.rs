//! What the person has set up for their own commands: where programs are, and what those should know.

#[cfg(unix)]
use std::{collections::HashMap, process::Stdio, sync::LazyLock, time::Duration};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use crate::places::{NAMED, OF_TOOLS};

#[derive(Debug, Clone, Default)]
pub struct Person {
    pub home: PathBuf,
    pub variables: Vec<(OsString, OsString)>,
}

/// Whether a folder is one that nobody else should read all of, see [`Person::is_personal`].
pub fn is_personal(folder: &Path) -> bool {
    Person::here().is_personal(folder)
}

impl Person {
    pub fn here() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        #[cfg(unix)]
        if !OF_THE_PERSON.is_empty() {
            return Self { home, variables: OF_THE_PERSON.clone().into_iter().collect() };
        }
        // Windows keeps a few of its own among them, such as `=C:`.
        let is_real = |(name, _): &(OsString, _)| !name.as_encoded_bytes().starts_with(b"=");
        Self { home, variables: std::env::vars_os().filter(is_real).collect() }
    }

    /// What somebody else may know of it who only borrows this computer: which programs are installed and where they are,
    /// and nothing that is about the person.
    pub fn unnamed(self) -> Self {
        const OF_THE_SYSTEM: &[&str] = &[
            "ALLUSERSPROFILE",
            "COMMONPROGRAMFILES",
            "COMMONPROGRAMFILES(X86)",
            "COMMONPROGRAMW6432",
            "COMSPEC",
            "DRIVERDATA",
            "LANG",
            "LANGUAGE",
            "LOCALAPPDATA",
            "NUMBER_OF_PROCESSORS",
            "OS",
            "PATHEXT",
            "PROCESSOR_ARCHITECTURE",
            "PROCESSOR_IDENTIFIER",
            "PROGRAMDATA",
            "SYSTEMDRIVE",
            "TZ",
            "WINDIR",
        ];
        let is_program = |place: &Path| {
            !place.starts_with(&self.home) || OF_TOOLS.iter().any(|tool| place.starts_with(self.home.join(tool)))
        };
        let keep = |(name, value): &(OsString, OsString)| {
            let known = name.to_string_lossy().to_uppercase();
            if NAMED.iter().any(|named| named.eq_ignore_ascii_case(&known)) {
                return is_program(Path::new(value));
            }
            known.starts_with("LC_") || OF_THE_SYSTEM.contains(&known.as_str())
        };
        let mut variables: Vec<_> = self.variables.iter().filter(|one| keep(one)).cloned().collect();
        let path = self.path().into_iter().filter(|place| is_program(place));
        variables.push(("PATH".into(), std::env::join_paths(path).unwrap_or_default()));
        Self { home: self.home, variables }
    }

    pub fn variable(&self, name: &str) -> Option<&OsStr> {
        let is_it = |other: &OsStr| match cfg!(windows) {
            true => other.eq_ignore_ascii_case(name),
            false => other == name,
        };
        self.variables.iter().find(|(other, _)| is_it(other)).map(|(_, value)| value.as_os_str())
    }

    /// The folder that a variable names.
    pub fn folder(&self, name: &str) -> Option<PathBuf> {
        self.variable(name).map(PathBuf::from).filter(|folder| folder.is_absolute())
    }

    /// Where commands look for programs, in order.
    pub fn path(&self) -> Vec<PathBuf> {
        let mut all: Vec<_> =
            self.variable("PATH").map(|path| std::env::split_paths(path).collect()).unwrap_or_default();
        all.retain(|folder: &PathBuf| folder.is_absolute());
        all
    }

    /// Whether a folder is one that programs share with the person's own files and settings, so that nobody should read
    /// all of it.
    pub fn is_personal(&self, folder: &Path) -> bool {
        const SHARED: [&str; 14] = [
            "AppData/Local",
            "AppData/LocalLow",
            "AppData/Roaming",
            "Desktop",
            "Documents",
            "Downloads",
            "Library/Application Support",
            "Library/Caches",
            "Library/Preferences",
            "OneDrive",
            ".cache",
            ".config",
            ".local/share",
            ".local/state",
        ];
        folder.parent().is_none()
            || self.home.starts_with(folder)
            || SHARED.iter().any(|shared| self.home.join(shared).starts_with(folder))
            || ["ProgramData", "LOCALAPPDATA", "APPDATA"]
                .iter()
                .any(|name| self.folder(name).is_some_and(|it| it == folder))
    }
}

/// A program that was not started in a terminal does not know any of it, such as where Homebrew, Node.js or Rust are.
#[cfg(unix)]
pub static OF_THE_PERSON: LazyLock<HashMap<OsString, OsString>> = LazyLock::new(|| {
    use std::os::unix::ffi::OsStringExt;
    /// What the files of the person print by themselves comes before this.
    const BEGIN: &str = "--- hub ---";
    /// Only true for the shell that was asked.
    const NOT_THEIRS: [&str; 5] = ["PWD", "OLDPWD", "SHLVL", "_", "TERM"];
    let usual = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" };
    let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty()).unwrap_or_else(|| usual.into());
    let mut asked = std::process::Command::new(shell);
    asked.args(["-ilc", &format!("echo '{BEGIN}'; env -0")]);
    asked.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // It must not take over the terminal that this was started in.
    std::os::unix::process::CommandExt::process_group(&mut asked, 0);
    let said = crate::output_within(&mut asked, Duration::from_secs(10)).unwrap_or_default();
    let begin = [BEGIN.as_bytes(), b"\n"].concat();
    let Some(at) = said.windows(begin.len()).position(|part| part == begin) else { return HashMap::new() };
    let all = said[at + begin.len()..].split(|byte| *byte == 0).filter_map(|one| {
        let (name, value) = one.split_at(one.iter().position(|byte| *byte == b'=')?);
        Some((OsString::from_vec(name.to_vec()), OsString::from_vec(value[1..].to_vec())))
    });
    all.filter(|(name, _)| NOT_THEIRS.iter().all(|not| name != not)).collect()
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn somebody_else_learns_nothing_about_the_person() {
        let home = std::env::temp_dir().join("kim");
        let tools = std::env::temp_dir().join("tools");
        let path = [home.join(".cargo/bin"), home.join("Documents/secret project/bin"), tools.clone()];
        let variables = [
            ("PATH", std::env::join_paths(&path).unwrap()),
            ("LANG", "en_GB.UTF-8".into()),
            ("USERNAME", "kim".into()),
            ("COMPANY_PROJECT", "secret".into()),
            ("JAVA_HOME", tools.clone().into()),
            ("GOROOT", home.join("Documents/go").into()),
        ];
        let variables = variables.into_iter().map(|(name, value)| (name.into(), value)).collect();
        let known = Person { home, variables }.unnamed();
        assert_eq!(known.path(), [path[0].clone(), tools.clone()]);
        assert_eq!(known.folder("JAVA_HOME"), Some(tools));
        assert_eq!(known.variable("LANG"), Some("en_GB.UTF-8".as_ref()));
        for gone in ["USERNAME", "COMPANY_PROJECT", "GOROOT"] {
            assert_eq!(known.variable(gone), None);
        }
    }
}
