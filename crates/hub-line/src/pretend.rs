//! A network that is as bad as it should be, and bad in the same way every time.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    time::{Duration, Instant},
};

/// One direction of a network.
#[derive(Debug, Clone, Copy)]
pub struct Weather {
    /// Bits per second that fit through.
    pub room: u64,
    /// How long everything takes at least.
    pub delay: Duration,
    /// How restless it is. A tenth of the time nothing gets through, as when somebody else uses the same Wi-Fi, for this
    /// long on average. What came meanwhile arrives all at once afterwards. A few packets take that much longer alone, so
    /// that others overtake them.
    pub jitter: Duration,
    /// The share that gets lost, from 0 to 1.
    pub loss: f64,
    /// How many get lost in a row, on average.
    pub burst: f64,
    /// How long things can wait in a router until it throws away what comes next.
    pub queue: Duration,
}

impl Weather {
    pub const HOME: Self = Self {
        room: 300_000_000,
        delay: Duration::from_millis(1),
        jitter: Duration::from_micros(500),
        loss: 0.,
        burst: 1.,
        queue: Duration::from_millis(100),
    };
}

/// The share of packets that are overtaken by others.
const OVERTAKEN: f64 = 0.005;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub from: SocketAddr,
    pub to: SocketAddr,
    pub data: Vec<u8>,
}

pub struct Network {
    pub weather: Weather,
    chance: fastrand::Rng,
    losing: bool,
    free_at: Option<Instant>,
    /// When it stood still the last time, and until when.
    pause: Option<(Instant, Instant)>,
    on_the_way: BTreeMap<(Instant, u64), Packet>,
    count: u64,
}

impl Network {
    pub fn new(weather: Weather, seed: u64) -> Self {
        let chance = fastrand::Rng::with_seed(seed);
        Self { weather, chance, losing: false, free_at: None, pause: None, on_the_way: BTreeMap::new(), count: 0 }
    }

    pub fn send(&mut self, now: Instant, packet: Packet) {
        let Weather { room, delay, jitter, loss, burst, queue } = self.weather;
        // Two states, because what gets lost usually gets lost together.
        let change = if self.losing { 1. / burst } else { loss / burst / (1. - loss) };
        self.losing = loss >= 1. || self.losing ^ (self.chance.f64() < change);
        let begins = self.free_at.unwrap_or(now).max(now);
        if self.losing || begins - now > queue {
            return;
        }
        // Addresses and the like need 28 bytes.
        let through = begins + Duration::from_secs_f64((packet.data.len() + 28) as f64 * 8. / room as f64);
        self.free_at = Some(through);
        let mut some = || -self.chance.f64().max(1e-6).ln();
        let late = jitter.mul_f64(some());
        while self.pause.is_none_or(|(_, until)| until <= through) && !jitter.is_zero() {
            let after = self.pause.map_or(through, |(_, until)| until) + jitter.mul_f64(9. * some());
            self.pause = Some((after, after + jitter.mul_f64(some())));
        }
        let through = self.pause.map_or(through, |(from, until)| if from <= through { until } else { through });
        let late = if self.chance.f64() < OVERTAKEN { late } else { Duration::ZERO };
        self.count += 1;
        self.on_the_way.insert((through + delay + late, self.count), packet);
    }

    /// How long something that is sent now waits in the router before it leaves.
    pub fn waits(&self, now: Instant) -> Duration {
        self.free_at.map_or(Duration::ZERO, |at| at.saturating_duration_since(now))
    }

    /// When the next one arrives.
    pub fn next(&self) -> Option<Instant> {
        self.on_the_way.keys().next().map(|(at, _)| *at)
    }

    pub fn receive(&mut self, now: Instant) -> Option<Packet> {
        let first = self.on_the_way.first_entry().filter(|packet| packet.key().0 <= now)?;
        Some(first.remove())
    }
}
