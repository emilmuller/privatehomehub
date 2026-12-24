//! A voice on its way through a network that is late, loses things and mixes them up.
//!
//! [`Speaker`] turns sound into packets, [`Listener`] turns packets into sound. The listener holds back as little as
//! the network allows, and stretches or shortens the sound a tiny bit to change that, so nobody hears it happen. That
//! part is NetEQ from WebRTC. Packets that never arrive come back from the ones after them: each can tell the last
//! second again, in very few bits (DRED). What is missing even then is continued by a small network inside of Opus.
//!
//! What a shared screen plays goes the same way, with two channels and as music instead of a voice.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

use hub_sound::{FRAME, Frame, RATE, SILENCE, Stereo, Wanted};
use neteq::{
    AudioFrame, Config, NetEq, RtpHeader, RtpPacketInfo, SdpAudioFormat,
    api::audio_decoder::{AudioDecoder, AudioDecoderFactory, DecodeResult, EncodedAudioFrame, ParseResult, SpeechType},
};

use crate::{
    CallError, Result,
    opus::{Decoder, Encoder, Past},
};

/// How sound is sent, which depends on the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Way {
    /// Bits per second for the sound, with what is sent again.
    pub bits: u32,
    /// The share of packets that gets lost, in percent.
    pub loss: u8,
    /// How much of the past goes along with every packet, in pieces of 10 ms.
    pub past: u8,
    /// How many pieces of 10 ms go into one packet: 1, 2, 4 or 6. Fewer are quicker, more need fewer bits for addresses.
    pub pieces: usize,
}

impl Default for Way {
    fn default() -> Self {
        Self { bits: 64_000, loss: 0, past: 0, pieces: 2 }
    }
}

/// One packet with sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub number: u16,
    /// When it was said, in samples.
    pub time: u32,
    pub data: Vec<u8>,
}

pub struct Speaker {
    encoder: Encoder,
    wanted: Wanted,
    channels: usize,
    way: Way,
    /// How many pieces the packet gets that is being filled.
    pieces: usize,
    waiting: Vec<f32>,
    number: u16,
    time: u32,
}

impl Speaker {
    pub fn new(way: Way) -> Result<Self> {
        Self::with(way, Wanted::default(), 1)
    }

    /// For what a computer plays.
    pub fn stereo(way: Way) -> Result<Self> {
        Self::with(way, Wanted::Everything, 2)
    }

    fn with(way: Way, wanted: Wanted, channels: usize) -> Result<Self> {
        let encoder = Encoder::new(wanted, channels)?;
        let (pieces, waiting) = (way.pieces, Vec::new());
        let mut this = Self { encoder, wanted, channels, way, pieces, waiting, number: 0, time: 0 };
        this.tune(way)?;
        Ok(this)
    }

    /// Notices that nothing was said for a while, if by now so many samples should have been.
    pub fn catch_up(&mut self, samples: u32) {
        let behind = samples.wrapping_sub(self.time) as i32;
        if self.waiting.is_empty() && behind.unsigned_abs() > APART {
            self.time = samples;
        }
    }

    /// Goes on as if this much sound had been said already.
    pub fn after(mut self, samples: u32) -> Self {
        self.time = samples;
        self
    }

    /// Whether voices come through best, or everything there is to hear.
    pub fn want(&mut self, wanted: Wanted) -> Result<()> {
        if wanted != self.wanted {
            (self.encoder, self.wanted) = (Encoder::new(wanted, self.channels)?, wanted);
            self.tune(self.way)?;
        }
        Ok(())
    }

    pub fn wanted(&self) -> Wanted {
        self.wanted
    }

    /// Changes how sound is sent, from the next packet on.
    pub fn tune(&mut self, way: Way) -> Result<()> {
        self.encoder.set_bits(way.bits)?;
        self.encoder.set_loss(way.loss)?;
        self.encoder.set_past(way.past)?;
        self.way = way;
        Ok(())
    }

    /// Takes 10 ms. With two channels, their samples alternate.
    pub fn say(&mut self, sound: &[f32]) -> Result<Option<Packet>> {
        debug_assert_eq!(sound.len(), FRAME * self.channels);
        self.waiting.extend_from_slice(sound);
        if self.waiting.len() < self.pieces * FRAME * self.channels {
            return Ok(None);
        }
        let data = self.encoder.encode(&self.waiting)?;
        let packet = Packet { number: self.number, time: self.time, data };
        self.number = self.number.wrapping_add(1);
        self.time = self.time.wrapping_add((self.waiting.len() / self.channels) as u32);
        self.waiting.clear();
        self.pieces = self.way.pieces;
        Ok(Some(packet))
    }
}

