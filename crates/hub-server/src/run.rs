use std::io;

use crate::{Config, Hub, control::Control};

/// Runs a hub until the system, the user or an update wants it to stop. `started` hears when it is ready.
pub async fn run(config: &Config, started: impl FnOnce(&Hub)) -> anyhow::Result<()> {
    let data = config.data()?;
    std::fs::create_dir_all(&data)?;
    let control = Control::open(&data).await?;
    let hub = Hub::start(config).await?;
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
