//! One running app for each person who uses the computer. Opening it again shows the one that runs.

use std::{
    io::{self, Read, Write},
    thread,
};

use gpui_kit::App;
use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
use tokio::sync::mpsc;

use crate::desk;

const SHOW: u8 = b'o';

/// The way for others to reach this one.
pub struct Only(Option<LocalSocketListener>);

/// `None` if the app runs already. It shows itself then.
pub fn only() -> Option<Only> {
    let listen = || -> io::Result<Option<LocalSocketListener>> {
        if let Ok(mut other) = Stream::connect(name()?) {
            // Windows only lets the program that somebody just opened come to the front, unless that one allows it.
            hub_ui::let_others_come_to_front();
            other.write_all(&[SHOW])?;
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

impl Only {
    pub fn listen(self, cx: &mut App) {
        let Some(listener) = self.0 else { return };
        let (say, mut said) = mpsc::unbounded_channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut asked = [0];
                let is_show = stream.is_ok_and(|mut stream| stream.read_exact(&mut asked).is_ok() && asked[0] == SHOW);
                if is_show && say.send(()).is_err() {
                    return;
                }
            }
        });
        cx.spawn(async move |cx| {
            while said.recv().await.is_some() {
                cx.update(desk::show);
            }
        })
        .detach();
    }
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
