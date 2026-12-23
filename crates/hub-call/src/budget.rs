//! Splits what fits through a line. The voice comes first and always gets what it needs: people forgive a blurred
//! picture, but not a word they did not hear.

use std::time::Duration;

use crate::{line::Health, voice::Way};

/// What is being shown besides the voice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Showing {
    /// The most that the camera would use, in bits per second. Zero when it is off.
    pub camera: u32,
    pub screen: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    pub voice: Way,
    /// Bits per second for pictures. Zero means that there is no room for any.
    pub camera: u32,
    pub screen: u32,
    /// The camera once more, for those in a group who have no room for the large picture.
    pub small: u32,
}

/// How many pictures a second make sense from so many bits a second on. Few clear ones are better than many blurred ones.
pub const PACES: [(u32, u32); 4] = [(0, 10), (150_000, 20), (500_000, 30), (1_500_000, 60)];

pub fn pace(bits: u32) -> u32 {
    PACES.iter().rfind(|(from, _)| *from <= bits).map_or(PACES[0].1, |(_, pace)| *pace)
}

/// Less than this makes a picture nobody wants to look at.
const LEAST: u32 = 60_000;
/// What the small picture of a camera gets. More would hardly look better.
const SMALL: u32 = 180_000;

/// What others in a group can take.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Most {
    pub camera: u32,
    pub screen: u32,
    /// What gets lost between the hub and the one with the worst line, in percent.
    pub loss: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Budget {
    room: u32,
    /// What gets lost, in percent. Rises at once and falls slowly, because trouble comes back.
    loss: f32,
    round_trip: Duration,
    pub showing: Showing,
    /// Only in a group.
    pub most: Option<Most>,
}

impl Budget {
    pub fn new(room: u32) -> Self {
        Self { room, loss: 0., round_trip: Duration::ZERO, showing: Showing::default(), most: None }
    }

    pub fn room(&mut self, room: u32) {
        self.room = room;
    }

    /// Called once a second.
    pub fn health(&mut self, health: Health) {
        let loss = health.loss * 100.;
        self.loss = loss.max(self.loss * 0.9);
        self.round_trip = health.round_trip.unwrap_or(self.round_trip);
    }

    pub fn round_trip(&self) -> Duration {
        self.round_trip
    }

    /// What would be used if everything fitted.
    pub fn wanted(&self) -> u32 {
        400_000 + (self.showing.camera + self.showing.screen) / 9 * 10
    }

    pub fn split(&self) -> Split {
        let (bits, pieces) = match self.room {
            ..70_000 => (20_000, 2),
            70_000..150_000 => (32_000, 2),
            150_000..400_000 => (48_000, 2),
            400_000..1_500_000 => (64_000, 2),
            // Half as long in a packet means 10 ms less delay, for 16 kbit/s more.
            _ => (96_000, 1),
        };
        // What gets lost is sent again, which is in time when the way is short. Repeating the past costs bits that would
        // make the voice clearer, so it only happens when there is a reason.
        let loss = self.most.map_or(self.loss, |most| self.loss.max(most.loss));
        let past = match (loss, self.round_trip.as_millis()) {
            (..0.5, _) => 0,
            (..5., ..30) => 10,
            (..5., _) => 20,
            (..15., _) => 40,
            _ => 80,
        };
        let voice = Way { bits, loss: loss.min(60.) as u8, past, pieces };
        // Addresses and seals need about 80 bytes a packet. The rest is kept free, or everything would be late.
        let for_voice = bits + 100 / pieces as u32 * 80 * 8;
        let left = (self.room / 10 * 9).saturating_sub(for_voice);
        let Showing { mut camera, mut screen } = self.showing;
        let mut small = 0;
        if let Some(most) = self.most {
            small = SMALL.min(camera).min(left);
            (camera, screen) = (camera.min(most.camera), screen.min(most.screen));
        }
        let left = left - small;
        let (camera, screen) = if screen == 0 {
            (camera.min(left), 0)
        } else {
            // Whoever shows a screen wants it to be read. The face next to it is small.
            let for_camera = camera.min(1_500_000).min(left / 6);
            (for_camera, screen.min(left - for_camera))
        };
        let enough = |bits| if bits < LEAST { 0 } else { bits };
        Split { voice, camera: enough(camera), screen: enough(screen), small: enough(small) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voice_always_fits_and_pictures_get_the_rest() {
        let mut budget = Budget::new(0);
        budget.showing = Showing { camera: 20_000_000, screen: 0 };
        for room in [40_000, 100_000, 300_000, 1_000_000, 5_000_000, 100_000_000] {
            budget.room(room);
            let split = budget.split();
            assert!(split.camera <= room, "{split:?}");
            assert_eq!(split.camera > 0, room >= 300_000, "{split:?}");
        }
        assert_eq!(budget.split().camera, 20_000_000);
    }

    #[test]
    fn a_screen_gets_more_than_a_face() {
        let mut budget = Budget::new(4_000_000);
        budget.showing = Showing { camera: 10_000_000, screen: 20_000_000 };
        let split = budget.split();
        assert!(split.screen > split.camera * 4 && split.camera > 0, "{split:?}");
    }

    #[test]
    fn repeats_the_past_when_things_get_lost_and_for_a_while_after() {
        let mut budget = Budget::new(1_000_000);
        assert_eq!(budget.split().voice.past, 0);
        budget.health(Health { round_trip: Some(Duration::from_millis(50)), loss: 0.2 });
        assert_eq!(budget.split().voice.past, 80);
        for _ in 0..5 {
            budget.health(Health::default());
        }
        assert_eq!(budget.split().voice.past, 40);
    }
}
