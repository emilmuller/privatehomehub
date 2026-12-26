//! The weather at home and at every other place somebody wants to know about.
//!
//! [`WeatherService`] asks Yr, and only once the owner has allowed it, because the hub then tells a service on the
//! internet about the area. Everybody shares what it answered, and it is kept in files, so that a restart asks for
//! nothing, and days that are over stay on the calendar. Places nobody looks at any more are forgotten.
//!
//! The forecast itself comes first. What is only known in some places ([`around`]) and what the whole country is told at
//! once ([`alerts`]) arrive a moment later, as news, so that nobody waits for them.

mod alerts;
mod area;
mod around;
mod calendar;
mod days;
mod for_home;
mod met;
mod night_sky;
mod noticing;
mod radar;
mod routes;
mod yr;

pub use met::Services;
pub use night_sky::NightSky;
pub use routes::router;

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex as QuickMutex},
    time::Duration,
};

use hub_home::{Home, Journal};
use hub_live::{Live, To};
use hub_protocol::weather::{Forecast, LaterDay, More, WeatherDay, WeatherHour};
use hub_vault::Vault;
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::Mutex;

use alerts::Alerts;
use area::Area;
use around::Around;
use met::{Met, Part};

/// Said when there is news about the weather anywhere, or the owner allows or forbids asking.
pub(crate) const WEATHER: &str = "weather";
/// Calendars that show the weather have to be drawn again then.
pub(crate) const CALENDARS: &str = "calendars";

/// A place stays up to date for this long after somebody looked at it.
const LOOKED_AT: SignedDuration = SignedDuration::from_hours(24);
/// The rain of the next minutes only matters to somebody who is there now, or looks at it.
const WATCHED: SignedDuration = SignedDuration::from_hours(2);
/// And is forgotten after this, with the days that were kept. A calendar for a holiday is looked at more often.
const FORGOTTEN: SignedDuration = SignedDuration::from_hours(120 * 24);
/// So long somebody waits for a place nobody has looked at before. The answer still arrives, as news.
const PATIENCE: Duration = Duration::from_secs(4);
/// The service says itself when it has a new forecast, which is about every half hour. Never sooner than this.
const LEAST: SignedDuration = SignedDuration::from_mins(10);
/// Days that are over.
const KEPT_DAYS: i32 = 400;
/// Far more than a household needs, and few enough to be a good guest.
const MOST_PLACES: usize = 60;

#[derive(Clone)]
pub struct WeatherService(Arc<Inner>);

struct Inner {
    met: Met,
    home: Home,
    vault: Vault,
    live: Live,
    folder: PathBuf,
    places: QuickMutex<HashMap<Area, Arc<Place>>>,
    alerts: QuickMutex<Alerts>,
    asking_alerts: Mutex<()>,
    /// Reading the map of time zones takes a moment.
    zones: QuickMutex<HashMap<Area, TimeZone>>,
}

#[derive(Default)]
struct Place {
    kept: QuickMutex<Kept>,
    /// Held while asking, so that several apps at once make one request.
    asking: Mutex<()>,
    asking_around: Mutex<()>,
}

/// Everything known about one place, as it is in its file.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    forecast: Part<Forecast>,
    around: Around,
    looked_at: Timestamp,
    /// When that was last written down. Once an hour is enough to know which places are still wanted.
    #[serde(skip)]
    noted_at: Timestamp,
}

