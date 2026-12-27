//! Where this device is.
//!
//! The system finds it out, with satellites or from the wireless networks around, and asks the person whether the app may
//! know. The app only listens while somebody shares where they are from this device: [`follow`] looks for as long as what
//! it returns is there.
//!
//! To try things without going for a walk, set `HUB_POSITION` to a place such as `59.9139,10.7522`, or to `walk` and a
//! place for somebody who walks around there.

#[cfg(windows)]
mod windows;

use std::time::Duration;

use hub_messenger::Position;
use jiff::Timestamp;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Without moving, a position is said again after this, so that the others see that it is still true.
const AGAIN: Duration = Duration::from_secs(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    #[error("the system does not let the app know where it is")]
    NotAllowed,
    #[error("the system does not know where it is")]
    Unknown,
    #[error("the app cannot find out where it is on this system yet")]
    NotHere,
}

pub type Found = Result<Position, Problem>;

/// Whether [`follow`] has a chance on this device.
pub fn is_possible() -> bool {
    cfg!(windows) || made_up().is_some()
}

/// Where this device is, now and whenever that changes. Needs a runtime of tokio.
pub fn follow() -> UnboundedReceiver<Found> {
    let (found, positions) = unbounded_channel();
    match made_up() {
        Some(walk) => drop(hub_tasks::spawn(walk.go(found))),
        None => follow_system(found),
    }
    positions
}

#[cfg(windows)]
fn follow_system(found: UnboundedSender<Found>) {
    windows::follow(found);
}

#[cfg(not(windows))]
fn follow_system(found: UnboundedSender<Found>) {
    let _ = found.send(Err(Problem::NotHere));
}

/// Opens the place in the settings of the system where people can allow it.
pub const SETTINGS: &str = "ms-settings:privacy-location";

/// Somebody who does not exist, and walks around a place or stands there.
struct Walk {
    latitude: f64,
    longitude: f64,
    accuracy: f64,
    walks: bool,
}

fn made_up() -> Option<Walk> {
    let wish = std::env::var("HUB_POSITION").ok()?;
    let (walks, place) = match wish.trim().strip_prefix("walk") {
        Some(place) => (true, place),
        None => (false, wish.as_str()),
    };
    let mut numbers = place.split(',').map(|number| number.trim().parse().ok());
    let (latitude, longitude) = (numbers.next()??, numbers.next()??);
    Some(Walk { latitude, longitude, accuracy: numbers.next().flatten().unwrap_or(14.), walks })
}

impl Walk {
    async fn go(self, found: UnboundedSender<Found>) {
        for step in 0.. {
            if found.send(Ok(self.at(f64::from(step)))).is_err() {
                return;
            }
            hub_tasks::sleep(if self.walks { Duration::from_secs(3) } else { AGAIN }).await;
        }
    }

    /// A round of about ten minutes.
    fn at(&self, step: f64) -> Position {
        const METRES: f64 = 130.;
        let at = Timestamp::now();
        let still = Position {
            latitude: self.latitude,
            longitude: self.longitude,
            accuracy: Some(self.accuracy),
            heading: None,
            speed: None,
            at,
        };
        if !self.walks {
            return still;
        }
        let turn = step * 3. * 1.4 / METRES;
        let degree = 111_320.;
        Position {
            latitude: self.latitude + turn.sin() * METRES / degree,
            longitude: self.longitude + turn.cos() * METRES / degree / self.latitude.to_radians().cos(),
            heading: Some((-turn.to_degrees()).rem_euclid(360.)),
            speed: Some(1.4),
            ..still
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn somebody_walks_the_way_they_look() {
        let walk = Walk { latitude: 60., longitude: 10., accuracy: 14., walks: true };
        for step in [0., 40., 90., 150.] {
            let (now, next) = (walk.at(step), walk.at(step + 1.));
            let north = (next.latitude - now.latitude) * 111_320.;
            let east = (next.longitude - now.longitude) * 111_320. * 60_f64.to_radians().cos();
            assert!((north.hypot(east) - 4.2).abs() < 0.1);
            let turned = (east.atan2(north).to_degrees() - now.heading.unwrap()).rem_euclid(360.);
            assert!(!(3.0..=357.).contains(&turned), "{turned}");
        }
    }
}
