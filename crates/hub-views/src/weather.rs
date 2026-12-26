//! What the weather is like, in words: what comes in the next hours, and everything that is known about a moment.
//! [`Track`] is the way through all hours of a forecast, and says what the sky looks like on it.

use hub_dates::{is_dark, night_lights, sun_on};
use hub_protocol::weather::{Conditions, Forecast, LaterDay, More, Sea, Sky, SunDay, Turn, Warning, WeatherHour};
use hub_words::Region;
use jiff::{Timestamp, civil::Date, tz::TimeZone};

mod sky;
mod track;

pub use sky::{in_the_sky, with_radar};
pub use track::{HOUR, Step, Track, seconds, timestamp};

/// In percent. Below that, thunder hardly ever comes.
const THUNDER: f64 = 10.;
/// As far as people look for the day on which the sun comes back.
const HALF_A_YEAR: usize = 190;

/// The clock at the place that is shown, the way whoever looks at it reads one.
#[derive(Clone, Copy)]
pub struct Clock<'a> {
    pub zone: &'a TimeZone,
    pub region: &'a Region,
}

impl Clock<'_> {
    pub fn time(&self, moment: Timestamp) -> String {
        self.region.time(self.zone.to_datetime(moment).time())
    }
}

/// The name of the icon of a sky, one of `hub-icons`.
pub fn icon(sky: Conditions, night: bool) -> &'static str {
    match sky.kind {
        Sky::Rain | Sky::Sleet | Sky::Snow if sky.thunder => "storm",
        Sky::Clear if night => "moon",
        Sky::Clear => "sun",
        Sky::Fair | Sky::PartlyCloudy if night => "weather-night",
        Sky::Fair | Sky::PartlyCloudy => "weather",
        Sky::Cloudy => "cloud",
        Sky::Fog => "fog",
        Sky::Rain if sky.showers && !night => "showers",
        Sky::Rain => "rain",
        Sky::Sleet => "sleet",
        Sky::Snow => "snowfall",
    }
}

fn what_falls(hour: &WeatherHour) -> &'static str {
    match hour.sky.kind {
        Sky::Snow => "Snow",
        Sky::Sleet => "Sleet",
        _ => "Rain",
    }
}

/// Such as `0.4 mm` or `12 mm`.
pub fn millimetres(amount: f64) -> String {
    let tenths = (amount * 10.).round() / 10.;
    if tenths >= 10. { format!("{tenths:.0} mm") } else { format!("{tenths} mm") }
}

/// Such as `5 h 54 min`.
pub fn long(seconds: i64) -> String {
    let minutes = (seconds + 30) / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// When to go outside for the northern lights in the coming night.
pub fn lights_tonight(
    forecast: &Forecast,
    (latitude, longitude): (f64, f64),
    now: Timestamp,
    clock: Clock,
) -> Option<String> {
    let seen = night_lights(forecast, latitude, longitude, now)?;
    let words = forecast.more.lights_at(seen.from)?.words();
    Some(match seen.from <= now {
        true => format!("{words} until {}.", clock.time(seen.until)),
        false => format!("{words} from {}.", clock.time(seen.from)),
    })
}

/// The one thing about the next day that is worth knowing: when it begins to rain, or when it stops.
pub fn coming(forecast: &Forecast, now: Timestamp, clock: Clock) -> Option<String> {
    let is_today = |moment: Timestamp| clock.zone.to_datetime(moment).date() == clock.zone.to_datetime(now).date();
    let at = |moment| if is_today(moment) { clock.time(moment) } else { format!("{} tomorrow", clock.time(moment)) };
    // The radar sees it to the minute.
    let soon = |moment: Timestamp| {
        forecast.more.soon.as_ref()?.at(moment)?;
        let minutes = (moment.duration_since(now).as_secs() + 30) / 60;
        Some(if minutes < 2 { "now".into() } else { format!("in {minutes} min") })
    };
    Some(match forecast.turn(now)? {
        Turn::StaysDry => "Dry for the next 24 hours.".into(),
        Turn::Starts { at: starts, hour } => match soon(starts) {
            Some(soon) => format!("{} starts {soon}.", what_falls(hour)),
            None => format!("Dry until {}, then {}.", at(starts), hour.sky.words().to_lowercase()),
        },
        Turn::Stops { at: stops, on_and_off: true, .. } => format!("On and off until {}.", at(stops)),
        Turn::Stops { at: stops, again: None, .. } => match soon(stops) {
            Some(soon) => format!("Stops {soon}."),
            None => format!("Stops around {}.", at(stops)),
        },
        // If both are tomorrow, it is said once.
        Turn::Stops { at: stops, again: Some(again), .. } => {
            format!("Dry from {} to {}.", clock.time(stops), at(again))
        }
        Turn::Continues { on_and_off: true } => "On and off for the next 24 hours.".into(),
        Turn::Continues { on_and_off: false } => "Continues for the next 24 hours.".into(),
    })
}

/// Something that is known about a moment, with its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    pub name: &'static str,
    pub value: String,
    /// Where the wind comes from, in degrees, for an arrow before its value.
    pub from: Option<f64>,
}

