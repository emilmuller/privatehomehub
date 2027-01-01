//! What is different on each device. The program that shows these pages says it once, before anything else, see [`is`].

use std::{rc::Rc, sync::OnceLock};

use gpui_kit::{App, Global, SharedString, Window};
use hub_app::Section;
use hub_client::protocol::HubKey;
use hub_ui::Picked;

/// What somebody can pick from a menu, and what each of it does.
pub type Offers = Vec<(Picked, Run)>;
pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;
/// What whoever is signed in can do about that on this device. Asked each time, because it depends on who that is.
pub type Leaves = Rc<dyn Fn(&App) -> Offers>;

pub struct Device {
    /// The settings that only this device has, each below the heading where it belongs, see [`crate::settings_for`].
    /// One with the id of one that every device has takes its place.
    pub settings: &'static [(&'static str, &'static [Section])],
    /// The ids of the sections that do not work on it.
    pub without: &'static [&'static str],
    /// Whether it shows Home. Where widgets can lie on the desktop, there is none.
    pub has_home: fn(&App) -> bool,
    /// What somebody gets who opens the hub, and nothing in particular: Home, or what is in its place.
    pub open_hub: fn(&mut App),
    /// The search over everything, which also adds things and asks the AI.
    pub search: Option<fn(&mut App)>,
    /// How to lock it, switch to somebody else, and sign out. Reads once who uses it.
    pub leaves: fn() -> Leaves,
    /// Makes a tablet on the wall of it, or a computer again.
    pub stand_on_wall: Option<fn(bool, &mut App)>,
    /// How the hub starts, if it can run on this very device.
    pub hub_here: Option<HubHere>,
}

/// A hub that this computer runs as a service. Only the computer can change how that starts, and
/// who gets through its firewall.
pub struct HubHere {
    /// Whether it starts with the computer. None if this is not the computer of that hub.
    pub starts: fn(HubKey) -> Option<bool>,
    /// Changes that. False if it did not work. Somebody who has just refused it does not need to hear that.
    pub start: fn(bool) -> bool,
    /// Lets visitors from the internet through the firewall of the computer, in the same way.
    pub let_in: fn() -> bool,
}

static DEVICE: OnceLock<Device> = OnceLock::new();

/// Says which device this is. Only the first one counts. The app does it before it knows what somebody opened it for:
/// already while it installs itself, it asks which pages there are.
pub fn is(device: Device) {
    if DEVICE.set(device).is_err() {
        tracing::error!("this program is on one device already");
    }
}

#[cfg(not(test))]
pub(crate) fn device() -> &'static Device {
    DEVICE.get().expect("the program says which device this is before it shows anything")
}

/// Tests are about what all devices have in common.
#[cfg(test)]
pub(crate) fn device() -> &'static Device {
    DEVICE.get_or_init(|| Device {
        settings: &[],
        without: &[],
        has_home: |_| true,
        open_hub: |_| {},
        search: None,
        leaves: || Rc::new(|_| Vec::new()),
        stand_on_wall: None,
        hub_here: None,
    })
}

/// A new version of the app that somebody can change to now.
#[derive(Clone)]
pub struct Update {
    /// The most important of what is new.
    pub hint: SharedString,
    pub install: fn(&mut App),
}

/// The one that is here, if there is one. The program keeps this up to date.
#[derive(Clone, Default)]
pub struct UpdateIsHere(pub Option<Update>);

impl Global for UpdateIsHere {}
