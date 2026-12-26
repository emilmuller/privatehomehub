//! What all threads of a player know together.

use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};

use hub_media::{Film, Shot};
use hub_sound::Frame;

use crate::{Status, lines::Lines, player::lock};

/// How much memory pictures may take that wait to be shown.
const ROOM: usize = 200 << 20;
/// How much has to be ready before it begins, and before it goes on after it had to wait.
const START: f64 = 0.15;
const RESUME: f64 = 0.8;
/// How late pictures may be before the sound waits for them.
const LATE: f64 = 0.3;
/// While somebody drags, a new place counts once there was a picture of the one before, or after this time.
const DRAG: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Stage {
    state: Mutex<State>,
    changed: Condvar,
    film: OnceLock<Film>,
}

pub struct State {
    pub stopped: bool,
    pub refused: bool,
    pub graphics: bool,
    pub playing: bool,
    pub ended: bool,
    pub loudness: f32,
    clock: Clock,
    /// Goes up whenever it goes to another moment. Work for an older one is worth nothing.
    pub take: u64,
    /// Where somebody wants to go.
    next: Option<f64>,
    went: Instant,
    /// It ran out of pictures or sound.
    dry: bool,
    parts: BTreeMap<usize, Progress>,
    /// By when they are shown, in millionths of a second.
    shots: BTreeMap<u64, Arc<Shot>>,
    pub sound: SoundState,
}

pub struct SoundState {
    pub ready: VecDeque<Frame>,
    /// Nothing comes after what is ready, or there is no sound at all.
    pub over: bool,
}

enum Clock {
    Still(f64),
    /// It was at the first number at that moment.
    Runs(f64, Instant),
}

/// How far a part is decoded.
struct Progress {
    until: f64,
    done: bool,
}

/// A part that somebody should decode.
pub struct Job {
    pub part: usize,
    pub take: u64,
    /// Nothing before this is needed.
    pub from: f64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            stopped: false,
            refused: false,
            graphics: false,
            playing: false,
            ended: false,
            loudness: 1.,
            clock: Clock::Still(0.),
            take: 0,
            next: None,
            went: Instant::now(),
            dry: false,
            parts: BTreeMap::new(),
            shots: BTreeMap::new(),
            sound: SoundState { ready: VecDeque::new(), over: false },
        }
    }
}

impl State {
    pub fn now(&self) -> f64 {
        match self.clock {
            Clock::Still(at) => at,
            Clock::Runs(at, since) => at + since.elapsed().as_secs_f64(),
        }
    }

    pub fn runs(&self) -> bool {
        matches!(self.clock, Clock::Runs(..))
    }

    /// Brings the clock closer to where the sound is. Small steps are not seen.
    pub fn follow_sound(&mut self, heard: f64) {
        if self.runs() {
            let now = self.now();
            let away = heard - now;
            let step = if away.abs() > 0.1 { away } else { away * 0.05 };
            self.clock = Clock::Runs(now + step, Instant::now());
        }
    }

    /// Has it wait at a moment until there is something to hear.
    pub fn hold(&mut self, at: f64) {
        if self.runs() {
            self.clock = Clock::Runs(at, Instant::now());
        }
    }

    fn halt(&mut self) {
        self.clock = Clock::Still(self.now());
    }

    /// Has it wait until there is enough again.
    pub fn run_dry(&mut self) {
        self.halt();
        self.dry = true;
    }

    /// Up to where there is a picture for every moment from `at` on.
    fn decoded(&self, film: &Film, at: f64) -> f64 {
        let mut until = at;
        for part in film.part_at(at)..film.parts().len() {
            match self.parts.get(&part) {
                Some(progress) if progress.done => {
                    until = film.parts().get(part + 1).map_or(film.seconds(), |next| next.from).max(until);
                }
                Some(progress) => return until.max(progress.until.min(film.seconds())),
                None => return until,
            }
        }
        until.max(film.seconds())
    }

    /// Whether the picture of this moment is there.
    fn is_there(&self, film: &Film, at: f64) -> bool {
        match self.parts.get(&film.part_at(at)) {
            Some(progress) => progress.done || progress.until > at,
            None => false,
        }
    }

