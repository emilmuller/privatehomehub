//! How much may be on its way at the same time.
//!
//! A connection carries files and calls, and they need opposite things. A file takes whatever it gets and waits when
//! something is lost, which is how the internet stays usable for everybody. A call measures the whole way from one
//! device to the other by itself, and sends no more than fits. If the connection held it back as well, the voice would
//! wait in a queue that the call cannot see, and a few lost packets would be taken for a line without any room.
//!
//! So what calls send is not counted here. Files get what they would get anyway, and everything of a call goes out at
//! once.

use std::{
    any::Any,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use iroh::endpoint::{Connection, Controller, ControllerFactory, ControllerMetrics, RttEstimator};
use web_time::{Duration, Instant};

/// Calls send evenly, but a whole picture comes at once.
const AT_ONCE: u64 = 24 * 1024;
/// The other end does not say at once that something has arrived.
const LATER: Duration = Duration::from_millis(50);
/// How long what a call sends says something about what it sends next.
const TURN: Duration = Duration::from_millis(200);
/// Connections find new ways while they go on, and each has a room of its own.
const LOOK: Duration = Duration::from_millis(500);

/// What calls send over one way of a connection.
#[derive(Debug, Default)]
struct Calls {
    /// Bytes in this turn and in the one before.
    turn: Mutex<Option<(Instant, u64, u64)>>,
    /// How many of their bytes may be on the way now.
    room: AtomicU64,
}

impl Calls {
    fn send(&self, now: Instant, bytes: u64) {
        let mut turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let (began, this, last) = turn.get_or_insert((now, 0, 0));
        if now >= *began + TURN {
            *last = if now < *began + TURN * 2 { *this } else { 0 };
            (*began, *this) = (now, 0);
        }
        *this += bytes;
    }

    fn see(&self, now: Instant, round_trip: Duration) {
        let turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let room = turn.filter(|(began, ..)| now < *began + TURN * 5).map_or(0, |(_, this, last)| {
            let on_the_way = this.max(last) as f64 * (round_trip + LATER).as_secs_f64() / TURN.as_secs_f64();
            // Twice as much, or it would be held back whenever it grows.
            AT_ONCE + (on_the_way * 2.) as u64
        });
        self.room.store(room, Relaxed);
    }
}

/// Makes the [`Room`] of every way.
pub(crate) struct Rooms(pub Arc<dyn ControllerFactory + Send + Sync>);

impl ControllerFactory for Rooms {
    fn build(self: Arc<Self>, now: Instant, mtu: u16) -> Box<dyn Controller> {
        Box::new(Room { files: self.0.clone().build(now, mtu), calls: Arc::default() })
    }
}

/// What may be on its way on one way of a connection.
#[derive(Debug)]
struct Room {
    files: Box<dyn Controller>,
    calls: Arc<Calls>,
}

impl Controller for Room {
    fn on_sent(&mut self, now: Instant, bytes: u64, largest: u64) {
        self.files.on_sent(now, bytes, largest);
    }

    fn on_packet_sent(&mut self, now: Instant, bytes: u16, number: u64) {
        self.files.on_packet_sent(now, bytes, number);
    }

    fn on_cwnd_limited(&mut self) {
        self.files.on_cwnd_limited();
    }

    fn on_ack(&mut self, now: Instant, sent: Instant, bytes: u64, number: u64, had_less: bool, rtt: &RttEstimator) {
        self.calls.see(now, rtt.get());
        self.files.on_ack(now, sent, bytes, number, had_less, rtt);
    }

    fn on_end_acks(&mut self, now: Instant, on_the_way: u64, had_less: bool, largest: Option<u64>) {
        self.files.on_end_acks(now, on_the_way, had_less, largest);
    }

    fn on_congestion_event(&mut self, now: Instant, sent: Instant, for_long: bool, ecn: bool, bytes: u64, last: u64) {
        self.files.on_congestion_event(now, sent, for_long, ecn, bytes, last);
    }

    fn on_packet_lost(&mut self, bytes: u16, number: u64, now: Instant) {
        self.files.on_packet_lost(bytes, number, now);
    }

    fn on_spurious_congestion_event(&mut self) {
        self.files.on_spurious_congestion_event();
    }

    fn on_mtu_update(&mut self, mtu: u16) {
        self.files.on_mtu_update(mtu);
    }

    fn on_ack_frequency_update(&mut self, threshold: u64, delay: Duration) {
        self.files.on_ack_frequency_update(threshold, delay);
    }

    fn window(&self) -> u64 {
        self.files.window() + self.calls.room.load(Relaxed)
    }

    fn metrics(&self) -> ControllerMetrics {
        let mut metrics = self.files.metrics();
        metrics.congestion_window = self.window();
        metrics
    }

    /// Belongs to the same calls, which is how [`Marker`] gets to them.
    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(Self { files: self.files.clone_box(), calls: self.calls.clone() })
    }

    fn initial_window(&self) -> u64 {
        self.files.initial_window()
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

/// Tells a connection what calls send over it.
#[derive(Debug, Default)]
pub(crate) struct Marker {
    looked: Option<(usize, Instant)>,
    ways: Vec<Arc<Calls>>,
}

impl Marker {
    pub fn sends(&mut self, connection: &Connection, bytes: usize) {
        let now = Instant::now();
        let id = connection.stable_id();
        if self.looked.is_none_or(|(known, at)| known != id || now >= at + LOOK) {
            self.looked = Some((id, now));
            let calls = |state: Box<dyn Controller>| state.into_any().downcast::<Room>().ok().map(|room| room.calls);
            let paths = connection.paths();
            self.ways =
                paths.iter().filter_map(|path| connection.congestion_state(path.id())).filter_map(calls).collect();
        }
        // Only one of them is used, and room on the others does no harm.
        self.ways.iter().for_each(|calls| calls.send(now, bytes as u64));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_has_room_for_what_it_sends_and_files_get_it_back() {
        let (begin, calls) = (Instant::now(), Calls::default());
        let at = |ms| begin + Duration::from_millis(ms);
        let round_trip = Duration::from_millis(100);
        let room = |ms| {
            calls.see(at(ms), round_trip);
            calls.room.load(Relaxed)
        };
        assert_eq!(room(0), 0);
        // 4 Mbit/s are 50,000 bytes on the way in 100 ms.
        (0..500).for_each(|ms| calls.send(at(ms), 500));
        assert!((100_000..250_000).contains(&room(500)), "{}", room(500));
        assert_eq!(room(3000), 0);
    }
}
