//! The hub as programs on a computer that take each other's place.

use std::path::Path;

use hub_keeper::{Aside, Step, Update};
use hub_postgres::Engine;

use crate::Config;

/// What no version changes, or can make again. The files themselves are named after what is in them, so a new version
/// only ever adds some.
pub const LEFT_OUT: &[&str] = &[
    "files",
    "uploads",
    "cache",
    "backup",
    "models",
    "weather",
    "map",
    "browser",
    "workroom",
    // It runs while the hub updates, and only starts in a new version once the hub works. Every version can read what the
    // next one writes, because nothing there may change its meaning.
    "smart-home",
    "logs",
    "control",
    "trouble.txt",
    "updates/packages",
    "postgres/programs",
];

/// Changes whenever a database has to change for a new version. If it is the same in two versions, the older one can go
/// on with what the newer one leaves.
const SHAPE_OF_DATA: &str = env!("HUB_SHAPE_OF_DATA");

const SHAPE_FILE: &str = "shape-of-data";

/// The programs that this hub is one of. `None` if they are not installed, such as while somebody develops them.
pub fn of_this_hub() -> Option<Update> {
    let this = std::env::current_exe().ok()?;
    if this.file_name()? != hub_keeper::file_name(hub_keeper::SERVER).as_str() {
        return None;
    }
    let programs = this.parent()?;
    programs.join(hub_keeper::file_name(hub_keeper::KEEPER)).exists().then(|| Update::of(programs, "hub"))
}

/// Before anything opens the data: brings back what was there if a new version did not work.
pub async fn sort_out(programs: &Update, config: &Config, data: &Path) -> anyhow::Result<()> {
    let Some(state) = programs.state().filter(|state| state.data == data) else { return Ok(()) };
    match state.step {
        Step::GoneBack => {
            tracing::warn!(
                "Version {} did not work: {}",
                state.to,
                state.reason.as_deref().unwrap_or("nobody knows why")
            );
            // The new version may have left it running.
            Engine::halt(&data.join("postgres"), config.postgres_programs.as_deref()).await?;
            let data = data.to_owned();
            tokio::task::spawn_blocking(move || Aside::new(&data, LEFT_OUT).bring_back()).await??;
            programs.is_over()?;
            tracing::info!("Everything is as it was before the update");
        }
        Step::ProgramsBack => programs.is_over()?,
        Step::Ready => programs.call_off()?,
        Step::Trying | Step::Proven | Step::Over => {}
    }
    Ok(())
}

/// This version works with the data as it is now. Says whether the version before could still use it.
pub fn is_proven(programs: &Update, data: &Path) -> anyhow::Result<()> {
    let before = std::fs::read_to_string(data.join(SHAPE_FILE)).unwrap_or_default();
    write_shape(data)?;
    Ok(programs.is_proven(before == SHAPE_OF_DATA)?)
}

/// For the version that comes after this one.
pub fn write_shape(data: &Path) -> std::io::Result<()> {
    std::fs::write(data.join(SHAPE_FILE), SHAPE_OF_DATA)
}
