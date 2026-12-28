# What is different here

This is [gpui-fast-web](https://crates.io/crates/gpui-fast-web) 0.1.24, which puts the app into a page, with two changes. A picture that the browser has read goes straight to the graphics card (`src/fast/pictures.rs`, with `WgpuContext::dynamic_texture_of` in `vendor/gpui-fast-wgpu`). And an app can have more than one window. The first one fills the page. Every further one, such as a dialog, is a box above it with a canvas of its own, which somebody can move and resize. A window waits for its dialog here as well.

- `src/in_page.rs` is new. It has the boxes, their order, and which window gets the keys. It explains what a page can style.
- `src/platform.rs` opens every kind of window except for anchored popups, and makes canvases ahead of time where windows cannot share a graphics device (WebGL).
- `src/window.rs` has `WebWindowInner::{handle, stack, frame}`. Bounds, moving, maximizing, showing and activating ask those.
- `src/events.rs` brings a window to the front when somebody presses on it, moves it with the pointer, and leaves out what goes to a window that waits.
- `src/ime_mirror.rs` no longer takes the focus as soon as there is a window. The window that is in front does.

For a new version, copy it over this folder and add these again.
