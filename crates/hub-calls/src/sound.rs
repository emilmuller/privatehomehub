//! What this device records and plays during a call. Devices open on threads of their own, because that takes a while.

use std::{
    f32::consts::TAU,
    sync::mpsc,
    time::{Duration, Instant},
};

use hub_audio::{AudioError, Microphone, Player, Speakers};
use hub_sound::{FRAME, Frame, RATE, SILENCE};
use uuid::Uuid;

use crate::{Devices, Trouble, engine::Input, tones::Tone};

const PIECE: Duration = Duration::from_millis(10);
/// How much waits in the speakers. Less, and it stops whenever the computer is busy for a moment.
const AHEAD: Duration = Duration::from_millis(20);
/// Tones are not in a hurry.
const TONES_AHEAD: Duration = Duration::from_millis(80);

/// Something that was opened, for the call it was opened for.
pub enum Opened {
    Microphone(Uuid, Result<Microphone, AudioError>),
    Speakers(Result<Speakers, AudioError>),
}

/// What is heard on this device.
pub struct Playing {
    speakers: Option<Speakers>,
    opening: bool,
    voice: Option<Player>,
    tone: Option<(Tone, usize, Player)>,
    /// How far sound got that nobody hears, when there are no speakers.
    silent: Option<Instant>,
}

impl Playing {
    pub fn new() -> Self {
        Self { speakers: None, opening: false, voice: None, tone: None, silent: None }
    }

    /// Opens the speakers if they are not.
    pub fn need(&mut self, devices: &Devices, inputs: &mpsc::Sender<Input>) {
        if self.speakers.as_ref().is_some_and(Speakers::is_broken) {
            self.close();
        }
        if self.speakers.is_none() && !self.opening {
            self.opening = true;
            let (id, inputs) = (devices.speakers.clone(), inputs.clone());
            std::thread::spawn(move || {
                _ = inputs.send(Input::Opened(Opened::Speakers(Speakers::open(id.as_deref()))));
            });
        }
    }

    pub fn opened(&mut self, speakers: Result<Speakers, AudioError>) -> Option<Trouble> {
        self.opening = false;
        match speakers {
            Ok(speakers) => {
                self.speakers = Some(speakers);
                None
            }
            Err(error) => {
                tracing::warn!("There is nothing to hear calls with: {error}");
                Some(Trouble::NoSpeakers)
            }
        }
    }

    pub fn close(&mut self) {
        (self.voice, self.tone, self.speakers, self.silent) = (None, None, None, None);
    }

    pub fn is_open(&self) -> bool {
        self.speakers.is_some()
    }

    /// Keeps a tone going, or ends it.
    pub fn ring(&mut self, wanted: Option<Tone>) {
        if self.tone.as_ref().map(|(tone, ..)| *tone) != wanted {
            self.tone = wanted.and_then(|tone| Some((tone, 0, self.speakers.as_ref()?.player())));
        }
        if let Some((tone, n, player)) = &mut self.tone {
            while player.waiting() < TONES_AHEAD && player.play(&tone.piece(*n)) {
                *n += 1;
            }
        }
    }

    /// Plays what the other side says. Takes it from `hear` at the speed at which it is played, whoever listens.
    pub fn play(&mut self, now: Instant, mut hear: impl FnMut() -> Frame) {
        if self.voice.is_none() {
            self.voice = self.speakers.as_ref().map(Speakers::player);
        }
        if let Some(voice) = &mut self.voice {
            self.silent = None;
            while voice.waiting() < AHEAD && voice.play(&hear()) {}
            return;
        }
        let silent = self.silent.get_or_insert(now);
        while *silent <= now {
            *silent += PIECE;
            hear();
        }
    }

    /// The call is over.
    pub fn stop_voice(&mut self) {
        (self.voice, self.silent) = (None, None);
    }
}

/// What this device says.
pub struct Saying {
    call: Uuid,
    microphone: Option<Microphone>,
    opening: bool,
    pretend: bool,
    /// Until when something was said. Silence takes over when no microphone does it.
    until: Instant,
    pieces: usize,
}

impl Saying {
    pub fn new(now: Instant, call: Uuid, pretend: bool) -> Self {
        Self { call, microphone: None, opening: false, pretend, until: now, pieces: 0 }
    }

