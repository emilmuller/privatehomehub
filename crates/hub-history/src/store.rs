//! Where the values are, and how they get there.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use jiff::Timestamp;
use parking_lot::{Condvar, Mutex};
use redb::{
    Database, Key, ReadOnlyTable, ReadTransaction, ReadableDatabase, ReadableTable, ReadableTableMetadata,
    TableDefinition, WriteTransaction, backends::InMemoryBackend,
};

use crate::{
    Kind, Moment, Reading, Series,
    pack::{At, Summary, pack_some, unpack},
};

/// The series by their numbers.
const SERIES: TableDefinition<'_, u32, &[u8]> = TableDefinition::new("series");
/// Many values each, by the series and the time of the first one.
const BLOCKS: TableDefinition<'_, (u32, i64), &[u8]> = TableDefinition::new("blocks");
/// What a graph needs of each block.
const SUMMARIES: TableDefinition<'_, (u32, i64), &[u8]> = TableDefinition::new("summaries");
/// What came since then, in the pieces in which it was written.
const NEW: TableDefinition<'_, u64, &[u8]> = TableDefinition::new("new");
const NUMBERS: TableDefinition<'_, &str, u64> = TableDefinition::new("numbers");
/// The last piece whose values are in blocks.
const MOVED: &str = "moved";
/// When the hub was last there, in milliseconds since 1970.
const THERE: &str = "there";

/// So much is lost in a power cut at most.
const WRITE_EVERY: Duration = Duration::from_secs(5);
/// How exactly it is known afterwards when the hub went off, if nothing else was written.
const SAY_THERE_EVERY: Duration = Duration::from_secs(60);
const MOVE_EVERY: Duration = Duration::from_secs(3600);
const MOVE_AT_BYTES: usize = 1 << 20;
/// redb takes a gigabyte if nobody says anything, and some hubs have four altogether.
const CACHE: usize = 16 << 20;

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("The history can't be opened: {0}")]
    Open(#[from] redb::DatabaseError),
    #[error("The history can't be read or written: {0}")]
    File(#[from] redb::Error),
    #[error("The history has something in it that can't be read: {0}")]
    Strange(String),
}

macro_rules! from {
    ($($error:ty => $to:expr),* $(,)?) => {
        $(impl From<$error> for HistoryError {
            fn from(error: $error) -> Self {
                let to: fn($error) -> Self = $to;
                to(error)
            }
        })*
    };
}

from! {
    redb::TransactionError => |error| Self::File(error.into()),
    redb::TableError => |error| Self::File(error.into()),
    redb::StorageError => |error| Self::File(error.into()),
    redb::CommitError => |error| Self::File(error.into()),
    postcard::Error => |error| Self::Strange(error.to_string()),
    pco::errors::PcoError => |error| Self::Strange(error.to_string()),
}

/// Every value of every device. Whoever has a clone has the same history, and it is written once the last one is gone.
#[derive(Clone)]
pub struct History {
    pub(crate) shared: Arc<Shared>,
    _writer: Arc<Writer>,
}

pub(crate) struct Shared {
    database: Database,
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    numbers: HashMap<Series, u32>,
    /// Those that aren't in the file yet.
    not_written: Written,
    series: BTreeMap<u32, Known>,
    /// The number that the next piece gets.
    next: u64,
    is_over: bool,
    /// Somebody waits until everything is written.
    is_wanted: bool,
}

struct Known {
    series: Series,
    last: Option<At>,
    /// Values that aren't in blocks yet, by their time, with the number of their piece.
    new: Vec<(u64, At)>,
}

/// So many rows are written at once, so that a small computer has room for them.
const AT_ONCE: usize = 4096;

fn copy_table<K: Key + 'static>(
    from: &ReadTransaction,
    to: &Database,
    table: TableDefinition<'static, K, &'static [u8]>,
) -> Result<(), HistoryError> {
    let from = from.open_table(table)?;
    let mut rows = from.iter()?;
    loop {
        let write = to.begin_write()?;
        let mut count = 0;
        {
            let mut to = write.open_table(table)?;
            for entry in rows.by_ref().take(AT_ONCE) {
                let (key, value) = entry?;
                to.insert(key.value(), value.value())?;
                count += 1;
            }
        }
        write.commit()?;
        if count < AT_ONCE {
            return Ok(());
        }
    }
}

