//! Shows a page that was made for white paper on another one, which mostly is dark.
//!
//! Nearly nobody who designs a page thinks of the night. So what is bright and has no real colour gets dark, and the words on
//! it bright. Everything else stays as it is: photos, buttons in the colour of a shop, a dark header, and what is written on
//! them.

use std::collections::HashMap;

use anyrender::{
    AntiAliasing, BoxShadowKind, Filter, Glyph, GlyphPixelSnap, MaskMode, NonUniformRoundedRect, NormalizedCoord,
    Paint, PaintRef, PaintScene, RenderContext,
};
use kurbo::{Affine, Point, Rect, Shape, Stroke, Vec2};
use peniko::{
    BlendMode, Blob, Color, Fill, FontData, Gradient, ImageAlphaType, ImageBrushRef, ImageData, ImageFormat, StyleRef,
    color::{AlphaColor, Oklab, Srgb},
};
use std::sync::Arc;

use crate::Paper;

/// What is darker than this is dark on purpose.
const DARK: f32 = 0.6;
/// What has more colour than this has it on purpose.
const VIVID: f32 = 0.085;
/// What is thinner is a line, in points.
const THIN: f64 = 3.;

/// How light a colour is from 0 to 1, how far it is from grey in two directions, and how opaque.
type Lab = [f32; 4];

fn lab(color: Color) -> Lab {
    color.convert::<Oklab>().components
}

fn color([light, a, b, opaque]: Lab) -> Color {
    let [red, green, blue, opaque] = AlphaColor::<Oklab>::new([light, a, b, opaque]).convert::<Srgb>().components;
    Color::new([red.clamp(0., 1.), green.clamp(0., 1.), blue.clamp(0., 1.), opaque])
}

fn is_plain([light, a, b, _]: Lab) -> bool {
    light >= DARK && a.hypot(b) <= VIVID
}

fn is_white([light, a, b, _]: Lab) -> bool {
    light > 0.995 && a.hypot(b) < 0.005
}

/// A bright surface gets as dark as the paper, and what stood out from white by a little still does.
fn surface(paper: Lab, [light, a, b, opaque]: Lab) -> Lab {
    let light = paper[0] + (1. - light) * (DARK - paper[0]) / (1. - DARK);
    [light, a + paper[1], b + paper[2], opaque]
}

/// Dark words on what got dark are bright, and grey ones a little less.
fn ink([light, a, b, opaque]: Lab) -> Lab {
    let new = light.max(0.95 - light * 0.45);
    // Strong colours would shine.
    let calm = (0.15 / a.hypot(b)).min(1.);
    if new > light { [new, a * calm, b * calm, opaque] } else { [light, a, b, opaque] }
}

/// What a page is drawn on.
#[derive(Default)]
pub struct Dark {
    /// None for white.
    paper: Option<Lab>,
    /// Whether the paper is behind the page already.
    is_clear: bool,
    /// Pictures that would disappear, and what is shown instead.
    pictures: HashMap<u64, Option<ImageData>>,
}

impl Dark {
    pub fn behind(&mut self, paper: Paper) {
        self.is_clear = matches!(paper, Paper::Clear(_));
        self.paper = match paper {
            Paper::White => None,
            Paper::Toned([red, green, blue]) | Paper::Clear([red, green, blue]) => {
                Some(lab(Color::from_rgb8(red, green, blue)))
            }
        };
    }

    fn is_dark(&self) -> bool {
        self.paper.is_some_and(|paper| paper[0] < DARK)
    }

    pub fn over<'a, S: PaintScene>(&'a mut self, scene: &'a mut S, scale: f32, size: (u32, u32)) -> OnPaper<'a, S> {
        let size = Rect::new(0., 0., size.0.into(), size.1.into());
        OnPaper { scene, thin: THIN * f64::from(scale), size, surfaces: vec![], dark: self }
    }
}

/// Draws on the paper.
pub struct OnPaper<'a, S> {
    scene: &'a mut S,
    dark: &'a mut Dark,
    size: Rect,
    thin: f64,
    /// Where something was painted, and whether it kept its colour. The last one is on top.
    surfaces: Vec<(Rect, bool)>,
}

