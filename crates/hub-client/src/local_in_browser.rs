//! A page cannot tell what runs on the computer that it is shown on.

use hub_protocol::{HubKey, HubLink};

pub fn local_setup_link() -> Option<HubLink> {
    None
}

pub fn local_hub() -> Option<HubKey> {
    None
}

pub fn local_trouble() -> Option<String> {
    None
}
