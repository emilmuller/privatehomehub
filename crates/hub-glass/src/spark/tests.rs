use super::*;

const LOOK: Look = Look { colors: [[[0.5; 3]; 2]; 3], is_dark: true, has_picture: false, is_still: false };
const PLACE: [f32; 4] = [10., 10., 58., 58.];
const CLIP: [f32; 4] = [0., 0., 500., 500.];

/// An icon, and what time it is there.
struct Watched {
    spark: Spark,
    now: Instant,
}

impl Watched {
    fn new(look: Look) -> Self {
        let spark = Spark::new(look);
        Self { now: spark.moved, spark }
    }

    fn turn_to(&mut self, mood: Mood) {
        assert!(self.spark.turn_at(mood, self.now));
    }

    /// Draws it for so many seconds, and says how far anything went from one frame to the next.
    fn watch(&mut self, seconds: f32) -> f32 {
        let mut most = 0_f32;
        let mut before = self.spark.draw(PLACE, CLIP, 1., self.now);
        for _ in 0..(seconds * 120.) as usize {
            self.now += Duration::from_secs_f32(1. / 120.);
            let next = self.spark.draw(PLACE, CLIP, 1., self.now);
            for (one, other) in before.lights.iter().flatten().zip(next.lights.iter().flatten()) {
                most = most.max((one - other).abs());
            }
            before = next;
        }
        most
    }
}

#[test]
fn goes_from_one_thing_to_the_next_without_a_jump() {
    let mut watched = Watched::new(LOOK);
    let all = [Mood::Listening, Mood::Thinking, Mood::Resting, Mood::Thinking, Mood::Listening, Mood::Resting];
    for (mood, seconds) in all.into_iter().zip([0.5, 1.7, 0.1, 0.3, 0.05, 2.]) {
        watched.turn_to(mood);
        let far = watched.watch(seconds);
        assert!(far < 0.12, "a light goes {far} in one frame on its way to {mood:?}");
    }
}

#[test]
fn rests_as_the_icon_is_drawn_and_needs_no_frames_then() {
    let mut watched = Watched::new(LOOK);
    assert!(!watched.spark.is_moving_at(watched.now));
    watched.turn_to(Mood::Thinking);
    watched.watch(3.);
    assert!(watched.spark.is_moving_at(watched.now));
    watched.turn_to(Mood::Resting);
    watched.watch(0.2);
    assert!(watched.spark.is_moving_at(watched.now));
    watched.watch(SETTLES);
    assert!(!watched.spark.is_moving_at(watched.now));
    let drawn = watched.spark.draw(PLACE, CLIP, 1., watched.now);
    for (light, (place, size)) in drawn.lights.into_iter().zip(AT_REST) {
        assert_eq!(light, [place[0], place[1], size, 1.]);
    }
}

#[test]
fn listens_quietly_when_nobody_writes_for_a_while() {
    let mut watched = Watched::new(LOOK);
    watched.turn_to(Mood::Listening);
    watched.watch(PATIENCE);
    assert!(watched.spark.is_moving_at(watched.now));
    watched.watch(DOZES_OFF + 0.1);
    assert!(!watched.spark.is_moving_at(watched.now));
}

#[test]
fn stands_still_for_people_who_want_that() {
    let mut watched = Watched::new(Look { is_still: true, ..LOOK });
    watched.turn_to(Mood::Thinking);
    assert!(!watched.spark.is_moving_at(watched.now));
    assert_eq!(watched.watch(1.), 0.);
}

#[test]
fn gets_louder_with_words_and_quiet_without() {
    let mut watched = Watched::new(LOOK);
    watched.turn_to(Mood::Speaking);
    watched.spark.words = 1.;
    let mut loudest = 0_f32;
    for _ in 0..60 {
        watched.watch(0.01);
        loudest = loudest.max(watched.spark.loud);
    }
    assert!(loudest > 0.3, "{loudest}");
    watched.watch(3.);
    assert!(watched.spark.loud < 0.01);
}