/// Further apart than this, two clocks do not mean the same any more. A tenth of a second, in samples.
const APART: u32 = RATE as u32 / 10;

/// What a listener can tell about how well it goes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Hearing {
    /// How long sound waits here before it is played, in milliseconds.
    pub waits: u32,
    /// The share of sound that had to be made up, from 0 to 1, since the beginning.
    pub made_up: f32,
}

pub struct Listener {
    buffer: NetEq,
    frame: AudioFrame,
    /// How many pieces of 10 ms were played.
    played: i64,
    lateness: Lateness,
}

/// How late packets are, in milliseconds.
///
/// NetEQ holds back as much sound as it takes to have nearly all packets in time, and learns that from the last minute.
/// After a jam on the line, in which everything was late together, that is far too much. So this tells the two apart:
/// what comes late now and then has to be waited for, and what a jam did is forgotten as soon as it is over.
#[derive(Default)]
struct Lateness {
    /// When packets came and how long they took. Only differences mean something. Each is shorter than all after it...
    shortest: VecDeque<(i64, i64)>,
    /// ...and each of these is longer than all after it.
    longest: VecDeque<(i64, i64)>,
    /// What came late lately.
    late: Vec<(i64, i64)>,
    /// Since when everything is late.
    since: Option<i64>,
    jammed: bool,
    most: Option<i64>,
}

/// Later than this is worth a look, in milliseconds.
const LATE: i64 = 60;
/// If everything is late for so long, and so much sound, it is a jam. All in milliseconds.
const STAYS: i64 = 80;
const SOUND: i64 = 80;
/// If everything is as late as this long ago, it is none.
const SAME: i64 = 1000;
/// How long to remember the shortest way, in milliseconds...
const REMEMBERED: i64 = 30_000;
/// ...and what was late. The longer ago it is, the less it counts: to be late in every word is worse than a word that is
/// a little blurred now and then.
const FORGIVEN: i64 = 12_000;
/// A little more is held back than was needed lately.
const SPARE: i64 = 30;

impl Lateness {
    /// Returns the most that should be held back, if anything is known about it.
    fn came(&mut self, now: i64, took: i64, length: i64) -> Option<i64> {
        while self.shortest.pop_back_if(|(_, other)| *other >= took).is_some() {}
        self.shortest.push_back((now, took));
        while self.shortest.pop_front_if(|(at, _)| now > *at + REMEMBERED).is_some() {}
        let usual = self.shortest.front().map_or(took, |(_, usual)| *usual);
        if took - usual >= LATE {
            self.late.push((now, took));
            let since = *self.since.get_or_insert(now);
            self.jammed |= now >= since + STAYS && self.late.len() as i64 * length >= SOUND.max(length * 2);
            if !self.jammed {
                return self.most;
            }
            self.late.retain(|(at, _)| now < at + SAME);
            let times = || self.late.iter().map(|(_, took)| *took);
            let (least, longest) = (times().min().unwrap_or(took), times().max().unwrap_or(took));
            if now < since + SAME || longest - least >= LATE {
                self.most = None;
                return None;
            }
            // Nothing piles up and nothing gets less: the way itself has become longer.
            (self.shortest, self.longest) = ([(now, least)].into(), VecDeque::new());
            return self.came(now, took, length);
        }
        self.since = None;
        let late = std::mem::take(&mut self.late);
        let late = if std::mem::take(&mut self.jammed) { Vec::new() } else { late };
        for (at, took) in late.into_iter().chain([(now, took)]) {
            while self.longest.pop_back_if(|(_, other)| *other <= took).is_some() {}
            self.longest.push_back((at, took));
        }
        while self.longest.pop_front_if(|(at, _)| now >= *at + FORGIVEN).is_some() {}
        let counts = |(at, took): &(i64, i64)| (took - usual).max(0) * (FORGIVEN - (now - at)) / FORGIVEN;
        self.most = self.longest.iter().map(counts).max().map(|longest| longest + length + SPARE);
        self.most
    }
}

/// Any number would do. Both sides only ever use this one.
const OPUS: u8 = 111;

impl Listener {
    pub fn new() -> Self {
        Self::with(1)
    }

    /// For what a computer plays.
    pub fn stereo() -> Self {
        Self::with(2)
    }

