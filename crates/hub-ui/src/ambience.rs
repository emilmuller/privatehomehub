//! The colors of a picture behind the top of a page that is about it, such as the page of a person. It's their picture
//! again, so blurred that only its light is left, and it fades into the page.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, Global, ObjectFit, Pixels, RenderImage, div, img, linear_color_stop, linear_gradient, px};
use image::{Frame, RgbaImage, imageops::FilterType};
use uuid::Uuid;

use crate::{ActiveStyle, Toolbar, arranged::WithBeside, colors_of, faces::Faces, page_fill};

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

/// What was worked out already, by the picture it came from.
#[derive(Default)]
struct Known(Mutex<HashMap<Uuid, (usize, Arc<RenderImage>)>>);

impl Global for Known {}

/// A page about somebody or something, with the colors of its picture behind its top. Without a picture they are the ones
/// that stand for the name.
pub fn screen_about(picture: Option<Uuid>, name: &str, toolbar: Toolbar, body: impl IntoElement, cx: &mut App) -> Div {
    let light = ambience(picture, name, cx);
    let body = div().flex().flex_1().min_h_0().w_full().child(WithBeside(body.into_any_element()));
    let page = div().relative().size_full().flex().flex_col().child(toolbar).child(body);
    div().relative().size_full().child(page_fill(px(0.))).child(light).child(page)
}

fn ambience(of: Option<Uuid>, name: &str, cx: &mut App) -> Div {
    let style = cx.style();
    let pane = style.colors.pane;
    let much = if style.dark { DARK } else { LIGHT };
    let blurred = of.and_then(|of| blurred(of, cx));
    let (light, deep) = colors_of(name);
    let colors = div().absolute().inset_0().opacity(much);
    let colors = match blurred {
        Some(picture) => {
            colors.child(img(picture).absolute().top_0().left_0().w_full().h(HIGH).object_fit(ObjectFit::Fill))
        }
        None => colors.bg(linear_gradient(105., linear_color_stop(light, 0.), linear_color_stop(deep, 1.))),
    };
    let fades = linear_gradient(180., linear_color_stop(pane.opacity(0.), 0.), linear_color_stop(pane, 1.));
    div().absolute().top_0().left_0().right_0().h(HIGH).child(colors).child(div().absolute().inset_0().bg(fades))
}

fn blurred(of: Uuid, cx: &mut App) -> Option<Arc<RenderImage>> {
    let whole = cx.global::<Faces>().whole(of)?;
    // Another picture of the same person lies somewhere else.
    let which = Arc::as_ptr(&whole) as usize;
    let known = cx.default_global::<Known>();
    let mut known = known.0.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, picture)) = known.get(&of).filter(|(known, _)| *known == which) {
        return Some(picture.clone());
    }
    let picture = Arc::new(RenderImage::new(vec![Frame::new(only_its_light(&whole))]));
    known.insert(of, (which, picture.clone()));
    Some(picture)
}

/// Blue first, as the graphics card wants it.
fn only_its_light(picture: &RgbaImage) -> RgbaImage {
    let small = image::imageops::resize(picture, LEFT.0, LEFT.1, FilterType::Triangle);
    let mut large = image::imageops::resize(&small, SIZE.0, SIZE.1, FilterType::CatmullRom);
    for pixel in large.pixels_mut() {
        let [red, green, blue, _] = pixel.0.map(f32::from);
        // What is mixed from many colors gets grey. This brings some of the color back, and makes light of a dark picture.
        let grey = red * 0.3 + green * 0.59 + blue * 0.11;
        let more = |color: f32| (DARKEST + grey * (1. - DARKEST / 255.) + (color - grey) * 1.8).clamp(0., 255.) as u8;
        pixel.0 = [more(blue), more(green), more(red), 255];
    }
    large
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    #[test]
    fn only_the_light_of_a_picture_is_left() {
        let half = |x, _| if x < 32 { Rgba([220, 40, 40, 255]) } else { Rgba([30, 60, 200, 255]) };
        let light = only_its_light(&RgbaImage::from_fn(64, 64, half));
        assert_eq!(light.dimensions(), SIZE);
        let (left, right) = (light.get_pixel(4, 60), light.get_pixel(315, 60));
        assert!(left[2] > left[0] + 80 && right[0] > right[2] + 80, "red on the left and blue on the right");
        // No edge anywhere.
        let steps = (1..SIZE.0).map(|x| light.get_pixel(x, 60)[0].abs_diff(light.get_pixel(x - 1, 60)[0]));
        assert!(steps.max().unwrap() <= 6);
    }
}
