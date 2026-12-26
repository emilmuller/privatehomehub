// Added by Private Home Hub, see ../../CHANGES.md.
//! How long the graphics card works on the frames of the windows.
//!
//! The app draws less when that is too long for the screen, so it has to know. Two time stamps go along with each frame,
//! and nothing ever waits for them: they are read when a later frame is drawn.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use anyhow::{Context as _, Result};
use gpui_util::ResultExt as _;
use parking_lot::Mutex;
use windows::Win32::{
    Foundation::S_OK,
    Graphics::Direct3D11::{
        D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC,
        D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT, ID3D11Asynchronous, ID3D11Device, ID3D11DeviceContext,
        ID3D11Query,
    },
};
use windows::core::Interface;

/// Nobody needs older ones than this many frames.
const MOST: usize = 512;
/// So many frames may be with the graphics card at once. Others go without a time.
const TURNS: usize = 6;

static IS_WANTED: AtomicBool = AtomicBool::new(false);
static TIMES: Mutex<Vec<Duration>> = Mutex::new(Vec::new());

/// The times of the frames that are done since the last call, of all windows. Frames are only timed once somebody has
/// asked.
pub fn take() -> Vec<Duration> {
    IS_WANTED.store(true, Ordering::Relaxed);
    std::mem::take(&mut *TIMES.lock())
}

/// Times the frames of one window.
#[derive(Default)]
pub(crate) struct Clock {
    turns: Vec<Turn>,
    /// The one that times the frame which is drawn now.
    now: Option<usize>,
    has_failed: bool,
}

struct Turn {
    /// Tells whether the time stamps can be compared, and what they count.
    whole: ID3D11Query,
    began: ID3D11Query,
    ended: ID3D11Query,
    is_out: bool,
}

impl Clock {
    /// Before the first thing that is drawn.
    pub(crate) fn begin(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext) {
        if !IS_WANTED.load(Ordering::Relaxed) || self.has_failed {
            return;
        }
        self.now = self.try_begin(device, context).log_err().unwrap_or_else(|| {
            self.has_failed = true;
            None
        });
    }

    fn try_begin(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext) -> Result<Option<usize>> {
        for turn in self.turns.iter_mut().filter(|turn| turn.is_out) {
            let Some(time) = turn.read(context)? else { continue };
            turn.is_out = false;
            let mut times = TIMES.lock();
            if let Some(time) = time
                && times.len() < MOST
            {
                times.push(time);
            }
        }
        let free = self.turns.iter().position(|turn| !turn.is_out);
        let turn = match free {
            Some(turn) => turn,
            None if self.turns.len() < TURNS => {
                self.turns.push(Turn::new(device)?);
                self.turns.len() - 1
            }
            None => return Ok(None),
        };
        // SAFETY: the queries belong to the device of this context, and `end` ends what begins here.
        unsafe {
            context.Begin(&self.turns[turn].whole);
            context.End(&self.turns[turn].began);
        }
        Ok(Some(turn))
    }

    /// After the last thing that is drawn.
    pub(crate) fn end(&mut self, context: &ID3D11DeviceContext) {
        let Some(turn) = self.now.take() else { return };
        let turn = &mut self.turns[turn];
        turn.is_out = true;
        // SAFETY: `try_begin` has begun these.
        unsafe {
            context.End(&turn.ended);
            context.End(&turn.whole);
        }
    }
}

impl Turn {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let query = |what: D3D11_QUERY| -> Result<ID3D11Query> {
            let wanted = D3D11_QUERY_DESC { Query: what, MiscFlags: 0 };
            let mut query = None;
            // SAFETY: both live until the call is over.
            unsafe { device.CreateQuery(&wanted, Some(&mut query))? };
            query.context("no query")
        };
        Ok(Self {
            whole: query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
            began: query(D3D11_QUERY_TIMESTAMP)?,
            ended: query(D3D11_QUERY_TIMESTAMP)?,
            is_out: false,
        })
    }

    /// Nothing if the graphics card is not done, and no time if it changed its pace in the middle.
    fn read(&self, context: &ID3D11DeviceContext) -> Result<Option<Option<Duration>>> {
        let Some(whole) = answer::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>(&self.whole, context)? else { return Ok(None) };
        let (Some(began), Some(ended)) = (answer::<u64>(&self.began, context)?, answer::<u64>(&self.ended, context)?)
        else {
            return Ok(None);
        };
        let can_compare = !whole.Disjoint.as_bool() && whole.Frequency > 0 && ended >= began;
        Ok(Some(can_compare.then(|| Duration::from_secs_f64((ended - began) as f64 / whole.Frequency as f64))))
    }
}

/// What a query says, as soon as it does.
fn answer<T: Default>(query: &ID3D11Query, context: &ID3D11DeviceContext) -> Result<Option<T>> {
    let query: ID3D11Asynchronous = query.cast()?;
    let mut answer = T::default();
    // SAFETY: `answer` is as large as Direct3D is told. The method of the crate makes no difference between an answer and
    // none yet, so this calls the one below it.
    let said = unsafe {
        (Interface::vtable(context).GetData)(
            Interface::as_raw(context),
            query.as_raw(),
            (&raw mut answer).cast(),
            size_of::<T>() as u32,
            D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
        )
    };
    said.ok()?;
    Ok((said == S_OK).then_some(answer))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;

    use super::*;
    use crate::fast::layers::tests::create_device;

    #[test]
    fn frames_have_a_time_once_somebody_asks() -> Result<()> {
        let (device, context) = create_device(D3D_DRIVER_TYPE_WARP).context("there is no WARP device")?;
        let mut clock = Clock::default();
        clock.begin(&device, &context);
        clock.end(&context);
        assert!(clock.turns.is_empty(), "nobody has asked");

        assert!(take().is_empty());
        let start = Instant::now();
        let mut times = Vec::new();
        while times.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(10), "no frame has a time");
            clock.begin(&device, &context);
            clock.end(&context);
            // SAFETY: the context belongs to this thread.
            unsafe { context.Flush() };
            std::thread::sleep(Duration::from_millis(5));
            times = take();
        }
        assert!(!clock.has_failed && clock.turns.len() <= TURNS);
        assert!(times.iter().all(|time| *time < Duration::from_secs(1)), "{times:?}");
        Ok(())
    }
}
