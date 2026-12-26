//! Files that the hub gets once and hands to every device at home. A device doesn't wait until the hub has all of it:
//! what has come goes on at once, so that people see how far it is. The device checks for itself who made it.

use std::{
    collections::HashMap,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use axum::body::Bytes;
use futures::{Stream, stream};
use hub_release::{Download, Error, Release, Result, Saving, Source};
use tokio::{fs::File, io::AsyncReadExt, sync::watch};
use tokio_util::bytes::BytesMut;

const PIECE: usize = 1 << 16;

/// The files that the hub gets right now, by their fingerprints.
#[derive(Clone, Default)]
pub struct Passing(Arc<Mutex<HashMap<String, watch::Receiver<State>>>>);

#[derive(Debug, Clone)]
enum State {
    Asked,
    /// What has come is in this file.
    Coming(Arc<Path>),
    Here,
    Failed(Arc<Error>),
}

impl Passing {
    /// The file as it comes, from its beginning. It is in `folder` from then on, whether or not the device waits for it.
    pub async fn pass(
        &self,
        source: &Source,
        release: &Release,
        download: &Download,
        folder: &Path,
    ) -> Result<impl Stream<Item = io::Result<Bytes>> + use<>, Arc<Error>> {
        let file = folder.join(&download.fingerprint);
        let mut state = {
            let mut coming = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match coming.get(&download.fingerprint) {
                Some(state) => state.clone(),
                None if file.exists() => watch::channel(State::Here).1,
                None => {
                    let (tell, state) = watch::channel(State::Asked);
                    coming.insert(download.fingerprint.clone(), state.clone());
                    let (source, version) = (source.clone(), release.version.clone());
                    let (this, download, file) = (self.clone(), download.clone(), file.clone());
                    tokio::spawn(async move {
                        let got = async {
                            let pieces = source.open(&version, &download).await?;
                            let saving = Saving::begin(&download, &file)?;
                            tell.send_replace(State::Coming(saving.part().into()));
                            saving.all(pieces, |_| tell.send_modify(|_| {})).await
                        };
                        let end = got.await.map_or_else(|error| State::Failed(Arc::new(error)), |()| State::Here);
                        tell.send_replace(end);
                        this.0.lock().unwrap_or_else(PoisonError::into_inner).remove(&download.fingerprint);
                    });
                    state
                }
            }
        };
        loop {
            let from = match state.borrow_and_update().clone() {
                State::Asked => None,
                State::Coming(part) => Some(part.to_path_buf()),
                State::Here => Some(file.clone()),
                State::Failed(error) => return Err(error),
            };
            if let Some(from) = from {
                match File::open(from).await {
                    Ok(file) => return Ok(growing(file, state)),
                    // It has got its name a moment ago, and the state follows.
                    Err(error) if error.kind() == ErrorKind::NotFound && !is_here(&state) => {}
                    Err(error) => return Err(Arc::new(error.into())),
                }
            }
            if state.changed().await.is_err() {
                return Err(Arc::new(Error::Nothing));
            }
        }
    }
}

fn is_here(state: &watch::Receiver<State>) -> bool {
    matches!(*state.borrow(), State::Here)
}

/// Reads a file that somebody still writes, until all of it is there.
fn growing(file: File, state: watch::Receiver<State>) -> impl Stream<Item = io::Result<Bytes>> {
    stream::try_unfold((file, state), async |(mut file, mut state)| {
        loop {
            // Before reading, so that nothing that comes in between goes unnoticed.
            let now = state.borrow_and_update().clone();
            let mut piece = BytesMut::with_capacity(PIECE);
            if file.read_buf(&mut piece).await? > 0 {
                return Ok(Some((piece.freeze(), (file, state))));
            }
            match now {
                State::Here => return Ok(None),
                State::Failed(error) => return Err(io::Error::other(error)),
                State::Asked | State::Coming(_) => state.changed().await.map_err(io::Error::other)?,
            }
        }
    })
}

/// What belongs to other versions is only in the way, and so is what was on its way when the hub stopped.
pub fn tidy(folder: &Path, release: &Release) {
    let Ok(files) = fs::read_dir(folder) else { return };
    let packages = release.packages.iter().map(|package| &package.download);
    let known: Vec<PathBuf> =
        packages.chain(&release.extras).map(|download| folder.join(&download.fingerprint)).collect();
    for file in files.flatten().map(|file| file.path()).filter(|file| !known.contains(file)) {
        let _ = fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures::{StreamExt, TryStreamExt};
    use hub_release::{Version, fingerprint};
    use tokio::{io::AsyncWriteExt, net::TcpListener, sync::oneshot, time::timeout};

    use super::*;

    /// A web server that sends half of a file, and the rest only when it is told to.
    async fn slow_server(content: Vec<u8>) -> (Source, oneshot::Sender<bool>) {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let source = format!("http://{}/", server.local_addr().unwrap()).parse().unwrap();
        let (go_on, told) = oneshot::channel();
        tokio::spawn(async move {
            let (mut line, _) = server.accept().await.unwrap();
            let mut asked = [0; 1024];
            assert!(line.read(&mut asked).await.unwrap() > 0);
            let (first, rest) = content.split_at(content.len() / 2);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", content.len());
            line.write_all(head.as_bytes()).await.unwrap();
            line.write_all(first).await.unwrap();
            if told.await.unwrap() {
                line.write_all(rest).await.unwrap();
            }
        });
        (source, go_on)
    }

    async fn some_of(pieces: &mut (impl Stream<Item = io::Result<Bytes>> + Unpin), most: usize) -> Vec<u8> {
        let mut all = Vec::new();
        while all.len() < most {
            let Some(piece) = timeout(Duration::from_secs(10), pieces.next()).await.expect("it comes in time") else {
                break;
            };
            all.extend(piece.unwrap());
        }
        all
    }

    #[tokio::test]
    async fn devices_get_what_has_come_before_the_hub_has_all_of_it() {
        let folder = tempfile::tempdir().unwrap();
        let content: Vec<u8> = (0..1_000_000u32).map(|number| (number % 251) as u8).collect();
        fs::write(folder.path().join("original"), &content).unwrap();
        let (fingerprint, size) = fingerprint(&folder.path().join("original")).unwrap();
        let download = Download { file: "an extra".into(), size, fingerprint };
        let (version, made) = (Version::new(2, 0, 0), jiff::Timestamp::now());
        let release =
            Release { version, made, from: None, news: vec![], packages: vec![], extras: vec![download.clone()] };
        let packages = folder.path().join("packages");
        let passing = Passing::default();
        let pass = |source: Source| {
            let (passing, release, download, packages) = (&passing, &release, &download, &packages);
            async move { passing.pass(&source, release, download, packages).await.map(Box::pin) }
        };

        let (source, go_on) = slow_server(content.clone()).await;
        let mut first = pass(source.clone()).await.unwrap();
        let mut begun = some_of(&mut first, content.len() / 2).await;
        assert_eq!(begun, content[..content.len() / 2]);
        // Another device asks meanwhile, and the server hears of it only once.
        let mut second = pass(source.clone()).await.unwrap();
        go_on.send(true).unwrap();
        begun.extend(some_of(&mut first, usize::MAX).await);
        assert!(begun == content && some_of(&mut second, usize::MAX).await == content);
        // The server is gone, and the hub has it.
        assert_eq!(some_of(&mut pass(source).await.unwrap(), usize::MAX).await, content);

        tidy(&packages, &release);
        assert_eq!(fs::read_dir(&packages).unwrap().count(), 1);
        tidy(&packages, &Release { extras: vec![], ..release.clone() });
        assert_eq!(fs::read_dir(&packages).unwrap().count(), 0);

        // Nobody takes half of a file for all of it, and the next one who asks starts again.
        let (source, go_on) = slow_server(content.clone()).await;
        let broken = pass(source.clone()).await.unwrap();
        go_on.send(false).unwrap();
        let all = timeout(Duration::from_secs(10), broken.try_collect::<Vec<Bytes>>()).await.unwrap();
        assert!(all.is_err());
        assert!(matches!(&*pass(source).await.map(drop).unwrap_err(), Error::Web(_)));
        assert_eq!(fs::read_dir(&packages).unwrap().count(), 0, "nothing half is left");
    }
}
