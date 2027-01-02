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
//! All futures need a tokio runtime, except in a browser. A page also reaches its hub in another way, and signs in as
//! [`browser`] says.

// In a browser reqwest can only fetch, and a hub at home is nothing that a browser can fetch from. This has the same
// names.
#[cfg(target_family = "wasm")]
extern crate hub_http as reqwest;

mod access;
mod accounts;
mod ai;
mod approve;
mod apps;
mod attach;
mod attachments;
mod automations;
mod backups;
pub mod browser;
mod calendar;
mod changes;
mod chat_files;
mod chats;
mod circles;
mod computers;
#[cfg(not(target_family = "wasm"))]
mod connector_sign_in;
mod connectors;
mod contacts;
mod copies;
mod data;
#[cfg_attr(target_family = "wasm", path = "disk_in_browser.rs")]
mod disk;
mod electricity;
mod emergency;
mod error;
mod events;
mod features;
mod fields;
mod files;
mod find;
mod front;
pub mod here;
mod homes;
mod hub;
mod importing;
mod line;
#[cfg_attr(target_family = "wasm", path = "local_in_browser.rs")]
mod local;
mod machine;
mod mail;
mod many_files;
mod nearby;
mod news;
mod notices;
mod old_chats;
mod on_map;
#[cfg(target_family = "wasm")]
mod online;
mod papers;
mod passkeys;
mod password;
mod phone;
mod plugins;
mod posts;
mod recovery;
#[cfg_attr(target_family = "wasm", path = "road_in_browser.rs")]
mod road;
mod screens;
mod session;
#[cfg_attr(target_family = "wasm", path = "sign_in_in_browser.rs")]
mod sign_in;
mod skills;
mod sources;
mod talk;
mod to_dos;
#[cfg(not(target_family = "wasm"))]
mod updates;
mod weather_places;
mod whereabouts;
mod wiki;

pub use ai::Ai;
pub use approve::Browser;
pub use attach::{Prepared, Source, open_picture};
pub use calendar::Birthday;
pub use chat_files::SentFile;
pub use chats::{Chats, HubPost};
pub use computers::{Arriving, Choosing, SavedWorker, Wanted, Worker};
pub use connectors::ConnectorPage;
#[cfg(not(target_family = "wasm"))]
pub use disk::fingerprint;
pub use error::Error;
pub use files::Progress;
pub use hub::{Hub, KnownHub, SignUp};
#[cfg(not(target_family = "wasm"))]
pub use hub_away::Flow;
pub use hub_crypto::locker::Locker;
pub use hub_crypto::recovery::is_code as is_recovery_code;
pub use hub_messenger as messenger;
pub use hub_passkey as passkey;
pub use hub_protocol as protocol;
pub use local::{local_hub, local_setup_link, local_trouble};
pub use mail::MailBefore;
pub use many_files::{FilesDone, FilesUndo};
pub use nearby::{Sighting, nearby};
pub use news::{Contact, Loaded, News, turns};
pub use old_chats::{OldAuthor, OldChat, OldChatWriter, OldMessage, OldPage};
pub use on_map::EventsThere;
pub use passkeys::passkey_for_website;
pub use password::Strength;
pub use phone::{Phone, now, people_write_like, time_zone};
pub use recovery::NewCode;
pub use session::{ItIsMe, SavedSession, Session};
pub use sign_in::PageSignIn;
pub use talk::{Topic, Topics};
#[cfg(not(target_family = "wasm"))]
pub use updates::NewApp;
pub use weather_places::{WeatherPlace, WeatherPlaceGone, is_same_place};
pub use whereabouts::say_where;
pub use wiki::WikiChange;
