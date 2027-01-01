# What is different here

This is [gpui-fast-wgpu](https://crates.io/crates/gpui-fast-wgpu) 0.1.24, which draws the windows of the app on Linux and other systems without Direct3D, with a few additions: glass, the icon of the assistant, and emoji that are always in color. A pane of glass comes with the scene as a picture whose number `hub_glass` knows, and is drawn by `hub_glass::Painter` in its place in the order. It shows what the window has drawn below it. The icon comes the same way, and `hub_glass::spark::Painter` draws it for each frame anew.

- `src/fast/spark.rs` is new. It finds the icons.
- `src/fast/glass.rs` is new. It finds the panes and how large each is shown, and cuts the opaque rectangles in pieces, because those are drawn front to back and glass must not show what lies above it.
- `src/fast/canvas.rs` is new. Glass looks at what the window has drawn. With OpenGL, and in browsers without WebGPU, that is only possible when it is drawn on a picture of our own first, so `src/wgpu_renderer.rs` does that there. With WebGPU, it asks the browser for a canvas that can be looked at.
- `src/fast/gpu_time.rs` is new. It says how long the graphics card works on each frame, as `vendor/gpui-fast-d3d11` does. `src/wgpu_context.rs` asks for the time stamps where there are any, and `src/fast/frame.rs` puts one at the start of a frame and one at the end.
- `src/fast/frame.rs` has `StepKind::Glass` and `StepKind::Spark`, and `StepKind::Opaque` holds which rectangles it draws. A pass ends before glass and goes on after it.
- `src/fast/layers/raster.rs`, `src/fast/mod.rs` and `src/wgpu_renderer.rs` hand the painters through.
- `src/fast/emoji.rs` is new. What the font of a text doesn't have is looked for in the emoji font first, because other fonts have some emoji only in black. `src/cosmic_text_system.rs` begins with it, and lets the emoji font be the font of a text.
- `src/fast/dynamic_textures.rs` has `WgpuContext::dynamic_texture_of`, for a picture that the browser has read.
- `Cargo.toml` depends on `hub-glass` and `unicode-script`, and looks for the system's library for fonts when the app starts instead of linking it. The hub, which shares these crates, starts on a server without it.

For a new version, copy it over this folder and add these again. `vendor/gpui-fast-d3d11` has the same for Windows.