    fn with(channels: usize) -> Self {
        let config = Config {
            enable_fast_accelerate: true,
            // Two seconds. More than that is not a conversation.
            max_packets_in_buffer: 200,
            ..Config::default()
        };
        let mut buffer = NetEq::builder(config).decoder_factory(Arc::new(Decoders { channels })).build();
        let known = buffer.register_payload_type(i32::from(OPUS), &SdpAudioFormat::new("opus", RATE as i32, channels));
        debug_assert!(known, "NetEQ takes every kind of sound that has a decoder");
        Self { buffer, frame: AudioFrame::new(), played: 0, lateness: Lateness::default() }
    }

    pub fn arrived(&mut self, packet: &Packet) -> Result<()> {
        let header = RtpHeader {
            marker_bit: false,
            payload_type: OPUS,
            sequence_number: packet.number,
            timestamp: packet.time,
            ssrc: 1,
        };
        let info = RtpPacketInfo::new(&header, None);
        let length = Decoder::length(&packet.data).unwrap_or(FRAME);
        // Sound is played as steadily as a clock. A packet can only leave when the last of its sound was recorded.
        let took = self.played * 10 - (i64::from(packet.time) + length as i64) * 1000 / RATE as i64;
        let most = self.lateness.came(self.played * 10, took, (length * 1000 / RATE) as i64);
        // Zero means that there is no limit.
        self.buffer.set_maximum_delay(most.unwrap_or(0) as i32);
        self.buffer.insert_packet(&header, &packet.data, info).map_err(|error| CallError::Sound(error.to_string()))
    }

    /// The next 10 ms to play. Has to be called whether something arrived or not.
    pub fn hear(&mut self) -> Frame {
        let mut sound = SILENCE;
        self.hear_into(&mut sound);
        sound
    }

    /// The same for one that is [`Listener::stereo`].
    pub fn hear_stereo(&mut self) -> Stereo {
        let mut sound = [[0.; 2]; FRAME];
        self.hear_into(sound.as_flattened_mut());
        sound
    }

    fn hear_into(&mut self, sound: &mut [f32]) {
        self.played += 1;
        match self.buffer.get_audio(&mut self.frame, None) {
            Ok(_) if !self.frame.muted() => {
                sound.iter_mut().zip(self.frame.data()).for_each(|(x, y)| *x = f32::from(*y) / 32768.);
            }
            Ok(_) => {}
            Err(error) => tracing::debug!("A piece of sound could not be played: {error}"),
        }
    }

    pub fn hearing(&self) -> Hearing {
        let all = self.buffer.lifetime_statistics();
        let made_up = all.concealed_samples - all.silent_concealed_samples;
        Hearing {
            waits: self.buffer.filtered_current_delay_ms().max(0) as u32,
            made_up: made_up as f32 / (all.total_samples_received.max(1)) as f32,
        }
    }
}

impl Default for Listener {
    fn default() -> Self {
        Self::new()
    }
}

struct Decoders {
    channels: usize,
}

impl AudioDecoderFactory for Decoders {
    fn make_decoder(&self, _: &SdpAudioFormat) -> Option<Box<dyn AudioDecoder>> {
        let decoder =
            Decoder::new(self.channels).inspect_err(|error| tracing::error!("Sound cannot be played: {error}")).ok()?;
        let channels = self.channels;
        Some(Box::new(OpusVoice { decoder, channels, seen: BTreeMap::new(), newest: None, pasts: BTreeMap::new() }))
    }
}

/// How long the times of packets are remembered, in samples: as long as the past can be.
const MEMORY: i64 = RATE as i64;

/// Opus for NetEQ. When a packet arrives and some before it did not, it also offers those, from the past it carries.
struct OpusVoice {
    decoder: Decoder,
    channels: usize,
    /// When what arrived in the last second begins and ends, counted without ever starting again at zero.
    seen: BTreeMap<i64, i64>,
    newest: Option<i64>,
    /// The pasts that something in the buffer may still need, by the time of the packet they came with.
    pasts: BTreeMap<i64, Past>,
}

/// A packet, or a piece of the past of one.
enum Offer {
    Packet { data: Vec<u8>, length: usize },
    Past { of: i64, before: usize, length: usize },
}

impl EncodedAudioFrame for Offer {
    fn duration(&self) -> usize {
        match self {
            Self::Packet { length, .. } | Self::Past { length, .. } => *length,
        }
    }

    fn decode(&self, decoder: &mut dyn AudioDecoder, sound: &mut [i16]) -> Option<DecodeResult> {
        let mut speech_type = SpeechType::Speech;
        let samples = match self {
            Self::Packet { data, .. } => decoder.decode(data, RATE as i32, sound, &mut speech_type),
            Self::Past { of, before, length } => {
                // NetEQ only passes bytes on to the decoder, so the place is written in bytes.
                let place = [of.to_le_bytes(), (*before as i64).to_le_bytes(), (*length as i64).to_le_bytes()].concat();
                decoder.decode_redundant(&place, RATE as i32, sound, &mut speech_type)
            }
        };
        let num_decoded_samples = usize::try_from(samples).ok()?;
        Some(DecodeResult { num_decoded_samples, speech_type })
    }
}