/// One piece of new values, for all series together.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Written {
    series: Vec<(u32, Series)>,
    values: Vec<(u32, At)>,
}

impl History {
    /// Opens the history in this file, or begins one.
    pub fn open(path: &Path) -> Result<Self, HistoryError> {
        Self::begin(Database::builder().set_cache_size(CACHE).create(path)?)
    }

    /// Keeps everything only until it is dropped.
    pub fn in_memory() -> Result<Self, HistoryError> {
        Self::begin(Database::builder().create_with_backend(InMemoryBackend::new())?)
    }

    fn begin(database: Database) -> Result<Self, HistoryError> {
        let state = State::read(&database)?;
        let shared = Arc::new(Shared { database, state: Mutex::new(state), wake: Condvar::new() });
        let writer = Writer::start(shared.clone());
        Ok(Self { shared, _writer: Arc::new(writer) })
    }

    /// Adds a value that a device has confirmed. It can come late, and goes to where it belongs.
    pub fn record(&self, series: &Series, at: Timestamp, reading: Reading) {
        let reading = match reading {
            Reading::Number(value) if !value.is_finite() => Reading::Nothing,
            reading => reading,
        };
        let mut state = self.shared.state.lock();
        let number = state.number(series);
        state.add(number, (at.as_millisecond(), reading));
    }

    /// Notes that a device is gone: nothing is known about its values until they come again.
    pub fn silent(&self, device: &str, at: Timestamp) {
        self.shared.state.lock().silence(at.as_millisecond(), |series| series.device == device);
    }

    /// Everything that is recorded of a device.
    pub fn series(&self, device: &str) -> Vec<Series> {
        let state = self.shared.state.lock();
        state.series.values().map(|known| &known.series).filter(|series| series.device == device).cloned().collect()
    }

    /// Deletes everything that is known about a device.
    pub fn forget(&self, device: &str) -> Result<(), HistoryError> {
        let numbers: Vec<u32> = {
            let mut state = self.shared.state.lock();
            let State { numbers, series, not_written, .. } = &mut *state;
            let gone: Vec<u32> =
                series.iter().filter(|(_, known)| known.series.device == device).map(|(number, _)| *number).collect();
            series.retain(|number, _| !gone.contains(number));
            numbers.retain(|_, number| !gone.contains(number));
            not_written.series.retain(|(number, _)| !gone.contains(number));
            not_written.values.retain(|(number, _)| !gone.contains(number));
            gone
        };
        // What is still in a piece of new values has no series any more, and goes with the piece.
        let write = self.shared.database.begin_write()?;
        for number in numbers {
            write.open_table(SERIES)?.remove(number)?;
            let all = (number, i64::MIN)..=(number, i64::MAX);
            write.open_table(BLOCKS)?.retain_in(all.clone(), |_, _| false)?;
            write.open_table(SUMMARIES)?.retain_in(all, |_, _| false)?;
        }
        write.commit()?;
        Ok(())
    }

    /// How many bytes all of it takes.
    pub fn size(&self) -> Result<u64, HistoryError> {
        let read = self.shared.database.begin_read()?;
        let (blocks, summaries) = (read.open_table(BLOCKS)?.stats()?, read.open_table(SUMMARIES)?.stats()?);
        let parts = [blocks, summaries, read.open_table(NEW)?.stats()?];
        Ok(parts.iter().map(|part| part.stored_bytes() + part.metadata_bytes() + part.fragmented_bytes()).sum())
    }

    /// Writes all of it into a new file, as it is at one moment, while new values go on arriving here.
    pub fn copy_to(&self, path: &Path) -> Result<(), HistoryError> {
        self.flush();
        let read = self.shared.database.begin_read()?;
        let copy = Database::builder().set_cache_size(CACHE).create(path)?;
        copy_table(&read, &copy, SERIES)?;
        copy_table(&read, &copy, BLOCKS)?;
        copy_table(&read, &copy, SUMMARIES)?;
        copy_table(&read, &copy, NEW)?;
        let write = copy.begin_write()?;
        for entry in read.open_table(NUMBERS)?.iter()? {
            let (name, number) = entry?;
            write.open_table(NUMBERS)?.insert(name.value(), number.value())?;
        }
        write.commit()?;
        Ok(())
    }

