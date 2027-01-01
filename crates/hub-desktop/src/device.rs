//! What the pages need to know about this computer, see [`hub_pages_ui::Device`].

use hub_app::Section;
use hub_client::protocol::HubKey;
use hub_pages_ui::{Device, HubHere};

use crate::{
    desk, leaves,
    pages::{DEFAULT_APPS, FILES_HERE, GENERAL, NOTIFICATIONS, SECURITY, UPDATES},
    search,
};

const SETTINGS: &[(&str, &[Section])] = &[
    ("You", &[SECURITY, hub_import_ui::BRING, hub_export_ui::EXPORT]),
    ("Apps", &[hub_calls_ui::CALL_SETTINGS]),
    ("This computer", &[GENERAL, NOTIFICATIONS, FILES_HERE, DEFAULT_APPS]),
    ("Your hub", &[UPDATES]),
];

pub fn this() -> Device {
    Device {
        settings: SETTINGS,
        without: &[],
        has_home: desk::has_home,
        open_hub: desk::open_hub,
        search: Some(search::open),
        leaves: leaves::all,
        stand_on_wall: Some(desk::stand_on_wall),
        hub_here: Some(HubHere { starts: hub_starts, start: start_hub, let_in }),
    }
}

fn hub_starts(hub: HubKey) -> Option<bool> {
    hub_setup::starts_automatically().filter(|_| hub_client::local_hub() == Some(hub))
}

fn start_hub(on: bool) -> bool {
    has_changed(hub_setup::set_automatic(on))
}

fn let_in() -> bool {
    has_changed(hub_setup::let_in())
}

fn has_changed(done: Result<(), hub_setup::Error>) -> bool {
    match done {
        Ok(()) | Err(hub_setup::Error::Refused) => true,
        Err(error) => {
            tracing::warn!(%error, "this computer changes nothing about its hub");
            false
        }
    }
}