    /// Whether it can go on from here for a while.
    fn is_ready(&self, film: &Film) -> bool {
        let at = self.now();
        let enough = if self.dry { RESUME.min(self.ahead(film) * 0.8) } else { START };
        let sound = self.sound.over || self.sound.ready.len() as f64 / 100. >= enough.min(0.5);
        let end = film.seconds() - 0.05;
        sound && self.is_there(film, at.min(end)) && self.decoded(film, at) >= (at + enough).min(end)
    }

    /// How far ahead pictures are decoded.
    fn ahead(&self, film: &Film) -> f64 {
        let Some((_, shot)) = self.shots.first_key_value() else { return 1. };
        let samples: usize = film.parts().iter().map(|part| part.samples.len()).sum();
        let pace = samples as f64 / film.seconds().max(0.1);
        (ROOM as f64 / (shot.bytes().max(1) as f64 * pace)).clamp(0.6, 5.)
    }
}

fn key(at: f64) -> u64 {
    (at.max(0.) * 1e6) as u64
}

impl Stage {
    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let done = change(&mut self.state());
        self.changed.notify_all();
        done
    }

    /// Waits until something changes, but not for long.
    pub fn wait<'a>(&self, state: MutexGuard<'a, State>, most: Duration) -> MutexGuard<'a, State> {
        self.changed.wait_timeout(state, most).unwrap_or_else(|broken| broken.into_inner()).0
    }

    pub fn film(&self) -> Option<&Film> {
        self.film.get()
    }

    pub fn opened(&self, film: Film) -> &Film {
        let film = self.film.get_or_init(|| film);
        self.changed.notify_all();
        film
    }

    pub fn stop(&self) {
        self.change(|state| state.stopped = true);
    }

    pub fn play(&self) {
        self.change(|state| {
            if state.ended {
                state.next = Some(0.);
            }
            (state.playing, state.dry) = (true, false);
        });
    }

    pub fn pause(&self) {
        self.change(|state| {
            state.playing = false;
            state.halt();
        });
    }

    pub fn go_to(&self, at: f64) {
        self.change(|state| state.next = Some(at.max(0.)));
    }

    pub fn status(&self, lines: &Lines) -> Status {
        let film = self.film();
        let state = self.state();
        let seconds = film.map_or(0., Film::seconds);
        let mut at = state.next.unwrap_or_else(|| state.now());
        if film.is_some() {
            at = at.min(seconds);
        }
        Status {
            at,
            seconds,
            loaded: film.map_or(0., |film| loaded(film, lines.loaded(), at)),
            playing: state.playing,
            waiting: !state.refused && (film.is_none() || state.playing && !state.runs()),
            ended: state.ended,
            graphics: state.graphics,
            refused: state.refused,
            trouble: lines.trouble(),
        }
    }

    /// Lets time go by, or has it wait. Called again and again by the thread that also plays the sound.
    pub fn direct(&self, state: &mut State) {
        let Some(film) = self.film() else { return };
        if let Some(to) = state.next
            && (state.went.elapsed() > DRAG || state.is_there(film, state.now()))
        {
            let to = to.min(film.seconds());
            state.next = None;
            state.went = Instant::now();
            state.take += 1;
            state.clock = Clock::Still(to);
            (state.ended, state.dry) = (false, false);
            state.parts.clear();
            state.shots.clear();
            state.sound = SoundState { ready: VecDeque::new(), over: false };
            self.changed.notify_all();
            return;
        }
        if !state.playing {
            return;
        }
        let now = state.now();
        if now >= film.seconds() {
            (state.playing, state.ended) = (false, true);
            state.clock = Clock::Still(film.seconds());
        } else if !state.runs() {
            if state.is_ready(film) {
                state.clock = Clock::Runs(now, Instant::now());
                state.dry = false;
            }
        } else if !state.is_there(film, now) && !state.is_there(film, now - LATE) {
            state.run_dry();
        }
    }

    /// The next part to decode. Waits until there is one. `None` when everything stops.
    pub fn job(&self) -> Option<Job> {
        let film = self.film()?;
        let mut state = self.state();
        loop {
            if state.stopped {
                return None;
            }
            let now = state.now();
            let until = now + state.ahead(film);
            let first = film.part_at(now);
            let next = (first..film.parts().len()).find(|part| !state.parts.contains_key(part));
            if let Some(part) = next.filter(|part| *part == first || film.parts()[*part].from <= until) {
                state.parts.insert(part, Progress { until: f64::MIN, done: false });
                return Some(Job { part, take: state.take, from: now });
            }
            state = self.wait(state, Duration::from_millis(100));
        }
    }

    /// Whether the rest of a part is still wanted, and whether it has to go faster.
    pub fn goes_on(&self, job: &Job) -> Option<bool> {
        let film = self.film()?;
        let state = self.state();
        let now = state.now();
        let is_over = film.parts().get(job.part + 1).is_some_and(|next| next.from < now);
        if state.stopped || state.take != job.take || is_over {
            return None;
        }
        let until = state.parts.get(&job.part)?.until;
        let is_current = film.part_at(now) == job.part;
        Some(state.runs() && is_current && until > f64::MIN && until < now + 0.05)
    }

    /// Takes pictures and waits while there are enough. There will be no others before `until`. False if nobody wants
    /// them any more.
    pub fn take(&self, job: &Job, shots: Vec<Shot>, until: f64) -> bool {
        let Some(film) = self.film() else { return false };
        // The next one is only made once the last of these has some room.
        let last = shots.iter().map(|shot| shot.at).fold(f64::MIN, f64::max);
        let is_wanted = |state: &State| !state.stopped && state.take == job.take;
        let mut state = self.state();
        if !is_wanted(&state) {
            return false;
        }
        state.shots.extend(shots.into_iter().map(|shot| (key(shot.at), Arc::new(shot))));
        if let Some(progress) = state.parts.get_mut(&job.part) {
            progress.until = progress.until.max(until);
        }
        self.changed.notify_all();
        while last > state.now() + state.ahead(film) {
            state = self.wait(state, Duration::from_millis(100));
            if !is_wanted(&state) {
                return false;
            }
        }
        true
    }

    pub fn done(&self, job: &Job) {
        self.change(|state| {
            if state.take == job.take
                && let Some(progress) = state.parts.get_mut(&job.part)
            {
                progress.done = true;
            }
        });
    }

    /// Gives a part back, because somebody else has to decode it.
    pub fn give_back(&self, job: &Job) {
        self.change(|state| {
            if state.take == job.take {
                state.parts.remove(&job.part);
            }
        });
    }

    /// What is to be seen now, once it is something else than `last`. `None` when everything stops.
    pub fn shot(&self, last: Option<(u64, u64)>) -> Option<((u64, u64), Arc<Shot>)> {
        let film = self.film()?;
        let mut state = self.state();
        loop {
            if state.stopped {
                return None;
            }
            let now = state.now();
            let mut found = state.shots.range(..=key(now)).next_back().map(|(at, shot)| (*at, shot.clone()));
            // Many videos begin a moment later than at 0.
            if found.is_none() && state.is_there(film, now) {
                found = state.shots.first_key_value().map(|(at, shot)| (*at, shot.clone()));
            }
            // What comes before a moment that is not decoded yet belongs somewhere else, unless it goes on there.
            let found = found.filter(|_| state.runs() || state.is_there(film, now));
            if let Some((at, shot)) = found {
                let rest = state.shots.split_off(&at);
                state.shots = rest;
                if last != Some((state.take, at)) {
                    return Some(((state.take, at), shot));
                }
            }
            let next = state.shots.range(key(now) + 1..).next().map(|(at, _)| Duration::from_micros(at - key(now)));
            let wait = next.filter(|_| state.runs()).unwrap_or(Duration::from_millis(50));
            state = self.wait(state, wait.min(Duration::from_millis(50)));
        }
    }
}

/// Up to which moment a video is here, if it is here up to some place in the file.
fn loaded(film: &Film, place: u64, at: f64) -> f64 {
    let here = |part: &hub_media::Part| {
        let Range { start, end } =
            part.samples.first().map_or(0, |it| it.from)..part.samples.last().map_or(0, |it| it.from + it.size as u64);
        (place.saturating_sub(start) as f64 / end.saturating_sub(start).max(1) as f64).min(1.)
    };
    let mut until = at;
    for (n, part) in film.parts().iter().enumerate().skip(film.part_at(at)) {
        let end = film.parts().get(n + 1).map_or(film.seconds(), |next| next.from);
        let share = here(part);
        until = until.max(part.from + (end - part.from) * share);
        if share < 1. {
            break;
        }
    }
    until
}
