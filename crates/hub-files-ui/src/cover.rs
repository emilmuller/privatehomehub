use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Corners, DevicePixels, Entity, Hsla, ObjectFit, Pixels, RenderImage, Size,
    Window, black, div, linear_color_stop, linear_gradient, point, px, size, transparent_black,
};
use hub_client::protocol::{Face, PreviewSize, WallPhoto};
use hub_viewer_ui::{filling, framed};

use crate::pictures::{PictureEvent, Pictures, take};

/// How long a picture takes to come out of its blur.
const FADE: f32 = 0.22;

/// A photo that fills whatever it is put in: first its blur, then the small preview, and with `large` the large one.
pub fn photo(
    photo: &WallPhoto,
    large: bool,
    corners: impl Into<Corners<Pixels>>,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    layers(photo, large, 0., pictures, window, cx, covering(photo, corners))
}

/// The same for a photo that somebody looks at closely, as sharp as the screen can show it. In the window it is this long.
pub fn sharp(
    photo: &WallPhoto,
    long: Pixels,
    corners: impl Into<Corners<Pixels>>,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let pixels = long.as_f32() * window.scale_factor();
    layers(photo, true, pixels, pictures, window, cx, covering(photo, corners))
}

fn covering(photo: &WallPhoto, corners: impl Into<Corners<Pixels>>) -> impl Fn(Arc<RenderImage>) -> gpui_kit::Div {
    let (focus, corners) = (photo.focus, corners.into());
    move |image| match focus {
        Some(focus) => framed(image, corners, move |frame, size| around(focus, frame, size)),
        None => filling(image, corners, 1.),
    }
}

/// The same, but all of it can be seen, which matters for a chart or a drawing. With `long`, it is as sharp as the screen
/// can show it when it is this long in the window.
pub fn whole(
    photo: &WallPhoto,
    long: Option<Pixels>,
    corners: impl Into<Corners<Pixels>>,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let corners = corners.into();
    let pixels = long.map_or(0., |long| long.as_f32() * window.scale_factor());
    layers(photo, long.is_some(), pixels, pictures, window, cx, |image| {
        framed(image, corners, |frame, size| ObjectFit::Contain.get_bounds(frame, size))
    })
}

/// The same, but close to a face in it.
pub fn portrait(
    photo: &WallPhoto,
    face: Face,
    radius: Pixels,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // In the small preview, a small face would be a handful of pixels.
    layers(photo, face.width.max(face.height) < 0.4, 0., pictures, window, cx, |image| {
        framed(image, radius, move |frame, size| close_to(face, frame, size))
    })
}

/// `long` is how many pixels of the screen the photo has, if it should be as sharp as that.
fn layers(
    photo: &WallPhoto,
    large: bool,
    long: f32,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
    place: impl Fn(Arc<RenderImage>) -> gpui_kit::Div,
) -> AnyElement {
    let (id, glimpse) = (photo.id, photo.glimpse.as_ref());
    let sizes: &[PreviewSize] = match (glimpse, large) {
        (None, _) => &[],
        (_, false) => &[PreviewSize::Small],
        (_, true) => &[PreviewSize::Large, PreviewSize::Small],
    };
    let (mut layers, mut moves) = (Vec::new(), false);
    // From the best to the blur. What is hidden behind something solid is left out.
    take(pictures, id, window.current_view(), cx, |pictures, cx| {
        if let Some((image, share)) = pictures.moving(id) {
            layers.push((image, share));
            if share == 1.0 {
                return;
            }
            moves = true;
        }
        if glimpse.is_none()
            && let Some(picture) = pictures.kept(id, PreviewSize::Small)
        {
            layers.push((picture.image, 1.0));
        }
        for size in std::iter::once(None).chain(sizes.iter().map(Some)) {
            let picture = match size {
                None => pictures.sharp(photo, long, cx),
                Some(size) => pictures.get(id, *size, cx),
            };
            if let Some(picture) = picture {
                let share = picture.since.elapsed().as_secs_f32() / FADE;
                let share = if cx.reduce_motion() { 1.0 } else { share.min(1.0) };
                layers.push((picture.image, share));
                if share == 1.0 {
                    return;
                }
                moves = true;
            }
        }
        layers.extend(glimpse.and_then(|glimpse| pictures.glimpse(id, glimpse.as_ref())).map(|image| (image, 1.0)));
    });
    if moves {
        window.request_animation_frame();
    }
    div()
        .absolute()
        .inset_0()
        .children(layers.into_iter().rev().map(|(image, share)| place(image).opacity(share)))
        .into_any_element()
}

/// Where an image goes so that it covers the frame and a point of it is as close to the middle as can be.
fn around((x, y): (f32, f32), frame: Bounds<Pixels>, image: Size<DevicePixels>) -> Bounds<Pixels> {
    let all = ObjectFit::Cover.get_bounds(frame, image).size;
    let start = |share: f32, all: Pixels, frame: Pixels| (frame / 2. - all * share).clamp(frame - all, px(0.));
    let left = start(x, all.width, frame.size.width);
    let top = start(y, all.height, frame.size.height);
    Bounds::new(frame.origin + point(left, top), all)
}

/// Where an image goes so that a face in it is in the middle of the frame, with some room around it.
fn close_to(face: Face, frame: Bounds<Pixels>, image: Size<DevicePixels>) -> Bounds<Pixels> {
    let (width, height) = (image.width.0 as f32, image.height.0 as f32);
    let side = (face.width * width).max(face.height * height) * 1.6;
    let (across, down) = (frame.size.width.as_f32(), frame.size.height.as_f32());
    let scale = (across.max(down) / side).max(across / width).max(down / height);
    let all = size(px(width * scale), px(height * scale));
    // Never so far to a side that the frame would be empty there.
    let start = |middle: f32, all: Pixels, frame: Pixels| (frame / 2. - all * middle).clamp(frame - all, px(0.));
    let left = start(face.x + face.width / 2., all.width, frame.size.width);
    let top = start(face.y + face.height / 2., all.height, frame.size.height);
    Bounds::new(frame.origin + point(left, top), all)
}

/// Darkens the lower part of a picture, so that white text on it can be read.
pub fn shade(radius: Pixels, strength: f32) -> impl IntoElement {
    div().absolute().left_0().right_0().bottom_0().h_2_3().rounded_b(radius).bg(linear_gradient(
        180.,
        linear_color_stop(transparent_black(), 0.),
        linear_color_stop(Hsla { a: strength, ..black() }, 1.),
    ))
}

/// The pictures, for a view that says when some of them are missing. It is drawn again when that changes.
pub fn with_missing<V: 'static>(cx: &mut Context<V>) -> Entity<Pictures> {
    let pictures = Pictures::of(cx);
    cx.subscribe(&pictures, |_, _, event, cx| {
        if let PictureEvent::Missing(_) = event {
            cx.notify();
        }
    })
    .detach();
    pictures
}
