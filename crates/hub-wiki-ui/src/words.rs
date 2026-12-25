//! What several of the screens say.

use hub_app::words::ago;
use hub_client::protocol::wiki::WikiOf;
use hub_ui::Icon;
use jiff::Timestamp;

pub fn whose(of: WikiOf) -> &'static str {
    match of {
        WikiOf::Home => "Shared",
        WikiOf::Mine => "Private",
    }
}

pub fn icon_of(of: WikiOf) -> Icon {
    match of {
        WikiOf::Home => Icon::People,
        WikiOf::Mine => Icon::Lock,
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
