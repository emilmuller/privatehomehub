use std::path::{Path, PathBuf};

use hub_keeper::{KEEPER, SERVER, file_name, files_of_hub};
use hub_protocol::{HubLink, setup::Said};
use hub_release::{Part, RELEASES, Source, TARGET, version};
use hub_service::State;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};

use crate::{Computer, Error, Result, programs_folder, ssh::Remote};

/// Where a hub goes.
pub enum Place {
    /// Onto this computer.
    Here,
    /// Onto another one in the same network.
    There(Computer),
}

/// How far it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    /// Connecting with the other computer.
    Greeting,
    /// Getting the programs, from 0 to 1.
    Getting(f32),
    /// Bringing them over there, from 0 to 1.
    Sending(f32),
    /// What the hub says itself, in words.
    Doing(String),
}

/// A hub that runs.
pub enum Done {
    /// It waits for its owner, who opens this link.
    New(HubLink),
    /// It was there before.
    Known,
}

/// Whether this app has a hub for this computer: next to it, or among the releases.
pub fn has_hub_for_here() -> bool {
    has_hub_for_others() || beside().is_some()
}

/// Whether this app has a hub for other computers.
pub fn has_hub_for_others() -> bool {
    hub_release::trusts_somebody()
}

/// Whether a hub is installed on this computer, but does not run.
pub fn sleeps() -> bool {
    match hub_service::state() {
        Some(state) => state == State::Stopped,
        // One that belongs to whoever uses this computer.
        None => programs_folder()
            .is_ok_and(|programs| programs.join(file_name(KEEPER)).exists() && !hub_keeper::is_kept(&programs)),
    }
}

/// Starts the hub that is installed on this computer.
pub fn wake() -> std::io::Result<()> {
    if hub_service::state().is_some() {
        return hub_service::start().map_err(|error| std::io::Error::other(format!("{error:#}")));
    }
    hub_keeper::start_alone(&programs_folder()?.join(file_name(KEEPER)), &[])
}

/// Whether the hub on this computer starts together with it, and [`set_automatic`] can change that.
pub fn starts_automatically() -> Option<bool> {
    hub_service::starts_automatically().filter(|_| cfg!(windows))
}

/// Changes that. The system asks for an administrator first, and this waits for the answer.
pub fn set_automatic(on: bool) -> Result<()> {
    as_administrator(&["autostart", if on { "on" } else { "off" }])
}

/// Lets visitors from the internet through the firewall of this computer. This asks in the same way.
pub fn let_in() -> Result<()> {
    as_administrator(&["firewall"])
}

/// Removes the hub from this computer, but not its data. This asks in the same way.
pub(crate) fn remove_hub() -> Result<()> {
    as_administrator(&["uninstall"])
}

/// Lets the installed hub do something that only an administrator may.
fn as_administrator(arguments: &[&str]) -> Result<()> {
    #[cfg(windows)]
    {
        let server = hub_service::programs_folder()?.join(file_name(SERVER));
        if hub_service::start_as_administrator(&server, arguments).map_err(refused)?.wait()? {
            return Ok(());
        }
        Err(std::io::Error::other("the hub couldn't change anything on this computer").into())
    }
    #[cfg(not(windows))]
    Err(Error::NotSuited(format!("this needs a terminal: sudo homehub-server {}", arguments.join(" "))))
}

/// Somebody has answered the question of Windows with no.
#[cfg(windows)]
pub(crate) fn refused(error: std::io::Error) -> Error {
    if error.raw_os_error() == Some(hub_service::WAS_REFUSED) { Error::Refused } else { error.into() }
}

/// Puts a hub in its place and starts it. `packages` is a folder that may have the programs, such as the memory stick
/// that the app came on. With `by_itself`, the hub also starts whenever its computer does.
pub async fn set_up_hub(
    place: Place,
    packages: Option<PathBuf>,
    by_itself: bool,
    heard: impl Fn(Stage) + Send + Sync,
) -> Result<Done> {
    let folder = tempfile::tempdir()?;
    match place {
        Place::Here => {
            get(TARGET, packages.as_deref(), folder.path(), &heard).await?;
            install_here(&folder.path().join(file_name(SERVER)), by_itself, &heard).await
        }
        Place::There(computer) => {
            heard(Stage::Greeting);
            let remote = Remote::reach(&computer).await?;
            let target = remote.target().await?;
            get(target, packages.as_deref(), folder.path(), &heard).await?;
            remote.install(folder.path(), &arguments(by_itself), &heard).await
        }
    }
}

fn arguments(by_itself: bool) -> Vec<&'static str> {
    let mut arguments = vec!["install"];
    if !by_itself {
        arguments.push("--no-automatic-start");
    }
    arguments.push("--for-app");
    arguments
}

