//! For one run only: which way to bend the screen at the edge of a window looks right, and what each of them costs.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
use hub_glass::{Edge, INDEX};
#[cfg(windows)]
#[path = "../../src/screen/effects.rs"]
#[allow(unsafe_code)]
mod effects;
#[cfg(windows)]
#[path = "../../src/screen/private.rs"]
#[allow(unsafe_code, dead_code)]
mod private;
#[cfg(windows)]
#[path = "../../src/screen/rim.rs"]
#[allow(unsafe_code)]
mod rim;
#[cfg(windows)]
#[path = "ways.rs"]
mod ways;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    ways::all()
}
