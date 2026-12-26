use std::{path::Path, sync::Arc, time::Duration};

use hub_client::Worker;
use hub_local::{Calls, Folders, Hands, History, Pages, Python, Runner};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{is_removed, kept::Kept, remember, update};

/// How often to look where the hub is and whether it has a new version of this program.
const EVERY: Duration = Duration::from_secs(60 * 60);

/// Does what the AI asks for until somebody stops it here, or removes this computer in the app.
pub async fn work(worker: Worker, kept: &Kept) -> anyhow::Result<()> {
    // Once there is a new one, the system cannot say any more where this was.
    let program = std::env::current_exe()?;
    let folder = kept.folder();
    let folders = Folders::open(folder.join("folders.json"), Uuid::nil());
    // It is here for their other devices, because nobody chats on it.
    if !folders.is_shared() {
        folders.share(true)?;
    }
    let history = History::open(&folder.join("changes.redb"));
    let history = history.inspect_err(|error| tracing::warn!("Nothing can be undone: {error}")).ok();
    let calls = Calls::open(&folder.join("calls.redb"));
    let calls = calls.inspect_err(|error| tracing::warn!("Calls cannot be written down: {error}")).ok();
    let (pages, python) = (Pages::new(folder.join("browser")), Python::new(folder.join("python")));
    let runner = Runner::new(folder.to_owned(), folder.join("commands"));
    let hands = Hands::new(worker.clone(), Arc::new(folders), history.map(Arc::new), calls, pages, python, runner);
    hands.take_others(worker.clone(), folder.join("people"));

    let end = tokio::select! {
        () = hands.clone().work() => End::Removed,
        () = stay_awake(hands.is_busy()) => End::Stopped,
        () = keep_up(&worker, kept, hands.is_busy()) => End::Replaced,
        () = until_stopped() => End::Stopped,
    };
    // Browsers would go on without this.
    hands.stop().await;
    match end {
        End::Removed => is_removed(kept),
        End::Stopped => Ok(()),
        End::Replaced => Err(start_again(&program)),
    }
}

/// Goes on as the new version. Only returns if that is not possible, and then the computer starts it again.
fn start_again(program: &Path) -> anyhow::Error {
    let mut again = std::process::Command::new(program);
    again.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    return std::os::unix::process::CommandExt::exec(&mut again).into();
    #[cfg(not(unix))]
    match again.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => error.into(),
    }
}

enum End {
    Removed,
    Stopped,
    Replaced,
}

/// The computer does not go to sleep in the middle of something. The screen may.
async fn stay_awake(mut is_busy: watch::Receiver<bool>) {
    let mut awake = None;
    loop {
        let busy = *is_busy.borrow_and_update();
        if busy && awake.is_none() {
            let built = keepawake::Builder::default()
                .idle(true)
                .reason("The assistant is working")
                .app_name("Private Home Hub Helper")
                .app_reverse_domain("com.privatehomehub.helper")
                .create();
            awake = built.inspect_err(|error| tracing::info!("The computer may go to sleep meanwhile: {error}")).ok();
        } else if !busy {
            awake = None;
        }
        if is_busy.changed().await.is_err() {
            return std::future::pending().await;
        }
    }
}

/// Remembers where the hub is, and ends once there is a new version of this program in its place.
async fn keep_up(worker: &Worker, kept: &Kept, mut is_busy: watch::Receiver<bool>) {
    loop {
        if worker.learn_way().await.is_ok() {
            remember(worker, kept);
        }
        match update::newest(worker, kept).await {
            Ok(Some(new)) => {
                let _ = is_busy.wait_for(|busy| !busy).await;
                match new.replace_this() {
                    Ok(()) => return,
                    Err(error) => tracing::warn!("The update can't be installed: {error}"),
                }
            }
            Ok(None) => {}
            Err(error) => tracing::info!("The helper couldn't look for an update: {error:#}"),
        }
        tokio::time::sleep(EVERY).await;
    }
}

async fn until_stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut ended) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = ended.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
