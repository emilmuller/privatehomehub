//! Takes the sound out of videos, and plays that of short ones.

use std::{
    collections::VecDeque,
    io::{self, Cursor, Read, Seek, SeekFrom},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use hub_audio::{Pieces, Speakers};
use hub_media::Sample;
use hub_sound::{Frame, RATE};
use symphonia::core::{
    codecs::audio::AudioDecoder,
    formats::probe::Hint,
    io::{MediaSource, MediaSourceStream},
    packet::Packet,
    units::{Duration as Length, Timestamp},
};

/// A sound that is ready to be heard. Cheap to clone.
#[derive(Clone)]
pub struct Soundtrack(Arc<[Frame]>);

/// It is heard until this is dropped.
pub struct Playing(#[expect(dead_code, reason = "closes when it is dropped")] mpsc::Sender<()>);

/// The sound of a video of any length, piece by piece, read when it is needed.
pub struct Sound<R> {
    video: R,
    samples: Vec<Sample>,
    next: usize,
    track: u32,
    decoder: Box<dyn AudioDecoder>,
    /// Is there from the first sound on. That says how many channels there really are.
    pieces: Option<Pieces>,
    ready: VecDeque<Frame>,
    some: Vec<f32>,
    /// Everything before this moment is left out, in seconds.
    from: f64,
}

/// A file or something like it.
struct Whole<R>(R, u64);

impl<R: Read> Read for Whole<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        self.0.read(to)
    }
}

impl<R: Seek> Seek for Whole<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

impl<R: Read + Seek + Send + Sync> MediaSource for Whole<R> {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.1)
    }
}

impl<R: Read + Seek + Send + Sync + 'static> Sound<R> {
    /// `video` gives the same video every time, from its start. `None` if there is no sound in it that we understand.
    pub fn open(video: impl Fn() -> R, len: u64) -> Option<Self> {
        let mut sounds = hub_media::sounds(video()).ok()?;
        let stream = MediaSourceStream::new(Box::new(Whole(video(), len)), Default::default());
        let about = symphonia::default::get_probe().probe(
            Hint::new().with_extension("mp4"),
            stream,
            Default::default(),
            Default::default(),
        );
        let about = about.inspect_err(|error| tracing::debug!(%error, "a video without a sound")).ok()?;
        let (track, decoder) = about.tracks().iter().find_map(|track| {
            let about = track.codec_params.as_ref()?.audio()?;
            let decoder = symphonia::default::get_codecs().make_audio_decoder(about, &Default::default());
            Some((track.id, decoder.ok()?))
        })?;
        let samples = sounds.iter_mut().find(|(id, _)| *id == track).map(|(_, samples)| std::mem::take(samples))?;
        let (pieces, ready, some) = (None, VecDeque::new(), Vec::new());
        Some(Self { video: video(), samples, next: 0, track, decoder, pieces, ready, some, from: 0. })
    }

    /// Goes on from another moment.
    pub fn go_to(&mut self, at: Duration) {
        /// Decoders need what comes before a moment to get it right.
        const BEFORE: usize = 2;
        self.ready.clear();
        // What waited for more to become a piece must not be heard at another place.
        self.pieces = None;
        self.from = at.as_secs_f64();
        self.next = self.samples.partition_point(|sample| sample.at <= self.from).saturating_sub(1 + BEFORE);
        self.decoder.reset();
    }

    /// Decodes the next bit. `None` at the end.
    fn more(&mut self) -> Option<()> {
        let sample = *self.samples.get(self.next)?;
        self.next += 1;
        let mut data = vec![0; sample.size];
        let read = self.video.seek(SeekFrom::Start(sample.from)).and_then(|_| self.video.read_exact(&mut data));
        read.inspect_err(|error| tracing::debug!(%error, "a sound breaks off")).ok()?;
        let packet = Packet::new(self.track, Timestamp::new(0), Length::new(0), data);
        // Broken parts are left out.
        let Ok(sound) = self.decoder.decode(&packet) else { return Some(()) };
        let (rate, channels) = (sound.spec().rate(), sound.spec().channels().count());
        if self.pieces.is_none() {
            self.pieces = Some(Pieces::new(rate, channels as u16).ok()?);
        }
        sound.copy_to_vec_interleaved(&mut self.some);
        let early = ((self.from - sample.at).max(0.) * f64::from(rate)) as usize * channels;
        let wanted = self.some.get(early..).unwrap_or_default();
        self.pieces.as_mut()?.push(wanted, |frame| self.ready.push_back(frame));
        Some(())
    }
}

