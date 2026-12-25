//! Reads parts of a PMTiles archive (version 3) over HTTP.

use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    ops::Range,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, ensure};
use bytes::Bytes;
use flate2::read::GzDecoder;
use futures::{StreamExt, TryStreamExt, stream};
use hub_map::{PackBuilder, Piece, Tile};
use reqwest::{
    Client, StatusCode,
    header::{ETAG, IF_MATCH, RANGE},
};
use tokio::sync::Mutex;

/// Protomaps' map of OpenStreetMap, on the open data of Source Cooperative. <https://source.coop/protomaps/openstreetmap>
pub const MAP: &str =
    "https://s3.us-west-2.amazonaws.com/us-west-2.opendata.source.coop/protomaps/openstreetmap/v4.pmtiles";

/// Fetching a little that nobody needs is quicker than asking twice.
const GAP: u64 = 128 * 1024;
const AT_ONCE: usize = 6;

pub struct Archive {
    http: Client,
    address: String,
    /// `None` until it is needed, and after the file was replaced by a newer one.
    open: Mutex<Option<Arc<Opened>>>,
}

struct Opened {
    /// Which version of the file this is about. Another one has everything in other places.
    version: String,
    root: Vec<Entry>,
    leaves: u64,
    data: u64,
    known: Mutex<HashMap<u64, Arc<Vec<Entry>>>>,
}

/// Where some tiles are that follow each other and look the same, or another directory if `run` is 0.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Entry {
    first: u64,
    run: u64,
    offset: u64,
    length: u64,
}

/// Somebody replaced the file while it was read.
#[derive(Debug, thiserror::Error)]
#[error("the map was replaced by a newer one")]
struct Replaced;

impl Archive {
    pub fn new(address: String) -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent("PrivateHomeHub")
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(20))
            .build()?;
        Ok(Self { http, address, open: Mutex::default() })
    }

    pub async fn piece(&self, piece: Piece) -> anyhow::Result<Vec<u8>> {
        match self.try_piece(piece).await {
            Err(error) if error.is::<Replaced>() => {
                *self.open.lock().await = None;
                self.try_piece(piece).await
            }
            other => other,
        }
    }

    async fn try_piece(&self, piece: Piece) -> anyhow::Result<Vec<u8>> {
        let opened = self.opened().await?;
        // The same content can be in many tiles.
        let mut contents: BTreeMap<(u64, u64), Vec<Tile>> = BTreeMap::new();
        for numbers in piece.numbers() {
            for entry in self.entries(&opened, numbers.clone()).await? {
                let tiles = entry.first.max(numbers.start)..(entry.first + entry.run).min(numbers.end);
                contents.entry((entry.offset, entry.length)).or_default().extend(tiles.map(Tile::from_number));
            }
        }
        let ranges = together(contents.keys().copied());
        let parts: Vec<(u64, Bytes)> = stream::iter(ranges)
            .map(|range| {
                let opened = &opened;
                async move {
                    let place = opened.data + range.start..opened.data + range.end;
                    anyhow::Ok((range.start, self.read(place, Some(&opened.version)).await?.1))
                }
            })
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        let mut pack = PackBuilder::default();
        for ((offset, length), tiles) in contents {
            let part = parts.partition_point(|(start, _)| *start <= offset) - 1;
            let (start, bytes) = &parts[part];
            let from = (offset - start) as usize;
            pack.add(tiles, bytes.get(from..from + length as usize).context("a part of the map is missing")?);
        }
        Ok(pack.finish())
    }

    /// The bytes in this place, and the version of the file they are from.
    async fn read(&self, place: Range<u64>, version: Option<&str>) -> anyhow::Result<(String, Bytes)> {
        let mut request =
            self.http.get(&self.address).header(RANGE, format!("bytes={}-{}", place.start, place.end - 1));
        if let Some(version) = version {
            request = request.header(IF_MATCH, version);
        }
        let answer = request.send().await?;
        if answer.status() == StatusCode::PRECONDITION_FAILED {
            return Err(Replaced.into());
        }
        let answer = answer.error_for_status()?;
        ensure!(answer.status() == StatusCode::PARTIAL_CONTENT, "the map can only be had as a whole");
        let version = answer.headers().get(ETAG).and_then(|tag| tag.to_str().ok()).unwrap_or("*").to_owned();
        let bytes = answer.bytes().await?;
        ensure!(bytes.len() as u64 == place.end - place.start, "a part of the map is too short");
        Ok((version, bytes))
    }

    async fn opened(&self) -> anyhow::Result<Arc<Opened>> {
        let mut open = self.open.lock().await;
        if let Some(opened) = &*open {
            return Ok(opened.clone());
        }
        // The first directory is always within these.
        let (version, start) = self.read(0..16 * 1024, None).await?;
        ensure!(start.starts_with(b"PMTiles\x03"), "the map is in a format this hub does not know");
        let number = |at: usize| u64::from_le_bytes(start[at..at + 8].try_into().expect("eight bytes"));
        ensure!(start[97] == 2 && start[98] == 2, "the map is packed in a way this hub does not know");
        let (from, length) = (number(8) as usize, number(16) as usize);
        let root = directory(start.get(from..from + length).context("the directory is somewhere else")?)?;
        let opened = Opened { version, root, leaves: number(40), data: number(56), known: Mutex::default() };
        Ok(open.insert(Arc::new(opened)).clone())
    }

    /// Everything in the directories about these tiles.
    async fn entries(&self, opened: &Opened, numbers: Range<u64>) -> anyhow::Result<Vec<Entry>> {
        let mut found = Vec::new();
        let mut waiting: Vec<Entry> = about(&opened.root, &numbers).copied().collect();
        // Directories lead to directories, but never deeply.
        for _ in 0..4 {
            let (leaves, tiles): (Vec<Entry>, Vec<Entry>) = waiting.into_iter().partition(|entry| entry.run == 0);
            found.extend(tiles);
            waiting = Vec::new();
            for leaf in leaves {
                let known = opened.known.lock().await.get(&leaf.offset).cloned();
                let entries = match known {
                    Some(known) => known,
                    None => {
                        let place = opened.leaves + leaf.offset..opened.leaves + leaf.offset + leaf.length;
                        let entries = Arc::new(directory(&self.read(place, Some(&opened.version)).await?.1)?);
                        opened.known.lock().await.insert(leaf.offset, entries.clone());
                        entries
                    }
                };
                waiting.extend(about(&entries, &numbers));
            }
            if waiting.is_empty() {
                break;
            }
        }
        Ok(found)
    }
}