impl WeatherService {
    pub fn open(
        folder: PathBuf,
        services: Services,
        home: Home,
        vault: Vault,
        live: Live,
        journal: Journal,
    ) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&folder)?;
        let places = std::fs::read_dir(&folder)?.flatten().filter_map(|file| place(&file.path())).collect();
        let alerts = read(&folder.join(ALERTS)).unwrap_or_default();
        Ok(Self(Arc::new(Inner {
            met: Met::new(services, journal)?,
            home,
            vault,
            live,
            folder,
            places: QuickMutex::new(places),
            alerts: QuickMutex::new(alerts),
            asking_alerts: Mutex::default(),
            zones: QuickMutex::default(),
        })))
    }

    /// The weather around a place. `None` when the owner does not want the hub to ask, or when nobody answers.
    ///
    /// Only waits for the service when it knows nothing at all yet, and not for long. Otherwise what is known is there
    /// at once, and apps hear about news.
    pub async fn at(&self, latitude: f64, longitude: f64) -> Option<Forecast> {
        if !self.is_allowed().await {
            return None;
        }
        let area = Area::around(latitude, longitude);
        let place = self.place(area)?;
        let now = Timestamp::now();
        let (is_known, is_due, noted) = {
            let mut kept = place.kept.lock().unwrap();
            kept.looked_at = now;
            let noted = (now.duration_since(kept.noted_at) > SignedDuration::from_hours(1)).then(|| {
                kept.noted_at = now;
                kept.clone()
            });
            (kept.forecast.value.is_some(), kept.forecast.next <= now, noted)
        };
        if let Some(kept) = noted {
            self.write(&area.file(), &kept);
        }
        if is_due {
            let (this, place) = (self.clone(), place.clone());
            let asking = tokio::spawn(async move { this.renew(area, &place).await });
            if !is_known {
                let _ = tokio::time::timeout(PATIENCE, asking).await;
            }
        }
        let (this, asked) = (self.clone(), place.clone());
        tokio::spawn(async move { tokio::join!(this.renew_around(area, &asked), this.renew_alerts()) });
        self.known(area, &place, now)
    }

    /// Everything that is known about a place without asking anybody.
    fn known(&self, area: Area, place: &Place, now: Timestamp) -> Option<Forecast> {
        let kept = place.kept.lock().unwrap();
        let mut forecast = kept.forecast.value.clone()?;
        let Around { soon, weeks, air, sea } = &kept.around;
        let today = TimeZone::get(&forecast.time_zone).unwrap_or(TimeZone::UTC).to_datetime(now).date();
        let since = now - SignedDuration::from_hours(6);
        let soon = soon.value.clone().filter(|soon| soon.until() > now);
        if let Some(soon) = &soon {
            radar::correct(&mut forecast.hours, soon);
        }
        let alerts = self.0.alerts.lock().unwrap();
        forecast.more = More {
            soon,
            warnings: alerts.warnings(area, now),
            lights: alerts.lights(area, now),
            weeks: weeks.value.iter().flatten().filter(|day| day.day >= today).take(LaterDay::AHEAD).cloned().collect(),
            air: air.value.iter().flatten().filter(|air| air.from >= since).copied().collect(),
            sea: sea.value.iter().flatten().filter(|sea| sea.from >= since).copied().collect(),
        };
        Some(forecast)
    }

    /// Whose clocks people have at a place.
    async fn zone(&self, latitude: f64, longitude: f64) -> TimeZone {
        let area = Area::around(latitude, longitude);
        if let Some(zone) = self.0.zones.lock().unwrap().get(&area) {
            return zone.clone();
        }
        let name = hub_home::time_zone_at(area.latitude(), area.longitude()).await;
        let zone = name.and_then(|name| TimeZone::get(&name).ok()).unwrap_or(TimeZone::UTC);
        self.0.zones.lock().unwrap().insert(area, zone.clone());
        zone
    }

    pub async fn is_allowed(&self) -> bool {
        self.0.vault.weather_allowed().await.unwrap_or(false)
    }

    /// Keeps the places that people look at up to date. Never ends.
    pub async fn keep_up(self) {
        let mut minutes = tokio::time::interval(Duration::from_secs(60));
        minutes.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            minutes.tick().await;
            if !self.is_allowed().await {
                continue;
            }
            for (area, place) in self.places() {
                let looked_at = place.kept.lock().unwrap().looked_at;
                let quiet = Timestamp::now().duration_since(looked_at);
                if quiet > FORGOTTEN {
                    self.0.places.lock().unwrap().remove(&area);
                    let _ = std::fs::remove_file(self.0.folder.join(area.file()));
                } else if quiet < LOOKED_AT {
                    self.renew(area, &place).await;
                    self.renew_around(area, &place).await;
                }
            }
            self.renew_alerts().await;
        }
    }

    fn places(&self) -> Vec<(Area, Arc<Place>)> {
        self.0.places.lock().unwrap().iter().map(|(area, place)| (*area, place.clone())).collect()
    }

    fn place(&self, area: Area) -> Option<Arc<Place>> {
        let mut places = self.0.places.lock().unwrap();
        if !places.contains_key(&area) && places.len() >= MOST_PLACES {
            tracing::warn!("The hub follows the weather at {MOST_PLACES} places already");
            return None;
        }
        Some(places.entry(area).or_default().clone())
    }

    /// Asks for a new forecast if it is time to.
    async fn renew(&self, area: Area, place: &Place) {
        let _alone = place.asking.lock().await;
        let mut forecast = place.kept.lock().unwrap().forecast.clone();
        let now = Timestamp::now();
        if forecast.next > now {
            return;
        }
        let zone = self.zone(area.latitude(), area.longitude()).await;
        let before = forecast.value.clone();
        let read = move |reply| {
            let (hours, made_at) = yr::read(reply);
            Some(merge(before, hours, made_at, &zone, now))
        };
        let address = format!("{}/{}", self.0.met.services.met, yr::PATH);
        let is_new = forecast.renew(&self.0.met, address, Some(area), LEAST, read).await;
        self.keep(area, place, |kept| kept.forecast = forecast);
        if is_new {
            self.0.live.tell(To::Everyone, WEATHER);
            self.0.live.tell(To::Everyone, CALENDARS);
        }
    }

    /// The same for what is only known in some places.
    async fn renew_around(&self, area: Area, place: &Place) {
        let _alone = place.asking_around.lock().await;
        let now = Timestamp::now();
        let (mut around, is_watched) = {
            let kept = place.kept.lock().unwrap();
            (kept.around.clone(), now.duration_since(kept.looked_at) < WATCHED)
        };
        if !around.is_due(now, is_watched) {
            return;
        }
        let is_new = around.renew(&self.0.met, area, is_watched).await;
        // The radar has a new picture all the time. It stays dry on most of them, and that is no news.
        let seen = || {
            let mut forecast = self.known(area, place, now)?;
            forecast.more.soon.take_if(|soon| soon.is_dry());
            Some(forecast)
        };
        let before = seen();
        self.keep(area, place, |kept| kept.around = around);
        if is_new && seen() != before {
            self.0.live.tell(To::Everyone, WEATHER);
        }
    }

    /// The same for what the whole country is told.
    async fn renew_alerts(&self) {
        let _alone = self.0.asking_alerts.lock().await;
        let now = Timestamp::now();
        let is_wanted = |place: &Place| now.duration_since(place.kept.lock().unwrap().looked_at) < LOOKED_AT;
        let areas: Vec<Area> =
            self.places().iter().filter(|(_, place)| is_wanted(place)).map(|(area, _)| *area).collect();
        let mut alerts = self.0.alerts.lock().unwrap().clone();
        if !alerts.is_due(&areas, now) {
            return;
        }
        let is_new = alerts.renew(&self.0.met, &areas).await;
        self.write(ALERTS, &alerts);
        *self.0.alerts.lock().unwrap() = alerts;
        if is_new {
            self.0.live.tell(To::Everyone, WEATHER);
        }
    }

    fn keep(&self, area: Area, place: &Place, change: impl FnOnce(&mut Kept)) {
        let kept = {
            let mut kept = place.kept.lock().unwrap();
            change(&mut kept);
            kept.clone()
        };
        self.write(&area.file(), &kept);
    }

    /// Small enough to be written on the spot. Losing it costs one more question.
    fn write(&self, name: &str, what: &impl Serialize) {
        let file = self.0.folder.join(name);
        // Two can write about the same place at once.
        let new = file.with_extension(format!("{}.new", uuid::Uuid::new_v4()));
        let written = serde_json::to_vec(what).map_err(std::io::Error::from);
        let written = written.and_then(|bytes| std::fs::write(&new, bytes)).and_then(|()| std::fs::rename(&new, file));
        if let Err(error) = written {
            tracing::warn!(%error, "the weather cannot be kept");
        }
    }
}

