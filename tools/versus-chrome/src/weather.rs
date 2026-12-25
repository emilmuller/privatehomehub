//! The networks that both have to cope with.

use std::time::Duration;

use hub_call::pretend::Weather;

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

const fn weather(room: u64, delay: u64, jitter: u64, loss: f64, burst: f64, queue: u64) -> Weather {
    Weather { room, delay: ms(delay), jitter: ms(jitter), loss, burst, queue: ms(queue) }
}

/// How the network is, and from which second on.
pub type Forecast = &'static [(u64, Weather)];

const FAR: Weather = weather(10_000_000, 25, 3, 0.005, 2., 100);

pub const ALL: [(&str, Forecast); 6] = [
    ("home", &[(0, Weather::HOME)]),
    ("wifi", &[(0, weather(60_000_000, 3, 5, 0.01, 3., 100))]),
    ("far", &[(0, FAR)]),
    ("phone", &[(0, weather(2_000_000, 40, 12, 0.03, 3., 300))]),
    ("awful", &[(0, weather(400_000, 60, 20, 0.15, 4., 500))]),
    // Somebody walks out of the reach of the Wi-Fi and comes back.
    ("drop", &[(0, FAR), (15, weather(600_000, 50, 10, 0.02, 3., 400)), (25, FAR)]),
];

pub fn named(name: &str) -> Forecast {
    ALL.iter().find(|(known, _)| *known == name).unwrap_or_else(|| panic!("there is no weather called {name}")).1
}

pub fn at(forecast: Forecast, since: Duration) -> Weather {
    forecast.iter().rfind(|(from, _)| *from <= since.as_secs()).expect("the first begins at zero").1
}
