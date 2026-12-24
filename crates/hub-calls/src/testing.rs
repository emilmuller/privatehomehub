//! Trying out the microphone and the speakers without calling anybody. What is recorded never leaves this device, and is
//! forgotten as soon as it was played.

use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use hub_audio::{AudioError, Microphone, Speakers};
use hub_sound::{FRAME, Frame, Wanted};
use tokio::sync::watch;

use crate::{
    Devices, Trouble,
    sound::{PIECE, made_up, no_microphone},
    tones::Tone,
};

/// How long it records if nobody stops it.
const LONGEST: Duration = Duration::from_secs(10);
/// How much waits in the speakers.
const AHEAD: Duration = Duration::from_millis(60);
/// How much longer than it should playing may take.
const PATIENCE: Duration = Duration::from_secs(4);
/// How often something can be seen to move.
const PIECES_SHOWN: usize = 3;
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
        let loudness = (sound.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
        // From a whisper to somebody who shouts, in decibels.
        let level = ((20. * loudness.max(1e-6).log10() + 55.) / 45.).clamp(0., 1.);
        self.0 = level.max(self.0 * 0.92);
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
        let (said, heard) = mpsc::sync_channel::<Frame>(100);
        let hear = move |clean: hub_sound::Clean| _ = said.try_send(clean.voice);
        let open = || Microphone::open(devices.microphone.as_deref(), devices.speakers.as_deref(), hear);
        let microphone = match (!pretend).then(open).transpose() {
            Ok(microphone) => microphone,
            Err(error) => {
                tracing::warn!("The microphone cannot be tested: {error}");
                return Err(no_microphone(&error));
            }
        };
        if let (Some(microphone), Wanted::Everything) = (&microphone, devices.wanted()) {
            microphone.want(Wanted::Everything);
        }
        let (mut recorded, mut meter, mut has_heard) = (Vec::new(), Meter::default(), false);
        let started = Instant::now();
        while started.elapsed() < LONGEST {
            match self.stop.try_recv() {
                Ok(()) => break,
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Ok(None),
            }
            let sound = if let Some(microphone) = &microphone {
                match heard.recv_timeout(Duration::from_millis(100)) {
                    Ok(sound) => sound,
                    Err(RecvTimeoutError::Timeout) if !microphone.is_broken() => continue,
                    Err(_) => return Err(Trouble::NoMicrophone),
                }
            } else {
                thread::sleep(PIECE);
                made_up(recorded.len())
            };
            let level = meter.hear(&sound);
            has_heard |= level > SPEAKS;
            recorded.push(sound);
            if recorded.len().is_multiple_of(PIECES_SHOWN) {
                self.tell.send_replace(Testing::Recording { level, heard: has_heard });
            }
        }
        Ok(Some(recorded))
    }

    /// Plays so many pieces of 10 ms.
    fn play(
        &self,
        devices: &Devices,
        pretend: bool,
        pieces: usize,
        piece: impl Fn(usize) -> Frame,
    ) -> Result<(), Trouble> {
        let open = || Speakers::open(devices.speakers.as_deref());
        let speakers = (!pretend).then(open).transpose().map_err(|error: AudioError| {
            tracing::warn!("The speakers cannot be tested: {error}");
            Trouble::NoSpeakers
        })?;
        let mut player = speakers.as_ref().map(Speakers::player);
        let (mut brought, mut meter, mut shown) = (0, Meter::default(), 0);
        let started = Instant::now();
        loop {
            let played = player.as_ref().map_or_else(|| started.elapsed(), hub_audio::Player::played);
            let at = (played.as_millis() / PIECE.as_millis()) as usize;
            if at >= pieces || !matches!(self.stop.try_recv(), Err(TryRecvError::Empty)) {
                return Ok(());
            }
            // Some speakers that nobody can hear take sound and never play it.
            let is_stuck = started.elapsed() > PIECE * pieces as u32 + PATIENCE;
            if is_stuck || speakers.as_ref().is_some_and(Speakers::is_broken) {
                return Err(Trouble::NoSpeakers);
            }
            if let Some(player) = &mut player {
                while brought < pieces && player.waiting() < AHEAD && player.play(&piece(brought)) {
                    brought += 1;
                }
            }
            let mut level = meter.0;
            while shown < at {
                level = meter.hear(&piece(shown));
                shown += 1;
            }
            self.tell.send_replace(Testing::Playing { level, share: at as f32 / pieces as f32 });
            thread::sleep(PIECE * PIECES_SHOWN as u32);
        }
    }
}

#[cfg(test)]
mod tests {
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
