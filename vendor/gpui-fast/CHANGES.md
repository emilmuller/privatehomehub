# What is different here

This is [gpui-fast](https://crates.io/crates/gpui-fast) 0.1.24, which lays out and paints the windows of the app on every system, with the changes below. Most of them are about drawing less, one tells why something was drawn, one tells what a window shows, one tells where the shapes of an SVG are, and with one, Escape doesn't make focus rings appear. All but a few lines of each are in files of their own, or in `src/fast/`.

## While something is dragged, only what changed is drawn again

gpui builds every view of a window again on each move of the pointer during a drag, and for each frame of an animation meanwhile. With this change, views keep what they drew last, as they do at any other time. Everything is drawn anew once when a drag begins and when it ends, because hover styles are off and drop styles are on in between.

- `src/fast/retained.rs` has `note_dragged` and `draw_next_frame`, and `RetainedState::dragged`. `reusable_record` no longer gives up during a drag.
- `src/fast/splice.rs` doesn't either, in `splice_layout` and `splice_cached`.
- `src/window.rs` calls `draw_next_frame` instead of `refresh` when the pointer moves in a drag.

For views this means the same as always: whoever changes something while the pointer moves calls `cx.notify()`.

## Nothing is built for another look, and looks change softly

gpui builds a view again when the pointer gets to an element with a hover style, leaves it, presses it or lets go. With this change, an element whose `hover`, `group_hover`, `active` and `group_active` styles only change its background, the color of its border and its text, its opacity or its shadow is painted as if nobody pointed at it, and the frame keeps what is different in its other looks. When the pointer does something, what was painted is changed on its way to the screen, and no view is built.

It goes softly from one look to the next. `App::set_look_glides` says how for the whole app, and `look_glides` for one element: at once, along a curve, or on a spring, each for when the pointer comes and leaves, and for when it presses and lets go. An element looks pressed only while the pointer is on it. Any other style works as before.

- `src/fast/hover_look.rs` explains and does it.
- `src/elements/div.rs` decides which way is taken, in `request_layout` and `paint`, and has `look_glides`.
- `src/style.rs` notes the background, the border and the shadow of an element while it paints them.
- `src/window.rs` keeps the looks of a frame in `Frame::looks`, and changes what was painted in `present`.
- `src/fast/retained.rs` takes the looks along when a view is painted again from the last frame.

## Something can move, grow and fade as a whole, also while it goes

`posed(id, child)` shows an element in a `Pose`: how large, how far from its place and how clear. It gets there with a curve or a spring, comes from another pose when it is new (`comes`) or when the page says so (`starts`), and goes to one when it's taken away (`goes`). The element is built, laid out and painted once. `fast/pose.rs` then changes what was painted on its way to the screen, so a popover that comes out of a button costs no view, and whoever closes one has nothing to keep until it's gone: its last picture is painted again.

Something that goes together with a posed element around it doesn't go in its own way, so a menu doesn't fade out of a window that is closing. `goes_from_within` is for the parts of a list, which only do it while the list itself stays. `goes_if` is for a page that decides in the frame in which something is gone: `MayLeave` says whether it was deleted, or only scrolled out of view. `Window::exchange_all_in` says that an element shows something else now, and nothing that was in it goes in its own way.

What lies at the edge of a list is only painted as far as it is in view. If it comes from far away or changes its size a lot, `comes_into_view` also paints the rest while it moves, so it isn't cut off on the way. It's still never seen outside of the list, and only what is in view can be clicked.

`swells_when_pressed` makes an element a few pixels wider while somebody holds the mouse button on it, as the glass of a button does. It has a hitbox of its own for that, and builds nothing either.

A movement that begins with something new begins once its first picture is there. The clock of all movements goes on by one usual step after a picture that took long, so the second picture doesn't jump. It is in `src/fast/glide_clock.rs`. Springs and animations that run once, without steps or a limit for their pictures, go by it too, in `src/elements/animation.rs`. What works out by itself where something is asks `Window::glided` or `Window::glide_time`.

- `window.rs` keeps the poses of a frame in `Frame::poses`, and looks for what was taken away before it paints and before each deferred draw.
- `src/fast/hover_look.rs` calls it, because both change the paint operations of a frame and put them back.
- `src/scene.rs` and `src/path_winding.rs` let pictures and paths have another size after they were painted.
- A box that somebody scrolls keeps its content as a picture that is only moved (`src/fast/layers`). An element in there is painted in its pose right away, and the box goes without that picture while one of them moves. The test is in `src/fast/tests/layers.rs`.
- In a window with round corners, timed pictures such as a spinner turn now, and a frame with a pose is put in order again. That is in `src/fast/rounded_clip_scene.rs` and `src/fast/layers/scene.rs`.

## Only what shows the focus is built when it moves

gpui builds the whole window for each change of the focus. Whatever opens takes the focus, so its first picture took as long as the whole window does. With this change, a view that asks a handle whether it has the focus, contains it or is within it depends on that answer, and is built when there is another one. So do what had the focus and what gets it. Elements ask for a focus style, a listener for keys and an input. `Window::focused` depends on every change.

- `src/fast/focus_reads.rs` explains and does it, and `src/fast/tests/focus_reads.rs` has the tests.
- `src/window.rs` calls it where `FocusId` and `Window` answer, in `focus` and `blur`, and at the end of a frame, because something can have the focus before it is drawn for the first time.
- `src/fast/splice.rs` adds what the views built inside another one read while they were painted to what that one read. Without it, the next change in there had the outer view built.

## When the words about something come

`App::set_tooltip_times` says for all tooltips how long the pointer has to rest before they are there, how soon those of the next thing follow, and how they fade. They are drawn as a posed element, so they fade without a view, and a press takes them away at once. It is in `src/fast/tooltip.rs`, and `src/elements/div.rs` and `src/window.rs` ask it.

## A box can begin behind the tools of its page

`ScrollHandle::goes_on_above` says how much of a box that scrolls is behind something, such as a toolbar. Its content begins below that, and so does what `ScrollHandle::bounds` gives. The keyboard doesn't leave a row behind the toolbar then, and a photo goes back to where its small picture is. It is in `src/elements/div.rs`.

`Interactivity::tracked_scroll` says which handle an element got with `track_scroll`. `Scrolls::scrolls` of the app puts a scroll bar over a box, and has to keep that handle.

## What was clicked last

`Window::last_clicked` says where the element was that was clicked last, and when. The app uses it to let a cover grow out of the card that somebody clicked, and not out of one that only happened to be in view. It is in `src/fast/press.rs`, and `src/elements/div.rs` notes each click.

## A view can draw something of another entity

`Entity::draw` lends an entity to a view that draws a part of it, and doesn't count as a change of it. `Context::processor` does the same for the rows of a list, which had every reader of the page built again.

`Entity::aside` lends an entity to a view that only takes a little out of it, and the view doesn't depend on the entity for it. The photos of the app share one store of pictures, and without this, each picture that arrived had every photo on the screen built again. Whoever takes something out that way has to be notified when just that changes. Home also uses it to tell the Dock and its widgets how much room they have, and is no longer built again when one of them changes. Both are in `src/app/entity_map.rs`, `src/app/context.rs` and `src/fast/dependencies.rs`.

## A view with a fixed place is built on its own wherever it is

An element can lay out what is inside it only once it knows how much room there is, such as a page that goes on behind the field at its lower end. gpui-fast had the whole view around such an element built again for whatever changed inside. With this change, a view in there that is `cached`, so that its place doesn't depend on what is in it, is built on its own. It is in `splice_layout` in `src/fast/splice.rs`.

## An element can tell something to everything inside it

`Window::with_surroundings` tells a value to what is laid out and painted inside an element, and `Window::surroundings` asks for it, such as whether there is a toolbar above. It works like the text style: a view that is built on its own, while everything around it is drawn from the last frame, finds what was around it. With a global that is only set while the element draws, such a view would find nothing. It is in `src/fast/surroundings.rs`, and `splice.rs` and `retained.rs` keep it for each view.

## A picture that is written again doesn't build anything

`Window::update_dynamic_texture` had every view of the window built again for each picture of a video or a moving background. It only puts the last frame together again now, as `refresh_dynamic_texture` does. That is in `src/fast/dynamic_textures.rs`.

## A texture can be alive

`DynamicTexture::new_live` makes one that the renderer draws anew for each picture of the window, such as the icon of the assistant (`hub_glass::spark`). It gets a function that says how long the texture can wait for its next frame, or `None` while it rests. The window shows its last frame again in that time, as it does for an SVG with a `TimedTransformation`, and builds no view for it. If all of them rest, the window draws nothing.

- `src/fast/dynamic_textures.rs` has `new_live`, `moving` and `frame_interval`.
- `src/scene.rs` keeps the live textures of a frame in `moving_textures`, and counts them in `animation_frame_interval`.
- `src/window.rs` asks for the interval again each time in `advance_scene_animations`, because a texture can want more or fewer frames than before.

## Escape doesn't make focus rings appear

Somebody who opens a menu with a click and closes it with Escape doesn't use the keyboard to get around, and would see a ring around the button. That is in `counts_as_keyboard` in `src/fast/input_modality.rs`.

## An SVG that was read says where its shapes are

Shapes in the designs of the assistant can be pressed. `ParsedSvg::bounds_of` in `src/svg_renderer.rs` says where they are. Without it, a drawing would have to be read twice, and the second time without its fonts.

## Emoji are in color, whatever the font of the text has

Inter and other fonts have a black heart, sun and arrow of their own. `❤️` says with a variation selector that it is an emoji, and those are shaped with the emoji font of the system now. The line stays as high as its own fonts make it. It is in `src/fast/emoji.rs`, and `src/fast/text.rs` calls it for each line that it shapes.

## Why something is built

With the feature `profiler` and `HUB_WATCH`, `take_built()` says which views were built and why, in words: who called `notify`, what they read that changed and who updated it, or why they couldn't be taken from the last frame around something in them. While something scrolls, it also says why that is painted again instead of only moved, and why a list builds one of its rows again. It is in `src/fast/why.rs`. `notify`, `update` and `request_animation_frame` are `#[track_caller]` for this.

## What a window shows can be measured

While `HUB_TEXTS` names a folder, each window writes a file there whenever it draws everything anew: its texts and icons, where they are, and in which color. `scripts/contrast.py` compares that with a picture of the window. It is in `src/fast/texts.rs`, and `src/window.rs` and `src/text_system/line.rs` call it.

## A listener that tells nobody changes nothing

gpui-fast builds a view again if something it read was updated, also without a notification, when it's in a view that is built. Text fields listen to every step of the wheel and every move of the pointer, and note in their state that it isn't for them. So all text fields of a page were built with each picture while a list next to them scrolled. With this change, what a listener for the pointer updates only counts if it also tells somebody: with a notification, an event, or something for later or for the next frame. A global that it writes isn't enough, because what reads the global is built again anyway. It is `listen` in `src/fast/dependencies.rs`, `dispatch_mouse_event` in `src/window.rs` calls it, and the tests are in `src/fast/tests/page_parts.rs`.

After somebody has scrolled, only what is under the pointer then is built, and not the whole window. That is in `src/fast/layers/hover_freeze.rs`.

## What scrolls is only moved, whatever is behind it

gpui-fast paints what is in a box that scrolls once, into tiles, and only moves them after that. The tiles need one opaque color behind the box. Over a photo, a color gradient or a page that lets the wallpaper through, gpui-fast painted everything again for each step. With this change, such a box keeps what it painted and draws that again, moved, as a `list` does with its rows. It is `replayed` in `src/fast/layers/record.rs` and `replays` in `src/fast/layers/paint.rs`.

- `Window::with_id_beside` is for what an element draws around what it holds, such as the bar of a box that scrolls. If the bar fades, that isn't something that moves in the box, which would have to be painted again.
- `ListState::is_past` says whether a list is scrolled past one of its items. A view that asks for the offset is built for each step, and one that only asks this is built when the answer changes. It is `Read::Past` in `src/fast/layers/invalidate.rs`.
- `ScrollHandle::stretch` is the same for a page that isn't a list: it says roughly how far it is scrolled, as a multiple of a length. A long page that draws only what is near asks this, and is built once for each such length instead of for each step. It is `Read::Stretch`. How much of a page is in view is `ScrollHandle::view_size`, and whoever asks for it is built again when it changes. With `ScrollHandle::bounds`, a view got what was so a frame ago, and nothing told it when that was different.
- A view inside a box that scrolls is built before the layer of that box begins to note what its content reads. After the layer had been painted a second time, it no longer knew what such a view had read, and showed the old picture when that changed, until the box was drawn without its layer. `finish_retained_prepaint` in `src/fast/retained.rs` tells the layer now.
- A layer was painted again with each step of a scroll near the top of every page whose content begins below something, such as a toolbar. `covers` in `src/fast/layers/policy.rs` took the edge of the box for the beginning of its content, so something always seemed to be missing. It knows about the padding now.
- A layer isn't given up any more because its content is often painted again if that content is only what is near. Without the layer, all of that would be built for each step.
- The tests are in `src/fast/tests/layers.rs`, `layers_lists.rs` and `page_parts.rs`.

## One thing scrolls at a time

In gpui, everything at the pointer that can scroll hears of each step of the wheel, and each decides for itself. A box in a page moved together with the page. A box in a list with a `ScrollBounce` of gpui-kit around it, such as a chat, only got what that left over, which is nothing until the list is at its end. Now one of them gets the step, as in a browser, and keeps the wheel until it has rested for half a second, the pointer is somewhere else, or another key is held.

- `src/fast/one_scrolls.rs` explains and does it. `begin` and `end` are called around each event, in `src/fast/layers/input.rs` and `Window::dispatch_event`.
- `src/elements/div.rs` and `src/elements/list.rs` say in the capture phase where they are and how far they can go. `StateInner::wheel_max` is what the list knew only while it scrolled.
- `HitboxId::should_handle_scroll` in `src/window.rs` asks it. So everything that asks as gpui wants it follows the rule, also what is in gpui-kit.
- `Window::go_on_scrolling` hands out a part of a step that has begun already, for a glide. `Window::scroll_alone` hands out one that no hand has made.
- The tests are in `src/fast/tests/one_scrolls.rs`. Those in `layers.rs` and `layers_lists.rs` that turn the wheel over a page and then over a list in it let it rest in between.

## A list that follows its end glides there

A `list` in `FollowMode::Tail` jumped to its end as soon as something was added there, so each new message moved the whole chat up at once. With this change it goes there on a spring. What is added meanwhile, such as the next line of an answer, only gives the spring more to do. The list moves as it does with a wheel, so its layer goes there and no row is built. What is still at the end stays where it is. Nothing glides in the list's first half second, when it gets another width, or with reduced motion, and whoever scrolls up stops it. It is in `src/fast/list_follow.rs`.

- `Window::grows` is for a row that makes room by itself, a little more in each frame. The list goes along with that at once.
- `Window::moves_end_of_list` is for something in front of the end of the list, such as a field in which somebody writes, that gets higher or lower.
- The tests are in `src/fast/tests/list_follow.rs`.

## A window that moves isn't built again

gpui builds the whole window for each step while somebody drags it. It looks the same everywhere, so only those views are built now that asked where the window is, with `Window::bounds`, `Window::window_bounds` or `Window::display`. That is `Place` in `src/fast/dependencies.rs`, and `bounds_changed` in `src/window.rs`. A window that gets another size is built as before.

## A press belongs to what is in front

This is for a window that can be dragged by its background, as a dialog, and for everything else that begins on empty ground. gpui hands Windows every place on a drag area as a place to drag, also where a control lies on it, and then the control never gets its click.

- `src/elements/div.rs` notes in `Interactivity::takes_press` whether an element listens for presses of the main button, and hands that on to its `Hitbox`. It has `on_background_mouse_down`, for what begins on empty ground: it isn't called where something in front takes the press.
- `src/window.rs` has `window_control_at_pointer`, for the platform and for the menu of a window, and `takes_press_at_pointer`. What has a cursor of its own takes presses too, such as a scrollbar or text that can be selected, and so does everything with the role of a control, also while it is disabled.
- `src/fast/misc/reentrant_window.rs` asks `window_control_at_pointer`, and `src/fast/layers/input.rs` keeps the note.
- `src/fast/tests/front_press.rs` has the tests.

## What can be clicked shows that it is pressed

gpui only shows a press on an element with an `active` style. With this change, one that has a hover style or the role of a button goes one step further than its hover style. An `active` style takes its place, and an empty one says that a press doesn't show. Of several things at the pointer, only the front one is pressed.

- `src/fast/press_look.rs` explains and does it. `src/elements/div.rs` calls it in `request_layout`, and where a press begins.

## Short beginnings stay with their word

A line may end after a hyphen, but not if that leaves one or two letters of the word behind, as in “To-do”, “e-mail” and “Wi-Fi”. `leaves_a_stub` in `src/text_system/line_wrapper.rs` decides it.

## Texts of different sizes stand on one line

`items_baseline` put the bottoms of texts on one line, because the layout knew only their sizes. Smaller text beside a name was too low that way. Now each text says where its first line stands.

- `src/fast/baseline.rs` explains and does it. `measure_text` in `src/fast/text.rs` says it, and `src/fast/taffy.rs` hands it on.
- The test is in `src/fast/tests/text.rs`.

## Text can be read by a screen reader

In gpui, only an element with an id and a role is something for a screen reader, and only its `aria_label` is read. Text that is drawn isn't there at all. So most of an app is silent, unless somebody writes every text down a second time.

Here, every text that is drawn is said, in the order in which it is drawn:

- A button, a field, a heading and everything else that is only one thing (`Speaks::Alone`) is called what its texts say. If it has a label, the texts are its description, without what the label says already. An image or a canvas with a label (`Speaks::ByName`) says only that.
- A row of a list or a table (`Speaks::Whole`) is called what all of it says, with the buttons in it left out, because the keyboard goes to it as a whole. Its texts are also there one by one.
- Anywhere else, a text is a label of its own.
- Text in something with `Visibility::Hidden` isn't said, and `aria_hidden()` leaves out what is only decoration.

`Window::say` says something that isn't drawn as text, such as the words in a chart. `Window::announce` reads something aloud, wherever the keyboard is. The roles `Status` and `Alert` do that by themselves when their text changes, like on the web.

For a list where the keyboard stays with the list while its rows are drawn or not, `aria_active_descendant_of(&focus)` on a row says that this is the one that the keyboard is at, and `aria_focused()` does the same for something that has no focus handle, such as an open menu. `aria_stays_at_row(true)` on the list keeps the row that the keyboard was at while the next one isn't drawn yet. `Window::insert_tab_stop` lets a list say after which of its rows the Tab key goes on, and `passes_tab(true)` has the Tab key pass over everything in the other rows. After a click on something in there, it goes on from there as always.

- It is in `src/fast/said.rs`, and the texts go through the same log as the other nodes (`src/fast/a11y.rs`), so a view that isn't built again keeps its words. Nothing of it runs until a screen reader or a test asks for the first time.
- The tests are in `src/fast/tests/said.rs` and `src/fast/tab_stop.rs`, and the ones with random histories compare the words as well.

## Tests, and a new version

`src/fast/tests/` has `drag.rs`, `focus_reads.rs`, `front_press.rs`, `hover_look.rs`, `one_scrolls.rs`, `page_parts.rs`, `pose.rs`, `press_look.rs` and `said.rs`, and one of its tests in `text.rs`. `Cargo.toml` allows unused imports, because cargo shows the warnings of a crate in a folder.

The published crate lacks some files that its tests need: `examples/image/exif-orientation-rotate-180.jpg`, `test_fonts` and `assets/fonts`. To run the tests, copy the folder, put empty files there, add `static_assertions = "1"` to the dev-dependencies and `#![feature(drop_guard)]` to `src/gpui.rs`, and run `RUSTC_BOOTSTRAP=1 cargo test --lib --features test-support fast::` there.

Tests of gpui that expected a view to be built when the pointer changes a color use a hover style now that changes more than that, and quads that have to be drawn have a color.

For a new version, copy it over this folder and add these again. When gpui-fast has its own way to do this, delete the folder and the line below `[patch.crates-io]` in `Cargo.toml`.
