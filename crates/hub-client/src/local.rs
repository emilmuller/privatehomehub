//! What a hub on this very computer says to the apps of the same user.

use hub_protocol::{HubKey, HubLink};

/// The link to set up a new hub that runs on this very computer, if there is one waiting for an owner. Only for a hub
/// that belongs to the same user.
pub fn local_setup_link() -> Option<HubLink> {
    from_local_hub("setup-link.txt")?.parse().ok()
}

/// Which hub is on this very computer, whether it runs or not. `None` if there is none, or if it is so old that it does
/// not say.
pub fn local_hub() -> Option<HubKey> {
    let says = || from_local_hub("hub-key.txt")?.trim().parse().ok();
    says().or_else(|| local_setup_link().map(|link| link.hub_key))
}

/// Why the hub on this very computer could not start the last time, in the words of its log. There is nothing to hear
/// when it runs, or when there is none.
pub fn local_trouble() -> Option<String> {
    from_local_hub("trouble.txt")
}

fn from_local_hub(file: &str) -> Option<String> {
    let folder = match std::env::var_os("HOMEHUB_DATA") {
        Some(folder) => folder.into(),
        // Only the installed hub gets to its data. It writes what others may know somewhere else, and gives its setup
        // link to nobody but the app that has installed it.
        None if hub_service::state().is_some() => hub_service::folder_for_all().ok()?,
        None => dirs::data_local_dir()?.join("PrivateHomeHub").join("server"),
    };
    std::fs::read_to_string(folder.join(file)).ok()
}
