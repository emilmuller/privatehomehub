//! Recordings, music and videos: how long they are, and what whoever made them wrote into them.

use std::io::{self, Read, Seek, SeekFrom};

use symphonia::core::{
    formats::{TrackType, probe::Hint},
    io::{MediaSource, MediaSourceStream},
    meta::{MetadataRevision, StandardTag},
};

use super::{Glance, Source};

struct Whole<'a>(&'a mut dyn Source, u64);

impl Read for Whole<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.0.read(into)
    }
}

impl Seek for Whole<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

impl MediaSource for Whole<'_> {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.1)
    }
}

pub fn open(kind: String, ending: &str, source: &mut dyn Source, len: u64) -> Option<Glance> {
    source.seek(SeekFrom::Start(0)).ok()?;
    let mut hint = Hint::new();
    hint.with_extension(ending);
    let stream = MediaSourceStream::new(Box::new(Whole(source, len)), Default::default());
    let mut file = symphonia::default::get_probe().probe(&hint, stream, Default::default(), Default::default()).ok()?;
    let length = |track: &symphonia::core::formats::Track| {
        let rate = track.codec_params.as_ref()?.audio()?.sample_rate?;
        Some(track.num_frames? as f64 / f64::from(rate))
    };
    let track = file.default_track(TrackType::Audio);
    let seconds = track.and_then(length).or_else(|| file.tracks().iter().find_map(length));
    let mut facts = Vec::new();
    facts.extend(seconds.map(|seconds| ("Length", hub_words::playback_time(seconds as f32))));
    let mut metadata = file.metadata();
    if let Some(said) = metadata.skip_to_latest() {
        facts.extend(tags(said));
    }
    Some(Glance { kind, facts, ..Glance::default() })
}

fn tags(said: &MetadataRevision) -> Vec<(&'static str, String)> {
    let tags = said.media.tags.iter().filter_map(|tag| tag.std.as_ref());
    let named = tags.filter_map(|tag| {
        Some(match tag {
            StandardTag::TrackTitle(text) => ("Title", text.to_string()),
            StandardTag::Artist(text) => ("Artist", text.to_string()),
            StandardTag::Album(text) => ("Album", text.to_string()),
            StandardTag::Composer(text) => ("Composer", text.to_string()),
            StandardTag::Genre(text) => ("Genre", text.to_string()),
            StandardTag::Comment(text) => ("Comment", text.to_string()),
            _ => return None,
        })
    });
    let mut facts: Vec<(&'static str, String)> = Vec::new();
    for (name, value) in named {
        if !value.trim().is_empty() && !facts.iter().any(|(there, _)| *there == name) {
            facts.push((name, value));
        }
    }
    facts
}