impl Fact {
    fn new(name: &'static str, value: impl Into<String>) -> Self {
        Self { name, value: value.into(), from: None }
    }
}

/// Everything that is known about a moment besides the sun.
pub fn facts(
    hour: Option<&WeatherHour>,
    (more, at): (&More, Timestamp),
    place: (f64, f64),
    Clock { region, .. }: Clock,
) -> Vec<Fact> {
    let mut facts = Vec::new();
    if let Some(hour) = hour {
        facts.push(Fact::new("Feels like", region.temperature(hour.feels_like())));
        let (name, gusts) = match hour.gusts {
            Some(gusts) => ("Wind (gusts)", format!(" ({:.0})", gusts.round())),
            None => ("Wind", String::new()),
        };
        let wind = format!("{:.0}{gusts} m/s", hour.wind.round());
        facts.push(Fact { from: hour.wind_from, ..Fact::new(name, wind) });
        let falls = match (hour.precipitation >= 0.05, hour.chance) {
            (true, Some(chance)) => format!("{}, {chance:.0} %", millimetres(hour.precipitation)),
            (true, None) => millimetres(hour.precipitation),
            (false, Some(chance)) => format!("{chance:.0} %"),
            (false, None) if hour.sky.is_wet() => "Under 0.1 mm".into(),
            (false, None) => "None".into(),
        };
        facts.push(Fact::new("Precipitation", falls));
        facts.extend(hour.humidity.map(|humidity| Fact::new("Humidity", format!("{humidity:.0} %"))));
        facts.extend(
            hour.thunder
                .filter(|chance| *chance >= THUNDER)
                .map(|chance| Fact::new("Thunder", format!("{chance:.0} %"))),
        );
        // Below 1 nobody has to think about it.
        facts.extend(hour.uv.filter(|uv| *uv >= 1.).map(|uv| Fact::new("UV index", format!("{uv:.0}"))));
    }
    // Good air is nothing to know about.
    facts.extend(more.air_at(at).filter(|air| air.index >= 2.).map(|air| Fact::new("Air quality", air.words())));
    facts.extend(lights(hour, more, at, place));
    facts.extend(more.sea_at(at).and_then(|found| sea(found, region)));
    facts
}

fn lights(hour: Option<&WeatherHour>, more: &More, at: Timestamp, (latitude, longitude): (f64, f64)) -> Option<Fact> {
    let lights = more.lights_at(at).filter(|lights| lights.strength >= 0.1 && is_dark(at, latitude, longitude))?;
    let words = match lights.strength {
        _ if hour.is_some_and(|hour| hour.clouds > 0.8 || hour.sky.is_wet()) => "Behind clouds",
        ..0.3 => "Unlikely",
        0.3..0.6 => "Possible",
        _ => "Likely",
    };
    Some(Fact::new(lights.words(), format!("{words} (Kp {:.0})", lights.kp)))
}

