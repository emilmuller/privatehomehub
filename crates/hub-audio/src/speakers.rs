//! Plays sound from several places at once.

use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread::Thread,
    time::Duration,
};

use cpal::{
    BufferSize, SampleFormat, Stream, StreamConfig,
    traits::{DeviceTrait, StreamTrait},
};
use hub_sound::{FRAME, Frame, RATE, Stereo};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::{Result, device};

/// What goes to the left and to the right.
type Both = [f32; 2];

/// The most that can wait in one player. Whoever has more to say, such as an assistant, keeps it until there is room.
const MOST: usize = RATE / 2;

struct Voice {
    sound: Consumer<Both>,
    shared: Arc<Shared>,
    /// How loud it is at this moment, on its way to how loud it should be.
    loudness: f32,
}

#[derive(Default)]
struct Shared {
    /// As the bits of an f32.
    loudness: AtomicU32,
    played: AtomicU64,
    stopped: AtomicBool,
}

/// One thing that plays, such as a person in a call. Falls silent when it is dropped.
pub struct Player {
    sound: Producer<Both>,
    shared: Arc<Shared>,
}

impl Player {
    /// Adds sound behind what is waiting already. Returns false if there is no room for it.
    pub fn play(&mut self, sound: &Frame) -> bool {
        self.play_stereo(&sound.map(|x| [x, x]))
    }

    pub fn play_stereo(&mut self, sound: &Stereo) -> bool {
        self.sound.push_entire_slice(sound).is_ok()
    }

    /// How much is waiting to be played.
    pub fn waiting(&self) -> Duration {
        samples((MOST - self.sound.slots()) as u64)
    }

    /// How much was played so far.
    pub fn played(&self) -> Duration {
        samples(self.shared.played.load(Relaxed))
    }

    /// From 0 to 1. Changes over a fiftieth of a second, so that nothing clicks.
    pub fn set_loudness(&self, loudness: f32) {
        self.shared.loudness.store(loudness.to_bits(), Relaxed);
    }

    /// Falls silent at once and tells how much was really played. The rest is thrown away.
    pub fn stop(self) -> Duration {
        self.played()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Relaxed);
    }
}

fn samples(count: u64) -> Duration {
    Duration::from_nanos(count * 1_000_000_000 / RATE as u64)
}

pub struct Speakers {
    _stream: Stream,
    voices: mpsc::Sender<Voice>,
    broken: Arc<AtomicBool>,
    waker: Arc<Mutex<Option<Thread>>>,
    /// Which ones they are.
    pub id: Option<String>,
}

impl Speakers {
    /// Opens the speakers with this id, or those the person uses for everything else.
    pub fn open(id: Option<&str>) -> Result<Self> {
        let speakers = device(id, false)?;
        let id = speakers.id().ok().map(|id| id.to_string());
        let channels = speakers.default_output_config()?.channels();
        let config = StreamConfig { channels, sample_rate: RATE as u32, buffer_size: BufferSize::Default };
        let (voices, new) = mpsc::channel::<Voice>();
        let broken = Arc::new(AtomicBool::new(false));
        let waker: Arc<Mutex<Option<Thread>>> = Arc::default();
        let mut mixer = Mixer { new, voices: Vec::new() };
        let play = {
            let waker = waker.clone();
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                mixer.mix(out, usize::from(channels));
                // Never waits. If somebody holds it, they are awake anyway.
                if let Some(thread) = waker.try_lock().ok().as_deref().and_then(Option::as_ref) {
                    thread.unpark();
                }
            }
        };
        let failed = {
            let broken = broken.clone();
            move |error: cpal::Error| crate::failed(&broken, &error)
        };
        debug_assert_eq!(SampleFormat::F32.sample_size(), size_of::<f32>());
        let stream = speakers.build_output_stream(config, play, failed, None)?;
        stream.play()?;
        Ok(Self { _stream: stream, voices, broken, waker, id })
    }

    pub fn player(&self) -> Player {
        let (sound, waiting) = RingBuffer::new(MOST);
        let shared = Arc::new(Shared { loudness: 1_f32.to_bits().into(), ..Shared::default() });
        // Only fails when the speakers are gone, and then nothing plays anyway.
        _ = self.voices.send(Voice { sound: waiting, shared: shared.clone(), loudness: 1. });
        Player { sound, shared }
    }

    /// This thread is woken whenever sound was played, to bring more.
    pub fn wake(&self, thread: Thread) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(thread);
    }

    /// Somebody pulled the plug. Open other ones.
    pub fn is_broken(&self) -> bool {
        self.broken.load(Relaxed)
    }
}