    /// Turns the microphone on. Only for a call the person is in.
    pub fn open(&mut self, devices: &Devices, inputs: &mpsc::Sender<Input>) {
        self.microphone = None;
        if self.pretend || self.opening {
            return;
        }
        self.opening = true;
        let (call, devices, inputs) = (self.call, devices.clone(), inputs.clone());
        std::thread::spawn(move || {
            let said = inputs.clone();
            let hear = move |clean: hub_sound::Clean| _ = said.send(Input::Said(call, Box::new(clean.voice)));
            let opened = Microphone::open(devices.microphone.as_deref(), devices.speakers.as_deref(), hear);
            _ = inputs.send(Input::Opened(Opened::Microphone(call, opened)));
        });
    }

    pub fn opened(&mut self, microphone: Result<Microphone, AudioError>) -> Option<Trouble> {
        self.opening = false;
        match microphone {
            Ok(microphone) => {
                self.microphone = Some(microphone);
                None
            }
            Err(error) => {
                tracing::warn!("Nobody will hear this person: {error}");
                let is_forbidden = matches!(error, AudioError::NotAllowed);
                Some(if is_forbidden { Trouble::MicrophoneNotAllowed } else { Trouble::NoMicrophone })
            }
        }
    }

    pub fn is_broken(&self) -> bool {
        self.microphone.as_ref().is_some_and(Microphone::is_broken)
    }

    /// The microphone brought something.
    pub fn heard(&mut self, now: Instant) {
        self.until = now + PIECE * 5;
    }

    /// What to say in place of a microphone, if there is none.
    pub fn instead(&mut self, now: Instant) -> Option<Frame> {
        if self.until > now {
            return None;
        }
        self.until += PIECE;
        self.pieces += 1;
        Some(if self.pretend { made_up(self.pieces) } else { SILENCE })
    }

    pub fn next(&self) -> Instant {
        self.until
    }
}

/// Notices when somebody talks although their microphone is off.
#[derive(Default)]
pub struct Unheard {
    /// How many pieces of a voice came lately. Pauses between words take a little away again.
    voice: u32,
    until: Option<Instant>,
    is_so: bool,
}

impl Unheard {
    /// As loud as this is a voice. Noise is gone from the sound by now, and a voice is about ten times as loud.
    const VOICE: f32 = 0.012;
    /// Half a second. A cough is shorter.
    const TALKS: u32 = 50;
    const SAID: Duration = Duration::from_secs(4);

    pub fn hear(&mut self, now: Instant, sound: &Frame) {
        let loud = (sound.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
        self.voice =
            if loud > Self::VOICE { self.voice + 2 } else { self.voice.saturating_sub(1) }.min(Self::TALKS * 2);
        if self.voice >= Self::TALKS * 2 {
            self.until = Some(now + Self::SAID);
        }
    }

    /// Whether it began or ended since the last time.
    pub fn has_changed(&mut self, now: Instant) -> bool {
        let is_so = self.until.is_some_and(|until| now < until);
        std::mem::replace(&mut self.is_so, is_so) != is_so
    }

    pub fn is_so(&self) -> bool {
        self.is_so
    }
}

/// A soft tone that goes up and down, with a short beep each second to measure with.
fn made_up(piece: usize) -> Frame {
    let mut sound = SILENCE;
    for (n, x) in sound.iter_mut().enumerate() {
        let time = (piece * FRAME + n) as f32 / RATE as f32;
        let beep = if time.fract() < 0.05 { 0.4 } else { 0.0 };
        *x = (time * 220. * TAU).sin() * (0.05 + 0.04 * (time * 0.5 * TAU).sin()) + (time * 880. * TAU).sin() * beep;
    }
    sound
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talking_while_muted_is_noticed_and_coughing_is_not() {
        let (mut unheard, mut now) = (Unheard::default(), Instant::now());
        let mut hears = |pieces: usize, loud: f32| {
            for _ in 0..pieces {
                now += PIECE;
                unheard.hear(now, &[loud; FRAME]);
                unheard.has_changed(now);
            }
            unheard.is_so()
        };
        assert!(!hears(200, 0.002), "a quiet room");
        assert!(!hears(20, 0.2), "a cough");
        assert!(!hears(100, 0.));
        // Words with short pauses.
        assert!((0..4).map(|_| hears(25, 0.08) | hears(8, 0.001)).any(|noticed| noticed));
        assert!(!hears(450, 0.), "it goes away again");
    }
}