fn sea(sea: Sea, region: &Region) -> Option<Fact> {
    let temperature = sea.temperature.map(|celsius| region.temperature(celsius));
    // Lower ones nobody notices.
    let waves = sea.waves.filter(|waves| *waves >= 0.5).map(|waves| format!("waves {waves:.1} m"));
    let known: Vec<_> = temperature.into_iter().chain(waves).collect();
    (!known.is_empty()).then(|| Fact::new("Sea", known.join(", ")))
}

/// When the sun rises and sets on a day, and what is special about it far in the north.
pub fn sun(day: Date, (latitude, longitude): (f64, f64), clock: Clock) -> Vec<Fact> {
    let sun = |day| sun_on(day, clock.zone, latitude, longitude);
    let lasts = |rise: Timestamp, set: Timestamp| set.as_second() - rise.as_second();
    match sun(day) {
        SunDay::Rises { rise, set } => {
            let before = day.yesterday().ok().and_then(|day| match sun(day) {
                SunDay::Rises { rise, set } => Some(lasts(rise, set)),
                _ => None,
            });
            let change = before.map(|before| change(lasts(rise, set) - before)).unwrap_or_default();
            vec![
                Fact::new("Sunrise", clock.time(rise)),
                Fact::new("Sunset", clock.time(set)),
                Fact::new("Daylight", format!("{}{change}", long(lasts(rise, set)))),
            ]
        }
        always => {
            let (now, next) = match always {
                SunDay::StaysUp => ("No sunset", "Next sunset"),
                _ => ("No sunrise", "Next sunrise"),
            };
            let other = day.series(jiff::Span::new().days(1)).take(HALF_A_YEAR).find(|day| sun(*day) != always);
            let other = other.map(|day| Fact::new(next, day.strftime("%-d %B").to_string()));
            [Fact::new("Sun", now)].into_iter().chain(other).collect()
        }
    }
}

/// How much longer the day is than the one before.
fn change(seconds: i64) -> String {
    let sign = if seconds > 0 { '+' } else { '−' };
    match seconds.abs() {
        0..5 => String::new(),
        5..60 => format!(" ({sign}{} s)", seconds.abs()),
        _ => format!(" ({sign}{})", long(seconds.abs())),
    }
}

/// Short enough to have ten of them side by side.
pub fn short_day(day: Date, today: Date) -> String {
    if day == today {
        return "Today".into();
    }
    // The same weekday comes again after a week.
    let is_far = today.until(day).is_ok_and(|ahead| ahead.get_days() >= 7);
    day.strftime(if is_far { "%a %-d" } else { "%a" }).to_string()
}

/// Such as `06:00`, `tomorrow 06:00` or `Mon 06:00`.
fn soon(moment: Timestamp, now: Timestamp, clock: Clock) -> String {
    let (day, today) = (clock.zone.to_datetime(moment).date(), clock.zone.to_datetime(now).date());
    let time = clock.time(moment);
    match today.until(day).map_or(0, |ahead| ahead.get_days()) {
        0 => time,
        1 => format!("tomorrow {time}"),
        _ => format!("{} {time}", day.strftime("%a")),
    }
}

/// How long a warning still counts, such as `until tomorrow 06:00`.
pub fn in_force(warning: &Warning, now: Timestamp, clock: Clock) -> String {
    match warning.until {
        _ if warning.from > now => format!("from {}", soon(warning.from, now, clock)),
        Some(until) => format!("until {}", soon(until, now, clock)),
        None => String::new(),
    }
}

/// From when until when a warning counts, with the days.
pub fn from_to(warning: &Warning, clock: Clock) -> String {
    let day = |moment: Timestamp| {
        format!("{} {}", clock.zone.to_datetime(moment).date().strftime("%A %-d %B"), clock.time(moment))
    };
    match warning.until {
        Some(until) => format!("{} to {}", day(warning.from), day(until)),
        None => format!("From {}", day(warning.from)),
    }
}

