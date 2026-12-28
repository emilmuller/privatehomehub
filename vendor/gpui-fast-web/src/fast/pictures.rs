//! Pictures that the browser has read, as textures of a window. They go straight from the browser to the graphics card,
//! so nothing of them takes up memory of the app.

use std::{cell::RefCell, collections::HashMap};

use anyhow::Context as _;
use gpui_renderer_wgpu::{WgpuContext, WgpuDynamicTexture};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use wasm_bindgen::JsValue;
use web_sys::{HtmlCanvasElement, ImageBitmap};

thread_local! {
    /// What draws each window, by where its canvas is. With WebGL, no two windows share one.
    static WINDOWS: RefCell<HashMap<usize, WgpuContext>> = RefCell::default();
}

fn place(canvas: &HtmlCanvasElement) -> usize {
    let canvas: &JsValue = canvas.as_ref();
    std::ptr::from_ref(canvas).addr()
}

/// `canvas` has to stay where it is until [`forget`].
pub(crate) fn remember(canvas: &HtmlCanvasElement, context: &WgpuContext) {
    WINDOWS.with_borrow_mut(|all| all.insert(place(canvas), context.clone()));
}

pub(crate) fn forget(canvas: &HtmlCanvasElement) {
    WINDOWS.with_borrow_mut(|all| all.remove(&place(canvas)));
}

/// Brings a picture to the graphics card, for this window. Paint it only there. The picture itself is empty afterwards.
pub fn texture_of(picture: &ImageBitmap, window: &gpui::Window) -> anyhow::Result<WgpuDynamicTexture> {
    let handle = HasWindowHandle::window_handle(window).ok().context("the window is gone")?;
    let RawWindowHandle::WebCanvas(canvas) = handle.as_raw() else { anyhow::bail!("the window has no canvas") };
    let context = WINDOWS.with_borrow(|all| all.get(&canvas.obj.as_ptr().addr()).cloned());
    context.context("nothing draws this window")?.dynamic_texture_of(picture)
}
