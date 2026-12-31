//! Many values in few bytes.
//!
//! Values that lie next to each other are alike, and so are their times. So a block has all times, then what kind each
//! value is, then all whole numbers, all numbers and all texts. A series almost always has one kind, so the others take
//! no space. Yes and no are kinds, and need nothing else.

use std::{collections::HashMap, sync::Arc};

use pco::{
    ChunkConfig,
    data_types::Number,
    standalone::{simple_compress, simple_decompress},
};
use serde::{Deserialize, Serialize};

use crate::{HistoryError, Reading};

/// How many bytes a block has at most. The file has pages of 4 KiB, and a block that is a little smaller fills one.
/// Anything else would leave a part of it empty.
const PAGE: usize = 4000;
/// It is full enough from here on, because each try takes time.
const FULL: usize = PAGE * 15 / 16;
/// Values that never change need almost no space, but somebody has to unpack them.
const MOST: usize = 16 * 1024;
const TRIES: usize = 8;

/// Milliseconds since 1970, with what was so then.
pub type At = (i64, Reading);

#[derive(Clone, Copy)]
#[repr(u8)]
enum Is {
    Silence,
    Nothing,
    No,
    Yes,
    Whole,
    Number,
    Text,
    Parts,
}

/// The first byte says how to read the rest. Whoever changes this has to be able to read what others already have.
const FORMAT: u8 = 1;

#[derive(Serialize, Deserialize)]
struct Block<'a> {
    #[serde(borrow)]
    times: &'a [u8],
    kinds: &'a [u8],
    wholes: &'a [u8],
    numbers: &'a [u8],
    /// Which of the texts it is each time.
    which: &'a [u8],
    #[serde(borrow)]
    texts: Vec<&'a str>,
}

/// Packs as many of these values into one block as fit, from the first on. Returns how many it took.
pub fn pack_some(moments: &[At]) -> Result<(usize, Vec<u8>), HistoryError> {
    let most = moments.len().min(MOST);
    // Something this long fits, and something that long doesn't.
    let (mut fits, mut too_many): (Option<(usize, Vec<u8>)>, usize) = (None, most + 1);
    let mut count = most.min(PAGE / 2);
    for _ in 0..TRIES {
        let bytes = pack(&moments[..count])?;
        let guess = count * (PAGE + FULL) / 2 / bytes.len();
        if bytes.len() <= PAGE {
            let is_enough = bytes.len() >= FULL || count == most;
            let least = count + 1;
            fits = Some((count, bytes));
            if is_enough || least >= too_many {
                break;
            }
            count = guess.clamp(least, too_many - 1);
        } else {
            too_many = count;
            let least = fits.as_ref().map_or(1, |(count, _)| count + 1);
            if least >= too_many {
                break;
            }
            count = guess.clamp(least, too_many - 1);
        }
    }
    // One value that is longer than a page has to go somewhere.
    let (mut count, mut bytes) = fits.map_or_else(|| Ok((1, pack(&moments[..1])?)), Ok::<_, HistoryError>)?;
    // Two blocks can't begin at the same time.
    let is_same = |count: usize| moments.get(count).is_some_and(|(at, _)| *at == moments[count - 1].0);
    if is_same(count) {
        while is_same(count) {
            count += 1;
        }
        bytes = pack(&moments[..count])?;
    }
    Ok((count, bytes))
}

fn pack(moments: &[At]) -> Result<Vec<u8>, HistoryError> {
    let (mut kinds, mut wholes, mut numbers) = (Vec::with_capacity(moments.len()), Vec::new(), Vec::new());
    let (mut which, mut texts, mut known) = (Vec::new(), Vec::new(), HashMap::new());
    for (_, reading) in moments {
        let kind = match reading {
            Reading::Silence => Is::Silence,
            Reading::Nothing => Is::Nothing,
            Reading::YesOrNo(false) => Is::No,
            Reading::YesOrNo(true) => Is::Yes,
            Reading::Whole(value) => {
                wholes.push(*value);
                Is::Whole
            }
            Reading::Number(value) => {
                numbers.push(*value);
                Is::Number
            }
            Reading::Text(text) | Reading::Parts(text) => {
                which.push(*known.entry(&**text).or_insert_with(|| {
                    texts.push(&**text);
                    texts.len() as u32 - 1
                }));
                if matches!(reading, Reading::Text(_)) { Is::Text } else { Is::Parts }
            }
        };
        kinds.push(kind as u8);
    }
    let times: Vec<i64> = moments.iter().map(|(at, _)| *at).collect();
    let (times, kinds, wholes) = (column(&times)?, column(&kinds)?, column(&wholes)?);
    let (numbers, which) = (column(&numbers)?, column(&which)?);
    let block = Block { times: &times, kinds: &kinds, wholes: &wholes, numbers: &numbers, which: &which, texts };
    Ok(postcard::to_extend(&block, vec![FORMAT])?)
}

