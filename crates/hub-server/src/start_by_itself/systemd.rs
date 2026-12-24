use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, ensure};

const UNIT: &str = "private-home-hub.service";

/// A service of systemd that belongs to the user, so that nobody needs to be an administrator, and the hub may replace
/// its own programs.
#[derive(Clone)]
pub struct Entry {
    file: PathBuf,
    text: String,
}

impl Entry {
    pub fn new(program: &Path, arguments: &[String]) -> anyhow::Result<Self> {
        let folder = dirs::config_dir().context("this user has no folder for settings")?.join("systemd/user");
        let program = program.to_str().context("this program is in a folder with an unusual name")?;
        Ok(Self { file: folder.join(UNIT), text: text(program, arguments) })
    }

    pub fn is_on(&self) -> anyhow::Result<bool> {
        Ok(self.file.exists() && systemctl(&["is-enabled", "--quiet", UNIT]).is_ok())
    }

    pub fn set(&self, on: bool) -> anyhow::Result<()> {
        if on {
            fs::create_dir_all(self.file.parent().expect("it is in a folder"))?;
            fs::write(&self.file, &self.text)?;
            systemctl(&["daemon-reload"])?;
            systemctl(&["enable", UNIT])?;
            start_without_anybody();
        } else if self.file.exists() {
            // One that runs goes on.
            systemctl(&["disable", UNIT])?;
            fs::remove_file(&self.file)?;
            systemctl(&["daemon-reload"])?;
        }
        Ok(())
    }

    /// Systemd starts it again if it ends, and keeps an eye on it.
    pub fn start(&self) -> anyhow::Result<bool> {
        systemctl(&["restart", UNIT])?;
        Ok(true)
    }
}

fn text(program: &str, arguments: &[String]) -> String {
    let line: Vec<String> = [program].into_iter().chain(arguments.iter().map(String::as_str)).map(quoted).collect();
    format!(
        "[Unit]\nDescription=Private Home Hub\n\n\
         [Service]\nExecStart={}\nRestart=on-failure\nRestartSec=10\n\n\
         [Install]\nWantedBy=default.target\n",
        line.join(" ")
    )
}

/// Quotes a word so that systemd takes it as it is.
fn quoted(word: &str) -> String {
    let word = word.replace('\\', r"\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$");
    format!("\"{word}\"")
}

fn systemctl(what: &[&str]) -> anyhow::Result<()> {
    let mut command = Command::new("systemctl");
    command.arg("--user").args(what);
    // Somebody who came in without a session of their own, such as with `su`, does not know where theirs is.
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        command.env("XDG_RUNTIME_DIR", format!("/run/user/{}", rustix::process::getuid().as_raw()));
    }
    let done = command.output().context("this computer has no systemd to start the hub with")?;
    ensure!(done.status.success(), "systemd refused: {}", String::from_utf8_lossy(&done.stderr).trim());
    Ok(())
}

/// Nobody ever signs in to a small device that only runs the hub. This has systemd start what belongs to this user as
/// soon as the device is on.
fn start_without_anybody() {
    let allow = |program: &str, words: &[&str]| {
        Command::new(program).args(words).output().is_ok_and(|done| done.status.success())
    };
    let user = std::env::var("USER").unwrap_or_default();
    // Some systems only let an administrator do that, and small devices often let their user be one without asking.
    if !allow("loginctl", &["enable-linger"]) && !allow("sudo", &["-n", "loginctl", "enable-linger", &user]) {
        tracing::warn!(
            "The hub starts when its user signs in, and not before. `sudo loginctl enable-linger {user}` changes that."
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_gets_every_word_as_it_is() {
        let text =
            text("/home/bob/my hub/homehub-background", &["--data=/srv/100% \"ours\"".into(), "--address=$a".into()]);
        let line = text.lines().find(|line| line.starts_with("ExecStart=")).unwrap();
        assert_eq!(
            line,
            r#"ExecStart="/home/bob/my hub/homehub-background" "--data=/srv/100%% \"ours\"" "--address=$$a""#
        );
    }
}
