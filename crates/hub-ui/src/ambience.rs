//! The colors of a picture behind the top of a page that is about it, such as the page of a person. It's their picture
//! again, so blurred that only its light is left, and it fades into the page. It belongs to the page and scrolls with it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, ContentMask, Corners, Div, Global, Pixels, RenderImage, Rgba, Window, point, px, size};
use image::{Frame, RgbaImage, imageops::FilterType};
use uuid::Uuid;

use crate::{
    ActiveStyle, Toolbar, colors_of,
    faces::Faces,
    frame::{Says, below},
    on_page,
};

/// So few pixels of the picture are left, across and down.
const LEFT: (u32, u32) = (5, 3);
/// Large enough that the graphics card finds no edges between them.
const SIZE: (u32, u32) = (320, 120);
/// How far it goes down the page.
const HIGH: Pixels = px(270.);
/// How much of it there is, in a light and in a dark app.
const LIGHT: f32 = 0.38;
const DARK: f32 = 0.42;

/// Black gets this much light, of 255.
const DARKEST: f32 = 80.;

/// What was worked out already, by whom it's about and whether the app is dark, and the picture it came from.
#[derive(Default)]
struct Known(Mutex<HashMap<(String, bool), (usize, Arc<RenderImage>)>>);

impl Global for Known {}

/// A page about somebody or something, with the colors of its picture behind its top. Without a picture they are the ones
/// that stand for the name.
pub fn screen_about(picture: Option<Uuid>, name: &str, toolbar: Toolbar, body: impl IntoElement, cx: &mut App) -> Div {
    let light = Light(light_of(picture, name, cx));
    on_page(below(toolbar, Says(light, body.into_any_element())))
}

/// Said to such a page. The box in it that scrolls draws the light, because it moves with what is in there. Behind the
/// tools, it lies over what keeps them easy to read, so that they have the same color as the page below them.
#[derive(Clone)]
pub(crate) struct Light(Arc<RenderImage>);

impl PartialEq for Light {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Light {
    /// Draws the part of it that is in `room`. `gone` is how much of the `page` is out of view above.
    pub(crate) fn paint(&self, page: Bounds<Pixels>, gone: Pixels, room: Bounds<Pixels>, window: &mut Window) {
        let place = Bounds::new(page.origin - point(px(0.), gone), size(page.size.width, HIGH));
        if place.intersects(&room) {
            window.with_content_mask(Some(ContentMask { bounds: room }), |window| {
                let _ = window.paint_image(place, place, Corners::default(), self.0.clone(), 0, false);
            });
        }
    }
}

fn light_of(of: Option<Uuid>, name: &str, cx: &mut App) -> Arc<RenderImage> {
    let whole = of.and_then(|of| cx.global::<Faces>().whole(of));
    // Another picture of the same person lies somewhere else.
    let which = whole.as_ref().map_or(0, |whole| Arc::as_ptr(whole) as usize);
    let dark = cx.style().dark;
    let of = (of.map_or_else(|| name.to_owned(), |of| of.to_string()), dark);
    let much = if dark { DARK } else { LIGHT };
    let known = cx.default_global::<Known>();
    let mut known = known.0.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, picture)) = known.get(&of).filter(|(known, _)| *known == which) {
        return picture.clone();
    }
    let light = match whole {
        Some(whole) => only_its_light(&whole, much),
        None => {
            let (light, deep) = colors_of(name);
            let bytes =
                [light, deep].map(|color| Rgba::from(color).into()).map(|color: u32| image::Rgba(color.to_be_bytes()));
            only_its_light(&RgbaImage::from_fn(2, 1, |x, _| bytes[x as usize]), much)
        }
    };
    let picture = Arc::new(RenderImage::new(vec![Frame::new(light)]));
    known.insert(of, (which, picture.clone()));
    picture
}

/// Blue first, as the graphics card wants it. It fades out at the bottom.
fn only_its_light(picture: &RgbaImage, much: f32) -> RgbaImage {
    let small = image::imageops::resize(picture, LEFT.0, LEFT.1, FilterType::Triangle);
    let mut large = image::imageops::resize(&small, SIZE.0, SIZE.1, FilterType::CatmullRom);
    for (_, down, pixel) in large.enumerate_pixels_mut() {
        let [red, green, blue, _] = pixel.0.map(f32::from);
        // What is mixed from many colors gets grey. This brings some of the color back, and makes light of a dark picture.
        let grey = red * 0.3 + green * 0.59 + blue * 0.11;
        let more = |color: f32| (DARKEST + grey * (1. - DARKEST / 255.) + (color - grey) * 1.8).clamp(0., 255.) as u8;
        let left = 1. - down as f32 / (SIZE.1 - 1) as f32;
        pixel.0 = [more(blue), more(green), more(red), (255. * much * left * left * (3. - 2. * left)).round() as u8];
    }
    large
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_light_of_a_picture_is_left() {
        let half = |x, _| if x < 32 { image::Rgba([220, 40, 40, 255]) } else { image::Rgba([30, 60, 200, 255]) };
        let light = only_its_light(&RgbaImage::from_fn(64, 64, half), 1.);
        assert_eq!(light.dimensions(), SIZE);
        let (left, right) = (light.get_pixel(4, 60), light.get_pixel(315, 60));
        assert!(left[2] > left[0] + 80 && right[0] > right[2] + 80, "red on the left and blue on the right");
        // No edge anywhere.
        let steps = (1..SIZE.0).map(|x| light.get_pixel(x, 60)[0].abs_diff(light.get_pixel(x - 1, 60)[0]));
        assert!(steps.max().unwrap() <= 6);
    }
}
