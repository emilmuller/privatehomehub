//! What commands run in.

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::{collections::HashMap, ffi::OsString, process::Stdio, sync::LazyLock, time::Duration};

use tokio::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(unix, allow(dead_code))]
pub enum Shell {
    /// Also on Windows where git is installed, because models know it far better than PowerShell.
    Bash(PathBuf),
    /// Version 7, which has to be installed.
    PowerShell(PathBuf),
    /// The old one, which every Windows has.
    WindowsPowerShell,
}

/// What programs should know: nobody is there to answer a question or to look at a page, and nobody needs colors.
const NOBODY_IS_THERE: [(&str, &str); 26] = [
    ("PAGER", "cat"),
    ("GIT_PAGER", "cat"),
    ("GH_PAGER", "cat"),
    ("AWS_PAGER", ""),
    ("TERM", "dumb"),
    ("NO_COLOR", "1"),
    ("CI", "true"),
    ("GIT_EDITOR", "true"),
    ("GIT_SEQUENCE_EDITOR", "true"),
    ("EDITOR", "true"),
    ("VISUAL", "true"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("GH_PROMPT_DISABLED", "1"),
    ("PYTHONUNBUFFERED", "1"),
    ("PYTHONUTF8", "1"),
    ("PIP_NO_INPUT", "1"),
    ("PIP_DISABLE_PIP_VERSION_CHECK", "1"),
    ("npm_config_yes", "true"),
    ("npm_config_fund", "false"),
    ("npm_config_audit", "false"),
    ("npm_config_progress", "false"),
    ("npm_config_update_notifier", "false"),
    ("CARGO_TERM_PROGRESS_WHEN", "never"),
    ("DEBIAN_FRONTEND", "noninteractive"),
    ("DOTNET_CLI_TELEMETRY_OPTOUT", "1"),
];

/// The same program is called this on some computers and that on others. The AI often writes the one that is not there.
const TWO_NAMES: [(&str, &str); 4] = [("python3", "python"), ("python", "python3"), ("pip3", "pip"), ("pip", "pip3")];

#[cfg(windows)]
const COMMAND: &str = "HOMEHUB_COMMAND";
/// Programs of Windows itself, and `cmd` and PowerShell, write in the letters of the console they are started in. Without
/// this, those are from the time of DOS, and `æ` comes out as something else.
#[cfg(windows)]
const IN_UTF_8: &str = "chcp.com 65001 > /dev/null 2>&1";

impl Shell {
    #[cfg(unix)]
    pub fn here() -> Self {
        let bash = ["/bin/bash", "/usr/bin/bash"].into_iter().map(PathBuf::from).find(|bash| bash.exists());
        Self::Bash(bash.or_else(|| which::which("bash").ok()).unwrap_or_else(|| "/bin/sh".into()))
    }

    #[cfg(windows)]
    pub fn here() -> Self {
        if let Some(bash) = git_bash() {
            return Self::Bash(bash);
        }
        let installed =
            std::env::var_os("ProgramFiles").map(|programs| Path::new(&programs).join("PowerShell/7/pwsh.exe"));
        match which::which("pwsh").ok().or(installed.filter(|place| place.exists())) {
            Some(place) => Self::PowerShell(place),
            None => Self::WindowsPowerShell,
        }
    }

    /// For the AI, which has to write for it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Bash(_) if cfg!(windows) => "Git Bash",
            Self::Bash(place) if place.ends_with("sh") => "sh",
            Self::Bash(_) => "bash",
            Self::PowerShell(_) => "PowerShell 7",
            Self::WindowsPowerShell => "Windows PowerShell 5.1, which does not know && and ||",
        }
    }

    pub fn command(&self, text: &str) -> Command {
        let names = self.other_names(text, is_installed);
        let mut command = match self {
            #[cfg(unix)]
            Self::Bash(place) => {
                let mut command = Command::new(place);
                command.args(["-c", &format!("{names}{text}")]);
                command
            }
            // It cuts what is longer than about 8 KB when it reads its own command line, so the text comes another way.
            // The coding agent pi has found that out.
            #[cfg(windows)]
            Self::Bash(place) => {
                let mut command = Command::new(place);
                let script = format!("{IN_UTF_8}; {names}eval -- \"unset {COMMAND}; ${COMMAND}\"");
                command.args(["-c", &script]).env(COMMAND, text);
                command
            }
            Self::PowerShell(place) => power_shell(place.clone(), &names, text),
            Self::WindowsPowerShell => power_shell("powershell.exe".into(), &names, text),
        };
        #[cfg(unix)]
        command.envs(&*OF_THE_PERSON);
        command.envs(NOBODY_IS_THERE);
        command
    }

    /// Lets a program be found by its other name if the command uses one that is not there.
    fn other_names(&self, text: &str, is_there: impl Fn(&str) -> bool) -> String {
        let is_used = |name: &str| text.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word == name);
        let missing = TWO_NAMES.iter().filter(|(name, _)| is_used(name) && !is_there(name));
        let other = missing.filter(|(_, other)| is_there(other)).map(|(name, other)| match self {
            Self::Bash(_) => format!("{name}() {{ {other} \"$@\"; }}; "),
            Self::PowerShell(_) | Self::WindowsPowerShell => format!("Set-Alias {name} {other}; "),
        });
        other.collect()
    }
}

