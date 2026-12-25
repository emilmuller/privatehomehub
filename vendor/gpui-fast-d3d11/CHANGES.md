# What is different here

This is [gpui-fast-d3d11](https://crates.io/crates/gpui-fast-d3d11) 0.1.24, which draws the windows of the app on Windows, with four additions. `fast::shared_textures` lets a window show what another device on the same graphics card draws, without a copy through the memory of the computer. The renderer for the other systems, gpui-fast-wgpu, has the same as `WgpuContext::create_dynamic_texture`. `fast::written_textures` shows the frames of a video without laying out the whole window for each of them. `fast::glass` draws panes of glass that show what the window has drawn below them. And a window can lie on glass of its own that shows what is behind it, see `hub_glass::screen`, with corners that are rounder than those of the system.

- `src/fast/shared_textures.rs` and `src/fast/written_textures.rs` are new.
- `src/fast/dynamic_textures.rs` has `device`, `put`, `take` and `size_of`, lets the new modules use `create_texture_2d` and `create_view`, and counts in `view` how often a frame draws one of their textures.
- `src/fast/glass.rs` and `src/fast/corners.rs` are new.
- `src/fast/frame.rs` and `src/fast/partial.rs` draw panes in their place in the order, and opaque rectangles in pieces, because those are drawn front to back and glass needs what is below it first.
- `src/directx_renderer.rs` draws a part of the opaque rectangles, puts what the window draws in front of its glass (`CreateTargetForHwnd` with `true`), and cuts its corners before each frame is shown.
- `src/fast/mod.rs` names the new modules, and `Cargo.toml` depends on `hub-glass`.

For a new version, copy it over this folder and add these again. When gpui-fast has its own way to do this for Direct3D 11, delete the folder and the line below `[patch.crates-io]` in `Cargo.toml`.
