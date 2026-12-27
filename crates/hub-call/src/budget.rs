//! Splits what fits through a line. The voice comes first and always gets what it needs: people forgive a blurred
//! picture, but not a word they did not hear.

use std::time::Duration;

use crate::{
    line::Health,
    relay::{PICTURE_LEAST, REPORTS},
    voice::Way,
};

/// What is being shown besides the voice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Showing {
    /// The most that the camera would use, in bits per second. Zero when it is off.
    pub camera: u32,
    pub screen: u32,
    /// Whether others hear what the computer plays.
    pub sound: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    pub voice: Way,
    /// For what the computer plays, if there is room for it.
    pub sound: Option<Way>,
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

/// What the small picture of a camera gets. More would hardly look better.
const SMALL: u32 = 180_000;

/// Up to how much room there is for a voice, and how it is sent then. Addresses and seals need as many bits for a short
/// packet as for a long one, so it is said in longer pieces when there is little room. That makes it later, but on a
/// line this slow everything else would be later still.
const VOICES: [(u32, u32, usize); 7] = [
    (30_000, 12_000, 6),
    (45_000, 16_000, 6),
    (70_000, 24_000, 4),
    (130_000, 32_000, 2),
    (400_000, 48_000, 2),
    (1_500_000, 64_000, 2),
    // Half as long in a packet means 10 ms less delay, for 16 kbit/s more.
    (u32::MAX, 96_000, 1),
];
/// The same for what a computer plays, with what is left after the voice. That is music and films, in stereo, and with less
/// than the first there is none.
const SOUNDS: [(u32, u32, usize); 6] = [
    (50_000, 0, 4),
    (150_000, 24_000, 4),
    (400_000, 48_000, 2),
    (1_500_000, 64_000, 2),
    (6_000_000, 96_000, 2),
    // Nobody hears a difference from here on.
    (u32::MAX, 160_000, 2),
];
/// Addresses and seals, in bytes a packet.
const AROUND: u32 = 80;

/// How much gets lost in a jam, in percent.
const JAM: f32 = 25.;

/// What others in a group can take.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Most {
    /// Of each voice, with everything around it.
    pub voice: u32,
    pub camera: u32,
    pub screen: u32,
    /// Of the small picture of the camera.
    pub small: u32,
    /// What gets lost between the hub and the one with the worst line, in percent.
    pub loss: f32,
    pub jammed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Budget {
    room: u32,
    /// What gets lost, in percent. Rises at once and falls slowly, because trouble comes back.
    loss: f32,
    jammed: bool,
    round_trip: Duration,
    pub showing: Showing,
    /// Only in a group.
    pub most: Option<Most>,
}

impl Way {
    /// What it needs on the line, in bits per second.
    pub fn needs(self) -> u32 {
        self.bits + 100 * AROUND * 8 / self.pieces as u32
    }
}

impl Budget {
    pub fn new(room: u32) -> Self {
        Self { room, loss: 0., jammed: false, round_trip: Duration::ZERO, showing: Showing::default(), most: None }
    }

    pub fn room(&mut self, room: u32) {
        self.room = room;
    }

    /// Called once a second.
    pub fn health(&mut self, health: Health) {
        let loss = health.loss * 100.;
        (self.loss, self.jammed) = (loss.max(self.loss * 0.9), health.jammed);
        self.round_trip = health.round_trip.unwrap_or(self.round_trip);
    }

    pub fn round_trip(&self) -> Duration {
        self.round_trip
    }

    /// What would be used if everything fitted.
    pub fn wanted(&self) -> u32 {
        let sound = if self.showing.sound { 250_000 } else { 0 };
        400_000 + sound + (self.showing.camera + self.showing.screen) / 9 * 10
    }