/// Lets the program of the hub put itself in place, with the rights of an administrator. What it says comes through a
/// pipe that nobody else knows of, because the link to a new hub is a secret.
#[cfg(windows)]
async fn install_here(server: &Path, by_itself: bool, heard: &(impl Fn(Stage) + Sync)) -> Result<Done> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let name = format!(r"\\.\pipe\private-home-hub-{}", uuid::Uuid::new_v4());
    let mut options = ServerOptions::new();
    options.first_pipe_instance(true).max_instances(1).access_outbound(false).reject_remote_clients(true);
    let pipe = options.create(&name)?;
    let connected = tokio::spawn(async move { pipe.connect().await.map(|()| pipe) });
    let server = server.to_owned();
    // Waits for whoever sits at the computer.
    let hub = tokio::task::spawn_blocking(move || {
        let arguments: Vec<&str> = arguments(by_itself).into_iter().chain([&*name]).collect();
        hub_service::start_as_administrator(&server, &arguments).map_err(refused)
    });
    let hub = hub.await.map_err(std::io::Error::other)??;
    let mut ended = tokio::task::spawn_blocking(move || hub.wait());
    let done = tokio::select! {
        biased;
        pipe = connected => listen(BufReader::new(pipe.map_err(std::io::Error::other)??), heard).await,
        _ = &mut ended => return Err(Error::Hub("the program that installs the hub ended without an answer".into())),
    };
    // Its programs are in the folder that goes away now.
    ended.await.map_err(std::io::Error::other)??;
    done
}

/// On the systems of people who build this, the hub belongs to them. There is no app to download for these yet.
#[cfg(not(windows))]
async fn install_here(server: &Path, by_itself: bool, heard: &(impl Fn(Stage) + Sync)) -> Result<Done> {
    use std::process::Stdio;

    let mut command = tokio::process::Command::new(server);
    command.args(arguments(by_itself)).arg("--user");
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut hub = command.spawn()?;
    let said = hub.stdout.take().ok_or_else(|| std::io::Error::other("the hub isn't responding"))?;
    let done = listen(BufReader::new(said), heard).await;
    // Its programs are in the folder that goes away now.
    hub.wait().await?;
    done
}

/// The programs of the hub next to this one, where somebody builds them.
fn beside() -> Option<PathBuf> {
    let this = std::env::current_exe().ok()?;
    let folder = this.parent()?;
    files_of_hub(folder).is_ok().then(|| folder.to_owned())
}

/// Gets the programs of the hub for a system. It is always the version of this app, so that both understand each other.
async fn get(target: &str, packages: Option<&Path>, to: &Path, heard: &(impl Fn(Stage) + Sync)) -> Result<()> {
    if target == TARGET
        && let Some(beside) = beside()
    {
        for file in files_of_hub(&beside)? {
            std::fs::copy(beside.join(&file), to.join(&file))?;
        }
        return Ok(());
    }
    let (source, sealed) = find(packages).await?;
    let release = sealed.open()?;
    if release.version != version() {
        return Err(hub_release::Error::Nothing.into());
    }
    let package = &release.package_for(Part::Hub, target)?.download;
    let (file, unpacked) = (to.join("package"), to.join("programs"));
    let size = package.size.max(1) as f32;
    let mut told = 0.;
    let hear = |bytes: u64| {
        let done = bytes as f32 / size;
        if done - told >= 0.01 {
            told = done;
            heard(Stage::Getting(done));
        }
    };
    source.fetch(&release.version, package, &file, hear).await?;
    tokio::task::spawn_blocking({
        let (file, unpacked) = (file.clone(), unpacked.clone());
        move || hub_release::unpack(&file, &unpacked)
    })
    .await
    .map_err(std::io::Error::other)??;
    for file in files_of_hub(&unpacked)? {
        std::fs::rename(unpacked.join(&file), to.join(&file))?;
    }
    Ok(())
}

/// The release of this version. `packages` is a folder that may have it.
pub(crate) async fn find(packages: Option<&Path>) -> Result<(Source, hub_release::Sealed)> {
    if let Some(folder) = packages {
        let source = Source::Folder(folder.to_owned());
        if let Ok(sealed) = source.newest().await {
            return Ok((source, sealed));
        }
    }
    let source: Source = RELEASES.parse()?;
    let sealed = source.of(&version()).await?;
    Ok((source, sealed))
}

/// Hears what `homehub-server install --for-app` says until it is done.
pub(crate) async fn listen(said: impl AsyncBufRead + Unpin, heard: &impl Fn(Stage)) -> Result<Done> {
    let mut lines = said.lines();
    while let Some(line) = lines.next_line().await? {
        match serde_json::from_str(&line) {
            Ok(Said::Doing(words)) => heard(Stage::Doing(words)),
            Ok(Said::New { setup_link }) => {
                let link = setup_link.parse().map_err(|_| Error::Hub("the hub didn't create a setup link".into()))?;
                return Ok(Done::New(link));
            }
            Ok(Said::Known) => return Ok(Done::Known),
            Ok(Said::Failed(why)) => return Err(Error::Hub(why)),
            // Such as the greeting that some computers show to everybody. It could be the link too, so nobody logs it.
            Err(_) => {}
        }
    }
    Err(Error::Silent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_app_hears_what_the_hub_says() {
        let heard = parking_lot::Mutex::new(Vec::new());
        let hear = |stage| heard.lock().push(stage);
        let said = "Welcome to Debian\n{\"doing\":\"Getting the programs\"}\n\"known\"\n{\"doing\":\"too late\"}\n";
        assert!(matches!(listen(said.as_bytes(), &hear).await, Ok(Done::Known)));
        assert_eq!(*heard.lock(), [Stage::Doing("Getting the programs".into())]);
        let failed = listen(&b"{\"failed\":\"no room\"}\n"[..], &hear).await;
        assert!(matches!(failed, Err(Error::Hub(why)) if why == "no room"));
        assert!(matches!(listen(&b""[..], &hear).await, Err(Error::Silent)));
    }
}