impl<S: PaintScene> OnPaper<'_, S> {
    /// The paper itself.
    pub fn paper(&mut self) {
        if self.dark.is_clear {
            return;
        }
        let (size, white) = (self.size, Color::WHITE);
        self.fill(Fill::NonZero, Affine::IDENTITY, white, None, &size, AntiAliasing::Disabled);
    }

    /// Whether what is there kept its colour.
    fn is_kept(&self, at: Point) -> bool {
        self.surfaces.iter().rev().find(|(place, _)| place.contains(at)).is_some_and(|(_, is_kept)| *is_kept)
    }

    fn put(&mut self, place: Rect, is_kept: bool) {
        self.surfaces.push((place, is_kept));
    }

    fn solid(&mut self, paper: Lab, old: Color, place: Rect, thickness: f64) -> Color {
        let was = lab(old);
        if was[3] < 0.02 {
            return old;
        }
        if thickness <= self.thin {
            return match (self.is_kept(place.center()) || !self.dark.is_dark(), was[0] < DARK) {
                (true, _) => old,
                (false, true) => color(ink(was)),
                (false, false) => {
                    let [light, a, b, opaque] = surface(paper, was);
                    color([light + 0.06, a, b, opaque])
                }
            };
        }
        let is_kept = !is_plain(was);
        // White on white is nothing that anybody would see.
        if self.dark.is_clear && is_white(was) && !self.surfaces.iter().any(|(other, _)| other.overlaps(place)) {
            return Color::TRANSPARENT;
        }
        if was[3] >= 0.5 {
            self.put(place, is_kept);
        }
        if is_kept { old } else { color(surface(paper, was)) }
    }

    fn gradient(&mut self, paper: Lab, old: &Gradient, place: Rect) -> Option<Gradient> {
        let is_kept = !old.stops.iter().all(|stop| is_plain(lab(stop.color.to_alpha_color())));
        self.put(place, is_kept);
        if is_kept {
            return None;
        }
        let mut new = old.clone();
        for stop in new.stops.iter_mut() {
            stop.color = color(surface(paper, lab(stop.color.to_alpha_color::<Srgb>()))).into();
        }
        Some(new)
    }

    fn picture(&mut self, old: &ImageData, place: Rect) -> Option<ImageData> {
        if !self.dark.is_dark() {
            self.put(place, true);
            return None;
        }
        let behind_is_kept = self.is_kept(place.center());
        let has_holes = self.dark.pictures.entry(old.data.id()).or_insert_with(|| brightened(old));
        match has_holes {
            Some(bright) if !behind_is_kept => Some(bright.clone()),
            Some(_) => None,
            None => {
                self.put(place, true);
                None
            }
        }
    }
}

/// A logo that is dark and has nothing behind it would disappear on dark paper.
fn brightened(old: &ImageData) -> Option<ImageData> {
    let (red, blue) = match old.format {
        ImageFormat::Rgba8 => (0, 2),
        ImageFormat::Bgra8 => (2, 0),
        _ => return None,
    };
    let was = |pixel: &[u8]| {
        let opaque = f32::from(pixel[3]) / 255.;
        let full = if old.alpha_type == ImageAlphaType::AlphaPremultiplied { opaque.max(0.004) } else { 1. };
        let part = |at: usize| (f32::from(pixel[at]) / 255. / full).min(1.);
        (lab(Color::new([part(red), part(1), part(blue), 1.])), opaque)
    };
    let pixels = old.data.data();
    let (mut holes, mut seen, mut bright, mut light) = (0_u32, 0_u32, 0_u32, 0.);
    // A few thousand say enough.
    let step = (pixels.len() / 4 / 4000).max(1) * 4;
    for pixel in pixels.chunks_exact(4).step_by(step / 4) {
        if pixel[3] < 40 {
            holes += 1;
            continue;
        }
        let ([here, a, b, _], _) = was(pixel);
        seen += 1;
        light += here;
        bright += u32::from(here > 0.7 || a.hypot(b) > 0.14);
    }
    let is_dark = seen > 0 && light / (seen as f32) < 0.5 && bright * 8 < seen;
    if holes * 20 < seen || !is_dark {
        return None;
    }
    let mut new = pixels.to_vec();
    for pixel in new.chunks_exact_mut(4).filter(|pixel| pixel[3] > 0) {
        let (old_lab, opaque) = was(pixel);
        let full = if old.alpha_type == ImageAlphaType::AlphaPremultiplied { opaque } else { 1. };
        let [r, g, b, _] = color(ink(old_lab)).components;
        for (at, part) in [(red, r), (1, g), (blue, b)] {
            pixel[at] = (part * full * 255.).round() as u8;
        }
    }
    Some(ImageData { data: Blob::from(new), ..old.clone() })
}

