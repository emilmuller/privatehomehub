use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    Bounds, Corners, DevicePixels, Div, ObjectFit, Pixels, RenderImage, Size, canvas, div, point, px, size,
};
use hub_ui::blue_first;
use image::{RgbaImage, imageops, imageops::FilterType};

/// Covers its frame with an image, cutting off what sticks out. `zoom` enlarges it inside of the frame.
pub fn filling(image: Arc<RenderImage>, corners: impl Into<Corners<Pixels>>, zoom: f32) -> Div {
    framed(image, corners, move |frame, size| grown(ObjectFit::Cover.get_bounds(frame, size), zoom))
}

/// `place` says where all of the image goes. Only what is inside of the frame is drawn.
pub fn framed(
    image: Arc<RenderImage>,
    corners: impl Into<Corners<Pixels>>,
    place: impl Fn(Bounds<Pixels>, Size<DevicePixels>) -> Bounds<Pixels> + 'static,
) -> Div {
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

fn grown(place: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    let grown = size(px(place.size.width.as_f32() * by), px(place.size.height.as_f32() * by));
    Bounds::new(place.center() - point(grown.width / 2., grown.height / 2.), grown)
}

/// A few colours of a picture that flow into each other, to light the room around it.
pub fn light_of(picture: &RenderImage) -> Option<Arc<RenderImage>> {
    let shape = picture.size(0);
    let pixels = RgbaImage::from_raw(shape.width.0 as u32, shape.height.0 as u32, picture.as_bytes(0)?.to_vec())?;
    let few = imageops::thumbnail(&pixels, 6, 5);
    // Enlarged smoothly here, because the graphics card would show the edges between the few pixels.
    Some(blue_first(imageops::resize(&few, 72, 60, FilterType::CatmullRom)))
}
