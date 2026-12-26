//! Lets another program of the same user ask a running hub to stop, such as an update, or to start over.

use std::path::Path;

use anyhow::Context;
use interprocess::local_socket::{
    ListenerOptions, Name,
    tokio::{Listener, Stream, prelude::*},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const STOP: u8 = b's';
/// Only answered by a hub that is ready.
const READY: u8 = b'r';
const START_OVER: u8 = b'o';

/// What another program wants from the hub.
pub enum Asked {
    /// They see that the hub has stopped when this goes away.
    Stop(Stream),
    /// There is a restored home to start with.
    StartOver,
}

/// There is only one for every hub, so it also keeps two programs from running the same one.
pub struct Control(Listener);

impl Control {
    /// `None` when this hub is running already.
    pub async fn open(data: &Path) -> anyhow::Result<Option<Self>> {
        if Stream::connect(name(data)?).await.is_ok() {
            return Ok(None);
        }
        let options = ListenerOptions::new().name(name(data)?);
        // A hub that ended suddenly leaves its file behind.
        #[cfg(unix)]
        let options = options.try_overwrite(true);
        Ok(Some(Self(
            options.create_tokio().context("another program is in the place where the hub can be told to stop")?,
        )))
    }

    /// Waits until somebody asks.
    pub async fn asked(&self) -> Asked {
        loop {
            let Ok(mut stream) = self.0.accept().await else { continue };
            let mut asked = [0];
            match stream.read_exact(&mut asked).await.map(|_| asked[0]) {
                Ok(STOP) => return Asked::Stop(stream),
                Ok(START_OVER) => return Asked::StartOver,
                Ok(READY) => drop(stream.write_all(&asked).await),
                _ => {}
            }
        }
    }
}

/// Stops the hub that runs with this data and waits until it has. False if there is none.
pub async fn stop(data: &Path) -> anyhow::Result<bool> {
    let Ok(mut stream) = Stream::connect(name(data)?).await else { return Ok(false) };
    stream.write_all(&[STOP]).await?;
    // The hub never answers. This ends together with it, with an error on Windows.
    let _ = stream.read_to_end(&mut Vec::new()).await;
    Ok(true)
}

/// Lets the hub that runs with this data start over, and waits until it is there again. False if it does not come back.
pub async fn start_over(data: &Path) -> bool {
    let ask = async { Stream::connect(name(data)?).await?.write_all(&[START_OVER]).await };
    ask.await.is_ok() && is_ready(data).await
}

/// Whether the hub with this data is there for everybody. While it still starts, this waits.
pub async fn is_ready(data: &Path) -> bool {
    let ask = async {
        let mut stream = Stream::connect(name(data)?).await?;
        stream.write_all(&[READY]).await?;
        stream.read_exact(&mut [0]).await
    };
    ask.await.is_ok()
}

/// Only the user who started the hub can write to it.
fn name(data: &Path) -> std::io::Result<Name<'static>> {
    #[cfg(unix)]
    return data.join("control").to_fs_name::<interprocess::local_socket::GenericFilePath>();
    // Pipes on Windows are not in a folder. The path tells them apart, without what a name must not contain.
    #[cfg(windows)]
    {
        let path: String = data
            .to_string_lossy()
            .to_lowercase()
            .chars()
            .map(|letter| if letter.is_alphanumeric() { letter } else { '-' })
            .collect();
        let end: String = path.chars().rev().take(180).collect::<Vec<_>>().into_iter().rev().collect();
        format!("homehub-{end}").to_ns_name::<interprocess::local_socket::GenericNamespaced>()
    }
}
