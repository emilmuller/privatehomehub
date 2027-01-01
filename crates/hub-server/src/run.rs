use std::{io, path::Path, pin::pin};

use hub_keeper::{Beside, Environment, HAS_SMART_HOME, SMART_HOME, Update};
use tokio::sync::oneshot;

use crate::{
    Config, Hub,
    control::{Control, Wish},
    programs, trial, write_private,
};

/// Says why the hub is not there, for an app on the same computer. Nobody reads the log of a program without a window.
pub const TROUBLE_FILE: &str = "trouble.txt";

/// Why the hub is not there any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Stopped,
    /// The new version is there and waits to be put in place.
    Update,
}

/// Runs a hub until the system, the user or an update wants it to stop. `started` hears when it is ready. Does nothing
/// when the same hub is running already, so starting it twice is fine. Starts over by itself after a restore.
pub async fn run(config: &Config, started: impl Fn(&Hub)) -> anyhow::Result<End> {
    let data = config.data()?;
    std::fs::create_dir_all(&data)?;
    let Some(control) = Control::open(&data).await? else {
        tracing::info!("This hub is already running");
        return Ok(End::Stopped);
    };
    let programs = programs::of_this_hub();
    if let Some(programs) = &programs {
        programs::sort_out(programs, config, &data).await?;
    }
    let mut keeper_is_gone = pin!(keeper_is_gone());
    let mut smart_home = None;
    loop {
        let hub = start(config, &data, programs.as_ref()).await?;
        tracing::info!("The hub is running on {}, identity {}", hub.address, hub.key.short());
        tracing::info!("Other apps can connect at http://{}", hub.apps_address);
        started(&hub);
        smart_home = smart_home.or_else(|| keep_smart_home(&data));
        let updates = hub.app.updates.clone();
        let (end, waiting) = tokio::select! {
            signal = stop_signal() => { signal?; (Some(End::Stopped), None) }
            (wish, waiting) = control.wants_to_end() => match wish {
                Wish::Stop => (Some(End::Stopped), Some(waiting)),
                Wish::MakeRoom => (Some(End::Update), Some(waiting)),
            },
            () = &mut keeper_is_gone, if config.kept => (Some(End::Stopped), None),
            () = updates.wants_to_leave() => (Some(End::Update), None),
            () = hub.is_replaced() => (None, None),
        };
        if end == Some(End::Update) {
            let troubles =
                hub.troubles().await.inspect_err(|error| tracing::warn!("Nobody knows what works: {error:#}"));
            trial::remember(&data, &troubles.unwrap_or_default())?;
        }
        tracing::info!("Stopping");
        hub.stop().await?;
        let Some(end) = end else {
            tracing::info!("Starting again");
            continue;
        };
        // Whoever asked for it has the new version in place already.
        if end == End::Update && waiting.is_none() {
            // If this fails, the keeper finds nothing new and starts this version again.
            if let Err(error) = updates.hand_over() {
                tracing::error!("The update did not begin: {error:#}");
            }
        }
        return Ok(end);
    }
}

/// Runs the smart home for as long as this hub runs, if nobody else does. The keeper does it, but not one from before there
/// was a smart home, and while somebody develops the hub there is none.
fn keep_smart_home(data: &Path) -> Option<Beside> {
    let program = hub_keeper::beside(&hub_keeper::file_name(SMART_HOME))?;
    let is_missing = std::env::var_os(HAS_SMART_HOME).is_none();
    is_missing.then(|| Beside::keep(program, vec![format!("--data={}", data.display())], Environment::new()))
}

/// If the hub can't start, an app on this computer can say why.
async fn start(config: &Config, data: &Path, programs: Option<&Update>) -> anyhow::Result<Hub> {
    let trouble = data.join(TROUBLE_FILE);
    let _ = std::fs::remove_file(&trouble);
    hub_service::tell_nobody(TROUBLE_FILE);
    let error = match Hub::start(config).await {
        Ok(hub) => return Ok(hub),
        Err(error) => error,
    };
    let words = format!("{error:#}");
    if let Err(error) = write_private(&trouble, &words).and_then(|()| hub_service::tell_all(TROUBLE_FILE, &words)) {
        tracing::warn!(%error, "an app on this computer will not hear why the hub is not there");
    }
    if let Some(programs) = programs.filter(|programs| programs.is_on_trial(hub_release::VERSION, data)) {
        programs.does_not_work(&format!("{error:#}"))?;
    }
    Err(error)
}

/// Whoever keeps the hub running holds the other end of its input for as long as they are there. This waits in a thread of
/// its own, because one of tokio would not let the hub end before the input does.
async fn keeper_is_gone() {
    let (say, said) = oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        drop(say);
    });
    let _ = said.await;
    tracing::warn!("Nobody keeps the hub running any more");
}

#[cfg(unix)]
async fn stop_signal() -> io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = terminate.recv() => Ok(()),
    }
}

#[cfg(windows)]
async fn stop_signal() -> io::Result<()> {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
    let (mut stopped, mut closed, mut shutdown) = (ctrl_break()?, ctrl_close()?, ctrl_shutdown()?);
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = stopped.recv() => Ok(()),
        _ = closed.recv() => Ok(()),
        _ = shutdown.recv() => Ok(()),
    }
}
