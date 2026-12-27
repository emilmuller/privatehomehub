//! Plays videos from the hub without having all of them here.

use std::{io, ops::Range};

use gpui_kit::App;
use hub_app::{Account, runtime};
use hub_client::{Session, protocol::File};
use hub_player::{Player, Source};
use hub_tasks::{Handle, wait_here};
use uuid::Uuid;

struct AtTheHub {
    session: Session,
    online: Handle,
    file: Uuid,
    size: u64,
}

impl Source for AtTheHub {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        let read = wait_here(&self.online, self.session.content(self.file, range));
        let read = read.ok_or_else(|| io::Error::other("the app ends"))?;
        read.map(|bytes| bytes.to_vec()).map_err(io::Error::other)
    }
}

/// `most` is about how many pixels the longer side of the video has on the screen.
pub fn player(file: &File, most: u32, cx: &App) -> Player {
    let source = AtTheHub { session: Account::session(cx), online: runtime(cx), file: file.id, size: file.size };
    Player::open(source, most)
}