/// What the person has set up for their own commands, such as where Homebrew, Node.js or Rust are. A program that was not
/// started in a terminal does not know any of it.
#[cfg(unix)]
static OF_THE_PERSON: LazyLock<HashMap<OsString, OsString>> = LazyLock::new(|| {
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
    let said = crate::about::output_within(&mut asked, Duration::from_secs(10)).unwrap_or_default();
    let begin = [BEGIN.as_bytes(), b"\n"].concat();
    let Some(at) = said.windows(begin.len()).position(|part| part == begin) else { return HashMap::new() };
    let all = said[at + begin.len()..].split(|byte| *byte == 0).filter_map(|one| {
        let (name, value) = one.split_at(one.iter().position(|byte| *byte == b'=')?);
        Some((OsString::from_vec(name.to_vec()), OsString::from_vec(value[1..].to_vec())))
    });
    all.filter(|(name, _)| NOT_THEIRS.iter().all(|not| name != not)).collect()
});

/// Where a program is that commands can use.
pub fn find(program: &str) -> Option<PathBuf> {
    #[cfg(unix)]
    if let Some(path) = OF_THE_PERSON.get(std::ffi::OsStr::new("PATH")) {
        return which::which_in(program, Some(path), "/").ok();
    }
    which::which(program).ok()
}

pub fn is_installed(program: &str) -> bool {
    find(program).is_some_and(|place| !(program.starts_with("python") && only_opens_the_store(&place)))
}

/// Windows has something called python that is none. The real one can lie in the same folder, but never alone.
fn only_opens_the_store(python: &Path) -> bool {
    let is_there = |name: &str| python.with_file_name(name).symlink_metadata().is_ok();
    python.components().any(|part| part.as_os_str() == "WindowsApps")
        && !["pip.exe", "py.exe", "pymanager.exe"].into_iter().any(is_there)
}

fn power_shell(place: PathBuf, names: &str, text: &str) -> Command {
    // On lines of their own, so that messages about mistakes only show what the AI wrote. PowerShell would turn every
    // code of another program into 1.
    let script = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; {names}\n{text}\n\
         if (-not $?) {{ if ($LASTEXITCODE) {{ exit $LASTEXITCODE }}; exit 1 }}; exit 0"
    );
    let mut command = Command::new(place);
    // Without the policy, not even npm would start.
    command.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script]);
    command
}

/// Only the one that comes with git. The `bash.exe` of Windows itself starts another system.
#[cfg(windows)]
fn git_bash() -> Option<PathBuf> {
    let folders = [("ProgramFiles", "Git"), ("ProgramFiles(x86)", "Git"), ("LOCALAPPDATA", "Programs/Git")];
    let usual = folders.into_iter().filter_map(|(name, git)| Some(Path::new(&std::env::var_os(name)?).join(git)));
    let git = which::which("git").ok();
    let elsewhere = git.iter().flat_map(|git| git.ancestors().skip(2).take(3).map(ToOwned::to_owned));
    usual.chain(elsewhere).map(|git| git.join("bin").join("bash.exe")).find(|bash| bash.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_found_by_its_other_name() {
        let bash = Shell::Bash("bash".into());
        let names = |there: &[&str], text: &str| bash.other_names(text, |name| there.contains(&name));
        assert_eq!(names(&["python"], "cd a && python3 b.py"), "python3() { python \"$@\"; }; ");
        assert_eq!(names(&["python3"], "python -m http.server"), "python() { python3 \"$@\"; }; ");
        assert_eq!(names(&["python", "python3"], "python3 b.py"), "");
        assert_eq!(names(&[], "python3 b.py"), "");
        assert_eq!(names(&["python"], "cat mypython3.txt"), "");
        let names = Shell::WindowsPowerShell.other_names("python3 b.py", |name| name == "python");
        assert_eq!(names, "Set-Alias python3 python; ");
    }

    #[test]
    fn the_store_is_no_python() {
        let folder = tempfile::tempdir().unwrap();
        let apps = folder.path().join("WindowsApps");
        std::fs::create_dir(&apps).unwrap();
        let python = apps.join("python.exe");
        std::fs::write(&python, "").unwrap();
        assert!(only_opens_the_store(&python));
        std::fs::write(apps.join("pip.exe"), "").unwrap();
        assert!(!only_opens_the_store(&python));
        assert!(!only_opens_the_store(Path::new("C:/Python314/python.exe")));
    }
}
