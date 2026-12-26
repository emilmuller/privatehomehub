# What is different here

This is [gpui-fast-d3d11](https://crates.io/crates/gpui-fast-d3d11) 0.1.24, which draws the windows of the app on Windows, with eight additions. `fast::shared_textures` lets a window show what another device on the same graphics card draws, without a copy through the memory of the computer. The renderer for the other systems, gpui-fast-wgpu, has the same as `WgpuContext::create_dynamic_texture`. `fast::written_textures` shows the frames of a video without laying out the whole window for each of them. `fast::ready_textures` brings pictures to the graphics card in the background, so that no window waits for that. `fast::glass` draws panes of glass that show what the window has drawn below them. `fast::spark` lets `hub_glass::spark` draw the icon of the assistant in its place, for each frame anew. And a window can lie on glass of its own that shows what is behind it, see `hub_glass::screen`. `fast::gpu_time` tells how long the graphics card works on the frames, so that the app can draw less on a weak one. And with `HUB_CARD` in the environment it draws with another graphics card than the first one, for trying that out.

- `src/fast/shared_textures.rs`, `src/fast/written_textures.rs`, `src/fast/ready_textures.rs`, `src/fast/gpu_time.rs` and `src/fast/other_card.rs` are new.
- `src/fast/dynamic_textures.rs` has `device`, `put`, `take` and `size_of`, lets the new modules use `create_texture_2d` and `create_view`, and counts in `view` how often a frame draws one of their textures.
- `src/fast/glass.rs` and `src/fast/spark.rs` are new. A pane is as large as its picture is shown, also while it grows.
- `src/fast/frame.rs` and `src/fast/partial.rs` draw panes in their place in the order, and opaque rectangles in pieces, because those are drawn front to back and glass needs what is below it first. They draw the icon of the assistant in its place too, and count it as something that may be different in every frame.
- `src/directx_atlas.rs` takes the texture of a picture that is ready (`allocate_ready`, `add_texture` and `is_ready`), and lets go of all of them when the graphics card was reset.
- `src/directx_renderer.rs` calls `ready_textures::sweep` in `draw`, draws a part of the opaque rectangles, puts what the window draws in front of its glass (`CreateTargetForHwnd` with `true`), and has a `gpu_time::Clock` that runs while a frame is drawn.
- `src/directx_devices.rs` begins with the graphics card that `other_card::first` says.
- `src/fast/mod.rs` names the new modules, and lets go of the textures when no window is left. `Cargo.toml` depends on `hub-glass`.

The tests of this crate need a file that only gpui-fast's own repository has. To run the one of `ready_textures`, copy the folder, keep only `create_device` and `read_back_bgra` in `src/fast/layers/tests.rs`, and run `cargo test --features test-support ready_textures` there.

For a new version, copy it over this folder and add these again. When gpui-fast has its own way to do this for Direct3D 11, delete the folder and the line below `[patch.crates-io]` in `Cargo.toml`.
