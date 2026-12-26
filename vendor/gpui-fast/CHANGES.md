# What is different here

This is [gpui-fast](https://crates.io/crates/gpui-fast) 0.1.24, which lays out and paints the windows of the app on every system, with one change: while something is dragged, only what changed is drawn again.

gpui builds every view of a window again on each move of the pointer during a drag, and for each frame of an animation meanwhile. With this change, views keep what they drew last, as they do at any other time. Everything is drawn anew once when a drag begins and when it ends, because hover styles are off and drop styles are on in between.

- `src/fast/retained.rs` has `note_dragged` and `follow_drag`, and `RetainedState::dragged`. `reusable_record` no longer gives up during a drag.
- `src/fast/splice.rs` doesn't either, in `splice_layout` and `splice_cached`.
- `src/window.rs` calls `follow_drag` instead of `refresh` when the pointer moves in a drag.
- `src/fast/tests/drag.rs` has the tests.
- `Cargo.toml` allows unused imports, because cargo shows the warnings of a crate in a folder.

For views this means the same as always: whoever changes something while the pointer moves calls `cx.notify()`.

The published crate lacks some files that its tests need: `examples/image/exif-orientation-rotate-180.jpg`, `test_fonts` and `assets/fonts`. To run the tests, copy the folder, put empty files there, add `static_assertions = "1"` to the dev-dependencies and `#![feature(drop_guard)]` to `src/gpui.rs`, and run `RUSTC_BOOTSTRAP=1 cargo test --lib --features test-support fast::` there.

For a new version, copy it over this folder and add these again. When gpui-fast has its own way to do this, delete the folder and the line below `[patch.crates-io]` in `Cargo.toml`.
