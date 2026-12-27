use anyhow::Context;
use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};

use crate::Program;

/// Among the programs that Windows starts when somebody signs in.
#[derive(Clone)]
pub struct Entry(AutoLaunch);

impl Entry {
    pub fn new(program: &Program) -> anyhow::Result<Self> {
        let entry = AutoLaunchBuilder::new()
            .set_app_name(&in_one_word(program.name))
            .set_app_path(program.path.to_str().context("this program is in a folder with an unusual name")?)
            .set_args(program.arguments)
            .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
            .build()?;
        Ok(Self(entry))
    }

    pub fn is_on(&self) -> anyhow::Result<bool> {
        Ok(self.0.is_enabled()?)
    }

    pub fn set(&self, on: bool) -> anyhow::Result<()> {
        Ok(if on { self.0.enable() } else { self.0.disable() }?)
    }

    /// Starts it now. False if the system leaves that to others.
    pub fn start(&self) -> anyhow::Result<bool> {
        Ok(false)
    }

    /// Ends it now. False if the system leaves that to others.
    pub fn stop(&self) -> anyhow::Result<bool> {
        Ok(false)
    }
}

/// Such as `PrivateHomeHub`.
fn in_one_word(name: &str) -> String {
    let with_capital = |word: &str| {
        let (first, rest) = word.split_at_checked(1).unwrap_or((word, ""));
        first.to_uppercase() + rest
    };
    name.split('-').map(with_capital).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_stay_what_they_were() {
        assert_eq!(super::in_one_word("private-home-hub"), "PrivateHomeHub");
    }
}
