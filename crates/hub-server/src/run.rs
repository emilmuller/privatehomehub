use std::io;

use crate::{Config, Hub, control::Control, write_private};

/// Says why the hub is not there, for an app on the same computer. Nobody reads the log of a program without a window.
const TROUBLE_FILE: &str = "trouble.txt";

/// Runs a hub until the system, the user or an update wants it to stop. `started` hears when it is ready. Does nothing
/// when the same hub is running already, so starting it twice is fine.
pub async fn run(config: &Config, started: impl FnOnce(&Hub)) -> anyhow::Result<()> {
    let data = config.data()?;
    std::fs::create_dir_all(&data)?;
    let Some(control) = Control::open(&data).await? else {
        tracing::info!("This hub is already running");
        return Ok(());
    };
    let trouble = data.join(TROUBLE_FILE);
    let _ = std::fs::remove_file(&trouble);
    let hub = match Hub::start(config).await {
        Ok(hub) => hub,
        Err(error) => {
            if let Err(error) = write_private(&trouble, &format!("{error:#}")) {
                tracing::warn!(%error, "an app on this computer will not hear why the hub is not there");
            }
            return Err(error);
        }
    };
    tracing::info!("The hub is running on {}, identity {}", hub.address, hub.key.short());
    tracing::info!("Other apps can connect at http://{}", hub.apps_address);
    started(&hub);
    let _waiting = tokio::select! {
        signal = stop_signal() => { signal?; None }
        stream = control.asked_to_stop() => Some(stream),
    };
    tracing::info!("Stopping");
    hub.stop().await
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
