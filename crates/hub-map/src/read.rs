//! What is in a tile. They come as Mapbox Vector Tiles, a small format of protocol buffers.

use std::{
    collections::HashMap,
    io::Read,
    sync::{Arc, Mutex, PoisonError},
};

use flate2::read::GzDecoder;

use crate::{Pack, Piece, Tile, Town};

/// Tiles have this many steps from one side to the other.
pub(crate) const EXTENT: f32 = 4096.;
/// Opened tiles that are kept. A window shows about ten.
const KEPT: usize = 128;
/// Squares with houses that are kept. A window shows four at most.
const TOWNS: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    Point,
    Line,
    Area,
}

/// Things of one sort.
#[derive(Debug, Default)]
pub(crate) struct Layer {
    pub features: Vec<Feature>,
    keys: Vec<String>,
    values: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Text(String),
    Number(f64),
    Other,
}

#[derive(Debug)]
pub(crate) struct Feature {
    pub form: Form,
    /// Lines, rings or points, in steps from the north-western corner. Some go beyond the edge.
    pub parts: Vec<Vec<(f32, f32)>>,
    tags: Vec<(u32, u32)>,
}

impl Layer {
    fn value(&self, feature: &Feature, key: &str) -> Option<&Value> {
        let key = self.keys.iter().position(|other| other == key)? as u32;
        let (_, value) = feature.tags.iter().find(|(other, _)| *other == key)?;
        self.values.get(*value as usize)
    }

    #[cfg(feature = "draw")]
    pub fn number(&self, feature: &Feature, key: &str) -> Option<f64> {
        match self.value(feature, key)? {
            Value::Number(number) => Some(*number),
            _ => None,
        }
    }

    #[cfg(feature = "draw")]
    pub fn has(&self, feature: &Feature, key: &str) -> bool {
        self.value(feature, key).is_some()
    }

    pub fn is_true(&self, feature: &Feature, key: &str) -> bool {
        match self.value(feature, key) {
            Some(Value::Number(number)) => *number != 0.,
            Some(Value::Text(text)) => text == "yes" || text == "true",
            _ => false,
        }
    }

    pub fn kind<'a>(&'a self, feature: &Feature) -> &'a str {
        self.text(feature, "kind").unwrap_or_default()
    }

    pub fn detail<'a>(&'a self, feature: &Feature) -> &'a str {
        self.text(feature, "kind_detail").unwrap_or_default()
    }

    pub fn text<'a>(&'a self, feature: &Feature, key: &str) -> Option<&'a str> {
        match self.value(feature, key)? {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    /// What people there call it, or in English if that takes letters our font does not have.
    pub fn name<'a>(&'a self, feature: &Feature) -> Option<&'a str> {
        let is_readable = |name: &&str| name.chars().all(|letter| (letter as u32) < 0x530 || !letter.is_alphabetic());
        let name = self.text(feature, "name").filter(is_readable);
        name.or_else(|| self.text(feature, "name:en").filter(is_readable)).filter(|name| !name.is_empty())
    }
}

/// Everything in one tile.
#[derive(Debug, Default)]
pub struct Shapes(HashMap<String, Layer>);

impl Shapes {
    pub(crate) fn layer(&self, name: &str) -> Option<&Layer> {
        self.0.get(name)
    }

    /// `None` if it is no tile. The hub passes on what it gets, so anything may be in there.
    pub fn read(packed: &[u8]) -> Option<Self> {
        let mut bytes = Vec::new();
        GzDecoder::new(packed).take(64 << 20).read_to_end(&mut bytes).ok()?;
        let mut layers = HashMap::new();
        for (number, field) in Fields(&bytes) {
            if let (3, Field::Bytes(bytes)) = (number, field) {
                let (name, layer) = layer(bytes)?;
                layers.insert(name, layer);
            }
        }
        Some(Self(layers))
    }
}

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Four([u8; 4]),
    Eight([u8; 8]),
}