    /// Waits until everything that was recorded before is in the file.
    pub fn flush(&self) {
        let mut state = self.shared.state.lock();
        state.is_wanted = true;
        self.shared.wake.notify_all();
        while state.is_wanted {
            self.shared.wake.wait(&mut state);
        }
    }

    /// What a series is made of between two times, the earliest first, and what held before that.
    pub(crate) fn pieces(&self, series: &Series, from: i64, to: i64) -> Result<Pieces, HistoryError> {
        // New values are looked at before the file is. So one that moves into a block meanwhile is in both, and never
        // in none of them.
        let (number, new) = {
            let state = self.shared.state.lock();
            let Some(number) = state.numbers.get(series).copied() else { return Ok(Pieces::default()) };
            (number, state.series.get(&number).map(|known| known.new.clone()).unwrap_or_default())
        };
        let read = self.shared.database.begin_read()?;
        let moved = read.open_table(NUMBERS)?.get(MOVED)?.map_or(0, |moved| moved.value());
        let mut new = new.into_iter().filter(|(piece, _)| *piece > moved).map(|(_, at)| at).peekable();
        let (blocks, summaries) = (read.open_table(BLOCKS)?, read.open_table(SUMMARIES)?);
        let begin = summaries.range((number, i64::MIN)..=(number, from))?.next_back().transpose()?;
        let begin = begin.map_or(from, |(key, _)| key.value().1);
        let mut pieces = Vec::new();
        for entry in summaries.range((number, begin)..=(number, to.max(begin)))? {
            let (key, summary) = entry?;
            let first = key.value().1;
            let summary: Summary = postcard::from_bytes(summary.value())?;
            let mut take = |until: i64| {
                let mut taken = Vec::new();
                while let Some(at) = new.next_if(|(at, _)| *at < until) {
                    taken.push(at);
                }
                taken
            };
            let between = take(first);
            if !between.is_empty() {
                pieces.push(Piece::Open(between));
            }
            let late = take(summary.last.0);
            pieces.push(if late.is_empty() {
                Piece::Packed { first, summary }
            } else {
                Piece::Open(merge(open_block(&blocks, number, first)?, late))
            });
        }
        let rest: Vec<At> = new.collect();
        if !rest.is_empty() {
            pieces.push(Piece::Open(rest));
        }
        Ok(Pieces { pieces, blocks: Some((number, blocks)) })
    }

    /// The last value of a series that is known, by its time.
    pub fn latest(&self, series: &Series) -> Option<Moment> {
        let state = self.shared.state.lock();
        state.series.get(state.numbers.get(series)?)?.last.clone().map(moment)
    }
}

pub(crate) fn moment((at, reading): At) -> Moment {
    Moment { at: Timestamp::from_millisecond(at).unwrap_or_default(), reading }
}

/// Values between two times.
#[derive(Default)]
pub(crate) struct Pieces {
    pub pieces: Vec<Piece>,
    blocks: Option<(u32, Blocks)>,
}

type Blocks = ReadOnlyTable<(u32, i64), &'static [u8]>;

pub(crate) enum Piece {
    /// Still in its block.
    Packed {
        first: i64,
        summary: Summary,
    },
    Open(Vec<At>),
}

impl Pieces {
    pub fn open(&self, first: i64) -> Result<Vec<At>, HistoryError> {
        let (number, blocks) = self.blocks.as_ref().ok_or_else(missing)?;
        open_block(blocks, *number, first)
    }
}

fn open_block(
    blocks: &impl ReadableTable<(u32, i64), &'static [u8]>,
    number: u32,
    first: i64,
) -> Result<Vec<At>, HistoryError> {
    unpack(blocks.get((number, first))?.ok_or_else(missing)?.value())
}

fn missing() -> HistoryError {
    HistoryError::Strange("a block is missing".into())
}

/// Puts new values between old ones. If two have the same time, the old one stays first.
fn merge(old: Vec<At>, new: Vec<At>) -> Vec<At> {
    let mut all = old;
    all.extend(new);
    all.sort_by_key(|(at, _)| *at);
    all
}

