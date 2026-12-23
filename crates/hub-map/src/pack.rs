use std::collections::HashMap;

use bytes::Bytes;

use crate::Tile;

const MARK: &[u8; 8] = b"hubmap01";
/// `z`, `x`, `y`, where it begins and how long it is.
const ENTRY: usize = 1 + 4 * 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this is not a piece of a map")]
pub struct BadPack;

/// The tiles of a piece, each packed with gzip as it came. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Pack {
    bytes: Bytes,
    tiles: std::sync::Arc<HashMap<Tile, (usize, usize)>>,
}

impl Pack {
    pub fn open(bytes: Bytes) -> Result<Self, BadPack> {
        let rest = bytes.strip_prefix(MARK).ok_or(BadPack)?;
        let (count, rest) = rest.split_first_chunk::<4>().ok_or(BadPack)?;
        let count = u32::from_le_bytes(*count) as usize;
        let entries = rest.get(..count.checked_mul(ENTRY).ok_or(BadPack)?).ok_or(BadPack)?;
        let start = MARK.len() + 4 + entries.len();
        let mut tiles = HashMap::with_capacity(count);
        for entry in entries.as_chunks::<ENTRY>().0 {
            let number = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().expect("four bytes"));
            let (from, length) = (start + number(9) as usize, number(13) as usize);
            if from + length > bytes.len() {
                return Err(BadPack);
            }
            tiles.insert(Tile { z: entry[0], x: number(1), y: number(5) }, (from, length));
        }
        Ok(Self { bytes, tiles: tiles.into() })
    }

    /// What is in a tile, or `None` if there is nothing there at all.
    pub fn tile(&self, tile: Tile) -> Option<Bytes> {
        let (from, length) = *self.tiles.get(&tile)?;
        Some(self.bytes.slice(from..from + length))
    }

    /// In bytes.
    pub fn size(&self) -> usize {
        self.bytes.len()
    }
}

/// Puts a piece together. Tiles that look the same, such as those in the sea, are in it once.
#[derive(Default)]
pub struct PackBuilder {
    entries: Vec<u8>,
    count: u32,
    data: Vec<u8>,
}

impl PackBuilder {
    /// Adds what is in some tiles.
    pub fn add(&mut self, tiles: impl IntoIterator<Item = Tile>, content: &[u8]) {
        let from = self.data.len() as u32;
        self.data.extend_from_slice(content);
        for Tile { z, x, y } in tiles {
            self.entries.push(z);
            for number in [x, y, from, content.len() as u32] {
                self.entries.extend_from_slice(&number.to_le_bytes());
            }
            self.count += 1;
        }
    }

    pub fn finish(self) -> Vec<u8> {
        [MARK.as_slice(), &self.count.to_le_bytes(), &self.entries, &self.data].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_in_comes_out() {
        let tile = |x| Tile { z: 5, x, y: 7 };
        let mut builder = PackBuilder::default();
        builder.add([tile(1), tile(2)], b"sea");
        builder.add([tile(3)], b"land");
        let packed = builder.finish();
        let pack = Pack::open(packed.clone().into()).unwrap();
        assert_eq!(pack.tile(tile(2)).unwrap(), "sea");
        assert_eq!(pack.tile(tile(3)).unwrap(), "land");
        assert_eq!(pack.tile(tile(4)), None);
        assert!(Pack::open(packed[..packed.len() - 1].to_vec().into()).is_err());
        assert!(Pack::open(Bytes::from_static(b"something else")).is_err());
    }
}
