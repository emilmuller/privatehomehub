//! Everything an app needs to talk to a hub, without any user interface.
//!
//! 1. Reach a hub with [`nearby`] (it is on the same network), [`Hub::from_link`] (someone opened a link) or
//!    [`Hub::find`] (someone typed an address).
//! 2. Get a [`Session`] with [`Hub::sign_in`] or [`Hub::sign_up`].
//! 3. Store [`Session::save`] in the system's credential store and bring it back with [`Session::restore`]. [`here`] does
//!    that for all the people who share a device.
//! 4. With [`Session::with_copies`], people can go on reading while the hub cannot be reached.
//! 5. [`Session::news`] keeps what an app shows up to date, and says whether the hub is there.
//!
//! All futures need a tokio runtime.

mod access;
mod accounts;
mod add_ons;
mod ai;
mod apps;
mod attach;
mod backups;
mod calendar;
mod changes;
mod chat_files;
mod chats;
mod circles;
mod computers;
mod connectors;
mod contacts;
mod copies;
mod data;
mod emergency;
mod error;
mod events;
mod facts;
mod features;
mod files;
mod find;
mod front;
pub mod here;
mod homes;
mod hub;
mod line;
mod mail;
mod many_files;
mod nearby;
mod news;
mod notices;
mod old_chats;
mod on_map;
mod papers;
mod passkeys;
mod phone;
mod plugins;
mod posts;
mod road;
mod screens;
mod session;
mod sign_in;
mod skills;
mod sources;
mod talk;
mod to_dos;
mod updates;
mod weather_places;
mod whereabouts;
mod wiki;

pub use ai::Ai;
pub use attach::{Prepared, Source, open_picture};
pub use calendar::Birthday;
pub use chat_files::SentFile;
pub use chats::{Chats, HubPost};
pub use computers::{Arriving, Choosing, SavedWorker, Wanted, Worker};
pub use connectors::ConnectorPage;
pub use error::Error;
pub use files::{Progress, fingerprint};
pub use hub::{Hub, KnownHub, SignUp};
pub use hub_away::Flow;
pub use hub_crypto::locker::Locker;
pub use hub_messenger as messenger;
pub use hub_passkey as passkey;
pub use hub_protocol as protocol;
pub use mail::MailBefore;
pub use many_files::{FilesDone, FilesUndo};
pub use nearby::{Sighting, nearby};
pub use news::{Contact, Loaded, News, turns};
pub use old_chats::{OldAuthor, OldChat, OldChatWriter, OldMessage, OldPage};
pub use on_map::EventsThere;
pub use passkeys::passkey_for_website;
pub use phone::{Phone, now, time_zone};
pub use session::{SavedSession, Session};
pub use sign_in::PageSignIn;
pub use talk::{Topic, Topics};
pub use updates::NewApp;
pub use weather_places::{WeatherPlace, WeatherPlaceGone, is_same_place};
pub use whereabouts::say_where;
pub use wiki::WikiChange;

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
