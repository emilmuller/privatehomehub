//! The weather at home and at every other place somebody wants to know about.
//!
//! [`WeatherService`] asks Yr, and only once the owner has allowed it, because the hub then tells a service on the
//! internet about the area. Everybody shares what it answered, and it is kept in files, so that a restart asks for
//! nothing, and days that are over stay on the calendar. Places nobody looks at any more are forgotten.

mod area;
mod calendar;
mod days;
mod for_home;
mod night_sky;
mod routes;
mod yr;

pub use night_sky::NightSky;
pub use routes::router;
pub use yr::YR;

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex as QuickMutex},
    time::Duration,
};

use hub_home::Home;
use hub_live::{Live, To};
use hub_protocol::weather::{Forecast, WeatherDay, WeatherHour};
use hub_vault::Vault;
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use area::Area;
use yr::{Answer, Yr};

/// Said when there is news about the weather anywhere, or the owner allows or forbids asking.
pub(crate) const WEATHER: &str = "weather";
/// Calendars that show the weather have to be drawn again then.
pub(crate) const CALENDARS: &str = "calendars";

/// A place stays up to date for this long after somebody looked at it.
const LOOKED_AT: SignedDuration = SignedDuration::from_hours(24);
/// And is forgotten after this, with the days that were kept. A calendar for a holiday is looked at more often.
const FORGOTTEN: SignedDuration = SignedDuration::from_hours(120 * 24);
const TRY_AGAIN: SignedDuration = SignedDuration::from_mins(5);
/// So long somebody waits for a place nobody has looked at before. The answer still arrives, as news.
const PATIENCE: Duration = Duration::from_secs(4);
/// After it said no. Asking again soon would only make that worse.
const REFUSED: SignedDuration = SignedDuration::from_hours(3);
/// Days that are over.
const KEPT_DAYS: i32 = 400;
/// Far more than a household needs, and few enough to be a good guest.
const MOST_PLACES: usize = 60;

#[derive(Clone)]
pub struct WeatherService(Arc<Inner>);

struct Inner {
    yr: Yr,
    home: Home,
    vault: Vault,
    live: Live,
    folder: PathBuf,
    places: QuickMutex<HashMap<Area, Arc<Place>>>,
    /// Reading the map of time zones takes a moment.
    zones: QuickMutex<HashMap<Area, TimeZone>>,
}

#[derive(Default)]
struct Place {
    kept: QuickMutex<Kept>,
    /// Held while asking, so that several apps at once make one request.
    asking: Mutex<()>,
}

/// Everything known about one place, as it is in its file.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    forecast: Option<Forecast>,
    #[serde(default)]
    last_modified: Option<String>,
    /// When to ask again.
    #[serde(default)]
    next: Timestamp,
    #[serde(default)]
    looked_at: Timestamp,
}

