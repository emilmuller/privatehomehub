use std::sync::{Arc, OnceLock};

use futures::stream::BoxStream;
use hub_protocol::Reader;
use hub_words::Region;
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

use crate::nearby::Sighting;

/// What only the app itself can find out on a phone or in a browser. On a computer this crate asks the system, and nobody
/// has to say anything.
#[derive(Clone)]
pub struct Phone {
    /// What people call it, such as `Alice's iPhone`. The list of devices shows it.
    pub name: String,
    /// The time zone that it is in right now, such as `Europe/Copenhagen`. People travel while the app is open.
    pub zone: Arc<dyn Fn() -> String + Send + Sync>,
    /// Begins to look for services named [`NEARBY`](hub_protocol::NEARBY) on this network, and goes on for as long as
    /// somebody reads the stream.
    pub looks_around: Arc<dyn Fn() -> BoxStream<'static, Sighting> + Send + Sync>,
}

static PHONE: OnceLock<Phone> = OnceLock::new();

impl Phone {
    /// Belongs at the very start of the app, and of everything that runs without it, such as what shows notifications.
    /// Only the first time counts.
    pub fn is_this(self) {
        let _ = PHONE.set(self);
    }

    pub(crate) fn this() -> Option<&'static Self> {
        PHONE.get()
    }
}

/// What this device is called.
pub(crate) fn device_name() -> String {
    #[cfg(not(target_family = "wasm"))]
    let name = gethostname::gethostname().into_string().ok().filter(|name| !name.is_empty());
    #[cfg(target_family = "wasm")]
    let name = None;
    Phone::this().map(|phone| phone.name.clone()).or(name).unwrap_or("Computer".into())
}

/// The name of the time zone that this device is in, such as `Europe/Copenhagen`.
pub fn time_zone() -> String {
    let of_system = || TimeZone::system().iana_name().unwrap_or("UTC").to_owned();
    Phone::this().map_or_else(of_system, |phone| (phone.zone)())
}

static READER: OnceLock<Reader> = OnceLock::new();

/// Belongs at the very start of the app: how people here write times and amounts. The hub needs it for sentences that it
/// writes itself, such as those about the weather in the calendar.
pub fn people_write_like(region: &Region) {
    let _ = READER.set(region.into());
}

pub(crate) fn reader() -> Reader {
    READER.get().cloned().unwrap_or_default()
}

/// The time where this device is, for everything that depends on which day it is there.
pub fn now() -> ZonedDateTime {
    let zone = Phone::this().and_then(|phone| TimeZone::get(&(phone.zone)()).ok());
    Timestamp::now().to_zoned_datetime(zone.unwrap_or_else(TimeZone::system))
}
