//! Puts the hub onto a computer to stay, such as a small one that does nothing else. This is what `homehub-server install`
//! does, for the script that people run on it as well as for the app that sets it up from another computer.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use hub_keeper::{KEEPER, SERVER, Step, Update, file_name, files_of_hub, programs_folder};
use hub_release::{Part, VERSION, version};
use jiff::Timestamp;

use crate::{
    Config, SETUP_LINK_FILE, SETUP_SECRET_FILE, StartByItself,
    control::{is_ready, make_room},
    programs::LEFT_OUT,
    run::TROUBLE_FILE,
    stop, write_private,
};

/// The first start gets and makes the database, which takes a while on a small computer with a slow connection.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// A little longer than the keeper waits for a new version.
const PATIENCE_WITH_UPDATE: Duration = Duration::from_secs(50 * 60);

const INSTALLING: &str = "Installing the program files";
const STOPPING: &str = "Stopping the current hub";
const STARTING: &str = "Starting the hub. The first start downloads the database and can take a few minutes";
const TRYING: &str = "Backing up your data and checking that the new version works with it";
const NOT_WITH_DATABASE: &str = "A hub that uses an external database can't be installed as a background program";

/// How a hub is that was just installed.
pub enum Installed {
    /// Nobody owns it yet. Whoever opens this link does from then on.
    New { setup_link: String },
    /// It was here before, and has these programs now.
    Known,
}

/// How somebody wants their hub.
#[derive(Debug, Clone)]
pub struct Wishes {
    /// A new hub also starts whenever the computer does.
    pub automatic: bool,
    /// It runs in the account of whoever installs it, as long as somebody has no way to become an administrator. Then
    /// everything they start can read its data. See `hub-service`.
    pub for_this_user: bool,
    /// Replaces the programs of a hub that is here without a way back, for one that is broken.
    pub force: bool,
    /// An app has prepared a new hub with this secret, see `hub_protocol::prepared`.
    pub setup_secret: Option<String>,
}

/// Puts the programs in place, starts the hub, and waits until it is there. `say` hears what is going on, in words for
/// people.
pub async fn install(config: &Config, wishes: Wishes, say: impl Fn(&str)) -> anyhow::Result<Installed> {
    if wishes.for_this_user || hub_keeper::is_tryout() || !hub_service::IS_POSSIBLE {
        install_for_this_user(config, wishes, say).await
    } else {
        install_service(config, wishes, say).await
    }
}

/// The hub gets an account of its own.
async fn install_service(config: &Config, wishes: Wishes, say: impl Fn(&str)) -> anyhow::Result<Installed> {
    ensure_administrator()?;
    let Some(arguments) = Config { data: None, ..config.clone() }.arguments()? else { bail!(NOT_WITH_DATABASE) };
    let programs = hub_service::programs_folder()?;
    is_free(&programs, &wishes)?;
    std::fs::create_dir_all(&programs)?;
    let new = tempfile::tempdir_in(&programs)?;
    say(INSTALLING);
    get_programs(config, new.path()).await?;

    // It goes on the way its owner wanted it, unless somebody says something else now.
    let is_here = hub_service::state().is_some();
    let arguments = (!is_here || config.has_wishes()?).then_some(arguments);
    let automatic = (!is_here || !wishes.automatic).then_some(wishes.automatic);
    // The hub goes on until everything is there, and then makes room itself, so that the smart home doesn't have to end.
    let goes_on = arguments.is_none()
        && config.data.is_none()
        && hub_service::state() == Some(hub_service::State::Runs)
        && is_update(&programs, &hub_service::data_folder()?, &wishes);
    if is_here && !goes_on {
        say(STOPPING);
        blocking(hub_service::stop).await?;
    }
    if let Some(data) = &config.data {
        hub_service::set_data_folder(&std::path::absolute(data)?)?;
    }
    let data = hub_service::data_folder()?;
    blocking(move || hub_service::enter(arguments.as_deref(), automatic)).await?;
    let update = put_in_place(new.path(), &programs, &data, &wishes)?;
    drop(new);
    keep_secret(&data, &wishes)?;
    let (folder, place) = (data.clone(), programs.clone());
    blocking(move || hub_service::give_programs(&place).and_then(|()| hub_service::give_data(&folder))).await?;

    say(if update.is_some() { TRYING } else { STARTING });
    let _ = std::fs::remove_file(data.join(TROUBLE_FILE));
    if !goes_on || !make_room(&data).await? {
        if goes_on {
            blocking(hub_service::stop).await?;
        }
        if let Some(update) = &update {
            put_keeper_in_place(update)?;
        }
        blocking(hub_service::start).await?;
    }
    wait(&data, update.as_ref()).await
}

/// The hub belongs to whoever does this, and so does everything it has.
async fn install_for_this_user(config: &Config, wishes: Wishes, say: impl Fn(&str)) -> anyhow::Result<Installed> {
    #[cfg(unix)]
    ensure!(!hub_service::is_administrator(), "Don't run this as root. Run it as the user who will run the hub");
    let (programs, data) = (programs_folder()?, config.data()?);
    is_free(&programs, &wishes)?;
    std::fs::create_dir_all(&programs)?;
    let new = tempfile::tempdir_in(&programs)?;
    say(INSTALLING);
    get_programs(config, new.path()).await?;

    let is_here = programs.join(file_name(SERVER)).exists();
    if is_here {
        say(STOPPING);
        stop_kept(&programs, &data).await?;
    }
    let update = put_in_place(new.path(), &programs, &data, &wishes)?;

    say(if update.is_some() { TRYING } else { STARTING });
    let _ = std::fs::remove_file(data.join(TROUBLE_FILE));
    keep_secret(&data, &wishes)?;
    let hub = StartByItself::in_folder(&programs, config)?.context(NOT_WITH_DATABASE)?;
    match wishes.automatic {
        // One that was here already stays the way its owner set it.
        true if !is_here => hub.set(true)?,
        true => {}
        false => hub.set(false)?,
    }
    if let Some(update) = &update {
        put_keeper_in_place(update)?;
    }
    hub.start_now()?;
    wait(&data, update.as_ref()).await
}

