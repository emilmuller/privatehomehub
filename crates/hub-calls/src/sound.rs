//! What this device records and plays during a call. Devices open on threads of their own, because that takes a while.

use std::{
    f32::consts::TAU,
    sync::mpsc,
    time::{Duration, Instant},
};

use hub_audio::{AudioError, Microphone, Pair, Playback, Player, Plays, Speakers};
use hub_call::{keys::Kind, talk::Talk};
use hub_sound::{FRAME, Frame, RATE, SILENCE, Stereo, Wanted};
use uuid::Uuid;

use crate::{Devices, Trouble, engine::Input, tones::Tone};

pub const PIECE: Duration = Duration::from_millis(10);
/// How much waits in the speakers. Less, and it stops whenever the computer is busy for a moment.
const AHEAD: Duration = Duration::from_millis(20);
/// Tones are not in a hurry.
const TONES_AHEAD: Duration = Duration::from_millis(80);
/// How often to look which devices there are.
const LOOK: Duration = Duration::from_secs(3);

/// Something that was opened, for the call it was opened for.
pub enum Opened {
    Microphone(Uuid, Result<Microphone, AudioError>),
    Speakers(Result<Speakers, AudioError>),
}

/// Looks which microphone and speakers a call should use, for as long as it exists. So when somebody turns on the headset
/// that they chose, the call moves there. A device that is gone is noticed at once, because its sound stops.
pub struct Looking {
    _stop: mpsc::Sender<()>,
}

impl Looking {
    pub fn start(devices: &Devices, inputs: &mpsc::Sender<Input>) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let (devices, inputs) = (devices.clone(), inputs.clone());
        std::thread::spawn(move || {
            while stopped.recv_timeout(LOOK) == Err(mpsc::RecvTimeoutError::Timeout) {
                let pair = Pair::now(devices.microphone.as_deref(), devices.speakers.as_deref());
                if inputs.send(Input::Connected(pair)).is_err() {
                    return;
                }
            }
        });
        Self { _stop: stop }
    }
}

/// Why there is no microphone, for the person who wants to use it.
pub fn no_microphone(error: &AudioError) -> Trouble {
    if matches!(error, AudioError::NotAllowed) { Trouble::MicrophoneNotAllowed } else { Trouble::NoMicrophone }
}

/// What the computer plays, for the others in a call, for as long as this exists.
pub struct Along {
    _stop: mpsc::Sender<()>,
}

impl Along {
    /// Only while the person shares a screen or a window, and wants others to hear it too.
    pub fn start(call: Uuid, plays: Plays, pretend: bool, inputs: &mpsc::Sender<Input>) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let inputs = inputs.clone();
        std::thread::spawn(move || {
            let is_wanted = || stopped.try_recv() == Err(mpsc::TryRecvError::Empty);
            let send = |sound| inputs.send(Input::Plays(call, Box::new(sound))).is_ok();
            if pretend {
                let started = Instant::now();
                for piece in 0.. {
                    std::thread::sleep((started + PIECE * piece as u32).saturating_duration_since(Instant::now()));
                    if !is_wanted() || !send(made_up_film(piece)) {
                        return;
                    }
                }
            }
            let record = || -> Result<(), AudioError> {
                let mut playback = Playback::open(plays)?;
                while is_wanted() {
                    if let Some(sound) = playback.next()?
                        && !send(sound)
                    {
                        break;
                    }
                }
                Ok(())
            };
            if let Err(error) = record() {
                tracing::warn!("Nobody will hear what this computer plays: {error}");
                _ = inputs.send(Input::NoPictures(call, Kind::ScreenSound, Some(Trouble::NoScreenSound)));
            }
        });
        Self { _stop: stop }
    }
}

/// What is heard on this device.
pub struct Playing {
    speakers: Option<Speakers>,
    opening: bool,
    voice: Option<Player>,
    /// What the screen of somebody plays.
    screen: Option<Player>,
    tone: Option<(Tone, usize, Player)>,
    /// How far sound got that nobody hears, when there are no speakers.
    silent: Option<Instant>,
}

