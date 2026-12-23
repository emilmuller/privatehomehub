//! Lets another program of the same user ask a running hub to stop, such as an update.

use std::path::Path;

use anyhow::Context;
use interprocess::local_socket::{
    ListenerOptions, Name,
    tokio::{Listener, Stream, prelude::*},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const STOP: u8 = b's';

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

    /// Waits until somebody asks. They see that the hub has stopped when what this returns goes away.
    pub async fn asked_to_stop(&self) -> Stream {
        loop {
            let Ok(mut stream) = self.0.accept().await else { continue };
            let mut asked = [0];
            if stream.read_exact(&mut asked).await.is_ok() && asked[0] == STOP {
                return stream;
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
