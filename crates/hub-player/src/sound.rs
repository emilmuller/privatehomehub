//! The sound of a video, which is also its clock.

use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_audio::{Player, Speakers};
use hub_sound::Frame;
use hub_soundtrack::Sound;

use crate::{
    lines::{Lines, Reader},
    player::begin,
    stage::{SoundState, Stage},
};

/// In pieces of 10 ms.
const AHEAD: usize = 150;
const STEP: Duration = Duration::from_millis(5);
/// The speakers are not kept for longer than this while nothing plays.
const REST: Duration = Duration::from_secs(5);

/// Has the time go by and plays the sound to it, until everything stops.
pub fn run(stage: &Arc<Stage>, lines: &Arc<Lines>) {
    let (there, from) = (stage.clone(), lines.clone());
    begin("video-hears", move || decode(&there, &from));
    // Speakers have to stay on the thread that opened them.
    let mut speakers: Option<Speakers> = None;
    let mut no_speakers = false;
    let mut voice: Option<Voice> = None;
    let mut rested = Instant::now();
    loop {
        let mut state = stage.state();
        if state.stopped {
            break;
        }
        if speakers.as_ref().is_some_and(Speakers::is_broken) {
            (speakers, voice) = (None, None);
        }
        // Opening them takes a moment, so nothing begins before that.
        if state.playing && speakers.is_none() && !no_speakers && !state.sound.ready.is_empty() {
            drop(state);
            match Speakers::open(None) {
                Ok(opened) => speakers = Some(opened),
                Err(error) => {
                    tracing::warn!(%error, "a video plays without its sound");
                    no_speakers = true;
                }
            }
            continue;
        }
        stage.direct(&mut state);
        if !state.runs() || voice.as_ref().is_some_and(|voice| voice.take != state.take) {
            // What was not heard yet comes first when it goes on.
            if let Some(voice) = voice.take()
                && voice.take == state.take
            {
                let unheard = (voice.player.waiting().as_millis() / 10) as usize;
                for frame in voice.given.iter().rev().take(unheard) {
                    state.sound.ready.push_front(*frame);
                }
            }
        }
        if state.playing {
            rested = Instant::now();
        }
        if !state.runs() {
            if rested.elapsed() > REST {
                speakers = None;
            }
            drop(stage.wait(state, Duration::from_millis(20)));
            continue;
        }
        match &speakers {
            Some(speakers) => {
                let voice = voice.get_or_insert_with(|| Voice {
                    player: speakers.player(),
                    from: state.now(),
                    take: state.take,
                    given: VecDeque::new(),
                });
                voice.player.set_loudness(state.loudness);
                while let Some(next) = state.sound.ready.front()
                    && voice.player.waiting() < Duration::from_millis(200)
                    && voice.player.play(next)
                {
                    voice.given.extend(state.sound.ready.pop_front());
                    if voice.given.len() > 50 {
                        voice.given.pop_front();
                    }
                }
                let heard = voice.player.played().as_secs_f64();
                // Once it is over, the pictures may still go on.
                if heard == 0. && !voice.given.is_empty() {
                    state.hold(voice.from);
                } else if !voice.player.waiting().is_zero() {
                    state.follow_sound(voice.from + heard);
                } else if !state.sound.over {
                    state.run_dry();
                }
            }
            // Nobody hears it, so the pictures do not wait for it.
            None if state.playing && no_speakers => state.sound = SoundState { ready: VecDeque::new(), over: true },
            None => {}
        }
        drop(state);
        std::thread::sleep(STEP);
    }
}

/// One stretch of sound without a break.
struct Voice {
    player: Player,
    /// Where in the video it began.
    from: f64,
    take: u64,
    /// The last of it. Some of that may not be heard yet.
    given: VecDeque<Frame>,
}

/// Reads the sound ahead of time.
fn decode(stage: &Stage, lines: &Arc<Lines>) {
    let Some(mut sound) = Sound::open(|| Reader::new(lines.clone()), lines.size()) else {
        // Every take begins as if there was one.
        loop {
            let mut state = stage.state();
            if state.stopped {
                return;
            }
            state.sound.over = true;
            drop(stage.wait(state, Duration::from_millis(100)));
        }
    };
    let mut take = 0;
    loop {
        let mut state = stage.state();
        if state.stopped {
            return;
        }
        if state.take != take {
            take = state.take;
            let at = Duration::from_secs_f64(state.now());
            drop(state);
            sound.go_to(at);
            continue;
        }
        if state.sound.over || state.sound.ready.len() >= AHEAD {
            state = stage.wait(state, Duration::from_millis(100));
            drop(state);
            continue;
        }
        drop(state);
        let next = sound.next();
        stage.change(|state| {
            if state.take == take {
                match next {
                    Some(frame) => state.sound.ready.push_back(frame),
                    None => state.sound.over = true,
                }
            }
        });
    }
}