/// `14–20` for the six hours from two in the afternoon.
pub fn span(hour: &WeatherHour, clock: Clock) -> String {
    let short = |at| clock.time(at).replace(":00", "");
    format!("{}–{}", short(hour.from), short(hour.until()))
}

/// All there is to say about an hour, in a few lines.
pub fn about(hour: &WeatherHour, clock: Clock) -> String {
    let degrees = |celsius| clock.region.temperature(celsius);
    let time = if hour.hours == 1 { clock.time(hour.from) } else { span(hour, clock) };
    let mut lines = vec![format!("{time}  {}", hour.sky.words())];
    lines.push(format!("{}, feels like {}", degrees(hour.temperature), degrees(hour.feels_like())));
    let chance = hour.chance.map(|chance| format!("{chance:.0} % chance of precipitation"));
    let amount = (hour.precipitation >= 0.05).then(|| millimetres(hour.precipitation));
    let falls: Vec<_> = amount.into_iter().chain(chance).collect();
    if !falls.is_empty() {
        lines.push(falls.join(", "));
    }
    let gusts = hour.gusts.map(|gusts| format!(", gusts {:.0}", gusts.round())).unwrap_or_default();
    lines.push(format!("Wind {:.0} m/s{gusts}", hour.wind.round()));
    lines.join("\n")
}

/// The same about a day of the next weeks, of which nobody knows much.
pub fn about_later(day: &LaterDay, today: Date, region: &Region) -> String {
    let degrees = |celsius| region.temperature(celsius);
    let name = if day.day == today { "Today".into() } else { day.day.strftime("%A %-d %B").to_string() };
    let mut lines = vec![name, format!("{} to {}", degrees(day.low), degrees(day.high))];
    lines.push(format!("80 % chance of {} to {}", degrees(day.range.0), degrees(day.range.1)));
    let chance = day.chance.map(|chance| format!("{chance:.0} % chance of precipitation"));
    let amount = (day.precipitation >= 0.05).then(|| millimetres(day.precipitation));
    let falls: Vec<_> = amount.into_iter().chain(chance).collect();
    if !falls.is_empty() {
        lines.push(falls.join(", "));
    }
    lines.extend(
        day.frost.filter(|frost| (5. ..95.).contains(frost)).map(|frost| format!("{frost:.0} % chance of frost")),
    );
    lines.join("\n")
}

/// The weather right now, for a widget or a line in a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub sky: Conditions,
    pub is_night: bool,
    pub degrees: String,
    /// When it turns, or else what it is like.
    pub said: String,
    /// Such as `High 4°  Low −2°`.
    pub today: Option<String>,
}

impl Now {
    pub fn of(forecast: &Forecast, now: Timestamp, clock: Clock) -> Option<Self> {
        let hour = forecast.at(now)?;
        let degrees = |celsius| clock.region.temperature(celsius);
        let today = clock.zone.to_datetime(now).date();
        let today = forecast.days.iter().find(|day| day.day == today);
        let coming = coming(forecast, now, clock).unwrap_or_default();
        let coming = coming.trim_end_matches('.');
        Some(Self {
            sky: hour.sky,
            is_night: hour.night,
            degrees: degrees(hour.temperature),
            said: if coming.is_empty() { hour.sky.words().to_owned() } else { coming.to_owned() },
            today: today.map(|day| format!("High {}  Low {}", degrees(day.high), degrees(day.low))),
        })
    }
}

/// `Now, 14:05`, or `Now, 14:05 local time` for a place where the clocks say something else than in `here`.
pub fn right_now(now: Timestamp, clock: Clock, here: &TimeZone) -> String {
    let is_elsewhere = clock.zone.to_offset(now) != here.to_offset(now);
    format!("Now, {}{}", clock.time(now), if is_elsewhere { " local time" } else { "" })
}

