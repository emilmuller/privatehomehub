use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Corners, Entity, Hsla, ObjectFit, Pixels, RenderImage, Window, black, canvas,
    div, linear_color_stop, linear_gradient, point, size, transparent_black,
};
use hub_client::protocol::{PreviewSize, WallPhoto};

use crate::{motion::mix, pictures::Pictures};

/// How long a picture takes to come out of its blur.
const FADE: f32 = 0.22;

/// A photo that fills whatever it is put in: first its blur, then the small preview, and with `large` the large one.
/// `zoom` enlarges it inside its frame.
pub fn photo(
    photo: &WallPhoto,
    large: bool,
    radius: Pixels,
    zoom: f32,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (id, glimpse) = (photo.id, photo.glimpse.as_ref());
    let sizes: &[PreviewSize] = match (glimpse, large) {
        (None, _) => &[],
        (_, false) => &[PreviewSize::Small],
        (_, true) => &[PreviewSize::Large, PreviewSize::Small],
    };
    let mut layers = Vec::new();
    // From the best to the blur. What is hidden behind something solid is left out.
    pictures.update(cx, |pictures, cx| {
        for size in sizes {
            if let Some(picture) = pictures.get(id, *size, cx) {
                let share = picture.since.elapsed().as_secs_f32() / FADE;
                let share = if cx.reduce_motion() { 1.0 } else { share.min(1.0) };
                layers.push((picture.image, share));
                if share == 1.0 {
                    return;
                }
                window.request_animation_frame();
            }
        }
        layers.extend(glimpse.and_then(|glimpse| pictures.glimpse(id, glimpse.as_ref())).map(|image| (image, 1.0)));
    });
    div()
        .absolute()
        .inset_0()
        .children(layers.into_iter().rev().map(|(image, share)| filling(image, radius, zoom).opacity(share)))
        .into_any_element()
}

/// Covers its frame with an image, cutting off what sticks out.
pub fn filling(image: Arc<RenderImage>, radius: Pixels, zoom: f32) -> gpui_kit::Div {
    div().absolute().inset_0().child(
        canvas(
            |_, _, _| {},
            move |frame, _, window, _| {
                let all = ObjectFit::Cover.get_bounds(frame, image.size(0));
                let _ = window.paint_image(frame, grown(all, zoom), Corners::all(radius), image, 0, false);
            },
        )
        .size_full(),
    )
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

/// Has a view drawn again when pictures arrive.
pub fn follow<V: 'static>(cx: &mut Context<V>) -> Entity<Pictures> {
    let pictures = Pictures::of(cx);
    cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
    pictures
}

/// Between two places on the window.
pub fn between(from: Bounds<Pixels>, to: Bounds<Pixels>, share: f32) -> Bounds<Pixels> {
    let mix = |from: Pixels, to: Pixels| gpui_kit::px(mix(from.as_f32(), to.as_f32(), share));
    Bounds::new(
        point(mix(from.origin.x, to.origin.x), mix(from.origin.y, to.origin.y)),
        size(mix(from.size.width, to.size.width), mix(from.size.height, to.size.height)),
    )
}
