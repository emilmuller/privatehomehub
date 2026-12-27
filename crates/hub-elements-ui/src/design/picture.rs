//! What the graphics card cannot draw by itself: shapes, and colors that go from one to the next in more than one step.
//! They are painted beside everything else, as sharp as the screen is, and only when they are different from before.

use std::{collections::HashMap, f32::consts::SQRT_2, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{Bounds, Context, Corners, DevicePixels, Pixels, RenderImage, Size, SvgSize, Task, canvas, px};
use hub_client::protocol::design::Fill;
use hub_design::Rgba;
use hub_ui::brought;

use super::look::color;
use crate::Live;

/// The longest side of a picture, in pixels.
const LARGEST: f32 = 4096.;

#[derive(Default)]
pub struct Pictures(HashMap<String, Picture>);

/// Where shapes are, by their ids.
pub type Places = Arc<HashMap<String, Bounds<Pixels>>>;

struct Picture {
    svg: String,
    image: Option<Arc<RenderImage>>,
    /// Where the shapes with a name are in `image`.
    places: Places,
    /// Only one at a time. What is wanted when it is done comes next, so something that moves all the time never waits
    /// for pictures that nobody needs any more.
    painting: Option<Task<()>>,
    round: u64,
}

impl Pictures {
    /// The picture as it is now, and where the shapes with these ids are in it. Whoever looks is told when it is another
    /// one.
    pub fn get(
        &mut self,
        (design, path): (&str, &str),
        svg: String,
        ids: &[&str],
        room: Size<Pixels>,
        scale: f32,
        round: u64,
        cx: &mut Context<Live>,
    ) -> Option<(Arc<RenderImage>, Places)> {
        let picture = self.0.entry(path.to_owned()).or_insert_with(|| Picture {
            svg: String::new(),
            image: None,
            places: Places::default(),
            painting: None,
            round,
        });
        picture.round = round;
        if picture.svg != svg && picture.painting.is_none() {
            picture.svg.clone_from(&svg);
            let largest = room.width.max(room.height).as_f32().max(1.);
            let scale = scale.min(LARGEST / largest);
            let pixels = room.map(|side| DevicePixels((side.as_f32() * scale).round().max(1.) as i32));
            let renderer = cx.svg_renderer();
            let ids: Vec<_> = ids.iter().map(|id| (*id).to_owned()).collect();
            let painted = cx.background_spawn(async move {
                let tree = renderer.parse_svg(svg.as_bytes())?;
                let places = ids.into_iter().filter_map(|id| {
                    let place = tree.bounds_of(&id)?.map(px);
                    Some((id, place))
                });
                let places = Places::new(places.collect());
                renderer.render_parsed(&tree, SvgSize::ExactSize(pixels)).map(|image| (brought(image), places))
            });
            let (design, path) = (design.to_owned(), path.to_owned());
            picture.painting = Some(cx.spawn(async move |live, cx| {
                let painted = painted.await;
                let _ = live.update(cx, |live, cx| {
                    let state = live.designs.get_mut(&design);
                    let Some(picture) = state.and_then(|state| state.pictures.0.get_mut(&path)) else { return };
                    picture.painting = None;
                    match painted {
                        Ok((image, places)) => {
                            picture.places = places;
                            if let Some(before) = picture.image.replace(image) {
                                cx.drop_image(before, None);
                            }
                        }
                        Err(error) => tracing::warn!(%error, "a drawing cannot be read"),
                    }
                    cx.notify();
                });
            }));
        }
        Some((picture.image.clone()?, picture.places.clone()))
    }

    /// Forgets what is not to be seen any more.
    pub fn tidy(&mut self, round: u64, cx: &mut Context<Live>) {
        self.0.retain(|_, picture| {
            let stays = picture.round == round;
            if !stays && let Some(image) = picture.image.take() {
                cx.drop_image(image, None);
            }
            stays
        });
    }
}

/// Fills what it is put in.
pub fn shown(image: Arc<RenderImage>, corners: Corners<Pixels>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let corners = corners.clamp_radii_for_quad_size(bounds.size);
            let _ = window.paint_image(bounds, bounds, corners, image, 0, false);
        },
    )
    .absolute()
    .inset_0()
}

/// Whether the graphics card can do it.
pub fn is_simple(fill: &Fill) -> bool {
    matches!(fill, Fill::Plain(_)) || matches!(fill, Fill::Line { stops, .. } if stops.len() == 2)
}

/// A box of this size, filled like this. `stops` are the ones of the fill, as they look in the end.
pub fn filled(fill: &Fill, stops: &[(Rgba, f32)], room: Size<Pixels>) -> String {
    let (width, height) = (room.width.as_f32().round().max(1.), room.height.as_f32().round().max(1.));
    let (middle, center) = (width / 2., height / 2.);
    let told: String =
        stops.iter().map(|(color, at)| format!("<stop offset=\"{at}\" stop-color=\"{color}\"/>")).collect();
    let inside = match fill {
        Fill::Plain(_) => String::new(),
        Fill::Line { angle, .. } => {
            let (across, down) = angle.to_radians().sin_cos();
            let half = (width * across.abs() + height * down.abs()) / 2.;
            let (x, y) = (across * half, down * half);
            format!(
                "<linearGradient id=\"f\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">{told}\
                 </linearGradient><rect width=\"{width}\" height=\"{height}\" fill=\"url(#f)\"/>",
                middle - x,
                center + y,
                middle + x,
                center - y,
            )
        }
        Fill::Round { at, .. } => {
            let (x, y) = (width * at[0], height * at[1]);
            // To the farthest corner.
            let across = x.max(width - x).max(1.) * SQRT_2;
            let down = y.max(height - y).max(1.) * SQRT_2;
            format!(
                "<radialGradient id=\"f\" gradientUnits=\"userSpaceOnUse\" cx=\"0\" cy=\"0\" r=\"1\" \
                 gradientTransform=\"translate({x} {y}) scale({across} {down})\">{told}</radialGradient>\
                 <rect width=\"{width}\" height=\"{height}\" fill=\"url(#f)\"/>"
            )
        }
        Fill::Around { angle, .. } => {
            // SVG has none of these, so it is made of thin slices.
            const SLICES: usize = 180;
            let reach = width.hypot(height);
            let point = |slice: f32| {
                let (sin, cos) = (angle + slice / SLICES as f32 * 360.).to_radians().sin_cos();
                (middle + sin * reach, center - cos * reach)
            };
            let slices = (0..SLICES).map(|slice| {
                let color = color_at(stops, (slice as f32 + 0.5) / SLICES as f32);
                // A little more than its part, or lines would show between them.
                let ((ax, ay), (bx, by)) = (point(slice as f32), point(slice as f32 + 1.6));
                format!("<path d=\"M{middle} {center}L{ax} {ay}L{bx} {by}Z\" fill=\"{color}\"/>")
            });
            slices.collect()
        }
    };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\">{inside}</svg>"
    )
}

fn color_at(stops: &[(Rgba, f32)], share: f32) -> Rgba {
    let after = stops.iter().position(|(_, at)| *at >= share).unwrap_or(stops.len().saturating_sub(1));
    let (Some((to, end)), Some((from, start))) = (stops.get(after), stops.get(after.saturating_sub(1))) else {
        return Rgba([0.; 4]);
    };
    color(*from, *to, ((share - start) / (end - start).max(f32::EPSILON)).clamp(0., 1.))
}
