//! Turning, straightening and cropping photos. The app uses the same to show how it will look.

use hub_protocol::Edit;
use image::{
    DynamicImage, GenericImageView, ImageBuffer, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Pixel,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
    metadata::Orientation,
};
use std::io::Cursor;

use crate::{
    Result,
    picture::{MAX_PICTURE, is_heif, on_white, open},
};

pub struct Edited {
    pub content: Vec<u8>,
    pub mime: &'static str,
    /// Of the name.
    pub ending: &'static str,
    pub width: u32,
    pub height: u32,
}

/// The whole photo with its changes, in a file that every program can open. What the camera wrote into it stays there.
pub fn edited(photo: &[u8], edit: &Edit) -> Result<Edited> {
    if photo.len() as u64 > MAX_PICTURE {
        return Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge).into());
    }
    let picture = apply(&open(photo)?, edit);
    let (width, height) = picture.dimensions();
    let written = written_by_camera(photo);
    let mut content = Vec::new();
    // What was saved without losses, such as a screenshot, stays sharp.
    let is_sharp = matches!(image::guess_format(photo), Ok(ImageFormat::Png | ImageFormat::Gif | ImageFormat::Bmp));
    if is_sharp {
        let mut encoder = PngEncoder::new(&mut content);
        if let Some(written) = written {
            let _ = encoder.set_exif_metadata(written);
        }
        picture.write_with_encoder(encoder)?;
        return Ok(Edited { content, mime: "image/png", ending: "png", width, height });
    }
    let mut encoder = JpegEncoder::new_with_quality(&mut content, 93);
    if let Some(written) = written {
        let _ = encoder.set_exif_metadata(written);
    }
    on_white(picture).write_with_encoder(encoder)?;
    Ok(Edited { content, mime: "image/jpeg", ending: "jpg", width, height })
}

/// When, where and with what it was taken, without which way up it is, because it is the right way up afterwards.
fn written_by_camera(photo: &[u8]) -> Option<Vec<u8>> {
    let mut written = if is_heif(photo) {
        heifer::read_metadata(photo).ok()?.exif?
    } else {
        ImageReader::new(Cursor::new(photo)).with_guessed_format().ok()?.into_decoder().ok()?.exif_metadata().ok()??
    };
    let _ = Orientation::remove_from_exif_chunk(&mut written);
    Some(written)
}

pub fn apply(picture: &DynamicImage, edit: &Edit) -> DynamicImage {
    let mut picture = match edit.turns % 4 {
        1 => picture.rotate90(),
        2 => picture.rotate180(),
        3 => picture.rotate270(),
        _ => picture.clone(),
    };
    if edit.tilt != 0. {
        picture = match &picture {
            DynamicImage::ImageLuma8(picture) => tilted(picture, edit).into(),
            DynamicImage::ImageRgb8(picture) => tilted(picture, edit).into(),
            other if other.color().has_alpha() => tilted(&other.to_rgba8(), edit).into(),
            other => tilted(&other.to_rgb8(), edit).into(),
        };
    }
    let (width, height) = picture.dimensions();
    let part = |from: f32, size: f32, all: u32| {
        let from = ((from * all as f32).round() as u32).min(all - 1);
        (from, ((size * all as f32).round() as u32).clamp(1, all - from))
    };
    let ((x, width_left), (y, height_left)) =
        (part(edit.crop.x, edit.crop.width, width), part(edit.crop.y, edit.crop.height, height));
    if (width_left, height_left) == (width, height) {
        return picture;
    }
    picture.crop_imm(x, y, width_left, height_left)
}

/// Each new pixel is mixed from the four around the place where it comes from.
fn tilted<P: Pixel<Subpixel = u8>>(picture: &ImageBuffer<P, Vec<u8>>, edit: &Edit) -> ImageBuffer<P, Vec<u8>> {
    let (width, height) = picture.dimensions();
    let growth = edit.growth(width as f32 / height as f32);
    let (sin, cos) = edit.tilt.to_radians().sin_cos();
    let (new_width, new_height) = (((width as f32 / growth) as u32).max(1), ((height as f32 / growth) as u32).max(1));
    let channels = usize::from(P::CHANNEL_COUNT);
    let (from, line) = (picture.as_raw(), width as usize * channels);
    let mut to = vec![0; new_width as usize * new_height as usize * channels];
    for (row, pixels) in to.chunks_exact_mut(new_width as usize * channels).enumerate() {
        let y = row as f32 + 0.5 - new_height as f32 / 2.;
        for (column, pixel) in pixels.chunks_exact_mut(channels).enumerate() {
            let x = column as f32 + 0.5 - new_width as f32 / 2.;
            let there_x = (x * cos + y * sin + width as f32 / 2. - 0.5).clamp(0., width as f32 - 1.);
            let there_y = (y * cos - x * sin + height as f32 / 2. - 0.5).clamp(0., height as f32 - 1.);
            let (left, above) = (there_x as usize, there_y as usize);
            let (right, below) = ((left + 1).min(width as usize - 1), (above + 1).min(height as usize - 1));
            // In 256ths, which is much quicker than with fractions.
            let (over, down) = ((there_x.fract() * 256.) as u32, (there_y.fract() * 256.) as u32);
            for (channel, value) in pixel.iter_mut().enumerate() {
                let at = |x: usize, y: usize| u32::from(from[y * line + x * channels + channel]);
                let upper = at(left, above) * (256 - over) + at(right, above) * over;
                let lower = at(left, below) * (256 - over) + at(right, below) * over;
                *value = ((upper * (256 - down) + lower * down + (1 << 15)) >> 16) as u8;
            }
        }
    }
    ImageBuffer::from_raw(new_width, new_height, to).expect("there are as many pixels as it takes")
}

#[cfg(test)]
mod tests {
    use hub_protocol::Crop;
    use image::{Rgb, RgbImage};

    use super::*;

    #[test]
    fn things_go_where_the_edit_says() {
        // One bright spot, which has to arrive where `forward` says.
        let spot = (240., 60.);
        let photo = RgbImage::from_fn(300, 200, |x, y| {
            let near = (x as f32 - spot.0).hypot(y as f32 - spot.1) < 6.;
            Rgb([if near { 255 } else { 0 }; 3])
        });
        for (turns, tilt) in [(0, 0.), (1, 0.), (3, 0.), (0, 10.), (1, -7.), (2, 15.)] {
            let edit = Edit { turns, tilt, crop: Crop { x: 0.05, y: 0.05, width: 0.9, height: 0.9 } };
            let made = apply(&photo.clone().into(), &edit).to_luma8();
            let (mut x, mut y, mut all) = (0., 0., 0.);
            for (at_x, at_y, value) in made.enumerate_pixels() {
                let value = f32::from(value[0]);
                (x, y, all) = (x + at_x as f32 * value, y + at_y as f32 * value, all + value);
            }
            let (found_x, found_y) = (x / all / made.width() as f32, y / all / made.height() as f32);
            let (there_x, there_y) = edit.forward((spot.0 / 300., spot.1 / 200.), 1.5);
            assert!(
                (found_x - there_x).abs() < 0.015 && (found_y - there_y).abs() < 0.015,
                "{edit:?}: {found_x} {found_y}, not {there_x} {there_y}"
            );
        }
    }
}
