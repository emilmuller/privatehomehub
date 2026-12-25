//! What several of the screens say.

use hub_app::words::ago;
use jiff::Timestamp;

/// Who changed something, and when. Nobody means that the assistant did.
pub fn edited(by: Option<&str>, at: Timestamp) -> String {
    match by {
        Some(by) => format!("Edited by {by} {}", ago(at)),
        None => format!("Updated automatically {}", ago(at)),
    }
}

/// `House/Kitchen` the way people read it.
pub fn path(folder: &str) -> String {
    folder.replace('/', " / ")
}
