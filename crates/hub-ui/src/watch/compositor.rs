//! How many pictures Windows itself has brought to the screens. It puts all windows together for each of them, with
//! whatever is blurred behind them, so it can be too slow even if every window is fast.
#![allow(unsafe_code)]

use gpui_kit::Global;
use windows::{
    Win32::{
        Graphics::DirectComposition::{
            COMPOSITION_FRAME_ID_COMPLETED, COMPOSITION_FRAME_ID_TYPE, COMPOSITION_FRAME_STATS, COMPOSITION_TARGET_ID,
            COMPOSITION_TARGET_STATS,
        },
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
    core::{HRESULT, PCSTR, s, w},
};

type FrameId = unsafe extern "system" fn(COMPOSITION_FRAME_ID_TYPE, *mut u64) -> HRESULT;
type Statistics =
    unsafe extern "system" fn(u64, *mut COMPOSITION_FRAME_STATS, u32, *mut COMPOSITION_TARGET_ID, *mut u32) -> HRESULT;
type TargetStatistics =
    unsafe extern "system" fn(u64, *const COMPOSITION_TARGET_ID, *mut COMPOSITION_TARGET_STATS) -> HRESULT;

/// Windows 11 counts them. Windows 10 doesn't have these functions, and an app that asks for them there doesn't start.
pub(super) struct Compositor {
    frame_id: FrameId,
    statistics: Statistics,
    target_statistics: TargetStatistics,
    before: Vec<Count>,
}

impl Global for Compositor {}

#[derive(Clone, Copy)]
struct Count {
    screen: COMPOSITION_TARGET_ID,
    shown: u32,
    refreshes: u32,
}

const MOST_SCREENS: usize = 16;

impl Compositor {
    pub fn find() -> Option<Self> {
        // SAFETY: these are the functions with these names, as `dcomp.h` declares them. The library stays, because the app
        // draws with it.
        unsafe {
            let library = LoadLibraryW(w!("dcomp.dll")).ok()?;
            let find = |name: PCSTR| GetProcAddress(library, name);
            Some(Self {
                frame_id: std::mem::transmute::<_, FrameId>(find(s!("DCompositionGetFrameId"))?),
                statistics: std::mem::transmute::<_, Statistics>(find(s!("DCompositionGetStatistics"))?),
                target_statistics: std::mem::transmute::<_, TargetStatistics>(find(s!(
                    "DCompositionGetTargetStatistics"
                ))?),
                before: Vec::new(),
            })
        }
    }

    /// For the screen that has shown the most since the last call: how many pictures it got, and how many it could have
    /// shown.
    pub fn shown(&mut self) -> Option<(u32, u32)> {
        let now = self.count()?;
        let since = now.iter().filter_map(|now| {
            let before = self.before.iter().find(|before| before.screen == now.screen)?;
            Some((now.shown.wrapping_sub(before.shown), now.refreshes.wrapping_sub(before.refreshes)))
        });
        let most = since.max();
        self.before = now;
        most
    }

    fn count(&self) -> Option<Vec<Count>> {
        let mut frame = 0;
        let mut about = COMPOSITION_FRAME_STATS::default();
        let mut screens = [COMPOSITION_TARGET_ID::default(); MOST_SCREENS];
        let mut found = 0;
        // SAFETY: everything that Windows writes to lives until the calls are over, and is as large as it is told.
        unsafe {
            (self.frame_id)(COMPOSITION_FRAME_ID_COMPLETED, &mut frame).ok().ok()?;
            (self.statistics)(frame, &mut about, MOST_SCREENS as u32, screens.as_mut_ptr(), &mut found).ok().ok()?;
        }
        let screens = &screens[..MOST_SCREENS.min(found as usize)];
        let count = |screen: &COMPOSITION_TARGET_ID| {
            let mut about = COMPOSITION_TARGET_STATS::default();
            // SAFETY: as above.
            unsafe { (self.target_statistics)(frame, screen, &mut about) }.ok().ok()?;
            let shown = about.presentedStats;
            Some(Count { screen: *screen, shown: shown.presentCount, refreshes: shown.refreshCount })
        };
        Some(screens.iter().filter_map(count).collect())
    }
}