impl State {
    fn read(database: &Database) -> Result<Self, HistoryError> {
        let write = database.begin_write()?;
        let mut state = Self::default();
        let there = {
            // Opening a table makes it, so that all of them are there for whoever reads later.
            let (series, summaries) = (write.open_table(SERIES)?, write.open_table(SUMMARIES)?);
            let (new, numbers) = (write.open_table(NEW)?, write.open_table(NUMBERS)?);
            write.open_table(BLOCKS)?;
            for entry in series.iter()? {
                let (number, known) = entry?;
                let (number, known) = (number.value(), postcard::from_bytes(known.value())?);
                let last = summaries.range((number, i64::MIN)..=(number, i64::MAX))?.next_back().transpose()?;
                let last = last.map(|(_, summary)| postcard::from_bytes::<Summary>(summary.value())).transpose()?;
                state.know(number, known);
                if let (Some(known), Some(summary)) = (state.series.get_mut(&number), last) {
                    known.last = Some(summary.last);
                }
            }
            state.next = numbers.get(MOVED)?.map_or(0, |moved| moved.value()) + 1;
            for entry in new.iter()? {
                let (piece, written) = entry?;
                let written: Written = postcard::from_bytes(written.value())?;
                state.next = piece.value();
                for (number, at) in written.values {
                    if let Some(known) = state.series.get_mut(&number) {
                        known.add(piece.value(), at);
                    }
                }
                state.next += 1;
            }
            numbers.get(THERE)?.map(|there| there.value() as i64)
        };
        write.commit()?;
        if let Some(there) = there {
            state.silence(there, |_| true);
        }
        Ok(state)
    }

    fn know(&mut self, number: u32, series: Series) {
        self.numbers.insert(series.clone(), number);
        self.series.insert(number, Known { series, last: None, new: Vec::new() });
    }

    fn number(&mut self, series: &Series) -> u32 {
        if let Some(number) = self.numbers.get(series) {
            return *number;
        }
        let number = self.series.last_key_value().map_or(0, |(number, _)| number + 1);
        self.know(number, series.clone());
        self.not_written.series.push((number, series.clone()));
        number
    }

    fn add(&mut self, number: u32, at: At) {
        if let Some(known) = self.series.get_mut(&number) {
            known.add(self.next, at.clone());
            self.not_written.values.push((number, at));
        }
    }

    /// Nothing is known about these any more. Something that happened is over anyway.
    fn silence(&mut self, at: i64, whose: impl Fn(&Series) -> bool) {
        let gone = self.series.iter().filter(|(_, known)| known.series.kind == Kind::Holds && whose(&known.series));
        let gone = gone.filter_map(|(number, known)| Some((*number, known.last.as_ref()?)));
        let gone = gone.filter(|(_, last)| last.1 != Reading::Silence);
        let gone: Vec<(u32, i64)> = gone.map(|(number, last)| (number, last.0.max(at))).collect();
        for (number, at) in gone {
            self.add(number, (at, Reading::Silence));
        }
    }
}

impl Known {
    fn add(&mut self, piece: u64, at: At) {
        if self.last.as_ref().is_none_or(|last| last.0 <= at.0) {
            self.last = Some(at.clone());
        }
        let place = self.new.partition_point(|(_, before)| before.0 <= at.0);
        self.new.insert(place, (piece, at));
    }
}

/// The thread that writes.
struct Writer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    fn start(shared: Arc<Shared>) -> Self {
        let writes = shared.clone();
        let thread = thread::Builder::new().name("history".into()).spawn(move || writes.write()).ok();
        Self { shared, thread }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.shared.state.lock().is_over = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn write(&self) {
        // Pieces that couldn't be written, which is what happens when a disk is full. They wait here until they can.
        let mut waiting: Vec<(u64, Written)> = Vec::new();
        let (mut said, mut moved, mut bytes) = (Instant::now(), Instant::now(), 0);
        loop {
            let (is_over, is_wanted) = {
                let mut state = self.state.lock();
                if !state.is_over && !state.is_wanted {
                    self.wake.wait_for(&mut state, WRITE_EVERY);
                }
                let written = std::mem::take(&mut state.not_written);
                if !written.series.is_empty() || !written.values.is_empty() {
                    waiting.push((state.next, written));
                    state.next += 1;
                }
                (state.is_over, state.is_wanted)
            };
            if !waiting.is_empty() || is_over || is_wanted || said.elapsed() >= SAY_THERE_EVERY {
                match self.write_new(&waiting) {
                    Ok(more) => {
                        bytes += more;
                        waiting.clear();
                        said = Instant::now();
                    }
                    Err(error) => tracing::warn!(%error, "New values of devices can't be written, and are tried again"),
                }
            }
            if bytes > 0 && (bytes >= MOVE_AT_BYTES || moved.elapsed() >= MOVE_EVERY || is_over) && waiting.is_empty() {
                match self.move_new() {
                    Ok(()) => bytes = 0,
                    Err(error) => tracing::warn!(%error, "The history can't be packed, and is tried again"),
                }
                moved = Instant::now();
            }
            if is_wanted {
                self.state.lock().is_wanted = false;
                self.wake.notify_all();
            }
            if is_over {
                return;
            }
        }
    }