/// The entries about these tiles. One that leads to another directory is about everything up to the next.
fn about<'a>(entries: &'a [Entry], numbers: &Range<u64>) -> impl Iterator<Item = &'a Entry> + use<'a> {
    let start = entries.partition_point(|entry| entry.first <= numbers.start).saturating_sub(1);
    let numbers = numbers.clone();
    let near = entries[start..].iter().take_while(move |entry| entry.first < numbers.end);
    near.filter(move |entry| entry.run == 0 || entry.first + entry.run > numbers.start)
}

/// Ranges to fetch for these places, which are in order.
fn together(places: impl Iterator<Item = (u64, u64)>) -> Vec<Range<u64>> {
    let mut ranges: Vec<Range<u64>> = Vec::new();
    for (offset, length) in places {
        match ranges.last_mut() {
            Some(last) if offset <= last.end + GAP => last.end = last.end.max(offset + length),
            _ => ranges.push(offset..offset + length),
        }
    }
    ranges
}

fn directory(packed: &[u8]) -> anyhow::Result<Vec<Entry>> {
    let mut bytes = Vec::new();
    // Real ones are far below a megabyte.
    GzDecoder::new(packed).take(64 << 20).read_to_end(&mut bytes)?;
    let mut rest = bytes.as_slice();
    let mut next = || -> anyhow::Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (byte, after) = rest.split_first().context("a directory ends too early")?;
            rest = after;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        anyhow::bail!("a number in a directory is too long")
    };
    let count = next()? as usize;
    ensure!(count <= bytes.len(), "a directory is broken");
    let mut entries = vec![Entry { first: 0, run: 0, offset: 0, length: 0 }; count];
    let mut first = 0;
    for entry in &mut entries {
        first += next()?;
        entry.first = first;
    }
    for entry in &mut entries {
        entry.run = next()?;
    }
    for entry in &mut entries {
        entry.length = next()?;
    }
    for index in 0..count {
        // Nothing but a zero means right after the one before.
        entries[index].offset = match (next()?, index) {
            (0, 1..) => entries[index - 1].offset + entries[index - 1].length,
            (0, _) => anyhow::bail!("a directory begins in the middle"),
            (offset, _) => offset - 1,
        };
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{Compression, write::GzEncoder};
    use hub_map::{Pack, Spot};

    use super::*;

    #[test]
    fn directories_are_read_the_way_they_are_written() {
        // Two tiles that follow each other, a run of three, and another directory.
        let numbers = [4u8, 5, 1, 10, 100, 1, 1, 3, 0, 20, 30, 40, 50, 1, 0, 101, 8];
        let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
        packed.write_all(&numbers).unwrap();
        let entries = directory(&packed.finish().unwrap()).unwrap();
        let entry = |first, run, offset, length| Entry { first, run, offset, length };
        assert_eq!(entries, [entry(5, 1, 0, 20), entry(6, 1, 20, 30), entry(16, 3, 100, 40), entry(116, 0, 7, 50)]);
        let firsts = |range| about(&entries, &range).map(|entry| entry.first).collect::<Vec<_>>();
        assert_eq!(firsts(6..18), [6, 16]);
        assert_eq!(firsts(18..19), [16]);
        assert_eq!(firsts(19..100), [0u64; 0]);
        assert_eq!(firsts(5000..5001), [116]);
        assert_eq!(together([(0, 10), (10, 10), (GAP + 100, 5)].into_iter()), [0..20, GAP + 100..GAP + 105]);
    }

    /// Needs the internet.
    #[tokio::test]
    #[ignore]
    async fn the_real_map_has_oslo() {
        let archive = Archive::new(MAP.into()).unwrap();
        let oslo = Spot { latitude: 59.9139, longitude: 10.7522 }.on_map();
        for z in [3, 7, 10, 14, 15] {
            let tile = Tile::at(oslo, z);
            let bytes = archive.piece(Piece::with(tile)).await.unwrap();
            let pack = Pack::open(bytes.into()).unwrap();
            println!("{z}: {} bytes", pack.size());
            assert!(pack.tile(tile).unwrap().len() > 1000);
            if let Ok(folder) = std::env::var("KEEP_MAP_IN") {
                let Piece { level, x, y } = Piece::with(tile);
                let bytes = archive.piece(Piece::with(tile)).await.unwrap();
                std::fs::write(format!("{folder}/{level}-{x}-{y}.map"), bytes).unwrap();
            }
        }
    }
}
