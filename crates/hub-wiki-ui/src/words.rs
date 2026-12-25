//! What several of the screens say.

use hub_app::words::ago;
use hub_client::protocol::Audience;
use hub_ui::Icon;
use jiff::Timestamp;

pub fn whose(of: Audience) -> &'static str {
    match of {
        Audience::Home => "Shared",
        Audience::Private => "Private",
    }
}

pub fn icon_of(of: Audience) -> Icon {
    match of {
        Audience::Home => Icon::People,
        Audience::Private => Icon::Lock,
    }
}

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
