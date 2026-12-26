//! What a voice message is sent as: Opus in an Ogg file, which every phone and browser can play, too.

use std::io::Cursor;

use hub_call::opus::{Decoder, Encoder};
use hub_sound::{FRAME, Frame, RATE, SILENCE, Wanted};
use ogg::{PacketReader, PacketWriter, writing::PacketWriteEndInfo};

/// Pieces of 10 ms in one packet.
const PIECES: usize = 2;
/// How many samples the encoder is behind. Whoever plays the file leaves them out.
const BEHIND: u16 = 312;
/// A decoder needs this many packets to find into the sound when it begins somewhere in the middle.
const RUN_UP: usize = 4;
/// The longest sound of one packet, 120 ms.
const LONGEST: usize = RATE * 120 / 1000;
/// Packets for each page of the file, a second of sound.
const PAGE: usize = 50;

/// Compresses while somebody still speaks, so that nothing has to be kept but the packets.
pub struct Writer {
    encoder: Encoder,
    waiting: Vec<f32>,
    packets: Vec<Vec<u8>>,
    pieces: usize,
}

impl Writer {
    pub fn new(wanted: Wanted) -> hub_call::Result<Self> {
        let mut encoder = Encoder::new(wanted, 1)?;
        encoder.set_bits(if wanted == Wanted::Voices { 32_000 } else { 96_000 })?;
        Ok(Self { encoder, waiting: Vec::new(), packets: Vec::new(), pieces: 0 })
    }

    pub fn push(&mut self, piece: &Frame) -> hub_call::Result<()> {
        self.pieces += 1;
        self.add(piece)
    }

    fn add(&mut self, piece: &Frame) -> hub_call::Result<()> {
        self.waiting.extend_from_slice(piece);
        if self.waiting.len() == PIECES * FRAME {
            self.packets.push(self.encoder.encode(&self.waiting)?);
            self.waiting.clear();
        }
        Ok(())
    }

    /// The whole file.
    pub fn finish(mut self) -> Option<Vec<u8>> {
        // The last words are still in the encoder, and come out with what follows them.
        let more = PIECES + self.pieces % PIECES;
        (0..more).try_for_each(|_| self.add(&SILENCE)).ok()?;
        let end = (self.pieces * FRAME) as u64 + u64::from(BEHIND);
        let mut head = b"OpusHead".to_vec();
        // The version, and one channel.
        head.extend([1, 1]);
        head.extend(BEHIND.to_le_bytes());
        head.extend((RATE as u32).to_le_bytes());
        // As loud as it is, and the usual order of channels.
        head.extend([0, 0, 0]);
        const BY: &[u8] = b"Private Home Hub";
        let mut tags = b"OpusTags".to_vec();
        tags.extend((BY.len() as u32).to_le_bytes());
        tags.extend(BY);
        tags.extend(0_u32.to_le_bytes());
        let mut file = Vec::new();
        let mut writer = PacketWriter::new(&mut file);
        // Tells streams in one file apart, and there is only one.
        const STREAM: u32 = 1;
        writer.write_packet(head, STREAM, PacketWriteEndInfo::EndPage, 0).ok()?;
        writer.write_packet(tags, STREAM, PacketWriteEndInfo::EndPage, 0).ok()?;
        let last = self.packets.len().checked_sub(1)?;
        for (index, packet) in self.packets.into_iter().enumerate() {
            let is_full = (index + 1).is_multiple_of(PAGE);
            let info = match index {
                _ if index == last => PacketWriteEndInfo::EndStream,
                _ if is_full => PacketWriteEndInfo::EndPage,
                _ => PacketWriteEndInfo::NormalPacket,
            };
            let so_far = ((index + 1) * PIECES * FRAME) as u64;
            writer.write_packet(packet, STREAM, info, so_far.min(end)).ok()?;
        }
        Some(file)
    }
}

/// A voice message, or another file with Opus in it, such as one from WhatsApp. It stays compressed until it is heard.
pub struct VoiceFile {
    /// Each with where its sound begins, in samples.
    packets: Vec<(usize, Vec<u8>)>,
    behind: usize,
    samples: usize,
}