/// The day and the time that are shown, such as `Tomorrow, 14:00` or `Friday 1 January, 13:00 to 19:00`.
pub fn when(at: Timestamp, hour: &WeatherHour, now: Timestamp, clock: Clock) -> String {
    let (day, today) = (clock.zone.to_datetime(at).date(), clock.zone.to_datetime(now).date());
    let day = match today.until(day).map_or(0, |ahead| ahead.get_days()) {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        _ => day.strftime("%A %-d %B").to_string(),
    };
    match hour.hours {
        1 => format!("{day}, {}", clock.time(hour.from)),
        _ => format!("{day}, {} to {}", clock.time(hour.from), clock.time(hour.until())),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::{Soon, Strength};
    use jiff::SignedDuration;

    use super::*;

    fn at<T>(now: Timestamp, say: impl Fn(Timestamp, Clock) -> T) -> T {
        say(now, Clock { zone: &TimeZone::UTC, region: &Region::from_locale("nb-NO") })
    }

    fn forecast(wet: &[bool]) -> Forecast {
        let from: Timestamp = "2026-12-23T18:00:00Z".parse().unwrap();
        let hour = |(ahead, wet): (usize, &bool)| {
            let from = from + SignedDuration::from_hours(ahead as i64);
            let kind = if *wet { Sky::Snow } else { Sky::Cloudy };
            // Yr shows rain and snow also where it expects less than it can say.
            WeatherHour::new(from, 1, Conditions { strength: Strength::Light, ..kind.into() }, 0.)
        };
        Forecast::new("UTC", from, wet.iter().enumerate().map(hour).collect(), vec![])
    }

    #[test]
    fn it_says_when_the_weather_turns() {
        let now: Timestamp = "2026-12-23T18:20:00Z".parse().unwrap();
        let say = |wet: &[bool]| at(now, |now, clock| coming(&forecast(wet), now, clock)).unwrap();
        assert!(say(&[false, false, true]).ends_with(", then light snow."));
        assert!(say(&[true, true, false]).starts_with("Stops around "));
        assert!(say(&[true, true, false, false, false, true]).starts_with("Dry from "));
        assert!(say(&[true, false, true, false, false]).starts_with("On and off until "));
        assert_eq!(say(&[true, false, true]), "On and off for the next 24 hours.");
        assert_eq!(say(&[true; 24]), "Continues for the next 24 hours.");
        let mut tomorrow = [false; 24];
        tomorrow[8] = true;
        assert!(say(&tomorrow).contains(" tomorrow, then"));
        assert_eq!(say(&[false; 24]), "Dry for the next 24 hours.");
        assert_eq!(at(now, |now, clock| coming(&forecast(&[]), now, clock)), None);

        // The radar knows better, down to the minute.
        let seen = |wet: &[bool], rates: &[f64]| {
            let mut seen = forecast(wet);
            seen.more.soon = Some(Soon { from: now, rates: rates.to_vec() });
            at(now, |now, clock| coming(&seen, now, clock)).unwrap()
        };
        assert_eq!(seen(&[true, false, false], &[0., 0., 0., 0.6, 0.6]), "Snow starts in 15 min.");
        assert_eq!(seen(&[true, false, false, false], &[0.4, 0.4, 0., 0., 0.]), "Stops in 10 min.");
    }
    #[test]
    fn a_moment_says_which_day_it_is_on() {
        let now: Timestamp = "2026-12-23T18:20:00Z".parse().unwrap();
        let say = |ahead: i64, hours: u8| {
            let from = "2026-12-23T18:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_hours(ahead);
            let hour = WeatherHour::new(from, hours, Sky::Cloudy, 0.);
            at(now, |now, clock| when(from, &hour, now, clock))
        };
        assert_eq!(say(1, 1), "Today, 19:00");
        assert_eq!(say(6, 1), "Tomorrow, 00:00");
        assert_eq!(say(66, 6), "Saturday 26 December, 12:00 to 18:00");
        let elsewhere = TimeZone::fixed(jiff::tz::offset(1));
        assert_eq!(at(now, |now, clock| right_now(now, clock, &TimeZone::UTC)), "Now, 18:20");
        assert_eq!(at(now, |now, clock| right_now(now, clock, &elsewhere)), "Now, 18:20 local time");
    }
}
