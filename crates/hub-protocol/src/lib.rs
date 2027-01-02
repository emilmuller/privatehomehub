//! Everything an app and a hub have to agree on: message shapes, error codes and invitation links.
//!
//! This crate does no I/O and knows nothing about encryption, so every other crate can depend on it cheaply.

pub mod access;
pub mod accounts;
pub mod activity;
pub mod ai;
pub mod apps;
pub mod arrival;
pub mod attachments;
mod audience;
mod away;
pub mod background;
mod bytes;
pub mod calendar;
pub mod changes;
pub mod chats;
pub mod children;
pub mod colors;
pub mod connectors;
pub mod contacts;
pub mod customize;
pub mod data;
pub mod day;
pub mod design;
mod edit;
pub mod electricity;
pub mod emergency;
mod era;
mod facts;
pub mod features;
mod files;
pub mod front;
mod home_photos;
pub mod homes;
pub mod house;
pub mod in_browser;
mod key;
pub mod known;
mod known_look;
mod link;
mod live;
pub mod machine;
pub mod mail;
pub mod meet;
mod messages;
mod names;
pub mod notices;
pub mod papers;
pub mod passkeys;
mod place;
pub mod plan;
pub mod plugins;
mod posts;
pub mod prepared;
mod problem;
pub mod projects;
mod reader;
pub mod recovery;
pub mod screens;
pub mod search;
pub mod setup;
pub mod skills;
pub mod sky;
pub mod sources;
mod storage;
pub mod tables;
mod talk;
pub mod to_dos;
pub mod updates;
pub mod weather;
pub mod web_address;
pub mod wiki;
pub mod wiki_data;

pub use audience::{Audience, Chosen, Circle, DeletedCircle, EditCircle, KEEP_DELETED_CIRCLES, NewCircle, NoAudience};
pub use away::{AWAY, ChooseRelay, FromAnywhere, NewRelay, NewWay, Place, RelayInUse, RemoteAccess, WayHome};
pub use bytes::Bytes;
pub use edit::{Crop, Edit, MOST_TILT};
pub use era::{Era, PastEra};
pub use facts::{PhotoFacts, TakenIn};
pub use files::*;
pub use home_photos::*;
pub use key::HubKey;
pub use known::{Extra, List};
pub use link::{HubLink, LinkError};
pub use live::{Changed, Extent};
pub use messages::*;
pub use names::{
    NameError, clean_name, file_name, free_name, is_device, normalize_password, normalize_username, numbered, renamed,
    safe_name, split_name,
};
pub use place::{
    AllowWeather, ChangePlace, FindPlaces, Location, MOST_CLOCKS, MapArea, MapPlace, NewHubName, NewPlace, Outside,
    PhotosThere, PlaceShown, SavePlace, SavedPlace, ShowPlace, ShownIn, StartByItself, Weather,
};
pub use posts::*;
pub use problem::{Problem, ProblemCode};
pub use reader::{AskedBy, Reader};
pub use storage::*;
pub use talk::*;

/// Port a hub listens on unless it is told otherwise.
pub const DEFAULT_PORT: u16 = 7443;
/// Where the hub for trying things out listens, next to a real one.
pub const TEST_HOME_PORT: u16 = 7444;
/// Where the hub of its friends does.
pub const FRIENDS_HOME_PORT: u16 = 7446;

/// By this name hubs tell other devices on the same network that they are there (DNS-SD, RFC 6763).
pub const NEARBY: &str = "_privatehomehub._tcp";

/// What they add to it is their key under this name.
pub const NEARBY_KEY: &str = "key";

/// Port for apps that somebody else made, unless the hub is told otherwise.
pub const APPS_PORT: u16 = 7480;

/// Where the hub answers browsers itself, with encryption, unless it is told otherwise.
pub const WEB_PORT: u16 = 7447;
/// Where the hub for trying things out does that.
pub const TEST_HOME_WEB_PORT: u16 = 7449;

/// Shortest password a hub accepts. The hub never sees the password, so apps enforce this.
pub const MIN_PASSWORD_CHARS: usize = 10;

/// Tells null from nothing at all, for changes in which what is missing stays as it is.
fn given<'a, D: serde::Deserializer<'a>, T: serde::Deserialize<'a>>(from: D) -> Result<Option<T>, D::Error> {
    T::deserialize(from).map(Some)
}