/// The fields of a message, until its end or the first that makes no sense.
struct Fields<'a>(&'a [u8]);

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (byte, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u64, Field<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let key = varint(&mut self.0)?;
        let field = match key & 7 {
            0 => Field::Number(varint(&mut self.0)?),
            1 => {
                let (bytes, rest) = self.0.split_first_chunk()?;
                self.0 = rest;
                Field::Eight(*bytes)
            }
            2 => {
                let length = usize::try_from(varint(&mut self.0)?).ok()?;
                let (bytes, rest) = self.0.split_at_checked(length)?;
                self.0 = rest;
                Field::Bytes(bytes)
            }
            5 => {
                let (bytes, rest) = self.0.split_first_chunk()?;
                self.0 = rest;
                Field::Four(*bytes)
            }
            _ => return None,
        };
        Some((key >> 3, field))
    }
}

fn numbers(mut bytes: &[u8]) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || varint(&mut bytes).map(|number| number as u32))
}

fn zigzag(value: u64) -> i64 {
    (value >> 1) as i64 ^ -((value & 1) as i64)
}

fn layer(bytes: &[u8]) -> Option<(String, Layer)> {
    let (mut name, mut layer, mut extent) = (String::new(), Layer::default(), EXTENT);
    let mut features = Vec::new();
    for (number, field) in Fields(bytes) {
        match (number, field) {
            (1, Field::Bytes(text)) => name = String::from_utf8_lossy(text).into(),
            (2, Field::Bytes(bytes)) => features.push(bytes),
            (3, Field::Bytes(text)) => layer.keys.push(String::from_utf8_lossy(text).into()),
            (4, Field::Bytes(bytes)) => layer.values.push(value(bytes)),
            (5, Field::Number(size)) => extent = size.max(1) as f32,
            _ => {}
        }
    }
    let scale = EXTENT / extent;
    layer.features = features.into_iter().filter_map(|bytes| feature(bytes, scale)).collect();
    (!name.is_empty()).then_some((name, layer))
}

fn value(bytes: &[u8]) -> Value {
    match Fields(bytes).next() {
        Some((1, Field::Bytes(text))) => Value::Text(String::from_utf8_lossy(text).into()),
        Some((2, Field::Four(bytes))) => Value::Number(f32::from_le_bytes(bytes).into()),
        Some((3, Field::Eight(bytes))) => Value::Number(f64::from_le_bytes(bytes)),
        Some((4 | 5 | 7, Field::Number(number))) => Value::Number(number as f64),
        Some((6, Field::Number(number))) => Value::Number(zigzag(number) as f64),
        _ => Value::Other,
    }
}

fn feature(bytes: &[u8], scale: f32) -> Option<Feature> {
    let (mut form, mut tags, mut geometry): (_, _, &[u8]) = (None, Vec::new(), &[]);
    for (number, field) in Fields(bytes) {
        match (number, field) {
            (2, Field::Bytes(bytes)) => {
                let all: Vec<u32> = numbers(bytes).collect();
                tags = all.as_chunks().0.iter().map(|&[key, value]| (key, value)).collect();
            }
            (3, Field::Number(number)) => {
                form = [Form::Point, Form::Line, Form::Area].get((number as usize).wrapping_sub(1)).copied();
            }
            (4, Field::Bytes(bytes)) => geometry = bytes,
            _ => {}
        }
    }
    let form = form?;
    let mut parts: Vec<Vec<(f32, f32)>> = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let mut commands = numbers(geometry);
    while let Some(command) = commands.next() {
        let (what, count) = (command & 7, command >> 3);
        if what == 7 {
            continue;
        }
        for _ in 0..count {
            let (Some(right), Some(down)) = (commands.next(), commands.next()) else { break };
            x = x.saturating_add(zigzag(right.into()));
            y = y.saturating_add(zigzag(down.into()));
            if what == 1 {
                parts.push(Vec::new());
            }
            parts.last_mut()?.push((x as f32 * scale, y as f32 * scale));
        }
    }
    Some(Feature { form, parts, tags })
}