impl<S: PaintScene> RenderContext for OnPaper<'_, S> {}

impl<S: PaintScene> PaintScene for OnPaper<'_, S> {
    fn reset(&mut self) {
        self.scene.reset();
    }

    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    ) {
        self.scene.push_layer(fill, blend, alpha, transform, clip, filter, backdrop_filter);
    }

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        self.scene.push_clip_layer(fill, transform, clip);
    }

    fn push_mask_layer(&mut self, fill: Fill, mode: MaskMode, transform: Affine, clip: &impl Shape) {
        self.scene.push_mask_layer(fill, mode, transform, clip);
    }

    fn pop_layer(&mut self) {
        self.scene.pop_layer();
    }

    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        let mut brush = brush.into();
        if let (Some(paper), Paint::Solid(old)) = (self.dark.paper, &brush) {
            let place = transform.transform_rect_bbox(shape.bounding_box());
            brush = Paint::Solid(self.solid(paper, *old, place, 0.));
        }
        self.scene.stroke(style, transform, brush, brush_transform, shape, anti_aliasing);
    }

    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        let brush = brush.into();
        let Some(paper) = self.dark.paper else {
            return self.scene.fill(style, transform, brush, brush_transform, shape, anti_aliasing);
        };
        let place = transform.transform_rect_bbox(shape.bounding_box());
        match brush {
            Paint::Solid(old) => {
                // A frame around something has little in it for its size, as a line has.
                let area = shape.area().abs() * transform.determinant().abs();
                let new = self.solid(paper, old, place, area / (place.width() + place.height()).max(1.));
                self.scene.fill(style, transform, new, brush_transform, shape, anti_aliasing);
            }
            Paint::Gradient(old) => {
                let new = self.gradient(paper, old, place);
                self.scene.fill(style, transform, new.as_ref().unwrap_or(old), brush_transform, shape, anti_aliasing);
            }
            Paint::Image(old) => {
                let new = self.picture(old.image, place);
                let new = ImageBrushRef { image: new.as_ref().unwrap_or(old.image), sampler: old.sampler };
                self.scene.fill(style, transform, new, brush_transform, shape, anti_aliasing);
            }
            other => self.scene.fill(style, transform, other, brush_transform, shape, anti_aliasing),
        }
    }

    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        pixel_snap: GlyphPixelSnap,
        normalized_coords: &'a [NormalizedCoord],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        anti_aliasing: AntiAliasing,
    ) {
        let mut brush = brush.into();
        if let (true, Paint::Solid(old), Some(first)) = (self.dark.is_dark(), &brush, glyphs.clone().next()) {
            // A little above the line that they stand on.
            let at = Point::new(first.x.into(), f64::from(first.y) - f64::from(font_size) * 0.3);
            if !self.is_kept(transform * at) {
                brush = Paint::Solid(color(ink(lab(*old))));
            }
        }
        self.scene.draw_glyphs(
            font,
            font_size,
            pixel_snap,
            normalized_coords,
            embolden,
            style,
            brush,
            brush_alpha,
            transform,
            glyph_transform,
            glyphs,
            anti_aliasing,
        );
    }

    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    ) {
        self.scene.draw_box_shadow(transform, box_shape, offset, spread, std_dev, color, kind);
    }
}
