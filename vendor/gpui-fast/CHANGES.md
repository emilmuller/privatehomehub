# What is different here

This is [gpui-fast](https://crates.io/crates/gpui-fast) 0.1.24, which lays out and paints the windows of the app on every system, with eight changes. Most of them are about drawing less, one tells why something was drawn, one tells where the shapes of an SVG are, and with one, Escape doesn't make focus rings appear. All but a few lines of each are in files of their own, or in `src/fast/`.

## While something is dragged, only what changed is drawn again

gpui builds every view of a window again on each move of the pointer during a drag, and for each frame of an animation meanwhile. With this change, views keep what they drew last, as they do at any other time. Everything is drawn anew once when a drag begins and when it ends, because hover styles are off and drop styles are on in between.

- `src/fast/retained.rs` has `note_dragged` and `draw_next_frame`, and `RetainedState::dragged`. `reusable_record` no longer gives up during a drag.
- `src/fast/splice.rs` doesn't either, in `splice_layout` and `splice_cached`.
- `src/window.rs` calls `draw_next_frame` instead of `refresh` when the pointer moves in a drag.

For views this means the same as always: whoever changes something while the pointer moves calls `cx.notify()`.

## Hover styles that only change colors don't build anything

gpui builds a view again when the pointer gets to an element with a hover style, or leaves it. With this change, an element whose hover style only changes its background and the color of its border has both looks in the frame, and the pointer only decides which of them is painted. `hover_glides(spring)` goes softly from one to the other, and this doesn't build anything either.

- `src/fast/hover_look.rs` explains and does it.
- `src/elements/div.rs` decides which way is taken, in `paint_hover_group_handler` and next to it, and has `hover_glides`. `.on_hover` and `.active` are as before.
- `src/style.rs` paints the background and the border through it.
- `src/window.rs` keeps the looks of a frame in `Frame::hover_looks`, and takes them along when a view is painted again from the last one.
- `src/scene.rs` keeps quads that nobody can see in the list of what was painted, so that they can get a color later, and doesn't give them to the renderer.

## A view can draw something of another entity

`Entity::draw` lends an entity to a view that draws a part of it, and doesn't count as a change of it. `Context::processor` does the same for the rows of a list, which had every reader of the page built again.

`Entity::aside` lends an entity to a view that only takes a little out of it, and the view doesn't depend on the entity for it. The photos of the app share one store of pictures, and without this, each picture that arrived had every photo on the screen built again. Whoever takes something out that way has to be notified when just that changes. Both are in `src/app/entity_map.rs`, `src/app/context.rs` and `src/fast/dependencies.rs`.

## An element can tell something to everything inside it

`Window::with_surroundings` tells a value to what is laid out and painted inside an element, and `Window::surroundings` asks for it, such as whether there is a toolbar above. It works like the text style: a view that is built on its own, while everything around it is drawn from the last frame, finds what was around it. With a global that is only set while the element draws, such a view would find nothing. It is in `src/fast/surroundings.rs`, and `splice.rs` and `retained.rs` keep it for each view.

## A picture that is written again doesn't build anything

`Window::update_dynamic_texture` had every view of the window built again for each picture of a video or a moving background. It only puts the last frame together again now, as `refresh_dynamic_texture` does. That is in `src/fast/dynamic_textures.rs`.

## Escape doesn't make focus rings appear

Somebody who opens a menu with a click and closes it with Escape doesn't use the keyboard to get around, and would see a ring around the button. That is in `counts_as_keyboard` in `src/fast/input_modality.rs`.

## An SVG that was read says where its shapes are

Shapes in the designs of the assistant can be pressed. `ParsedSvg::bounds_of` in `src/svg_renderer.rs` says where they are. Without it, a drawing would have to be read twice, and the second time without its fonts.

## Why something is built

With the feature `profiler` and `HUB_WATCH`, `take_built()` says which views were built and why, in words: who called `notify`, or what they read that changed. It is in `src/fast/why.rs`. `notify` and `request_animation_frame` are `#[track_caller]` for this.

## Tests, and a new version

`src/fast/tests/` has `drag.rs`, `hover_look.rs` and `page_parts.rs`. `Cargo.toml` allows unused imports, because cargo shows the warnings of a crate in a folder.

The published crate lacks some files that its tests need: `examples/image/exif-orientation-rotate-180.jpg`, `test_fonts` and `assets/fonts`. To run the tests, copy the folder, put empty files there, add `static_assertions = "1"` to the dev-dependencies and `#![feature(drop_guard)]` to `src/gpui.rs`, and run `RUSTC_BOOTSTRAP=1 cargo test --lib --features test-support fast::` there.

Tests of gpui that expected a view to be built when the pointer changes a color use a hover style now that changes more than that, and quads that have to be drawn have a color.

For a new version, copy it over this folder and add these again. When gpui-fast has its own way to do this, delete the folder and the line below `[patch.crates-io]` in `Cargo.toml`.
