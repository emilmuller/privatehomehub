//! TVs and speakers in the network at home, of any brand.
//!
//! Every brand has its own [`Way`] to talk with its devices, and each is a file here: [`samsung`], [`cast`] for everything
//! with Google Cast, [`sonos`], and [`renderer`] for all others that understand UPnP, which most TVs do. They all say the
//! same things about themselves ([`State`]) and take the same [`Order`]s, so nobody else has to know which one it is. A new
//! brand is one more file.
//!
//! - [`look_around`] finds them. They say by themselves that they are there, and nobody has to enter an address.
//! - A [`Player`] stays connected with one of them for as long as it exists, and finds it again after it was gone.
//! - [`Ear`] hears when something is new with a device that would otherwise have to be asked all the time.
//!
//! Nothing here goes further than the network at home.

mod cast;
mod http;
mod look;
mod player;
#[cfg(feature = "pretend")]
pub mod pretend;
mod renderer;
mod samsung;
mod sonos;
mod tls;
mod upnp;
mod wake;

use std::net::SocketAddr;

pub use http::{Ear, own_address};
pub use look::{Around, look_around};
pub use player::Player;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// How a device is talked with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// TVs of Samsung from 2016 on.
    Samsung,
    /// Google Cast: Chromecasts, and the many TVs and speakers that have it built in.
    Cast,
    Sonos,
    /// UPnP, which most TVs and network speakers understand. It can play, stop and change the volume, but not more.
    Renderer,
    /// One that only a newer version knows.
    #[serde(other)]
    Other,
}

impl Way {
    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Samsung => "Samsung Smart TV",
            Self::Cast => "Google Cast",
            Self::Sonos => "Sonos",
            Self::Renderer => "UPnP",
            Self::Other => "Network",
        }
    }
}

/// A TV or a speaker that is in the network, and everything that it takes to connect with it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// Stays the same for as long as the device exists, such as `cast/6f1ee6ab0d7f`.
    pub id: String,
    pub way: Way,
    /// What its owner has called it.
    pub name: String,
    pub maker: String,
    pub model: String,
    pub is_tv: bool,
    pub address: SocketAddr,
    /// Where it says what it can do with UPnP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The addresses of its network adapters, which wake it when it's off. It may use Wi-Fi or a cable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adapters: Vec<String>,
}

/// How one is right now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    /// None if it's always on, such as most speakers.
    pub is_on: Option<bool>,
    pub plays: Plays,
    /// In percent.
    pub volume: Option<f64>,
    pub is_muted: Option<bool>,
    pub title: Option<String>,
    pub by: Option<String>,
    pub album: Option<String>,
    /// Where the picture of what is playing is.
    pub picture: Option<String>,
    /// What it shows or plays, such as `HDMI`, and what there is to choose from.
    pub source: Option<String>,
    pub sources: Vec<String>,
    pub app: Option<String>,
    pub apps: Vec<String>,
    /// Which buttons its remote control has.
    pub buttons: Vec<Button>,
    /// What it can do right now.
    pub can: Vec<Can>,
    /// Somebody has to allow this home on its screen first.
    pub needs_permission: bool,
    /// The others that play the same, if it's in a group.
    pub with: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Plays {
    Playing,
    Paused,
    /// Nothing is playing, or it doesn't say.
    #[default]
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Can {
    On,
    Off,
    Volume,
    Mute,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Source,
    App,
    /// Text can be typed, because there is a field for it on the screen.
    Type,
    /// Plays what somebody gives it.
    Show,
}

/// What one of them can be told.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    On,
    Off,
    /// In percent.
    Volume(f64),
    Mute(bool),
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Source(String),
    App(String),
    Press(Button),
    /// For as long as somebody has to hold a button down for its second meaning.
    Hold(Button),
    Type(String),
    Show(Medium),
    /// Asks on its screen whether this home may control it.
    Ask,
}

/// Something to look at or to listen to, at an address that the device can reach.
#[derive(Debug, Clone, PartialEq)]
pub struct Medium {
    pub address: String,
    /// Such as `image/jpeg`.
    pub kind: String,
    pub title: String,
    pub picture: Option<String>,
}

/// What a device gave this home when somebody allowed it, so that it doesn't ask again. Never shown to anybody.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(secret: impl Into<String>) -> Self {
        Self(Zeroizing::new(secret.into()))
    }

    /// For the safe, and for the device that it's from.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str("Secret")
    }
}

/// What a device has said.
#[derive(Debug, Clone, PartialEq)]
pub enum Says {
    State(State),
    /// It can't be reached, and why, in words for people.
    Gone(String),
    /// Opens it the next time without asking. Without one, it doesn't accept the last one any more.
    Secret(Option<Secret>),
}

/// Why something didn't work, in words for people.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Problem {
    #[error("It doesn't respond")]
    Silent,
    #[error("The connection was lost")]
    Lost,
    #[error("{0}")]
    Refused(String),
    /// It says something that nobody here understands.
    #[error("It responds in an unexpected way: {0}")]
    Strange(String),
}

pub(crate) type Result<T, E = Problem> = std::result::Result<T, E>;

pub(crate) fn refused<T>(words: impl Into<String>) -> Result<T> {
    Err(Problem::Refused(words.into()))
}

pub(crate) fn strange(error: impl std::fmt::Display) -> Problem {
    Problem::Strange(error.to_string())
}

macro_rules! buttons {
    ($($button:ident = $name:literal),* $(,)?) => {
        /// A button of a remote control.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Button { $($button),* }

        impl Button {
            pub const ALL: &[Self] = &[$(Self::$button),*];

            /// What it is called in commands.
            pub fn name(self) -> &'static str {
                match self { $(Self::$button => $name),* }
            }

            pub fn named(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$button),)* _ => None }
            }
        }
    };
}

buttons! {
    Up = "up",
    Down = "down",
    Left = "left",
    Right = "right",
    Ok = "ok",
    Back = "back",
    Home = "home",
    Exit = "exit",
    Settings = "settings",
    Info = "info",
    Guide = "guide",
    Source = "source",
    VolumeUp = "volume_up",
    VolumeDown = "volume_down",
    Mute = "mute",
    ChannelUp = "channel_up",
    ChannelDown = "channel_down",
    Channels = "channels",
    Digit0 = "0",
    Digit1 = "1",
    Digit2 = "2",
    Digit3 = "3",
    Digit4 = "4",
    Digit5 = "5",
    Digit6 = "6",
    Digit7 = "7",
    Digit8 = "8",
    Digit9 = "9",
    Red = "red",
    Green = "green",
    Yellow = "yellow",
    Blue = "blue",
    Play = "play",
    Pause = "pause",
    Stop = "stop",
    Rewind = "rewind",
    Forward = "forward",
    Record = "record",
    Subtitles = "subtitles",
}
