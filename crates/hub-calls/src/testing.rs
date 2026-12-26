//! Trying out the microphone and the speakers without calling anybody. What is recorded never leaves this device, and is
//! forgotten as soon as it was played.

use std::{
    cell::Cell,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use hub_sound::Frame;
use tokio::sync::watch;

use crate::{
    Devices, Trouble,
    alone::{PIECES_SHOWN, loudness, play, record},
    tones::Tone,
};

/// How long it records if nobody stops it.
const LONGEST: Duration = Duration::from_secs(10);
/// From here on it is likely that somebody speaks.
const SPEAKS: f32 = 0.3;

/// What a [`SoundTest`] does at the moment. A `level` is how loud it is, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Testing {
    /// The devices take a moment to open.
    Starting,
    /// The microphone is on.
    Recording {
        level: f32,
        /// Whether it has heard a voice so far.
        heard: bool,
    },
    Playing {
        level: f32,
        /// How much of it was played, from 0 to 1.
        share: f32,
    },
    Over(Option<Trouble>),
}

/// A test that goes on until it is over or dropped.
pub struct SoundTest {
    enough: mpsc::Sender<()>,
    now: watch::Receiver<Testing>,
}

impl SoundTest {
    fn start(run: impl FnOnce(&Test) -> Result<(), Trouble> + Send + 'static) -> Self {
        let ((enough, stop), (tell, now)) = (mpsc::channel(), watch::channel(Testing::Starting));
        thread::spawn(move || {
            let test = Test { stop, tell };
            let trouble = run(&test).err();
            test.tell.send_replace(Testing::Over(trouble));
        });
        Self { enough, now }
    }

    pub(crate) fn microphone(devices: Devices, pretend: bool) -> Self {
        Self::start(move |test| {
            let Some(recorded) = test.record(&devices, pretend)? else { return Ok(()) };
            test.play(&devices, pretend, recorded.len(), |n| recorded[n])
        })
    }

    pub(crate) fn speakers(devices: Devices, pretend: bool) -> Self {
        Self::start(move |test| {
            let tone = Tone::Ringing;
            test.play(&devices, pretend, tone.pieces(), |n| tone.piece(n))
        })
    }

    /// Ends the recording and plays it, or ends the playing.
    pub fn next(&self) {
        _ = self.enough.send(());
    }

    pub fn now(&self) -> watch::Receiver<Testing> {
        self.now.clone()
    }
}

/// How loud something is for a person who looks at it: rises at once and falls slowly.
#[derive(Default)]
struct Meter(f32);

impl Meter {
    fn hear(&mut self, sound: &Frame) -> f32 {
        self.0 = loudness(sound).max(self.0 * 0.92);
        self.0
    }
}

struct Test {
    stop: Receiver<()>,
    tell: watch::Sender<Testing>,
}

impl Test {
    /// Gives back what was heard, or `None` if nobody waits for it any more.
    fn record(&self, devices: &Devices, pretend: bool) -> Result<Option<Vec<Frame>>, Trouble> {
        let (mut recorded, mut meter, mut has_heard) = (Vec::new(), Meter::default(), false);
        let (started, is_wanted) = (Instant::now(), Cell::new(true));
        let goes_on = || match self.stop.try_recv() {
            Err(TryRecvError::Empty) => started.elapsed() < LONGEST,
            Ok(()) => false,
            Err(TryRecvError::Disconnected) => {
                is_wanted.set(false);
                false
            }
        };
        record(devices, pretend, goes_on, |sound| {
            let level = meter.hear(&sound);
            has_heard |= level > SPEAKS;
            recorded.push(sound);
            if recorded.len().is_multiple_of(PIECES_SHOWN) {
                self.tell.send_replace(Testing::Recording { level, heard: has_heard });
            }
        })?;
        Ok(is_wanted.get().then_some(recorded))
    }

    /// Plays so many pieces of 10 ms.
    fn play(
        &self,
        devices: &Devices,
        pretend: bool,
        pieces: usize,
        piece: impl Fn(usize) -> Frame,
    ) -> Result<(), Trouble> {
        let (mut meter, mut shown) = (Meter::default(), 0);
        play(devices, pretend, (0..pieces).map(&piece), |at| {
            let mut level = meter.0;
            while shown < at {
                level = meter.hear(&piece(shown));
                shown += 1;
            }
            self.tell.send_replace(Testing::Playing { level, share: at as f32 / pieces as f32 });
            self.stop.try_recv() == Err(TryRecvError::Empty)
        })
    }
}

#[cfg(test)]
mod tests {
    use hub_sound::FRAME;

    use super::*;

    /// Waits until the test does something that `is_it` recognises.
    fn wait(test: &SoundTest, is_it: impl Fn(Testing) -> bool) -> Testing {
        let started = Instant::now();
        loop {
            let now = *test.now().borrow();
            if is_it(now) {
                return now;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "still {now:?}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_test_plays_what_it_recorded() {
        let test = SoundTest::microphone(Devices::default(), true);
        wait(&test, |now| matches!(now, Testing::Recording { heard: true, .. }));
        // Long enough to be seen when it plays.
        thread::sleep(Duration::from_millis(200));
        test.next();
        wait(&test, |now| matches!(now, Testing::Playing { level, .. } if level > SPEAKS));
        assert_eq!(wait(&test, |now| matches!(now, Testing::Over(_))), Testing::Over(None));
    }

    #[test]
    fn a_meter_tells_silence_from_a_voice() {
        let mut meter = Meter::default();
        assert!(meter.hear(&[0.; FRAME]) < 0.01);
        assert!(meter.hear(&[0.05; FRAME]) > 0.5);
        let after = (0..40).map(|_| meter.hear(&[0.; FRAME])).last().unwrap();
        assert!(after < 0.05, "{after}");
    }
}