    pub fn split(&self) -> Split {
        let for_voice = self.room.saturating_sub(REPORTS);
        let for_voice = self.most.map_or(for_voice, |most| for_voice.min(most.voice));
        let (_, bits, pieces) = VOICES[VOICES.partition_point(|(up_to, ..)| *up_to <= for_voice).min(VOICES.len() - 1)];
        // What gets lost is sent again, which is in time when the way is short. Repeating the past costs bits that would
        // make the voice clearer, so it only happens when there is a reason.
        let loss = self.most.map_or(self.loss, |most| self.loss.max(most.loss));
        // What was said during a jam comes once more afterwards.
        let loss = if self.jammed || self.most.is_some_and(|most| most.jammed) { loss.max(JAM) } else { loss };
        let past = match (loss, self.round_trip.as_millis()) {
            (..0.5, _) => 0,
            (..2., ..30) => 10,
            (..2., _) => 20,
            (..10., _) => 40,
            _ => 80,
        };
        let voice = Way { bits, loss: loss.min(60.) as u8, past, pieces };
        // A tenth is kept free, or everything would be late.
        let left = (self.room / 10 * 9).saturating_sub(voice.needs() + REPORTS);
        let Showing { mut camera, mut screen, sound } = self.showing;
        let for_sound = self.most.map_or(left, |most| left.min(most.screen));
        let (_, bits, pieces) = SOUNDS[SOUNDS.partition_point(|(up_to, ..)| *up_to <= for_sound).min(SOUNDS.len() - 1)];
        let sound = (sound && bits > 0).then_some(Way { bits, loss: voice.loss, past: 0, pieces });
        let left = left.saturating_sub(sound.map_or(0, Way::needs));
        let mut small = 0;
        if let Some(most) = self.most {
            let wanted = SMALL.min(most.small).min(camera).min(left);
            (camera, screen) = (camera.min(most.camera), screen.min(most.screen));
            // Where there is hardly room for one picture, it is better to send a single one that looks good. The hub passes
            // that on to those as well who draw it small.
            small = if left < SMALL * 3 && camera >= PICTURE_LEAST && screen == 0 { 0 } else { wanted };
        }
        let left = left - small;
        let (camera, screen) = if screen == 0 {
            (camera.min(left), 0)
        } else {
            // Whoever shows a screen wants it to be read. The face next to it is small.
            let for_camera = camera.min(1_500_000).min(left / 6);
            (for_camera, screen.min(left - for_camera))
        };
        let enough = |bits| if bits < PICTURE_LEAST { 0 } else { bits };
        Split { voice, sound, camera: enough(camera), screen: enough(screen), small: enough(small) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voice_always_fits_and_pictures_get_the_rest() {
        let mut budget = Budget::new(0);
        budget.showing = Showing { camera: 20_000_000, ..Showing::default() };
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
        budget.showing = Showing { camera: 10_000_000, screen: 20_000_000, sound: true };
        let split = budget.split();
        assert!(split.screen > split.camera * 4 && split.camera > 0, "{split:?}");
        assert_eq!(split.sound.map(|way| way.bits), Some(96_000));
        budget.room(250_000);
        let split = budget.split();
        assert!(split.voice.needs() + split.sound.unwrap().needs() < 200_000 && split.screen < 100_000, "{split:?}");
        budget.room(60_000);
        assert_eq!(budget.split().sound, None);
    }

    #[test]
    fn the_small_picture_fits_for_whoever_has_the_worst_line() {
        let mut budget = Budget::new(20_000_000);
        budget.showing = Showing { camera: 6_000_000, ..Showing::default() };
        let most = Most { voice: u32::MAX, camera: 4_000_000, screen: 0, small: u32::MAX, loss: 0., jammed: false };
        budget.most = Some(most);
        assert_eq!((budget.split().camera, budget.split().small), (4_000_000, SMALL));
        budget.most = Some(Most { small: 70_000, ..most });
        assert_eq!((budget.split().camera, budget.split().small), (4_000_000, 70_000));
    }

    #[test]
    fn repeats_the_past_when_things_get_lost_and_for_a_while_after() {
        let mut budget = Budget::new(1_000_000);
        assert_eq!(budget.split().voice.past, 0);
        budget.health(Health { round_trip: Some(Duration::from_millis(50)), loss: 0.2, jammed: false });
        assert_eq!(budget.split().voice.past, 80);
        for _ in 0..8 {
            budget.health(Health::default());
        }
        assert_eq!(budget.split().voice.past, 40);
    }
}