    fn write_new(&self, pieces: &[(u64, Written)]) -> Result<usize, HistoryError> {
        let write = self.database.begin_write()?;
        let mut bytes = 0;
        {
            let (mut series, mut new) = (write.open_table(SERIES)?, write.open_table(NEW)?);
            for (number, piece) in pieces {
                for (number, known) in &piece.series {
                    series.insert(number, postcard::to_stdvec(known)?.as_slice())?;
                }
                let packed = postcard::to_stdvec(piece)?;
                bytes += packed.len();
                new.insert(number, packed.as_slice())?;
            }
            let there = Timestamp::now().as_millisecond().max(0) as u64;
            write.open_table(NUMBERS)?.insert(THERE, there)?;
        }
        write.commit()?;
        Ok(bytes)
    }

    /// Moves the new values into blocks.
    fn move_new(&self) -> Result<(), HistoryError> {
        let (until, new) = {
            let state = self.state.lock();
            let until = state.next - 1;
            let new = |known: &Known| -> Vec<At> {
                known.new.iter().filter(|(piece, _)| *piece <= until).map(|(_, at)| at.clone()).collect()
            };
            let new: Vec<_> = state.series.iter().map(|(number, known)| (*number, new(known))).collect();
            (until, new)
        };
        let write = self.database.begin_write()?;
        for (number, new) in new {
            if !new.is_empty() {
                move_into_blocks(&write, number, new)?;
            }
        }
        write.open_table(NEW)?.retain(|piece, _| piece > until)?;
        write.open_table(NUMBERS)?.insert(MOVED, until)?;
        write.commit()?;
        for known in self.state.lock().series.values_mut() {
            known.new.retain(|(piece, _)| *piece > until);
        }
        Ok(())
    }
}

/// The block that a value of this time belongs into: the last one that begins before it, or else the first.
fn block_for(
    summaries: &impl ReadableTable<(u32, i64), &'static [u8]>,
    number: u32,
    at: i64,
) -> Result<Option<(i64, Summary)>, HistoryError> {
    let before = summaries.range((number, i64::MIN)..=(number, at))?.next_back().transpose()?;
    let found = match before {
        Some(found) => Some(found),
        None => summaries.range((number, i64::MIN)..=(number, i64::MAX))?.next().transpose()?,
    };
    found.map(|(key, summary)| Ok((key.value().1, postcard::from_bytes(summary.value())?))).transpose()
}

fn move_into_blocks(write: &WriteTransaction, number: u32, mut new: Vec<At>) -> Result<(), HistoryError> {
    let (mut blocks, mut summaries) = (write.open_table(BLOCKS)?, write.open_table(SUMMARIES)?);
    // From the latest to the earliest, so each block gets what belongs after its first value.
    while let Some((latest, _)) = new.last() {
        let before = block_for(&summaries, number, *latest)?;
        let all = match before {
            None => std::mem::take(&mut new),
            Some((first, summary)) => {
                let belongs = if *latest < first { 0 } else { new.partition_point(|(at, _)| *at < first) };
                let these = new.split_off(belongs);
                let is_after = these.first().is_some_and(|(at, _)| *at > summary.last.0);
                if is_after && summary.is_full {
                    these
                } else {
                    let old = open_block(&blocks, number, first)?;
                    blocks.remove((number, first))?;
                    summaries.remove((number, first))?;
                    merge(old, these)
                }
            }
        };
        let mut rest = all.as_slice();
        while !rest.is_empty() {
            let (count, bytes) = pack_some(rest)?;
            let (block, after) = rest.split_at(count);
            if let (Some((first, _)), Some(summary)) = (block.first(), Summary::of(block, !after.is_empty())) {
                blocks.insert((number, *first), bytes.as_slice())?;
                summaries.insert((number, *first), postcard::to_stdvec(&summary)?.as_slice())?;
            }
            rest = after;
        }
    }
    Ok(())
}
