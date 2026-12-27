use std::{fs, path::PathBuf, process::Command};

use anyhow::{Context, ensure};

use crate::Program;

/// An agent of launchd, which macOS lists among the login items under General.
#[derive(Clone)]
pub struct Entry {
    label: String,
    file: PathBuf,
    text: String,
}

impl Entry {
    pub fn new(program: &Program) -> anyhow::Result<Self> {
        let folder = dirs::home_dir().context("this user has no folder of their own")?.join("Library/LaunchAgents");
        let path = program.path.to_str().context("this program is in a folder with an unusual name")?;
        let label = format!("com.privatehomehub.{}", program.name);
        let text = text(&label, path, program.arguments);
        Ok(Self { file: folder.join(format!("{label}.plist")), label, text })
    }

    pub fn is_on(&self) -> anyhow::Result<bool> {
        Ok(self.file.exists())
    }

    pub fn set(&self, on: bool) -> anyhow::Result<()> {
        if on {
            fs::create_dir_all(self.file.parent().expect("it is in a folder"))?;
            fs::write(&self.file, &self.text)?;
        } else if self.file.exists() {
            // One that runs goes on.
            fs::remove_file(&self.file)?;
        }
        Ok(())
    }

    /// Starts it now, again if it runs already. Launchd starts it once more if it fails.
    pub fn start(&self) -> anyhow::Result<bool> {
        self.stop()?;
        let file = self.file.to_str().context("this user's folder has an unusual name")?;
        launchctl(&["bootstrap", &user(), file])?;
        Ok(true)
    }

    /// Ends it now.
    pub fn stop(&self) -> anyhow::Result<bool> {
        // It refuses if nothing runs, which is as good.
        let _ = launchctl(&["bootout", &format!("{}/{}", user(), self.label)]);
        Ok(true)
    }
}

/// Everything this user has started since they signed in.
fn user() -> String {
    format!("gui/{}", rustix::process::getuid().as_raw())
}

fn text(label: &str, program: &str, arguments: &[String]) -> String {
    let words = [program].into_iter().chain(arguments.iter().map(String::as_str));
    let words: String = words.map(|word| format!("        <string>{}</string>\n", quoted(word))).collect();
    // Without `Interactive`, macOS gives builds and tests less of the processor.
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>
{words}    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <dict>
        <key>SuccessfulExit</key>
        <false/>
    </dict>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#
    )
}

fn quoted(word: &str) -> String {
    word.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn launchctl(what: &[&str]) -> anyhow::Result<()> {
    let done = Command::new("/bin/launchctl").args(what).output()?;
    ensure!(done.status.success(), "launchd refused: {}", String::from_utf8_lossy(&done.stderr).trim());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launchd_understands_it() {
        let place = std::env::temp_dir().join(format!("hub-autostart-{}.plist", std::process::id()));
        fs::write(&place, text("com.privatehomehub.test", "/Users/bob/R&D/homehub-helper", &["work".into()])).unwrap();
        let checked = Command::new("/usr/bin/plutil").arg("-lint").arg(&place).output().unwrap();
        fs::remove_file(&place).unwrap();
        assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stdout));
    }
}