/// Gives a new hub the secret that an app has prepared it with. One that is here already knows who it belongs to.
fn keep_secret(data: &Path, wishes: &Wishes) -> anyhow::Result<()> {
    let Some(secret) = &wishes.setup_secret else { return Ok(()) };
    if data.join("postgres").exists() {
        return Ok(());
    }
    std::fs::create_dir_all(data)?;
    write_private(&data.join(SETUP_SECRET_FILE), secret).context("Couldn't save the setup secret")
}

/// Fails while the hub that is here tries another version. Its data may still have to be brought back.
fn is_free(programs: &Path, wishes: &Wishes) -> anyhow::Result<()> {
    let is_updating =
        Update::of(programs, "hub").state().is_some_and(|state| matches!(state.step, Step::Trying | Step::GoneBack));
    ensure!(
        wishes.force || !is_updating,
        "The hub hasn't finished its last update. Start the hub if it isn't running, and try again in a few minutes"
    );
    Ok(())
}

/// Whether there is a home already, and programs that can take care of an update.
fn is_update(programs: &Path, data: &Path, wishes: &Wishes) -> bool {
    let is_there = |program| programs.join(file_name(program)).exists();
    !wishes.force && is_there(SERVER) && is_there(KEEPER) && data.join("postgres").exists()
}

/// Before a stopped hub starts again, its keeper is new at once, because the one that is there may be what is broken.
fn put_keeper_in_place(update: &Update) -> anyhow::Result<()> {
    let keeper = file_name(KEEPER);
    hub_keeper::rename(&update.new_programs().join(&keeper), &update.programs().join(&keeper))
        .with_context(|| format!("Couldn't copy {keeper} to {}", update.programs().display()))
}

/// Puts the new programs in the place of those that are there. If there is a home already, they wait next to them instead
/// and the keeper tries them, as in an update that the hub has found itself. So everything can go back, also when the
/// new version is older or somebody else has made it.
fn put_in_place(new: &Path, programs: &Path, data: &Path, wishes: &Wishes) -> anyhow::Result<Option<Update>> {
    let update = Update::of(programs, "hub");
    let is_update = is_update(programs, data, wishes);
    if is_update {
        hub_keeper::remove(&update.new_programs())?;
        std::fs::create_dir_all(update.new_programs())?;
    } else {
        update.forget()?;
    }
    for program in files_of_hub(new)? {
        let place = if is_update { update.new_programs() } else { programs.to_owned() };
        hub_keeper::rename(&new.join(&program), &place.join(&program))
            .with_context(|| format!("Couldn't copy {program} to {}", place.display()))?;
    }
    if !is_update {
        return Ok(None);
    }
    update.is_ready(&version_in(programs).unwrap_or_default(), VERSION, data, Some(LEFT_OUT))?;
    Ok(Some(update))
}

/// Which version the programs in this folder are. Nothing if they are too broken to say so.
fn version_in(programs: &Path) -> Option<String> {
    let said = std::process::Command::new(programs.join(file_name(SERVER))).arg("--version").output().ok()?;
    let version = String::from_utf8(said.stdout).ok()?.split_whitespace().last()?.to_owned();
    version.parse::<hub_release::Version>().is_ok().then_some(version)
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
    wait(&hub_service::data_folder()?, None).await.map(drop)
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

/// Waits until the hub is there, or has said why it cannot be. After an `update`, it may be the old version that is.
async fn wait(data: &Path, update: Option<&Update>) -> anyhow::Result<Installed> {
    let since = Instant::now();
    let patience = if update.is_some() { PATIENCE_WITH_UPDATE } else { PATIENCE };
    while since.elapsed() < patience {
        let state = update.and_then(Update::state);
        let is_trying =
            state.as_ref().is_some_and(|state| matches!(state.step, Step::Ready | Step::Trying | Step::GoneBack));
        let ready = tokio::time::timeout(Duration::from_secs(1), is_ready(data)).await;
        if !is_trying && let Some(trouble) = trouble(data, state.as_ref().map(|state| state.at)) {
            bail!("The hub couldn't start: {trouble}");
        }
        if is_trying || ready != Ok(true) {
            tokio::time::sleep(Duration::from_millis(300)).await;
            continue;
        }
        if let Some(state) = state.filter(|state| state.step != Step::Proven) {
            let reason = state.reason.unwrap_or_default();
            bail!("Version {VERSION} wasn't installed, and your hub is running its previous version. Reason: {reason}");
        }
        return Ok(match std::fs::read_to_string(data.join(SETUP_LINK_FILE)) {
            Ok(link) => Installed::New { setup_link: link.trim().into() },
            Err(_) => Installed::Known,
        });
    }
    bail!("The hub didn't start. See the log in {}", data.join("logs").display())
}

/// Why the hub can't start. What a version wrote that is gone already, before `since`, does not count.
fn trouble(data: &Path, since: Option<Timestamp>) -> Option<String> {
    let file = data.join(TROUBLE_FILE);
    let written = file.metadata().and_then(|file| file.modified()).ok()?;
    if since.is_some_and(|since| Timestamp::try_from(written).is_ok_and(|written| written < since)) {
        return None;
    }
    std::fs::read_to_string(file).ok()
}