impl Playing {
    pub fn new() -> Self {
        Self { speakers: None, opening: false, voice: None, screen: None, tone: None, silent: None }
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
        self.stop_voice();
        (self.tone, self.speakers) = (None, None);
    }

    pub fn is_open(&self) -> bool {
        self.speakers.is_some()
    }

    /// Whether other speakers than these are open, or none.
    pub fn is_elsewhere(&self, speakers: Option<&String>) -> bool {
        !self.opening && speakers.is_some() && self.speakers.as_ref().and_then(|open| open.id.as_ref()) != speakers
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

    /// Plays what the others say, and what their screens play. Takes it at the speed at which it is played, whoever
    /// listens.
    pub fn play(&mut self, now: Instant, talk: &mut Talk) {
        let Some(speakers) = &self.speakers else {
            let silent = self.silent.get_or_insert(now);
            while *silent <= now {
                *silent += PIECE;
                talk.hear();
                talk.hear_along();
            }
            return;
        };
        self.silent = None;
        let voice = self.voice.get_or_insert_with(|| speakers.player());
        while voice.waiting() < AHEAD && voice.play(&talk.hear()) {}
        // It keeps its player for the next time something plays.
        while self.screen.as_ref().is_none_or(|screen| screen.waiting() < AHEAD) {
            let Some(sound) = talk.hear_along() else { break };
            self.screen.get_or_insert_with(|| speakers.player()).play_stereo(&sound);
        }
    }

    /// The call is over.
    pub fn stop_voice(&mut self) {
        (self.voice, self.screen, self.silent) = (None, None, None);
    }
}

/// What this device says.
pub struct Saying {
    call: Uuid,
    microphone: Option<Microphone>,
    opening: bool,
    wanted: Wanted,
    pretend: bool,
    /// Until when something was said. Silence takes over when no microphone does it.
    until: Instant,
    pieces: usize,
}

impl Saying {
    pub fn new(now: Instant, call: Uuid, wanted: Wanted, pretend: bool) -> Self {
        Self { call, microphone: None, opening: false, wanted, pretend, until: now, pieces: 0 }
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
                microphone.want(self.wanted);
                self.microphone = Some(microphone);
                None
            }
            Err(error) => {
                tracing::warn!("Nobody will hear this person: {error}");
                Some(no_microphone(&error))
            }
        }
    }

    /// Whether only voices are heard, or everything.
    pub fn want(&mut self, wanted: Wanted) {
        self.wanted = wanted;
        if let Some(microphone) = &self.microphone {
            microphone.want(wanted);
        }
    }

    /// Whether another microphone than this one is open, or none, or one that takes out the echo of other speakers.
    pub fn is_elsewhere(&self, pair: &Pair) -> bool {
        !self.opening && pair.microphone.is_some() && self.microphone.as_ref().map(|open| &open.of) != Some(pair)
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

/// Two calm chords that go around, one after the other on each side.
fn made_up_film(piece: usize) -> Stereo {
    let note = |time: f32, pitch: f32| (time * pitch * TAU).sin() * 0.03;
    std::array::from_fn(|n| {
        let time = (piece * FRAME + n) as f32 / RATE as f32;
        let turn = (time * 0.25 * TAU).sin() * 0.5 + 0.5;
        let left = note(time, 261.63) + note(time, 329.63);
        let right = note(time, 392.) + note(time, 493.88);
        [left * turn + right * 0.2, right * (1. - turn) + left * 0.2]
    })
}

/// A soft tone that goes up and down, with a short beep each second to measure with.
pub fn made_up(piece: usize) -> Frame {
    let mut sound = SILENCE;
    for (n, x) in sound.iter_mut().enumerate() {
        let time = (piece * FRAME + n) as f32 / RATE as f32;
        let beep = if time.fract() < 0.05 { 0.4 } else { 0.0 };
        *x = (time * 220. * TAU).sin() * (0.05 + 0.04 * (time * 0.5 * TAU).sin()) + (time * 880. * TAU).sin() * beep;
    }
    sound
}
