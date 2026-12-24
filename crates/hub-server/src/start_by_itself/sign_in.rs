use std::path::Path;

use anyhow::Context;
use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};

/// Among the programs that Windows or macOS starts when somebody signs in.
#[derive(Clone)]
pub struct Entry(AutoLaunch);

impl Entry {
    pub fn new(program: &Path, arguments: &[String]) -> anyhow::Result<Self> {
        let entry = AutoLaunchBuilder::new()
            .set_app_name(if hub_keeper::is_tryout() { "PrivateHomeHub.Test" } else { "PrivateHomeHub" })
            .set_app_path(program.to_str().context("this program is in a folder with an unusual name")?)
            .set_args(arguments)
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

    /// False if the system leaves that to others.
    pub fn start(&self) -> anyhow::Result<bool> {
        Ok(false)
    }
}
