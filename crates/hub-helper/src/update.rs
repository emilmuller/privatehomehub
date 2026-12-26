use std::path::PathBuf;

use hub_client::Worker;

use crate::kept::Kept;

/// A newer version of this program that is ready.
pub struct New(PathBuf);

/// Gets the helper that was made together with the hub, if it is newer than this one. Who made it is checked on the way.
pub async fn newest(worker: &Worker, kept: &Kept) -> anyhow::Result<Option<New>> {
    let Some(newer) = worker.hub().newer_helper().await? else { return Ok(None) };
    let programs = kept.folder().join("update");
    newer.get(&programs, |_| {}).await?;
    Ok(Some(New(programs.join(format!("homehub-helper{}", std::env::consts::EXE_SUFFIX)))))
}

impl New {
    pub fn replace_this(self) -> std::io::Result<()> {
        self_replace::self_replace(&self.0)?;
        std::fs::remove_file(&self.0)
    }
}
