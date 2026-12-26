//! Puts the hub onto a computer to stay, such as a small one that does nothing else. This is what `homehub-server install`
//! does, for the script that people run on it as well as for the app that sets it up from another computer.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use hub_keeper::{KEEPER, SERVER, file_name, files_of_hub, programs_folder};
use hub_release::{Part, version};

use crate::{Config, SETUP_LINK_FILE, StartByItself, control::is_ready, run::TROUBLE_FILE, stop};

/// The first start gets and makes the database, which takes a while on a small computer with a slow connection.
const PATIENCE: Duration = Duration::from_secs(15 * 60);

/// How a hub is that was just installed.
pub enum Installed {
    /// Nobody owns it yet. Whoever opens this link does from then on.
    New { setup_link: String },
    /// It was here before, and has these programs now.
    Known,
}

/// Puts the programs in place, starts the hub, and waits until it is there. With `by_itself` a new hub also starts
/// whenever the computer does. `say` hears what is going on, in words for people.
pub async fn install(config: &Config, by_itself: bool, say: impl Fn(&str)) -> anyhow::Result<Installed> {
    let (programs, data) = (programs_folder()?, config.data()?);
    std::fs::create_dir_all(&programs)?;
    let new = tempfile::tempdir_in(&programs)?;
    say("Installing the program files");
    get_programs(config, new.path()).await?;

    let is_here = programs.join(file_name(SERVER)).exists();
    if is_here {
        say("Stopping the current hub");
        stop_kept(&programs, &data).await?;
    }
    for program in files_of_hub(new.path())? {
        hub_keeper::rename(&new.path().join(&program), &programs.join(&program))
            .with_context(|| format!("Couldn't copy {program} to {}", programs.display()))?;
    }

    say("Starting the hub. The first start downloads the database and can take a few minutes");
    let _ = std::fs::remove_file(data.join(TROUBLE_FILE));
    let hub = StartByItself::in_folder(&programs, config)?
        .context("A hub that uses an external database can't be installed as a background program")?;
    match by_itself {
        // One that was here already stays the way its owner set it.
        true if !is_here => hub.set(true)?,
        true => {}
        false => hub.set(false)?,
    }
    hub.start_now()?;
    wait(&data).await
}

/// Stops the hub in a folder, together with whatever keeps it running.
pub async fn stop_kept(programs: &Path, data: &Path) -> anyhow::Result<bool> {
    // Whoever keeps the hub running hears it first, or it would start the hub again.
    let is_kept = hub_keeper::ask_to_stop(programs)?;
    let stopped = stop(data).await? || is_kept;
    if is_kept {
        let programs = programs.to_owned();
        tokio::task::spawn_blocking(move || hub_keeper::wait_until_gone(&programs)).await??;
    }
    Ok(stopped)
}

/// The programs next to this one, or those of the same version from where new versions come from.
async fn get_programs(config: &Config, to: &Path) -> anyhow::Result<()> {
    let this = std::env::current_exe()?;
    let here = this.parent().context("this program is in no folder")?;
    if here.join(file_name(KEEPER)).exists() {
        for file in files_of_hub(here)? {
            std::fs::copy(here.join(&file), to.join(&file))?;
        }
        return Ok(());
    }
    ensure!(hub_release::trusts_somebody(), "{} is missing next to this program", file_name(KEEPER));
    let source = config.updates_from()?;
    let release = source.of(&version()).await?.open()?;
    let package = to.join("package");
    source.fetch(&release.version, &release.package(Part::Hub)?.download, &package, |_| {}).await?;
    let unpacked = to.join("programs");
    let (from, into) = (package.clone(), unpacked.clone());
    tokio::task::spawn_blocking(move || hub_release::unpack(&from, &into)).await??;
    for file in files_of_hub(&unpacked)? {
        std::fs::rename(unpacked.join(&file), to.join(&file))?;
    }
    Ok(())
}

/// Waits until the hub is there, or has said why it cannot be.
async fn wait(data: &Path) -> anyhow::Result<Installed> {
    let since = Instant::now();
    while since.elapsed() < PATIENCE {
        let ready = tokio::time::timeout(Duration::from_secs(1), is_ready(data)).await;
        if let Ok(trouble) = std::fs::read_to_string(data.join(TROUBLE_FILE)) {
            bail!("The hub couldn't start: {trouble}");
        }
        if ready != Ok(true) {
            tokio::time::sleep(Duration::from_millis(300)).await;
            continue;
        }
        return Ok(match std::fs::read_to_string(data.join(SETUP_LINK_FILE)) {
            Ok(link) => Installed::New { setup_link: link.trim().into() },
            Err(_) => Installed::Known,
        });
    }
    bail!("The hub didn't start. See the log in {}", data.join("logs").display())
}
