// Added by Private Home Hub, see ../../CHANGES.md.
//! How long the graphics card works on the frames of the windows, as `vendor/gpui-fast-d3d11` tells for Windows.
//!
//! The app draws less when that is too long for the screen, so it has to know. Two time stamps go along with each frame,
//! and nothing ever waits for them: they are read when a later frame is drawn. A browser rounds them to a tenth of a
//! millisecond, and with WebGL there are none.

use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::Duration,
};

/// What a graphics card has to be asked for before it tells the time.
pub(crate) const NEEDS: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY;
/// Nobody needs older ones than this many frames.
const MOST: usize = 512;
/// So many frames may be with the graphics card at once. Others go without a time.
const TURNS: usize = 6;
/// When the frame began, and when it was done.
const STAMPS: u64 = 2 * size_of::<u64>() as u64;

static IS_WANTED: AtomicBool = AtomicBool::new(false);
static TIMES: Mutex<Vec<Duration>> = Mutex::new(Vec::new());

/// The times of the frames that are done since the last call, of all windows. Frames are only timed once somebody has
/// asked.
pub fn take() -> Vec<Duration> {
    IS_WANTED.store(true, Ordering::Relaxed);
    std::mem::take(&mut *TIMES.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Times the frames of one window.
#[derive(Default)]
pub(crate) struct Clock {
    turns: Vec<Turn>,
    /// The one that times the frame which is drawn now.
    now: Option<usize>,
}

struct Turn {
    stamps: wgpu::QuerySet,
    /// The graphics card writes them here, and then to where they can be read.
    written: wgpu::Buffer,
    read: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

const FREE: u8 = 0;
const OUT: u8 = 1;
const THERE: u8 = 2;
const FAILED: u8 = 3;

impl Clock {
    /// Before the first thing that is drawn.
    pub(crate) fn begin(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder) {
        if !IS_WANTED.load(Ordering::Relaxed) || !device.features().contains(NEEDS) {
            return;
        }
        for turn in &self.turns {
            let Some(time) = turn.time(queue.get_timestamp_period()) else { continue };
            let mut times = TIMES.lock().unwrap_or_else(PoisonError::into_inner);
            if times.len() < MOST {
                times.push(time);
            }
        }
        let free = self.turns.iter().position(|turn| turn.state.load(Ordering::Acquire) == FREE);
        self.now = free.or_else(|| {
            (self.turns.len() < TURNS).then(|| {
                self.turns.push(Turn::new(device));
                self.turns.len() - 1
            })
        });
        if let Some(turn) = self.now {
            self.turns[turn].stamp(0, encoder);
        }
    }

    /// After the last thing that is drawn.
    pub(crate) fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(turn) = self.now.map(|turn| &self.turns[turn]) else { return };
        turn.stamp(1, encoder);
        encoder.resolve_query_set(&turn.stamps, 0..2, &turn.written, 0);
        encoder.copy_buffer_to_buffer(&turn.written, 0, &turn.read, 0, STAMPS);
    }

    /// Once the graphics card has the frame.
    pub(crate) fn sent(&mut self) {
        let Some(turn) = self.now.take().map(|turn| &self.turns[turn]) else { return };
        turn.state.store(OUT, Ordering::Release);
        let state = turn.state.clone();
        turn.read.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            state.store(if result.is_ok() { THERE } else { FAILED }, Ordering::Release);
        });
    }
}

impl Turn {
    fn new(device: &wgpu::Device) -> Self {
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("time of a frame"),
                size: STAMPS,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            stamps: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("time of a frame"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            written: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            state: Arc::default(),
        }
    }

    /// Browsers only take the time at the beginning or the end of a pass, so this is one that does nothing else.
    fn stamp(&self, index: u32, encoder: &mut wgpu::CommandEncoder) {
        encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("time of a frame"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.stamps,
                beginning_of_pass_write_index: (index == 0).then_some(index),
                end_of_pass_write_index: (index == 1).then_some(index),
            }),
        });
    }

    /// How long the frame took, if the graphics card has said so since the last call. `period` is how many nanoseconds
    /// it counts at once.
    fn time(&self, period: f32) -> Option<Duration> {
        let state = self.state.load(Ordering::Acquire);
        if state != THERE {
            return None;
        }
        let stamps: [u64; 2] = {
            let bytes = self.read.slice(..).get_mapped_range().ok()?;
            bytemuck::pod_read_unaligned(&bytes)
        };
        self.read.unmap();
        self.state.store(FREE, Ordering::Release);
        between(stamps, period)
    }
}

/// Some graphics cards say 0 for a pass in which nothing is drawn.
fn between([began, ended]: [u64; 2], period: f32) -> Option<Duration> {
    let ticks = ended.checked_sub(began).filter(|_| began > 0)?;
    Some(Duration::from_nanos((ticks as f64 * f64::from(period)) as u64))
}