pub fn unpack(bytes: &[u8]) -> Result<Vec<At>, HistoryError> {
    let Some((&FORMAT, bytes)) = bytes.split_first() else {
        return Err(HistoryError::Strange("a block of another version".into()));
    };
    let block: Block<'_> = postcard::from_bytes(bytes)?;
    let (times, kinds) = (values::<i64>(block.times)?, values::<u8>(block.kinds)?);
    let mut wholes = values::<i64>(block.wholes)?.into_iter();
    let mut numbers = values::<f64>(block.numbers)?.into_iter();
    let texts: Vec<Arc<str>> = block.texts.into_iter().map(Arc::from).collect();
    let mut which = values::<u32>(block.which)?.into_iter();
    let mut text = || which.next().and_then(|at| texts.get(at as usize)).cloned();
    if times.len() != kinds.len() {
        return Err(broken());
    }
    let read = |(at, kind)| {
        let reading = match kind {
            kind if kind == Is::Silence as u8 => Some(Reading::Silence),
            kind if kind == Is::Nothing as u8 => Some(Reading::Nothing),
            kind if kind == Is::No as u8 => Some(Reading::YesOrNo(false)),
            kind if kind == Is::Yes as u8 => Some(Reading::YesOrNo(true)),
            kind if kind == Is::Whole as u8 => wholes.next().map(Reading::Whole),
            kind if kind == Is::Number as u8 => numbers.next().map(Reading::Number),
            kind if kind == Is::Text as u8 => text().map(Reading::Text),
            kind if kind == Is::Parts as u8 => text().map(Reading::Parts),
            _ => None,
        };
        Ok((at, reading.ok_or_else(broken)?))
    };
    times.into_iter().zip(kinds).map(read).collect()
}

fn broken() -> HistoryError {
    HistoryError::Strange("a block with parts that don’t belong together".into())
}

fn column<T: Number>(values: &[T]) -> Result<Vec<u8>, HistoryError> {
    // The kinds are small numbers, which it only takes if one says so.
    let config = ChunkConfig::default().with_enable_8_bit(true);
    if values.is_empty() { Ok(Vec::new()) } else { Ok(simple_compress(values, &config)?) }
}

fn values<T: Number>(bytes: &[u8]) -> Result<Vec<T>, HistoryError> {
    if bytes.is_empty() { Ok(Vec::new()) } else { Ok(simple_decompress(bytes)?) }
}

/// What a graph needs of a block without opening it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub count: u32,
    /// Nothing more fits into it.
    pub is_full: bool,
    /// When its last value came, and which one that is. It holds until the next block.
    pub last: At,
    /// From the first value to the last.
    pub sums: Sums,
}

impl Summary {
    pub fn of(moments: &[At], is_full: bool) -> Option<Self> {
        let mut sums = Sums::default();
        for pair in moments.windows(2) {
            let [(from, reading), (to, _)] = pair else { continue };
            sums.add(reading.as_number(), to - from);
        }
        let last = moments.last()?.clone();
        // It has begun to hold, so it counts for the lowest and the highest.
        sums.add(last.1.as_number(), 0);
        Some(Self { count: moments.len() as u32, is_full, last, sums })
    }
}

/// Numbers over a stretch of time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sums {
    pub lowest: f64,
    pub highest: f64,
    /// Each number times the milliseconds that it held.
    pub area: f64,
    /// For how many milliseconds there was a number.
    pub known: i64,
}

impl Default for Sums {
    fn default() -> Self {
        Self { lowest: f64::INFINITY, highest: f64::NEG_INFINITY, area: 0.0, known: 0 }
    }
}

impl Sums {
    pub fn add(&mut self, number: Option<f64>, held: i64) {
        let Some(number) = number else { return };
        self.merge(&Self { lowest: number, highest: number, area: number * held as f64, known: held });
    }

    pub fn merge(&mut self, other: &Self) {
        self.lowest = self.lowest.min(other.lowest);
        self.highest = self.highest.max(other.highest);
        self.area += other.area;
        self.known += other.known;
    }
}
