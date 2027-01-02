//! Runs the rules of the smart home.
//!
//! People and the assistant write them in TypeScript, with devices as observables, see `packages/home`. The hub checks
//! each file and makes JavaScript of it. This runs it, next to the devices and without the hub:
//!
//! - Files that use each other run together in an engine of their own, a [`Group`](group::Group). An endless loop or a
//!   mistake in one doesn't reach the others.
//! - A rule can only do what is in [`Around`]. It reaches no file, no network and nobody's private data.
//! - When several rules want something from one device, `claims` decides.
//! - What a rule wants from a lamp that isn't smart itself, the devices do that control it, see [`appliance`].
//! - [`play`] has them live through a time that was recorded, to see what a change would do.
//! - [`try_out`] runs the tests that a file brings along, in a home that only exists for them.

mod ahead;
pub mod appliance;
mod claims;
mod engine;
mod group;
mod past;
mod time;
mod trial;

pub use ahead::Ahead;
pub use claims::ByHand;
pub use engine::{Acted, Automations, Described, Origin, PriceSpan, Prices, Recall, Shown, Told, WeatherHour};
pub use hub_house_line::{FileNow, RuleFile};
pub use past::{Earlier, Offset, Past, Played, PlayedMessage, PlayedRow, Then, play};
pub use trial::{OfTest, TestHome, try_out};

use std::{collections::BTreeMap, time::Duration};

use hub_house_line::Row;
use hub_protocol::house::Command;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

/// The rooms and floors of the home, as the rules see them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// From the lowest to the highest.
    pub floors: Vec<Spot>,
    pub rooms: Vec<Spot>,
    /// Which room each part of a device is in, by the key of its row.
    pub places: BTreeMap<String, Uuid>,
}

/// A room or a floor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub id: Uuid,
    pub name: String,
    /// What it is called in code.
    #[serde(rename = "as")]
    pub known_as: String,
    /// The floor that a room is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<Uuid>,
}

/// Something that a rule wants a part of a device to do.
#[derive(Debug, Clone)]
pub struct Order {
    pub id: u64,
    pub row: String,
    pub command: Command,
    /// It says how a lamp looks while it's on, and must not turn it on.
    pub stays_off: bool,
    /// The rule, if it's known.
    pub origin: Option<Origin>,
    /// The row of the appliance that the rule wants this from, if this is a part of one.
    pub appliance: Option<String>,
    /// Another part of the same appliance hears the same at the same time. People don't have to read it twice.
    pub is_repeated: bool,
}

/// What the smart home does for the rules. All of it is called from the thread that they run in, so it must not wait.
pub trait Around: Send + 'static {
    /// Has a device do something. How it went goes to [`Automations::answered`].
    fn order(&self, order: Order);
    /// Has a device that is on turn itself off after this time, unless it hears this again until then. The file is that of
    /// the rule that wants it.
    fn stay_on(&self, file: &str, row: &str, time: Duration);
    /// A virtual device was told what somebody had planned for it.
    fn was_due(&self, _row: &str, _command: &Command) {}
    /// A virtual device or a value of the home is there, or has changed. The rows are the parts of one device.
    fn publish(&self, file: &str, rows: Vec<Row>, values: Vec<Shown>);
    fn withdraw(&self, file: &str, keys: &[String]);
    /// What a file has kept before.
    fn saved(&self, file: &str) -> Map<String, Value>;
    fn save(&self, file: &str, name: &str, value: Option<Value>);
    /// A part of a device is set by hand while a rule wants something else, or it isn't any more.
    fn by_hand(&self, row: &str, by_hand: Option<ByHand>);
    /// Whether [`comes`](Self::comes) does something with what it hears. To find it out costs the rules some time.
    fn looks_ahead(&self) -> bool {
        false
    }
    /// What rules will want of a part of a device next, one for each of its states, if that is only a matter of time. What
    /// personal ones will want is left out.
    fn comes(&self, _row: &str, _next: &[Ahead]) {}
    /// Code wants to know how a part of a device was. The answer goes to [`Automations::recalled`].
    fn recall(&self, _: Recall) {}
    /// A message to somebody at home, or to everyone.
    fn tell(&self, file: &str, whom: &str, words: &str);
    /// A test does something with the home that it runs in. In the real one, none ever runs.
    fn of_test(&self, _: OfTest) {}
    /// What a rule has written down, or what went wrong in it.
    fn log(&self, file: Option<&str>, is_error: bool, words: &str);
    /// How many minutes the clocks at home are ahead of UTC, at a moment in milliseconds since 1970.
    fn offset(&self, at: i64) -> i32;
}
