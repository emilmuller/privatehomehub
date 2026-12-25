# What is different here

This is [gpui-fast-d3d11](https://crates.io/crates/gpui-fast-d3d11) 0.1.24, which draws the windows of the app on Windows, with two additions. `fast::shared_textures` lets a window show what another device on the same graphics card draws, without a copy through the memory of the computer. The renderer for the other systems, gpui-fast-wgpu, has the same as `WgpuContext::create_dynamic_texture`. `fast::written_textures` shows the frames of a video without laying out the whole window for each of them.

- `src/fast/shared_textures.rs` and `src/fast/written_textures.rs` are new.
- `src/fast/dynamic_textures.rs` has `device`, `put`, `take` and `size_of`, lets the new modules use `create_texture_2d` and `create_view`, and counts in `view` how often a frame draws one of their textures.
- `src/fast/mod.rs` names the new modules.

For a new version, copy it over this folder and add these again. When gpui-fast has its own way to do this for Direct3D 11, delete the folder and the line below `[patch.crates-io]` in `Cargo.toml`.
