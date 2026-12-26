//! One running app for each person who uses the computer. Opening it again shows the one that runs.

use std::{
    borrow::Cow,
    io::{self, Read, Write},
    path::{self, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

use gpui_kit::App;
use hub_app::Handed;
use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
use tokio::sync::mpsc::unbounded_channel;

use crate::{commands, desk};

const QUIT: u8 = b'q';
/// Only whether anybody is there.
const HERE: u8 = b'?';
/// Stands between two paths, and cannot be in one.
const BETWEEN: &str = "\0";
/// More than this is nothing that somebody asked for. Windows gives a program no more than half of it.
const LONGEST: u32 = 64 * 1024;

/// The way for others to reach this one.
pub struct Only(Option<LocalSocketListener>);

/// What somebody wants who opens the app.
pub enum Ask {
    /// The hub itself, and nothing in particular.
    Hub,
    /// Home in full screen, for a tablet on the wall.
    Wall,
    /// The thing with this key.
    Thing(String),
    /// Something new in the section with this id.
    New(String),
    Search,
    /// The small window that adds something.
    QuickAdd,
    /// The one of the assistant.
    Assistant,
    /// Files of this computer, which somebody wants to send somewhere.
    SendTo(Vec<PathBuf>),
    /// Something that another program has for the app.
    Open(Handed),
}

impl Ask {
    /// For the way to an app that runs already.
    fn pack(&self) -> (u8, Cow<'_, str>) {
        match self {
            Self::Hub => (b'h', "".into()),
            Self::Wall => (b'H', "".into()),
            Self::Thing(key) => (b'o', key.into()),
            Self::New(section) => (b'n', section.into()),
            Self::Search => (b's', "".into()),
            Self::QuickAdd => (b'a', "".into()),
            Self::Assistant => (b'w', "".into()),
            Self::SendTo(files) => {
                // The two do not have to be in the same folder.
                let whole = |file: &PathBuf| path::absolute(file).unwrap_or_else(|_| file.clone());
                let files: Vec<_> = files.iter().map(|file| whole(file).to_string_lossy().into_owned()).collect();
                (b'f', files.join(BETWEEN).into())
            }
            Self::Open(Handed::Link(link)) => (b'l', link.into()),
            Self::Open(Handed::File(file)) => (b'i', file.to_string_lossy()),
        }
    }

    fn unpack(kind: u8, words: String) -> Option<Self> {
        Some(match kind {
            b'h' => Self::Hub,
            b'H' => Self::Wall,
            b'o' if words.is_empty() => Self::Hub,
            b'o' => Self::Thing(words),
            b'n' => Self::New(words),
            b's' => Self::Search,
            b'a' => Self::QuickAdd,
            b'w' => Self::Assistant,
            b'f' => Self::SendTo(words.split(BETWEEN).filter(|file| !file.is_empty()).map(Into::into).collect()),
            b'l' => Self::Open(Handed::Link(words)),
            b'i' => Self::Open(Handed::File(words.into())),
            _ => return None,
        })
    }
}

/// An app that is about to end still listens for a moment. So whoever asks waits this long for an answer, and tries this
/// many times when there is none because the other one is gone.
const PATIENCE: Duration = Duration::from_secs(5);
const TRIES: u32 = 20;

/// `None` if the app runs already. It has done what was asked for then, if it was anything.
pub fn only(ask: Option<&Ask>) -> Option<Only> {
    let listen = || -> io::Result<Option<LocalSocketListener>> {
        for _ in 0..TRIES {
            let Ok(other) = Stream::connect(name()?) else { break };
            if does(other, ask)? {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(100));
        }
        let options = ListenerOptions::new().name(name()?);
        // An app that ended suddenly leaves its file behind.
        #[cfg(unix)]
        let options = options.try_overwrite(true);
        options.create_sync().map(Some)
    };
    match listen() {
        Ok(listener) => listener.map(|listener| Only(Some(listener))),
        Err(error) => {
            // Two of them are better than none.
            tracing::warn!(%error, "the app cannot tell whether it runs already");
            Some(Only(None))
        }
    }
}

/// Asks the app that runs already. False if it ended before it did anything.
fn does(mut other: Stream, ask: Option<&Ask>) -> io::Result<bool> {
    let (kind, words) = ask.map_or((HERE, "".into()), Ask::pack);
    if ask.is_some() {
        // Windows only lets the program that somebody just opened come to the front, unless that one allows it.
        hub_ui::let_others_come_to_front();
    }
    let mut asked = vec![kind];
    asked.extend(u32::try_from(words.len()).map_err(io::Error::other)?.to_le_bytes());
    asked.extend(words.as_bytes());
    if other.write_all(&asked).is_err() {
        return Ok(false);
    }
    let (say, said) = mpsc::channel();
    thread::spawn(move || say.send(other.read_exact(&mut [0]).is_ok()));
    // One that is busy shows its window later.
    Ok(said.recv_timeout(PATIENCE).unwrap_or(true))
}

/// Closes the app that runs, if there is one, and waits until it is gone. For an update, which cannot replace a program
/// that is in use.
pub fn quit_other() {
    let ask = || -> io::Result<()> {
        let mut other = Stream::connect(name()?)?;
        other.write_all(&[QUIT])?;
        // It never answers. What ends the wait is that it is no longer there.
        let _ = other.read(&mut [0]);
        Ok(())
    };
    if ask().is_err() {
        return;
    }
    // It still puts things away after that.
    for _ in 0..50 {
        if name().and_then(Stream::connect).is_err() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

impl Only {
    pub fn listen(self, cx: &mut App) {
        let Some(listener) = self.0 else { return };
        let (say, mut said) = unbounded_channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut asked = [0];
                let Ok(mut stream) = stream else { continue };
                if stream.read_exact(&mut asked).is_err() {
                    continue;
                }
                let words = if asked[0] == QUIT { String::new() } else { read_words(&mut stream).unwrap_or_default() };
                if say.send((asked[0], words, stream)).is_err() {
                    return;
                }
            }
        });
        cx.spawn(async move |cx| {
            while let Some((asked, words, mut other)) = said.recv().await {
                if asked == QUIT {
                    // Stays open until this program ends, which is what the other one waits for.
                    std::mem::forget(other);
                    return cx.update(commands::quit);
                }
                match Ask::unpack(asked, words) {
                    Some(ask) => cx.update(|cx| desk::does(ask, cx)),
                    None => {}
                }
                // Whoever asked may be gone.
                let _ = other.write_all(&[asked]);
            }
        })
        .detach();
    }
}

/// What the other one says, after how long that is.
fn read_words(stream: &mut Stream) -> io::Result<String> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > LONGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut words = vec![0; length as usize];
    stream.read_exact(&mut words)?;
    String::from_utf8(words).map_err(io::Error::other)
}

/// Apps with other files are other apps, such as the one for testing.
fn name() -> io::Result<Name<'static>> {
    let folder = hub_app::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
    #[cfg(unix)]
    {
        std::fs::create_dir_all(&folder)?;
        folder.join("running").to_fs_name::<interprocess::local_socket::GenericFilePath>()
    }
    // Pipes on Windows are not in a folder, and their names cannot contain a path.
    #[cfg(windows)]
    {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        folder.to_string_lossy().to_lowercase().hash(&mut hasher);
        format!("homehub-app-{:x}", hasher.finish()).to_ns_name::<interprocess::local_socket::GenericNamespaced>()
    }
}
