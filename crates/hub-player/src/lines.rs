//! Reads a file from far away in chunks, ahead of what is needed.

use std::{
    collections::BTreeMap,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

use crate::player::lock;

const CHUNK: u64 = 512 << 10;
/// How many chunks are read ahead, and how many are kept that were played already.
const AHEAD: u64 = 48;
const BEHIND: u64 = 16;
/// How often a chunk is asked for before somebody hears about it.
const PATIENCE: u32 = 3;

/// Where a video comes from. Reading can take its time, every call is on a thread of its own.
pub trait Source: Send + Sync + 'static {
    fn size(&self) -> u64;
    fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>>;
}

impl Source for Vec<u8> {
    fn size(&self) -> u64 {
        self.len() as u64
    }

    fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        Ok(self[range.start as usize..range.end as usize].to_vec())
    }
}

pub struct Lines {
    source: Box<dyn Source>,
    size: u64,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// `None` while it is on its way.
    chunks: BTreeMap<u64, Option<Arc<[u8]>>>,
    /// The chunk that is played now.
    now: u64,
    trouble: Option<String>,
    stopped: bool,
}

impl State {
    fn window(&self) -> Range<u64> {
        self.now.saturating_sub(BEHIND)..self.now + AHEAD
    }
}

impl Lines {
    pub fn new(source: Box<dyn Source>) -> Self {
        Self { size: source.size(), source, state: Mutex::default(), changed: Condvar::new() }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// What went wrong, for as long as it does. It is tried again and again.
    pub fn trouble(&self) -> Option<String> {
        lock(&self.state).trouble.clone()
    }

    pub fn stop(&self) {
        lock(&self.state).stopped = true;
        self.changed.notify_all();
    }

    /// From here on, chunks are read ahead.
    pub fn play_from(&self, place: u64) {
        let mut state = lock(&self.state);
        if state.now != place / CHUNK {
            state.now = place / CHUNK;
            let window = state.window();
            // Others are only kept for as long as somebody may be waiting for them.
            state.chunks.retain(|chunk, data| data.is_none() || window.contains(chunk));
            self.changed.notify_all();
        }
    }

    /// Up to where everything is here, counted from what is played now.
    pub fn loaded(&self) -> u64 {
        let state = lock(&self.state);
        let mut next = state.now;
        while state.chunks.get(&next).is_some_and(Option::is_some) {
            next += 1;
        }
        (next * CHUNK).min(self.size)
    }

    /// Reads ahead until everything stops. Several threads can do this.
    pub fn read_ahead(&self) {
        loop {
            let next = {
                let mut state = lock(&self.state);
                loop {
                    if state.stopped {
                        return;
                    }
                    let end = (state.now + AHEAD).min(self.size.div_ceil(CHUNK));
                    if let Some(next) = (state.now..end).find(|chunk| !state.chunks.contains_key(chunk)) {
                        break next;
                    }
                    state = self.changed.wait(state).unwrap_or_else(|broken| broken.into_inner());
                }
            };
            if self.chunk(next).is_err() {
                return;
            }
        }
    }

    /// Only fails when everything stops.
    fn chunk(&self, chunk: u64) -> io::Result<Arc<[u8]>> {
        let mut state = lock(&self.state);
        loop {
            if state.stopped {
                return Err(io::Error::other("nobody watches any more"));
            }
            match state.chunks.get(&chunk) {
                Some(Some(data)) => return Ok(data.clone()),
                Some(None) => state = self.changed.wait(state).unwrap_or_else(|broken| broken.into_inner()),
                None => break,
            }
        }
        state.chunks.insert(chunk, None);
        drop(state);
        let mut tries = 0;
        let range = chunk * CHUNK..((chunk + 1) * CHUNK).min(self.size);
        let data = loop {
            let wrong = match self.source.read(range.clone()) {
                Ok(data) if data.len() as u64 == range.end - range.start => break data,
                Ok(_) => "a part of it is missing".to_owned(),
                Err(error) => error.to_string(),
            };
            tries += 1;
            let mut state = lock(&self.state);
            if tries >= PATIENCE {
                state.trouble = Some(wrong);
            }
            let wait = Duration::from_millis(250 << tries.min(4));
            let (mut state, _) = self
                .changed
                .wait_timeout_while(state, wait, |state| !state.stopped)
                .unwrap_or_else(|broken| broken.into_inner());
            if state.stopped {
                state.chunks.remove(&chunk);
                return Err(io::Error::other("nobody watches any more"));
            }
        };
        let data: Arc<[u8]> = data.into();
        let mut state = lock(&self.state);
        state.trouble = None;
        state.chunks.insert(chunk, Some(data.clone()));
        self.changed.notify_all();
        Ok(data)
    }

    pub fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        let mut all = Vec::with_capacity((range.end - range.start) as usize);
        let mut at = range.start;
        while at < range.end {
            let chunk = self.chunk(at / CHUNK)?;
            let from = (at % CHUNK) as usize;
            let to = chunk.len().min(from + (range.end - at) as usize);
            all.extend_from_slice(&chunk[from..to]);
            at += (to - from) as u64;
        }
        Ok(all)
    }
}

/// Reads from the start to the end, or from anywhere else.
pub struct Reader {
    lines: Arc<Lines>,
    at: u64,
    /// The chunk that was read last. Most reads are small.
    chunk: Option<(u64, Arc<[u8]>)>,
}

impl Reader {
    pub fn new(lines: Arc<Lines>) -> Self {
        Self { lines, at: 0, chunk: None }
    }
}

impl Read for Reader {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.lines.size || to.is_empty() {
            return Ok(0);
        }
        let wanted = self.at / CHUNK;
        let chunk = match &self.chunk {
            Some((number, data)) if *number == wanted => data,
            _ => &self.chunk.insert((wanted, self.lines.chunk(wanted)?)).1,
        };
        let rest = &chunk[(self.at % CHUNK) as usize..];
        let count = rest.len().min(to.len());
        to[..count].copy_from_slice(&rest[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.lines.size.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = to.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.at)
    }
}