impl VoiceFile {
    /// `None` for anything else.
    pub fn open(file: Vec<u8>) -> Option<Self> {
        let mut reader = PacketReader::new(Cursor::new(file));
        let head = reader.read_packet().ok()??.data;
        if !head.starts_with(b"OpusHead") {
            return None;
        }
        let behind = usize::from(u16::from_le_bytes([*head.get(10)?, *head.get(11)?]));
        // What it is called, by whom.
        reader.read_packet().ok()??;
        let (mut packets, mut so_far, mut end) = (Vec::new(), 0, 0);
        // Whatever comes before something that is broken can still be heard.
        while let Ok(Some(packet)) = reader.read_packet() {
            let Ok(length) = Decoder::length(&packet.data) else { continue };
            end = packet.absgp_page() as usize;
            packets.push((so_far, packet.data));
            so_far += length;
        }
        let samples = end.min(so_far).checked_sub(behind).filter(|samples| *samples > 0)?;
        Some(Self { packets, behind, samples })
    }

    pub fn seconds(&self) -> f32 {
        self.samples as f32 / RATE as f32
    }

    /// Its sound from there on, in seconds.
    pub fn from(&self, seconds: f32) -> hub_call::Result<Pieces<'_>> {
        let at = ((seconds.max(0.) * RATE as f32) as usize).min(self.samples) + self.behind;
        let packet = self.packets.partition_point(|(begin, _)| *begin <= at).saturating_sub(1);
        let packet = packet.saturating_sub(RUN_UP);
        let begin = self.packets.get(packet).map_or(at, |(begin, _)| *begin);
        Ok(Pieces {
            decoder: Decoder::new(1)?,
            packets: &self.packets[packet..],
            waiting: Vec::new(),
            skip: at - begin,
            left: self.samples + self.behind - at,
        })
    }
}

/// The sound of a [`VoiceFile`], 10 ms at a time.
pub struct Pieces<'a> {
    decoder: Decoder,
    packets: &'a [(usize, Vec<u8>)],
    waiting: Vec<f32>,
    skip: usize,
    left: usize,
}

impl Iterator for Pieces<'_> {
    type Item = Frame;

    fn next(&mut self) -> Option<Frame> {
        while self.waiting.len() < FRAME
            && let Some(((_, packet), rest)) = self.packets.split_first()
        {
            self.packets = rest;
            let mut sound = [0_i16; LONGEST];
            let count = self.decoder.decode(packet, &mut sound).unwrap_or_default();
            let new = &sound[self.skip.min(count)..count];
            self.skip -= self.skip.min(count);
            let new = &new[..new.len().min(self.left)];
            self.left -= new.len();
            self.waiting.extend(new.iter().map(|sample| f32::from(*sample) / 32768.));
        }
        if self.waiting.is_empty() {
            return None;
        }
        let mut piece = SILENCE;
        let count = self.waiting.len().min(FRAME);
        piece[..count].copy_from_slice(&self.waiting[..count]);
        self.waiting.drain(..count);
        Some(piece)
    }
}

/// The same sound in less time, at the same pitch. It leaves out short parts and joins the rest where both sides look
/// alike (WSOLA).
pub struct Faster<I> {
    sound: I,
    speed: f32,
    waiting: Vec<f32>,
    /// Where the next part should come from, in what is waiting.
    at: f32,
    /// How the last part would have gone on.
    goes_on: usize,
    fades: Frame,
}

/// How far to look for a place that fits, in both directions.
const LOOK: usize = FRAME / 2;

impl<I: Iterator<Item = Frame>> Faster<I> {
    pub fn new(sound: I, speed: f32) -> Self {
        Self { sound, speed: speed.max(1.), waiting: Vec::new(), at: LOOK as f32, goes_on: LOOK, fades: SILENCE }
    }

    /// Where the sound is most like what would have come next.
    fn best(&self) -> usize {
        let next = &self.waiting[self.goes_on..self.goes_on + FRAME];
        let around = self.at as usize - LOOK..=self.at as usize + LOOK;
        let alike = |place: &usize| {
            let there = &self.waiting[*place..*place + FRAME];
            // Every third sample is enough to compare them.
            let pairs = || there.iter().zip(next).step_by(3);
            let (both, power) = pairs().fold((0., 1e-9), |(both, power), (x, y)| (both + x * y, power + x * x));
            both / f32::sqrt(power)
        };
        around.step_by(2).max_by(|a, b| alike(a).total_cmp(&alike(b))).unwrap_or(self.at as usize)
    }
}