/// The file with what the whole country is told. It is no name of an area.
const ALERTS: &str = "alerts.json";

fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn place(file: &Path) -> Option<(Area, Arc<Place>)> {
    let area = file.file_name()?.to_str()?.strip_suffix(".json")?.parse().ok()?;
    Some((area, Arc::new(Place { kept: QuickMutex::new(read(file)?), ..Place::default() })))
}

/// The service only looks ahead. What it said before about hours and days that are over by now is kept, so that the
/// coldest hour of the morning still counts in the evening.
fn merge(
    before: Option<Forecast>,
    hours: Vec<WeatherHour>,
    made_at: Timestamp,
    zone: &TimeZone,
    now: Timestamp,
) -> Forecast {
    let today = zone.to_datetime(now).date();
    let yesterday = hub_dates::day_start(today.saturating_sub(1.day()), zone);
    let (old_hours, old_days) = before.map(|before| (before.hours, before.days)).unwrap_or_default();

    let begins = hours.first().map_or(now, |hour| hour.from);
    let mut all: Vec<WeatherHour> =
        old_hours.into_iter().filter(|hour| hour.from >= yesterday && hour.until() <= begins).collect();
    all.extend(hours);

    let oldest = today.saturating_sub(KEPT_DAYS.days());
    let over = old_days.into_iter().filter(|day| (oldest..today).contains(&day.day)).map(|day| (day.day, day));
    let mut by_day: BTreeMap<Date, WeatherDay> = over.collect();
    for day in days::days(&all, zone, today) {
        // What was worked out while the day went on knows all of its hours.
        if day.day >= today {
            by_day.insert(day.day, day);
        } else {
            by_day.entry(day.day).or_insert(day);
        }
    }
    Forecast::new(zone.iana_name().unwrap_or("UTC"), made_at, all, by_day.into_values().collect())
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::Sky;

    use super::*;

    fn hours(from: &str, count: i64, temperature: f64) -> Vec<WeatherHour> {
        let from: Timestamp = from.parse().unwrap();
        let hour = |ahead| WeatherHour::new(from + SignedDuration::from_hours(ahead), 1, Sky::Clear, temperature);
        (0..count).map(hour).collect()
    }

    #[test]
    fn the_cold_morning_still_counts_in_the_evening() {
        let at = |text: &str| text.parse::<Timestamp>().unwrap();
        let morning = at("2026-12-23T05:00:00Z");
        let first = merge(None, hours("2026-12-23T05:00:00Z", 60, -9.0), morning, &TimeZone::UTC, morning);
        let evening = at("2026-12-23T20:10:00Z");
        let later = merge(Some(first), hours("2026-12-23T20:00:00Z", 60, 2.0), evening, &TimeZone::UTC, evening);
        assert_eq!((later.days[0].low, later.days[0].high), (-9.0, 2.0));
        assert_eq!((later.days[1].low, later.days[1].high), (2.0, 2.0));
        assert!(later.hours.windows(2).all(|pair| pair[0].until() == pair[1].from));
        assert_eq!(later.at(evening).unwrap().temperature, 2.0);

        // A week later the day is still there, and its hours are gone.
        let week = at("2026-12-30T08:00:00Z");
        let much_later = merge(Some(later), hours("2026-12-30T08:00:00Z", 60, 5.0), week, &TimeZone::UTC, week);
        assert_eq!((much_later.days[0].low, much_later.days[0].high), (-9.0, 2.0));
        assert_eq!(much_later.hours[0].from, week);
    }
}
