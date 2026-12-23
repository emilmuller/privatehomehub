//! A voice on its way through a network that is late, loses things and mixes them up.
//!
//! [`Speaker`] turns sound into packets, [`Listener`] turns packets into sound. The listener holds back as little as
//! the network allows, and stretches or shortens the sound a tiny bit to change that, so nobody hears it happen. That
//! part is NetEQ from WebRTC. Packets that never arrive come back from the ones after them: each can tell the last
//! second again, in very few bits (DRED). What is missing even then is continued by a small network inside of Opus.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

use hub_sound::{FRAME, Frame, RATE, SILENCE};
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
    /// How many pieces of 10 ms go into one packet, 1 or 2. One is quicker, two need fewer bits for addresses.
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
    way: Way,
    waiting: Vec<f32>,
    number: u16,
    time: u32,
}

impl Speaker {
    pub fn new(way: Way) -> Result<Self> {
        let mut this = Self { encoder: Encoder::new()?, way, waiting: Vec::new(), number: 0, time: 0 };
        this.tune(way)?;
        Ok(this)
    }

    /// Goes on as if this much sound had been said already.
    pub fn after(mut self, samples: u32) -> Self {
        self.time = samples;
        self
    }

    /// Changes how sound is sent, from the next packet on.
    pub fn tune(&mut self, way: Way) -> Result<()> {
        self.encoder.set_bits(way.bits)?;
        self.encoder.set_loss(way.loss)?;
        self.encoder.set_past(way.past)?;
        self.way = way;
        Ok(())
    }

    pub fn say(&mut self, sound: &Frame) -> Result<Option<Packet>> {
        self.waiting.extend_from_slice(sound);
        if self.waiting.len() < self.way.pieces * FRAME {
            return Ok(None);
        }
        let data = self.encoder.encode(&self.waiting)?;
        let packet = Packet { number: self.number, time: self.time, data };
        self.number = self.number.wrapping_add(1);
        self.time = self.time.wrapping_add(self.waiting.len() as u32);
        self.waiting.clear();
        Ok(Some(packet))
    }
}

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
}

/// Any number would do. Both sides only ever use this one.
const OPUS: u8 = 111;

impl Listener {
    pub fn new() -> Self {
        let config = Config {
            enable_fast_accelerate: true,
            // Two seconds. More than that is not a conversation.
            max_packets_in_buffer: 200,
            ..Config::default()
        };
        let mut buffer = NetEq::builder(config).decoder_factory(Arc::new(Decoders)).build();
        let known = buffer.register_payload_type(i32::from(OPUS), &SdpAudioFormat::new("opus", RATE as i32, 1));
        debug_assert!(known, "NetEQ takes every kind of sound that has a decoder");
        Self { buffer, frame: AudioFrame::new() }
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
        self.buffer.insert_packet(&header, &packet.data, info).map_err(|error| CallError::Sound(error.to_string()))
    }

    /// The next 10 ms to play. Has to be called whether something arrived or not.
    pub fn hear(&mut self) -> Frame {
        let mut sound = SILENCE;
        match self.buffer.get_audio(&mut self.frame, None) {
            Ok(_) if !self.frame.muted() => {
                sound.iter_mut().zip(self.frame.data()).for_each(|(x, y)| *x = f32::from(*y) / 32768.);
            }
            Ok(_) => {}
            Err(error) => tracing::debug!("A piece of sound could not be played: {error}"),
        }
        sound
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

struct Decoders;

impl AudioDecoderFactory for Decoders {
    fn make_decoder(&self, _: &SdpAudioFormat) -> Option<Box<dyn AudioDecoder>> {
        let decoder = Decoder::new().inspect_err(|error| tracing::error!("Sound cannot be played: {error}")).ok()?;
        Some(Box::new(OpusVoice { decoder, seen: BTreeMap::new(), newest: None, pasts: BTreeMap::new() }))
    }
}

/// How long the times of packets are remembered, in samples: as long as the past can be.
const MEMORY: i64 = RATE as i64;

/// Opus for NetEQ. When a packet arrives and some before it did not, it also offers those, from the past it carries.
struct OpusVoice {
    decoder: Decoder,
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
        self.decoder.decode(data, sound).map_or(-1, |samples| samples as i32)
    }

    fn decode_redundant_internal(&mut self, place: &[u8], _: i32, sound: &mut [i16], kind: &mut SpeechType) -> i32 {
        *kind = SpeechType::Speech;
        let (numbers, _) = place.as_chunks::<8>();
        let [of, before, length] = numbers else { return -1 };
        let [of, before, length] = [of, before, length].map(|number| i64::from_le_bytes(*number));
        let (Some(past), Some(sound)) = (self.pasts.get(&of), sound.get_mut(..length as usize)) else { return -1 };
        self.decoder.decode_past(past, before as usize, sound).map_or(-1, |samples| samples as i32)
    }

    fn generate_plc(&mut self, wanted: usize, sound: &mut Vec<i16>) {
        let mut made = 0;
        while made < wanted {
            let mut piece = [0; FRAME];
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
        1
    }
}