impl WeatherService {
    /// `address` is [`YR`], except in tests and for trying things out.
    pub fn open(folder: PathBuf, address: String, home: Home, vault: Vault, live: Live) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&folder)?;
        let places = std::fs::read_dir(&folder)?.flatten().filter_map(|file| read(&file.path())).collect();
        let (places, zones) = (QuickMutex::new(places), QuickMutex::default());
        Ok(Self(Arc::new(Inner { yr: Yr::new(address)?, home, vault, live, folder, places, zones })))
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
        let (known, is_due, noted) = {
            let mut kept = place.kept.lock().unwrap();
            // Written down once an hour is enough to know which places are still wanted.
            let noted = (now.duration_since(kept.looked_at) > SignedDuration::from_hours(1)).then(|| {
                kept.looked_at = now;
                kept.clone()
            });
            (kept.forecast.clone(), kept.next <= now, noted)
        };
        if is_due {
            let (this, asked) = (self.clone(), place.clone());
            let asking = tokio::spawn(async move { this.renew(area, &asked).await });
            if known.is_none() {
                let _ = tokio::time::timeout(PATIENCE, asking).await;
                return place.kept.lock().unwrap().forecast.clone();
            }
        } else if let Some(kept) = noted {
            self.write(area, &kept);
        }
        known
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
            let places: Vec<_> =
                self.0.places.lock().unwrap().iter().map(|(area, place)| (*area, place.clone())).collect();
            for (area, place) in places {
                let looked_at = place.kept.lock().unwrap().looked_at;
                let quiet = Timestamp::now().duration_since(looked_at);
                if quiet > FORGOTTEN {
                    self.0.places.lock().unwrap().remove(&area);
                    let _ = std::fs::remove_file(self.file(area));
                } else if quiet < LOOKED_AT {
                    self.renew(area, &place).await;
                }
            }
        }
    }

    fn place(&self, area: Area) -> Option<Arc<Place>> {
        let mut places = self.0.places.lock().unwrap();
        if !places.contains_key(&area) && places.len() >= MOST_PLACES {
            tracing::warn!("The hub follows the weather at {MOST_PLACES} places already");
            return None;
        }
        Some(places.entry(area).or_default().clone())
    }

    /// Asks again if it is time to.
    async fn renew(&self, area: Area, place: &Place) {
        let _alone = place.asking.lock().await;
        let mut kept = place.kept.lock().unwrap().clone();
        let now = Timestamp::now();
        if kept.next > now {
            return;
        }
        let answer = self.0.yr.ask(area, kept.last_modified.as_deref()).await;
        let mut is_new = false;
        match answer {
            Ok(Answer::New { hours, made_at, last_modified, next }) => {
                let zone = self.zone(area.latitude(), area.longitude()).await;
                kept.next = yr::sensible(next, now);
                kept.last_modified = last_modified;
                kept.forecast = Some(merge(kept.forecast.take(), hours, made_at, &zone, now));
                is_new = true;
            }
            Ok(Answer::Same { next }) => kept.next = yr::sensible(next, now),
            Ok(Answer::Refused(status)) => {
                tracing::warn!(%status, "Yr rejected the request");
                kept.next = now + REFUSED;
            }
            Err(error) => {
                // Without the address, which says where somebody is.
                tracing::warn!(error = %error.without_url(), "Yr isn't responding");
                kept.next = now + TRY_AGAIN;
            }
        }
        {
            let mut place = place.kept.lock().unwrap();
            kept.looked_at = place.looked_at;
            *place = kept.clone();
        }
        self.write(area, &kept);
        if is_new {
            self.0.live.tell(To::Everyone, WEATHER);
            self.0.live.tell(To::Everyone, CALENDARS);
        }
    }

    fn file(&self, area: Area) -> PathBuf {
        self.0.folder.join(area.name()).with_extension("json")
    }

    /// Small enough to be written on the spot. Losing it costs one more question.
    fn write(&self, area: Area, kept: &Kept) {
        let (file, new) = (self.file(area), self.file(area).with_extension("new"));
        let written = serde_json::to_vec(kept).map_err(std::io::Error::from);
        let written = written.and_then(|bytes| std::fs::write(&new, bytes)).and_then(|()| std::fs::rename(&new, file));
        if let Err(error) = written {
            tracing::warn!(%error, "the weather cannot be kept");
        }
    }
}

fn read(file: &Path) -> Option<(Area, Arc<Place>)> {
    let area = file.file_name()?.to_str()?.strip_suffix(".json")?.parse().ok()?;
    let kept: Kept = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    Some((area, Arc::new(Place { kept: QuickMutex::new(kept), ..Place::default() })))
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
    let time_zone = zone.iana_name().unwrap_or("UTC").to_owned();
    Forecast { time_zone, made_at, hours: all, days: by_day.into_values().collect() }
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::{Conditions, Sky, Strength};

    use super::*;

    fn hours(from: &str, count: i64, temperature: f64) -> Vec<WeatherHour> {
        let from: Timestamp = from.parse().unwrap();
        let hour = |ahead| WeatherHour {
            from: from + SignedDuration::from_hours(ahead),
            hours: 1,
            sky: Conditions { kind: Sky::Clear, strength: Strength::Normal, showers: false, thunder: false },
            night: false,
            temperature,
            precipitation: 0.0,
            chance: None,
            wind: 1.0,
            gusts: None,
            wind_from: None,
            clouds: 0.0,
            layers: None,
            humidity: None,
            uv: None,
            range: None,
        };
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
