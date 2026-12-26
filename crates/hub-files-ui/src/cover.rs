use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Corners, DevicePixels, Entity, Hsla, ObjectFit, Pixels, RenderImage, Size,
    Window, black, canvas, div, linear_color_stop, linear_gradient, point, px, size, transparent_black,
};
use hub_client::protocol::{Face, PreviewSize, WallPhoto};
use hub_ui::motion::mix;

use crate::pictures::{PictureEvent, Pictures, take};

/// How long a picture takes to come out of its blur.
const FADE: f32 = 0.22;

/// A photo that fills whatever it is put in: first its blur, then the small preview, and with `large` the large one.
/// `zoom` enlarges it inside its frame.
pub fn photo(
    photo: &WallPhoto,
    large: bool,
    corners: impl Into<Corners<Pixels>>,
    zoom: f32,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (focus, corners) = (photo.focus, corners.into());
    layers(photo, large, pictures, window, cx, |image| match focus {
        Some(focus) => framed(image, corners, move |frame, size| grown(around(focus, frame, size), zoom)),
        None => filling(image, corners, zoom),
    })
}

/// The same, but all of it can be seen, which matters for a chart or a drawing.
pub fn whole(
    photo: &WallPhoto,
    large: bool,
    corners: impl Into<Corners<Pixels>>,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let corners = corners.into();
    layers(photo, large, pictures, window, cx, |image| {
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
    layers(photo, face.width.max(face.height) < 0.4, pictures, window, cx, |image| {
        framed(image, radius, move |frame, size| close_to(face, frame, size))
    })
}

fn layers(
    photo: &WallPhoto,
    large: bool,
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
        for size in sizes {
            if let Some(picture) = pictures.get(id, *size, cx) {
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

/// Covers its frame with an image, cutting off what sticks out.
pub fn filling(image: Arc<RenderImage>, corners: impl Into<Corners<Pixels>>, zoom: f32) -> gpui_kit::Div {
    framed(image, corners, move |frame, size| grown(ObjectFit::Cover.get_bounds(frame, size), zoom))
}

/// `place` says where all of the image goes. Only what is inside of the frame is drawn.
pub fn framed(
    image: Arc<RenderImage>,
    corners: impl Into<Corners<Pixels>>,
    place: impl Fn(Bounds<Pixels>, Size<DevicePixels>) -> Bounds<Pixels> + 'static,
) -> gpui_kit::Div {
    let corners = corners.into();
    div().absolute().inset_0().child(
        canvas(
            |_, _, _| {},
            move |frame, _, window, _| {
                let all = place(frame, image.size(0));
                let _ = window.paint_image(frame, all, corners, image, 0, false);
            },
        )
        .size_full(),
    )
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

fn grown(bounds: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    let grown = size(bounds.size.width * by, bounds.size.height * by);
    let origin = point(
        bounds.origin.x - (grown.width - bounds.size.width) / 2.,
        bounds.origin.y - (grown.height - bounds.size.height) / 2.,
    );
    Bounds::new(origin, grown)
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

/// Between two places on the window.
pub fn between(from: Bounds<Pixels>, to: Bounds<Pixels>, share: f32) -> Bounds<Pixels> {
    let mix = |from: Pixels, to: Pixels| px(mix(from.as_f32(), to.as_f32(), share));
    Bounds::new(
        point(mix(from.origin.x, to.origin.x), mix(from.origin.y, to.origin.y)),
        size(mix(from.size.width, to.size.width), mix(from.size.height, to.size.height)),
    )
}
