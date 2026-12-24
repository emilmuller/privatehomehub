use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

use hub_keeper::{KEEPER, SERVER, file_name, files_of_hub};
use hub_protocol::{HubLink, setup::Said};
use hub_release::{Part, RELEASES, Source, TARGET, version};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, BufReader},
    process::Command,
};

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
    programs_folder().is_ok_and(|programs| programs.join(file_name(KEEPER)).exists() && !hub_keeper::is_kept(&programs))
}

/// Starts the hub that is installed on this computer.
pub fn wake() -> std::io::Result<()> {
    let mut hub = std::process::Command::new(programs_folder()?.join(file_name(KEEPER)));
    hub.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut hub, 0);
    hub.spawn().map(drop)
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
            let mut command = Command::new(folder.path().join(file_name(SERVER)));
            command.args(arguments(by_itself)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
            #[cfg(windows)]
            command.creation_flags(crate::NO_WINDOW);
            let mut hub = command.spawn()?;
            let said = BufReader::new(hub.stdout.take().ok_or_else(|| std::io::Error::other("the hub is silent"))?);
            let done = listen(said, &heard).await;
            // Its programs are in the folder that goes away now.
            hub.wait().await?;
            done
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
    let mut arguments = vec!["install", "--for-app"];
    if !by_itself {
        arguments.push("--no-automatic-start");
    }
    arguments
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
    let package = release.package_for(Part::Hub, target)?;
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
    source.fetch(&release, package, &file, hear).await?;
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

async fn find(packages: Option<&Path>) -> Result<(Source, hub_release::Sealed)> {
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
                let link = setup_link.parse().map_err(|_| Error::Hub("the hub gave no link to set it up".into()))?;
                return Ok(Done::New(link));
            }
            Ok(Said::Known) => return Ok(Done::Known),
            Ok(Said::Failed(why)) => return Err(Error::Hub(why)),
            // Such as the greeting that some computers show to everybody. It could be the link too, so nobody logs it.
            Err(_) => {}
        }
    }
    Err(Error::Hub("the hub ended without a word".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_app_hears_what_the_hub_says() {
        let heard = std::sync::Mutex::new(Vec::new());
        let hear = |stage| heard.lock().unwrap().push(stage);
        let said = "Welcome to Debian\n{\"doing\":\"Getting the programs\"}\n\"known\"\n{\"doing\":\"too late\"}\n";
        assert!(matches!(listen(said.as_bytes(), &hear).await, Ok(Done::Known)));
        assert_eq!(*heard.lock().unwrap(), [Stage::Doing("Getting the programs".into())]);
        let failed = listen(&b"{\"failed\":\"no room\"}\n"[..], &hear).await;
        assert!(matches!(failed, Err(Error::Hub(why)) if why == "no room"));
        assert!(matches!(listen(&b""[..], &hear).await, Err(Error::Hub(_))));
    }
}
