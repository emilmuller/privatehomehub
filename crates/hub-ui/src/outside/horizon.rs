//! The picture of Home once more, for places where nobody is in the middle of something: a chat that is not chosen yet,
//! or a talk that has not begun. It lies at the bottom and melts into the window above it.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Global, IntoElement, RenderImage, Styled, div, img};
use image::{Frame, RgbaImage, imageops};

use crate::ActiveStyle;

/// How wide it is compared to its height.
const SHAPE: f32 = 16. / 8.;
const WIDTH: u32 = 1600;

/// Whoever leaves takes it along, like the photo itself.
#[derive(Default)]
struct Horizon(Option<Arc<RenderImage>>);

impl Global for Horizon {}

/// Lies behind everything else in a parent that is `relative`.
pub fn horizon(cx: &App) -> Option<impl IntoElement + use<>> {
    let picture = cx.try_global::<Horizon>()?.0.clone()?;
    // Next to dark windows it would shine.
    let strength = if cx.style().dark { 0.72 } else { 0.9 };
    let mut sheet = div().absolute().left_0().right_0().bottom_0().opacity(strength);
    sheet.style().aspect_ratio = Some(SHAPE);
    Some(sheet.child(img(picture).size_full()))
}

pub(super) fn set(picture: Option<Arc<RenderImage>>, cx: &mut App) {
    if let Some(old) = std::mem::replace(&mut cx.default_global::<Horizon>().0, picture) {
        cx.drop_image(old, None);
    }
    cx.refresh_windows();
}

/// The lower part of a picture, the less of it the higher up.
pub(super) fn melt(picture: &RenderImage) -> Option<Arc<RenderImage>> {
    let size = picture.size(0);
    let (wide, high) = (u32::try_from(size.width.0).ok()?, u32::try_from(size.height.0).ok()?);
    let whole = RgbaImage::from_raw(wide, high, picture.as_bytes(0)?.to_vec())?;
    let width = wide.min((high as f32 * SHAPE) as u32);
    let height = (width as f32 / SHAPE) as u32;
    // Most photos have their subject somewhat below the middle, and the very bottom is only ground.
    let top = (high - height) * 3 / 4;
    let part = imageops::crop_imm(&whole, (wide - width) / 2, top, width, height).to_image();
    let mut part = imageops::thumbnail(&part, WIDTH, (WIDTH as f32 / SHAPE) as u32);
    let rows = part.height() as f32;
    for (_, y, pixel) in part.enumerate_pixels_mut() {
        let down = ((y as f32 + 0.5) / rows / 0.85).min(1.);
        let seen = down * down * (3. - 2. * down);
        pixel[3] = (f32::from(pixel[3]) * seen * seen) as u8;
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(part)])))
}
