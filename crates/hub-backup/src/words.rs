//! What to tell somebody when a place does not work. Everything else about it is in the log.

use hub_blobs::Trouble;
use hub_protocol::PlaceConfig;

/// Without a full stop, because something may follow.
pub fn problem(error: &anyhow::Error, place: &PlaceConfig) -> String {
    let is_disk = matches!(place, PlaceConfig::Folder(_));
    let words = match (Trouble::of(error.as_ref()), is_disk) {
        (None, _) => return format!("{error:#}"),
        (Some(Trouble::Full), true) => "There isn't enough space on the disk. Free up some, or choose a larger disk",
        (Some(Trouble::Full), false) => {
            "The service is out of space. Free up some space there, or choose a larger plan"
        }
        (Some(Trouble::WriteProtected), _) => "The disk is write-protected",
        (Some(Trouble::NotAllowed), true) => "The hub doesn't have permission to write to this folder",
        (Some(Trouble::NotAllowed), false) => {
            "The service denied access. Check the access key, and that it has permission to read, write and delete"
        }
        (Some(Trouble::Missing), true) => "The folder can't be found. Check that the disk is connected",
        (Some(Trouble::Missing), false) => "The service can't find this bucket. Check its name and region",
        (Some(Trouble::NotWorking), true) => {
            "The disk can't be read or written. Reconnect it, and replace it if this happens again"
        }
        (Some(Trouble::NotWorking), false) => "Can't connect to the service. Check the hub's internet connection",
    };
    words.into()
}

#[cfg(test)]
mod tests {
    use std::io;

    use anyhow::Context;
    use hub_protocol::Folder;

    use super::*;

    #[test]
    fn whoever_reads_it_knows_what_to_do() {
        let disk = PlaceConfig::Folder(Folder { path: "/disk".into() });
        let error = |kind: io::ErrorKind| anyhow::Error::from(hub_blobs::Error::from(io::Error::from(kind)));
        let full = Err::<(), _>(error(io::ErrorKind::StorageFull)).context("Something about a file").unwrap_err();
        assert_eq!(
            problem(&full, &disk),
            "There isn't enough space on the disk. Free up some, or choose a larger disk"
        );
        assert_eq!(problem(&error(io::ErrorKind::ReadOnlyFilesystem), &disk), "The disk is write-protected");
        // Already in words.
        assert_eq!(problem(&anyhow::anyhow!("The disk isn't connected"), &disk), "The disk isn't connected");
    }
}