impl<I: Iterator<Item = Frame>> Iterator for Faster<I> {
    type Item = Frame;

    fn next(&mut self) -> Option<Frame> {
        let needed = (self.at as usize + LOOK).max(self.goes_on) + 2 * FRAME;
        while self.waiting.len() < needed {
            self.waiting.extend_from_slice(&self.sound.next()?);
        }
        let place = self.best();
        let mut piece = SILENCE;
        for (n, out) in piece.iter_mut().enumerate() {
            let rises = 0.5 - 0.5 * (std::f32::consts::PI * (n as f32 + 0.5) / FRAME as f32).cos();
            *out = self.fades[n] + rises * self.waiting[place + n];
            self.fades[n] = (1. - rises) * self.waiting[place + FRAME + n];
        }
        self.goes_on = place + FRAME;
        self.at += FRAME as f32 * self.speed;
        let over = self.goes_on.min(self.at as usize - LOOK);
        self.waiting.drain(..over);
        self.goes_on -= over;
        self.at -= over as f32;
        Some(piece)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::made_up;

    /// How often it goes from below to above, for each second.
    fn pitch(sound: &[f32]) -> f32 {
        let crossings = sound.windows(2).filter(|pair| pair[0] < 0. && pair[1] >= 0.).count();
        crossings as f32 * RATE as f32 / sound.len() as f32
    }

    /// A tone that changes a little, 10 ms at a time.
    fn hum(piece: usize) -> Frame {
        std::array::from_fn(|n| {
            let time = (piece * FRAME + n) as f32 / RATE as f32;
            (time * 200. * std::f32::consts::TAU).sin() * 0.3
        })
    }

    #[test]
    fn what_was_said_is_what_is_heard() {
        let mut writer = Writer::new(Wanted::Voices).unwrap();
        (0..251).for_each(|piece| writer.push(&hum(piece)).unwrap());
        let file = writer.finish().unwrap();
        assert!(file.len() < 13_000, "{}", file.len());
        let file = VoiceFile::open(file).unwrap();
        assert_eq!(file.seconds(), 2.51);
        let all: Vec<Frame> = file.from(0.).unwrap().collect();
        assert_eq!(all.len(), 251);
        assert!((pitch(&all.as_flattened()[RATE / 4..]) - 200.).abs() < 2.);
        // From the middle on it is the same, down to where the waves are.
        let rest: Vec<Frame> = file.from(1.5).unwrap().collect();
        assert_eq!(rest.len(), 101);
        let apart = |(x, y): (&f32, &f32)| (x - y).abs();
        let most = rest.as_flattened().iter().zip(all[150..].as_flattened()).skip(FRAME).map(apart).fold(0., f32::max);
        assert!(most < 0.05, "{most}");
        assert_eq!(file.from(9.).unwrap().count(), 0);
    }

    #[test]
    fn faster_keeps_the_pitch() {
        for speed in [1.5, 2.] {
            let fast: Vec<Frame> = Faster::new((0..300).map(hum), speed).collect();
            let expected = 300. / speed;
            assert!((fast.len() as f32 - expected).abs() < 6., "{speed}: {}", fast.len());
            let sound = &fast.as_flattened()[FRAME..];
            assert!((pitch(sound) - 200.).abs() < 4., "{speed}: {}", pitch(sound));
            // It is as loud as before, so nothing cancels out where parts meet.
            let loudness = (sound.iter().map(|x| x * x).sum::<f32>() / sound.len() as f32).sqrt();
            assert!((loudness - 0.3 / 2_f32.sqrt()).abs() < 0.02, "{speed}: {loudness}");
        }
    }

    #[test]
    fn other_files_are_none() {
        assert!(VoiceFile::open(b"nothing at all".to_vec()).is_none());
        let mut writer = Writer::new(Wanted::Everything).unwrap();
        (0..80).for_each(|piece| writer.push(&made_up(piece)).unwrap());
        let mut file = writer.finish().unwrap();
        file.truncate(file.len() * 2 / 3);
        // Half of a file is no reason to fall over.
        _ = VoiceFile::open(file).map(|file| file.from(0.).unwrap().count());
    }
}