impl OpusVoice {
    /// The same time as a number that never starts again at zero.
    fn unwrap(&self, time: u32) -> i64 {
        self.newest.map_or(i64::from(time), |newest| newest + i64::from(time.wrapping_sub(newest as u32) as i32))
    }

    fn offer_past(&mut self, now: i64, length: usize, data: &[u8]) -> Result<VecDeque<Offer>> {
        let mut offers = VecDeque::new();
        // Nothing before the first packet is missing.
        let Some((&first, _)) = self.seen.first_key_value() else { return Ok(offers) };
        let step = length as i64;
        // Packets can have different lengths, so what is missing need not begin where a packet would.
        let covered = |time: i64| self.seen.range(..time + step).next_back().is_some_and(|(_, end)| *end > time);
        let missing = |time: &i64| *time > first && !covered(*time);
        let gaps: Vec<i64> = (1..=MEMORY / step).map(|n| now - n * step).filter(missing).collect();
        if gaps.is_empty() {
            return Ok(offers);
        }
        let Some((past, reach)) = self.decoder.read_past(data)? else { return Ok(offers) };
        for time in gaps {
            let before = (now - time) as usize;
            if before <= reach {
                offers.push_back(Offer::Past { of: now, before, length });
            }
        }
        self.pasts.insert(now, past);
        Ok(offers)
    }
}

impl AudioDecoder for OpusVoice {
    fn parse_payload(&mut self, data: Vec<u8>, time: u32) -> Vec<ParseResult> {
        let Ok(length) = Decoder::length(&data) else { return Vec::new() };
        let now = self.unwrap(time);
        let past = self.offer_past(now, length, &data).unwrap_or_else(|error| {
            tracing::debug!("The past of a packet could not be read: {error}");
            VecDeque::new()
        });
        self.seen.insert(now, now + length as i64);
        self.newest = self.newest.max(Some(now));
        let old = self.newest.map_or(0, |newest| newest - MEMORY);
        self.seen = self.seen.split_off(&old);
        // What waits in the buffer is never older than two seconds.
        self.pasts = self.pasts.split_off(&(old - MEMORY));

        let mut offers = vec![ParseResult::new(time, 0, Box::new(Offer::Packet { data, length }))];
        offers.extend(past.into_iter().filter_map(|offer| {
            let Offer::Past { before, .. } = offer else { return None };
            // The nearer it is, the better it sounds.
            let worse = 1 + (before / length) as i32;
            Some(ParseResult::new(time.wrapping_sub(before as u32), worse, Box::new(offer)))
        }));
        offers
    }

    fn decode_internal(&mut self, data: &[u8], _: i32, sound: &mut [i16], kind: &mut SpeechType) -> i32 {
        *kind = SpeechType::Speech;
        self.decoder.decode(data, sound).map_or(-1, |samples| (samples * self.channels) as i32)
    }

    fn decode_redundant_internal(&mut self, place: &[u8], _: i32, sound: &mut [i16], kind: &mut SpeechType) -> i32 {
        *kind = SpeechType::Speech;
        let (numbers, _) = place.as_chunks::<8>();
        let [of, before, length] = numbers else { return -1 };
        let [of, before, length] = [of, before, length].map(|number| i64::from_le_bytes(*number));
        let (Some(past), Some(sound)) = (self.pasts.get(&of), sound.get_mut(..length as usize * self.channels)) else {
            return -1;
        };
        self.decoder.decode_past(past, before as usize, sound).map_or(-1, |samples| (samples * self.channels) as i32)
    }

    fn generate_plc(&mut self, wanted: usize, sound: &mut Vec<i16>) {
        let mut made = 0;
        while made < wanted {
            let mut piece = vec![0; FRAME * self.channels];
            if self.decoder.guess(&mut piece).is_err() {
                return;
            }
            sound.extend(piece);
            made += FRAME;
        }
    }

    fn reset(&mut self) {
        self.decoder.forget();
    }

    fn packet_duration(&self, data: &[u8]) -> i32 {
        Decoder::length(data).map_or(-1, |samples| samples as i32)
    }

    fn sample_rate_hz(&self) -> i32 {
        RATE as i32
    }

    fn channels(&self) -> usize {
        self.channels
    }
}
