//! Recording and playing when nobody is in a call: to try a microphone and speakers, and for voice messages.

use std::{
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use hub_audio::{AudioError, Microphone, Player, Speakers};
use hub_sound::{FRAME, Frame, Wanted};

use crate::{
    Devices, Trouble,
    sound::{PIECE, made_up, no_microphone},
};

/// How much waits in the speakers. Nobody notices this, because it falls silent at once when it should.
const AHEAD: Duration = Duration::from_millis(100);
/// Some speakers that nobody can hear take sound and never play it. After this long they are given up.
const PATIENCE: Duration = Duration::from_secs(4);
/// How often something can be seen to move.
pub const PIECES_SHOWN: usize = 3;

/// Hears what the microphone does until it should stop. Without a microphone, when it should `pretend`, the sound is made
/// up.
pub fn record(
    devices: &Devices,
    pretend: bool,
    goes_on: impl Fn() -> bool,
    mut hear: impl FnMut(Frame),
) -> Result<(), Trouble> {
    if pretend {
        let began = Instant::now();
        for piece in (0..).take_while(|_| goes_on()) {
            hear(made_up(piece));
            thread::sleep((began + PIECE * (piece as u32 + 1)).saturating_duration_since(Instant::now()));
        }
        return Ok(());
    }
    let (said, heard) = mpsc::sync_channel::<Frame>(100);
    let say = move |clean: hub_sound::Clean| _ = said.try_send(clean.voice);
    let microphone = Microphone::open(devices.microphone.as_deref(), devices.speakers.as_deref(), say);
    let microphone = microphone.map_err(|error: AudioError| {
        tracing::warn!("The microphone cannot be used: {error}");
        no_microphone(&error)
    })?;
    if devices.wanted() == Wanted::Everything {
        microphone.want(Wanted::Everything);
    }
    while goes_on() {
        match heard.recv_timeout(Duration::from_millis(100)) {
            Ok(sound) => hear(sound),
            Err(RecvTimeoutError::Timeout) if !microphone.is_broken() => {}
            Err(_) => return Err(Trouble::NoMicrophone),
        }
    }
    Ok(())
}

/// Plays until the sound is over or should stop. `goes_on` hears how many pieces of 10 ms were played so far.
pub fn play(
    devices: &Devices,
    pretend: bool,
    sound: impl Iterator<Item = Frame>,
    mut goes_on: impl FnMut(usize) -> bool,
) -> Result<(), Trouble> {
    let open = || Speakers::open(devices.speakers.as_deref());
    let speakers = (!pretend).then(open).transpose().map_err(|error: AudioError| {
        tracing::warn!("The speakers cannot be used: {error}");
        Trouble::NoSpeakers
    })?;
    let mut player = speakers.as_ref().map(Speakers::player);
    let (mut sound, mut brought) = (sound.peekable(), 0);
    let (began, mut moved) = (Instant::now(), (0, Instant::now()));
    loop {
        let played = player.as_ref().map_or_else(|| began.elapsed(), Player::played);
        let at = brought.min((played.as_millis() / PIECE.as_millis()) as usize);
        if !goes_on(at) || (at >= brought && sound.peek().is_none()) {
            return Ok(());
        }
        if at > moved.0 {
            moved = (at, Instant::now());
        }
        if moved.1.elapsed() > PATIENCE || speakers.as_ref().is_some_and(Speakers::is_broken) {
            return Err(Trouble::NoSpeakers);
        }
        while let Some(piece) = sound.peek() {
            let has_room = match &mut player {
                Some(player) => player.waiting() < AHEAD && player.play(piece),
                None => began.elapsed() + AHEAD > PIECE * brought as u32,
            };
            if !has_room {
                break;
            }
            brought += 1;
            sound.next();
        }
        thread::sleep(PIECE * PIECES_SHOWN as u32);
    }
}

/// How loud something is for a person who looks at it, from a whisper to somebody who shouts, from 0 to 1.
pub fn loudness(sound: &Frame) -> f32 {
    let loudness = (sound.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
    ((20. * loudness.max(1e-6).log10() + 55.) / 45.).clamp(0., 1.)
}