struct Mixer {
    new: mpsc::Receiver<Voice>,
    voices: Vec<Voice>,
}

impl Mixer {
    /// Runs on a thread that must never wait, so it takes no locks.
    fn mix(&mut self, out: &mut [f32], channels: usize) {
        self.voices.extend(self.new.try_iter());
        out.fill(0.);
        self.voices.retain_mut(|voice| {
            let wanted = f32::from_bits(voice.shared.loudness.load(Relaxed));
            let is_stopped = voice.shared.stopped.load(Relaxed);
            let wanted = if is_stopped { 0. } else { wanted };
            let step = 1. / (2 * FRAME) as f32;
            let mut played = 0;
            for all in out.chunks_exact_mut(channels) {
                let Ok(sound) = voice.sound.pop() else { break };
                voice.loudness += (wanted - voice.loudness).clamp(-step, step);
                let [left, right] = sound.map(|x| x * voice.loudness);
                for (n, x) in all.iter_mut().enumerate() {
                    *x += match n {
                        // In the middle, or for everything there is.
                        _ if channels == 1 => f32::midpoint(left, right),
                        2 | 3 if channels > 4 => f32::midpoint(left, right),
                        _ if n % 2 == 0 => left,
                        _ => right,
                    };
                }
                played += 1;
            }
            if !is_stopped {
                voice.shared.played.fetch_add(played, Relaxed);
            }
            // Fades out before it goes.
            !is_stopped || (voice.loudness > 0. && played > 0)
        });
        // Several people can be louder together than the speakers can play. Bends the peaks instead of cutting them.
        out.iter_mut().filter(|x| x.abs() > KNEE).for_each(|x| {
            let over = (x.abs() - KNEE) / (1. - KNEE);
            *x = x.signum() * (KNEE + (1. - KNEE) * over.tanh());
        });
    }
}

const KNEE: f32 = 0.8;

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer() -> (Mixer, impl Fn() -> Player) {
        let (voices, new) = mpsc::channel();
        let player = move || {
            let (sound, waiting) = RingBuffer::new(MOST);
            let shared = Arc::new(Shared { loudness: 1_f32.to_bits().into(), ..Shared::default() });
            voices.send(Voice { sound: waiting, shared: shared.clone(), loudness: 1. }).unwrap();
            Player { sound, shared }
        };
        (Mixer { new, voices: Vec::new() }, player)
    }

    #[test]
    fn mixes_ducks_and_counts() {
        let (mut mixer, player) = mixer();
        let (mut one, mut other) = (player(), player());
        for _ in 0..10 {
            assert!(one.play(&[0.2; FRAME]) && other.play(&[0.1; FRAME]));
        }
        let mut out = [0.; 2 * FRAME];
        mixer.mix(&mut out, 2);
        assert!(out.iter().all(|x| (x - 0.3).abs() < 1e-6));
        one.set_loudness(0.5);
        (0..3).for_each(|_| mixer.mix(&mut out, 2));
        assert!(out.iter().all(|x| (x - 0.2).abs() < 1e-3));
        assert_eq!((one.waiting(), one.played()), (Duration::from_millis(60), Duration::from_millis(40)));

        assert_eq!(one.stop(), Duration::from_millis(40));
        (0..2).for_each(|_| mixer.mix(&mut out, 2));
        mixer.mix(&mut out, 2);
        assert!(out.iter().all(|x| (x - 0.1).abs() < 1e-6) && mixer.voices.len() == 1);
    }

    #[test]
    fn a_film_stays_on_its_sides() {
        for (channels, expected) in [(1, &[0.2][..]), (2, &[0.3, 0.1]), (6, &[0.3, 0.1, 0.2, 0.2, 0.3, 0.1])] {
            let (mut mixer, player) = mixer();
            let mut film = player();
            assert!(film.play_stereo(&[[0.3, 0.1]; FRAME]));
            let mut out = vec![0.; channels * FRAME];
            mixer.mix(&mut out, channels);
            assert!(out.chunks(channels).all(|all| all.iter().zip(expected).all(|(x, y)| (x - y).abs() < 1e-6)));
        }
    }

    #[test]
    fn many_people_at_once_do_not_crackle() {
        let (mut mixer, player) = mixer();
        let mut players: Vec<_> = (0..5).map(|_| player()).collect();
        players.iter_mut().for_each(|player| assert!(player.play(&[0.5; FRAME])));
        let mut out = [0.; FRAME];
        mixer.mix(&mut out, 1);
        assert!(out.iter().all(|x| *x > KNEE && *x <= 1.));
    }
}