impl<R: Read + Seek + Send + Sync + 'static> Iterator for Sound<R> {
    type Item = Frame;

    fn next(&mut self) -> Option<Frame> {
        while self.ready.is_empty() {
            self.more()?;
        }
        self.ready.pop_front()
    }
}

impl Soundtrack {
    /// Takes the sound out of a video. `None` if it has none that we understand.
    pub fn of(video: Vec<u8>) -> Option<Self> {
        let len = video.len() as u64;
        let video: Arc<[u8]> = video.into();
        let frames: Vec<Frame> = Sound::open(|| Cursor::new(video.clone()), len)?.collect();
        (!frames.is_empty()).then(|| Self(frames.into()))
    }

    pub fn seconds(&self) -> f64 {
        self.0.as_flattened().len() as f64 / RATE as f64
    }

    pub fn play(&self) -> Playing {
        let (playing, stop) = mpsc::channel();
        let sound = self.clone();
        // Opening the speakers can take a moment.
        let thread = thread::Builder::new().name("soundtrack".into()).spawn(move || {
            if let Err(error) = sound.heard(&stop) {
                tracing::warn!(%error, "a sound cannot be played");
            }
        });
        if let Err(error) = thread {
            tracing::warn!(%error, "a sound cannot be played");
        }
        Playing(playing)
    }

    fn heard(&self, stop: &mpsc::Receiver<()>) -> hub_audio::Result<()> {
        const PAUSE: Duration = Duration::from_millis(50);
        let speakers = Speakers::open(None)?;
        let mut player = speakers.player();
        let mut left = &self.0[..];
        while !speakers.is_broken() {
            while let Some((next, rest)) = left.split_first()
                && player.play(next)
            {
                left = rest;
            }
            let is_over = left.is_empty() && player.waiting().is_zero();
            let is_wanted = stop.recv_timeout(PAUSE) == Err(mpsc::RecvTimeoutError::Timeout);
            if is_over || !is_wanted {
                break;
            }
        }
        // It fades out in the last moment that the speakers are open.
        drop(player);
        thread::sleep(PAUSE);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sound_of_a_video() {
        let sound = Soundtrack::of(include_bytes!("../tests/beep.mov").to_vec()).unwrap();
        assert!((sound.seconds() - 0.5).abs() < 0.1, "{}", sound.seconds());
        // A tone, and not noise or silence.
        let samples = sound.0.as_flattened();
        let loud = samples.iter().fold(0_f32, |most, sample| most.max(sample.abs()));
        assert!((0.05..=1.).contains(&loud), "{loud}");
        let middle = &samples[samples.len() / 4..samples.len() / 4 + RATE / 5];
        let crossings = middle.windows(2).filter(|pair| pair[0] < 0. && pair[1] >= 0.).count();
        assert!(crossings.abs_diff(440 / 5) <= 1, "{crossings}");
        assert!(Soundtrack::of(b"nothing at all".to_vec()).is_none());
    }

    /// Pictures lie between the pieces of sound in most videos.
    #[test]
    fn it_is_whole_and_goes_anywhere() {
        let video = include_bytes!("../tests/long.mp4");
        let mut sound = Sound::open(|| Cursor::new(video), video.len() as u64).unwrap();
        let all = sound.by_ref().count();
        assert!(all.abs_diff(300) <= 6, "{all}");
        sound.go_to(Duration::from_secs(2));
        let rest: Vec<Frame> = sound.by_ref().collect();
        assert!(rest.len().abs_diff(100) <= 6, "{}", rest.len());
        // It gets loud at two and a half seconds.
        let loud = rest.iter().position(|frame| frame.iter().any(|sample| sample.abs() > 0.2)).unwrap();
        assert!(loud.abs_diff(50) <= 5, "{loud}");
    }
}
