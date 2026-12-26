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

const INSTALLING: &str = "Installing the program files";
const STOPPING: &str = "Stopping the current hub";
const STARTING: &str = "Starting the hub. The first start downloads the database and can take a few minutes";
const NOT_WITH_DATABASE: &str = "A hub that uses an external database can't be installed as a background program";

/// How a hub is that was just installed.
pub enum Installed {
    /// Nobody owns it yet. Whoever opens this link does from then on.
    New { setup_link: String },
    /// It was here before, and has these programs now.
    Known,
}

/// How somebody wants their hub.
#[derive(Debug, Clone, Copy)]
pub struct Wishes {
    /// A new hub also starts whenever the computer does.
    pub automatic: bool,
    /// It runs in the account of whoever installs it, as long as somebody has no way to become an administrator. Then
    /// everything they start can read its data. See `hub-service`.
    pub for_this_user: bool,
}

/// Puts the programs in place, starts the hub, and waits until it is there. `say` hears what is going on, in words for
/// people.
pub async fn install(config: &Config, wishes: Wishes, say: impl Fn(&str)) -> anyhow::Result<Installed> {
    if wishes.for_this_user || hub_keeper::is_tryout() || !hub_service::IS_POSSIBLE {
        install_for_this_user(config, wishes.automatic, say).await
    } else {
        install_service(config, wishes.automatic, say).await
    }
}

/// The hub gets an account of its own.
async fn install_service(config: &Config, automatic: bool, say: impl Fn(&str)) -> anyhow::Result<Installed> {
    ensure_administrator()?;
    let Some(arguments) = Config { data: None, ..config.clone() }.arguments()? else { bail!(NOT_WITH_DATABASE) };
    let programs = hub_service::programs_folder()?;
    std::fs::create_dir_all(&programs)?;
    let new = tempfile::tempdir_in(&programs)?;
    say(INSTALLING);
    get_programs(config, new.path()).await?;

    // It goes on the way its owner wanted it, unless somebody says something else now.
    let is_here = hub_service::state().is_some();
    let arguments = (!is_here || config.has_wishes()?).then_some(arguments);
    let automatic = (!is_here || !automatic).then_some(automatic);
    if is_here {
        say(STOPPING);
        blocking(hub_service::stop).await?;
    }
    if let Some(data) = &config.data {
        hub_service::set_data_folder(&std::path::absolute(data)?)?;
    }
    let data = hub_service::data_folder()?;
    blocking(move || hub_service::enter(arguments.as_deref(), automatic)).await?;
    put_in_place(new.path(), &programs)?;
    drop(new);
    let folder = data.clone();
    blocking(move || hub_service::give_programs(&programs).and_then(|()| hub_service::give_data(&folder))).await?;

    say(STARTING);
    let _ = std::fs::remove_file(data.join(TROUBLE_FILE));
    blocking(hub_service::start).await?;
    wait(&data).await
}

/// The hub belongs to whoever does this, and so does everything it has.
async fn install_for_this_user(config: &Config, by_itself: bool, say: impl Fn(&str)) -> anyhow::Result<Installed> {
    #[cfg(unix)]
    ensure!(!hub_service::is_administrator(), "Don't run this as root. Run it as the user who will run the hub");
    let (programs, data) = (programs_folder()?, config.data()?);
    std::fs::create_dir_all(&programs)?;
    let new = tempfile::tempdir_in(&programs)?;
    say(INSTALLING);
    get_programs(config, new.path()).await?;

    let is_here = programs.join(file_name(SERVER)).exists();
    if is_here {
        say(STOPPING);
        stop_kept(&programs, &data).await?;
    }
    put_in_place(new.path(), &programs)?;

    say(STARTING);
    let _ = std::fs::remove_file(data.join(TROUBLE_FILE));
    let hub = StartByItself::in_folder(&programs, config)?.context(NOT_WITH_DATABASE)?;
    match by_itself {
        // One that was here already stays the way its owner set it.
        true if !is_here => hub.set(true)?,
        true => {}
        false => hub.set(false)?,
    }
    hub.start_now()?;
    wait(&data).await
}

fn put_in_place(new: &Path, programs: &Path) -> anyhow::Result<()> {
    for program in files_of_hub(new)? {
        hub_keeper::rename(&new.join(&program), &programs.join(&program))
            .with_context(|| format!("Couldn't copy {program} to {}", programs.display()))?;
    }
    Ok(())
}

/// Removes the installed hub from this computer. Its data stays.
pub async fn uninstall() -> anyhow::Result<()> {
    ensure!(hub_service::state().is_some(), "The hub isn't installed on this computer");
    ensure_administrator()?;
    blocking(hub_service::take_away).await
}

/// Starts the installed hub if it does not run, and waits until it is there.
#[cfg(windows)]
pub async fn wake() -> anyhow::Result<()> {
    ensure_administrator()?;
    blocking(hub_service::start).await?;
    wait(&hub_service::data_folder()?).await.map(drop)
}

/// Before somebody does something to the installed hub.
pub fn ensure_administrator() -> anyhow::Result<()> {
    let how = if cfg!(windows) { "Open Terminal as administrator and try again" } else { "Run this with sudo" };
    ensure!(hub_service::is_administrator(), "This needs administrator rights. {how}");
    Ok(())
}

/// Waits for the system without holding up anything else.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> anyhow::Result<T> {
    tokio::task::spawn_blocking(work).await?
}

/// Stops the hub in a folder, together with whatever keeps it running. False if it did not run.
pub async fn stop_kept(programs: &Path, data: &Path) -> anyhow::Result<bool> {
    if hub_service::is_this() {
        ensure_administrator()?;
        return blocking(hub_service::stop).await;
    }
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
