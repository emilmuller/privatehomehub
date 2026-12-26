//! Glass over whatever a window has drawn, such as a photo, a video or a page that scrolls. It blurs what is behind it,
//! bends the light at its round edge like real glass, and lets only as much of it through as the words on it need.
//!
//! gpui can't look at what it has drawn so far, so this belongs into the middle of its renderer. To gpui a pane is a
//! texture that somebody else fills in (`DynamicTexture::new_gpu`). It puts that in its place among everything else that
//! is drawn, and when the renderer comes across it, it asks here what the glass is like ([`glass_of`]) and lets the
//! `Painter` for its graphics interface paint it. The renderers in `vendor` do that. A renderer that doesn't know about
//! glass leaves the place empty, see [`IS_THERE`].
//!
//! The picture is the same everywhere, because there is only one shader (`glass.wgsl`).
//!
//! The assistant's icon is of the same kind: liquid glass that moves, and that the renderer draws for every frame. See
//! [`spark`].

mod blur;
mod pane;

#[cfg(windows)]
mod on_direct3d;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_family = "wasm"))]
mod on_wgpu;
#[cfg(windows)]
pub mod screen;
pub mod spark;

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

pub use pane::{Arrow, Behind, Edge, Glass, Light, Pane, Range, Shadow, Side, Through};

#[cfg(windows)]
pub use on_direct3d::Painter;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_family = "wasm"))]
pub use on_wgpu::{Painter, Target};

/// Whether the renderer on this system paints glass. If not, use something that nobody has to see through.
pub const IS_THERE: bool = cfg!(any(windows, target_os = "linux", target_os = "freebsd", target_family = "wasm"));

/// What each pane is made of, by the number of its texture. gpui draws all windows on one thread, so nobody ever waits
/// for this.
static PANES: Mutex<Option<HashMap<u32, Glass>>> = Mutex::new(None);

fn panes() -> MutexGuard<'static, Option<HashMap<u32, Glass>>> {
    PANES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Makes the texture with this number a pane of glass, or changes the pane it is. Says whether that is something new.
pub fn put(texture: u32, glass: Glass) -> bool {
    panes().get_or_insert_default().insert(texture, glass) != Some(glass)
}

/// The texture is gone.
pub fn take(texture: u32) {
    if let Some(panes) = panes().as_mut() {
        panes.remove(&texture);
    }
}

/// What this texture is made of, if it is glass.
pub fn glass_of(texture: u32) -> Option<Glass> {
    panes().as_ref()?.get(&texture).copied()
}
