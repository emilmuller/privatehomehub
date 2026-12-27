// Added by Private Home Hub, see ../../CHANGES.md.
//! Draws with another graphics card than the first one, to see how the app runs on a weaker computer: `HUB_CARD=intel`
//! takes the first one with that in its name, and `HUB_CARD=none` lets the processor draw.

use windows::Win32::Graphics::Dxgi::{IDXGIAdapter1, IDXGIFactory6};
use windows::core::Interface;

use super::occlusion::is_software_adapter;

/// The number of the graphics card to begin with.
pub(crate) fn first(factory: &IDXGIFactory6) -> u32 {
    let Ok(wanted) = std::env::var("HUB_CARD") else { return 0 };
    let wanted = wanted.to_lowercase();
    let is_wanted = |adapter: &IDXGIAdapter1| {
        // SAFETY: the description is copied out of the call.
        let Ok(about) = (unsafe { adapter.GetDesc1() }) else { return false };
        match wanted.as_str() {
            "none" => is_software_adapter(&about),
            _ => String::from_utf16_lossy(&about.Description).to_lowercase().contains(&wanted),
        }
    };
    // SAFETY: Direct3D says when there are no more.
    let adapter = |number| unsafe { factory.EnumAdapters(number) }.ok();
    let found = (0..).map_while(adapter).position(|adapter| adapter.cast().is_ok_and(|adapter| is_wanted(&adapter)));
    if found.is_none() {
        log::warn!("no graphics card is called {wanted}");
    }
    found.unwrap_or(0) as u32
}
