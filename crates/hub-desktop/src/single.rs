//! One running app for each person who uses the computer. Opening it again shows the one that runs.

use std::{
    io::{self, Read, Write},
    thread,
    time::Duration,
};

use gpui_kit::App;
use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
use tokio::sync::mpsc;

use crate::{commands, desk};

const SHOW: u8 = b'o';
const QUIT: u8 = b'q';

/// The way for others to reach this one.
pub struct Only(Option<LocalSocketListener>);

/// What an app wants that somebody opens.
pub enum Ask<'a> {
    Home,
    /// The thing with this key.
    Thing(&'a str),
    /// Only to be there, without a window.
    Nothing,
}

/// `None` if the app runs already. It does what was asked for then.
pub fn only(ask: &Ask) -> Option<Only> {
    let listen = || -> io::Result<Option<LocalSocketListener>> {
        if let Ok(mut other) = Stream::connect(name()?) {
            let key = match ask {
                Ask::Home => "",
                Ask::Thing(key) => key,
                Ask::Nothing => return Ok(None),
            };
            // Windows only lets the program that somebody just opened come to the front, unless that one allows it.
            hub_ui::let_others_come_to_front();
            let mut asked = vec![SHOW, u8::try_from(key.len()).map_err(io::Error::other)?];
            asked.extend(key.as_bytes());
            other.write_all(&asked)?;
            return Ok(None);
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
        let (say, mut said) = mpsc::unbounded_channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut asked = [0];
                let Ok(mut stream) = stream else { continue };
                if stream.read_exact(&mut asked).is_err() {
                    continue;
                }
                let key = if asked[0] == SHOW { read_key(&mut stream).unwrap_or_default() } else { String::new() };
                if say.send((asked[0], key)).is_err() {
                    return;
                }
                // Stays open until this program ends, which is what the other one waits for.
                if asked[0] == QUIT {
                    std::mem::forget(stream);
                }
            }
        });
        cx.spawn(async move |cx| {
            while let Some((asked, key)) = said.recv().await {
                match asked {
                    SHOW if key.is_empty() => cx.update(desk::show_home),
                    SHOW => cx.update(|cx| desk::open(key, cx)),
                    QUIT => cx.update(commands::quit),
                    _ => {}
                }
            }
        })
        .detach();
    }
}

/// What the other one wants to see, after how long that is.
fn read_key(stream: &mut Stream) -> io::Result<String> {
    let mut length = [0];
    stream.read_exact(&mut length)?;
    let mut key = vec![0; length[0].into()];
    stream.read_exact(&mut key)?;
    String::from_utf8(key).map_err(io::Error::other)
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
