//! What the app keeps on this computer for each person. It is sealed with a key that follows from the key of their
//! account, so somebody else who uses the computer finds nothing that they can read.

use std::{fs, io, path::PathBuf};

use gpui_kit::App;
use uuid::Uuid;

/// Each has a folder, and in it a file or a folder for every account, named by its id.
#[derive(Debug, Clone, Copy)]
pub enum Own {
    /// What people wrote to each other, and the keys for it.
    Chats,
    /// What they have begun to write.
    HalfWritten,
}

impl Own {
    const ALL: [Self; 2] = [Self::Chats, Self::HalfWritten];

    pub fn of(self, account: Uuid) -> Option<PathBuf> {
        let folder = match self {
            Self::Chats => "chats",
            Self::HalfWritten => "half-written",
        };
        Some(crate::folder()?.join(folder).join(account.to_string()))
    }
}

/// Removes everything of somebody who does not use this computer any more.
pub fn forget_account(account: Uuid, cx: &mut App) {
    crate::windows::forget_account(account, cx);
    let places = Own::ALL.into_iter().filter_map(|own| own.of(account));
    let remove = |place: PathBuf| if place.is_dir() { fs::remove_dir_all(place) } else { fs::remove_file(place) };
    for error in places.filter_map(|place| remove(place).err()) {
        if error.kind() != io::ErrorKind::NotFound {
            tracing::warn!(%error, "something of somebody who has left stays on this computer");
        }
    }
}