/// The pieces an app has at the moment, and the tiles it has opened. Cheap to clone, and shared with whoever draws.
#[derive(Clone, Default)]
pub struct Map(Arc<Mutex<Known>>);

#[derive(Default)]
struct Known {
    packs: HashMap<Piece, (Pack, u64)>,
    tiles: HashMap<Tile, (Arc<Shapes>, u64)>,
    towns: Vec<(Tile, Arc<Town>)>,
    clock: u64,
}

impl Map {
    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a piece. If there is more than `room` bytes, those that were not used for the longest time go.
    pub fn add(&self, piece: Piece, pack: Pack, room: usize) {
        let mut known = self.known();
        known.clock += 1;
        let now = known.clock;
        known.packs.insert(piece, (pack, now));
        while known.packs.values().map(|(pack, _)| pack.size()).sum::<usize>() > room {
            let oldest = known.packs.iter().filter(|(_, (_, used))| *used != now).min_by_key(|(_, (_, used))| *used);
            let Some(oldest) = oldest.map(|(piece, _)| *piece) else { break };
            known.packs.remove(&oldest);
        }
    }

    /// Adds the houses in a square of [`Town::LEVEL`], in place of those that came first.
    pub fn add_town(&self, square: Tile, town: Arc<Town>) {
        let mut known = self.known();
        known.towns.retain(|(other, _)| *other != square);
        if known.towns.len() >= TOWNS {
            known.towns.remove(0);
        }
        known.towns.push((square, town));
    }

    /// The houses in the square that this tile is in.
    pub fn town(&self, tile: Tile) -> Option<Arc<Town>> {
        let square = tile.above(Town::LEVEL);
        self.known().towns.iter().find(|(other, _)| *other == square).map(|(_, town)| town.clone())
    }

    #[cfg(feature = "draw")]
    pub fn has(&self, piece: Piece) -> bool {
        self.known().packs.contains_key(&piece)
    }

    #[cfg(feature = "draw")]
    /// The tile with the most detail that shows this place and is here.
    pub fn best(&self, tile: Tile) -> Option<Tile> {
        let known = self.known();
        let steps = [Tile::CLOSEST, Tile::STREETS, 11, 8, 4].into_iter();
        // Between two steps, such as at 13, the tile itself is as detailed as it should be.
        let steps = std::iter::once(tile.z.min(Tile::CLOSEST)).chain(steps.filter(|z| *z < tile.z));
        steps.map(|z| tile.above(z)).find(|tile| known.packs.contains_key(&Piece::with(*tile)))
    }

    /// What is in a tile. `None` if its piece is not here.
    pub fn shapes(&self, tile: Tile) -> Option<Arc<Shapes>> {
        let packed = {
            let known = &mut *self.known();
            known.clock += 1;
            let now = known.clock;
            if let Some((_, used)) = known.packs.get_mut(&Piece::with(tile)) {
                *used = now;
            }
            if let Some((shapes, used)) = known.tiles.get_mut(&tile) {
                *used = now;
                return Some(shapes.clone());
            }
            known.packs.get(&Piece::with(tile))?.0.tile(tile)
        };
        // Outside of the lock, because it takes a few milliseconds.
        let shapes = Arc::new(packed.and_then(|packed| Shapes::read(&packed)).unwrap_or_default());
        let mut known = self.known();
        let now = known.clock;
        known.tiles.insert(tile, (shapes.clone(), now));
        if known.tiles.len() > KEPT {
            let oldest = known.tiles.iter().min_by_key(|(_, (_, used))| *used).map(|(tile, _)| *tile);
            oldest.map(|tile| known.tiles.remove(&tile));
        }
        Some(shapes)
    }
}
