//! Lets another program of the same user ask a running hub to stop, or to make room for a new version.

use std::{path::Path, time::Duration};

use anyhow::Context;
use interprocess::local_socket::{
    ListenerOptions, Name,
    tokio::{Listener, Stream, prelude::*},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const STOP: u8 = b's';
/// Only answered by a hub that is ready.
const READY: u8 = b'r';
/// A hub from before there was this doesn't answer.
const MAKE_ROOM: u8 = b'm';

/// How long a hub that isn't stuck needs for an answer at most.
const ANSWERS: Duration = Duration::from_secs(5);
/// How long it may need to end.
const ENDS: Duration = Duration::from_secs(90);

/// What somebody wants the hub to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Stop,
    /// A new version waits next to the programs, and whoever keeps the hub running puts it in place.
    MakeRoom,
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

    /// Waits until somebody wants the hub to end. They see that it has when the stream goes away.
    pub async fn wants_to_end(&self) -> (Wish, Stream) {
        loop {
            let Ok(mut stream) = self.0.accept().await else { continue };
            let mut asked = [0];
            match stream.read_exact(&mut asked).await.map(|_| asked[0]) {
                Ok(STOP) => return (Wish::Stop, stream),
                Ok(MAKE_ROOM) if stream.write_all(&asked).await.is_ok() => return (Wish::MakeRoom, stream),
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

/// Has the hub that runs with this data make room for the new version that waits, and waits until it has. False if there is
/// none, or if it doesn't know how.
pub async fn make_room(data: &Path) -> anyhow::Result<bool> {
    let ask = async {
        let mut stream = Stream::connect(name(data)?).await?;
        stream.write_all(&[MAKE_ROOM]).await?;
        stream.read_exact(&mut [0]).await?;
        std::io::Result::Ok(stream)
    };
    let Ok(Ok(mut stream)) = tokio::time::timeout(ANSWERS, ask).await else { return Ok(false) };
    let ended = tokio::time::timeout(ENDS, stream.read_to_end(&mut Vec::new())).await;
    Ok(ended.is_ok())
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
