//! Smaller versions of pictures.

use std::io::Cursor;

use hub_protocol::PreviewSize;
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageReader, RgbImage, RgbaImage, codecs::jpeg::JpegEncoder,
    imageops::FilterType, metadata::Orientation,
};
use moxcms::{ColorProfile, Layout, TransformOptions};

use crate::Result;

/// Larger pictures are kept but not decoded, so that one file cannot use up the memory of a small computer.
pub const MAX_PICTURE: u64 = 200 << 20;
const MAX_DECODED: u64 = 1 << 30;

/// The longer side of a large preview.
pub const LARGE: u32 = 1600;

pub struct Previews {
    /// JPEG files.
    pub sizes: Vec<(PreviewSize, Vec<u8>)>,
    /// A ThumbHash.
    pub glimpse: Vec<u8>,
}

/// Decodes a picture once and makes a JPEG for each size. They have ordinary colours (sRGB) whatever the picture had,
/// so every app shows them right.
pub fn previews(picture: Vec<u8>) -> Result<Previews> {
    if picture.len() as u64 > MAX_PICTURE {
        return Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge).into());
    }
    let (picture, turn, colours) = decode(&picture)?;
    shrink(picture, turn, colours)
}

/// The same for a picture that was drawn here, such as a page.
pub fn previews_of(picture: DynamicImage) -> Result<Previews> {
    shrink(picture, Orientation::NoTransforms, None)
}

/// A JPEG for a screen that shows more than the large preview has.
pub fn sharp(picture: Vec<u8>) -> Result<Vec<u8>> {
    const SCREEN: u32 = 3840;
    let (picture, turn, colours) = decode(&picture)?;
    jpeg(&upright(smaller(picture, SCREEN), turn, colours.as_deref()), 86)
}

/// The whole picture, the right way up and in ordinary colours.
pub fn open(picture: &[u8]) -> Result<DynamicImage> {
    let (mut picture, turn, colours) = decode(picture)?;
    picture.apply_orientation(turn);
    if let Some(colours) = colours.filter(|_| picture.color().has_color()) {
        // Transparent parts stay as they are.
        let clear = picture.color().has_alpha().then(|| picture.to_rgba8());
        let mut plain = picture.to_rgb8();
        if to_ordinary_colours(&mut plain, &colours).is_ok() {
            picture = plain.into();
            if let Some(clear) = clear {
                let mut whole = picture.to_rgba8();
                whole.pixels_mut().zip(clear.pixels()).for_each(|(to, from)| to[3] = from[3]);
                picture = whole.into();
            }
        }
    }
    Ok(picture)
}

/// How large a picture is, without looking at the rest of it. None if it is not of a kind that web pages have.
pub fn measure(picture: &[u8]) -> Option<(u32, u32)> {
    use image::ImageFormat::{Gif, Jpeg, Png, WebP};
    let reader = ImageReader::new(Cursor::new(picture)).with_guessed_format().ok()?;
    reader.format().filter(|format| [Gif, Jpeg, Png, WebP].contains(format))?;
    reader.into_dimensions().ok()
}

/// How large the picture of a person is kept, in pixels along each side.
const FACE: u32 = 512;

/// A picture of a person as every app shows it: square, and with nothing in the file about where it was taken.
pub fn face(picture: &[u8]) -> Result<Vec<u8>> {
    let picture = on_white(open(picture)?);
    let (width, height) = picture.dimensions();
    let side = width.min(height);
    square(picture.crop_imm((width - side) / 2, (height - side) / 2, side, side))
}

/// The same for somebody in a photo, whose face is at this place: left, top, width and height, as shares of the photo.
/// Around it is enough room for their hair, also when the app shows it as a circle.
pub fn face_at(photo: &DynamicImage, [left, top, wide, high]: [f32; 4]) -> Result<Vec<u8>> {
    let (width, height) = photo.dimensions();
    let side = (wide * width as f32).max(high * height as f32) * 2.6;
    let side = (side.round() as u32).clamp(1, width.min(height).max(1));
    let start = |middle: f32, whole: u32| ((middle * whole as f32 - side as f32 / 2.).max(0.) as u32).min(whole - side);
    let (x, y) = (start(left + wide / 2., width), start(top + high / 2., height));
    square(on_white(photo.crop_imm(x, y, side, side)))
}

fn square(mut picture: DynamicImage) -> Result<Vec<u8>> {
    if picture.width() > FACE {
        picture = picture.resize_exact(FACE, FACE, FilterType::Lanczos3);
    }
    jpeg(&picture, 90)
}

/// The picture as it was saved, how to turn it, and what its colours mean.
fn decode(picture: &[u8]) -> Result<(DynamicImage, Orientation, Option<Vec<u8>>)> {
    if is_heif(picture) {
        return Ok((heif(picture)?, Orientation::NoTransforms, None));
    }
    let mut reader = ImageReader::new(Cursor::new(picture)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODED);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let colours = decoder.icc_profile()?;
    Ok((DynamicImage::from_decoder(decoder)?, orientation, colours))
}

/// HEIC, which phones take photos in, and AVIF.
pub(crate) fn is_heif(start: &[u8]) -> bool {
    use heifer::FileTypeResult::*;
    start.len() >= 12 && matches!(heifer::check_file_type(start), Supported | MayBe)
}

/// The right way up and in ordinary colours. What is brighter than a screen can show is made to fit.
pub(crate) fn heif(file: &[u8]) -> Result<DynamicImage> {
    let options = heifer::Options::new()
        .with_max_threads(std::thread::available_parallelism().map_or(1, |cores| cores.get().div_ceil(2)))
        .with_max_pixels(MAX_DECODED / 4)
        .with_fallback_to_coded_color(true);
    let picture = heifer::decode_srgb_rgba8(file, &options)?;
    let has_alpha = picture.has_alpha;
    let picture = RgbaImage::from_raw(picture.width, picture.height, picture.data).expect("four bytes for each pixel");
    let picture = DynamicImage::from(picture);
    Ok(if has_alpha { picture } else { picture.to_rgb8().into() })
}

pub(crate) fn shrink(mut picture: DynamicImage, turn: Orientation, colours: Option<Vec<u8>>) -> Result<Previews> {
    let mut sizes = Vec::new();
    // The small one is made from the large one, which is much quicker than starting over.
    for (size, side, quality) in [(PreviewSize::Large, LARGE, 82), (PreviewSize::Small, 560, 78)] {
        picture = smaller(picture, side);
        if size == PreviewSize::Large {
            picture = upright(picture, turn, colours.as_deref());
        }
        sizes.push((size, jpeg(&picture, quality)?));
    }
    let tiny = picture.thumbnail(100, 100).to_rgba8();
    let glimpse = thumbhash::rgba_to_thumb_hash(tiny.width() as usize, tiny.height() as usize, &tiny);
    Ok(Previews { sizes, glimpse })
}

fn smaller(picture: DynamicImage, side: u32) -> DynamicImage {
    let (width, height) = picture.dimensions();
    if width.max(height) > side { picture.thumbnail(side, side) } else { picture }
}

/// The right way up, in ordinary colours, and with nothing that shines through.
fn upright(mut picture: DynamicImage, turn: Orientation, colours: Option<&[u8]>) -> DynamicImage {
    picture.apply_orientation(turn);
    picture = on_white(picture);
    if let (DynamicImage::ImageRgb8(picture), Some(colours)) = (&mut picture, colours) {
        // A profile nobody understands is as good as none.
        let _ = to_ordinary_colours(picture, colours);
    }
    picture
}

/// The file for a picture that is all there, see [`on_white`].
pub fn jpeg(picture: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut jpeg = Vec::new();
    picture.write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, quality))?;
    Ok(jpeg)
}

/// Photos from modern phones have stronger colours than most programs expect, and look pale in them.
fn to_ordinary_colours(picture: &mut RgbImage, profile: &[u8]) -> Result<(), moxcms::CmsError> {
    let from = ColorProfile::new_from_slice(profile)?;
    let options = TransformOptions::default();
    let change = from.create_transform_8bit(Layout::Rgb, &ColorProfile::new_srgb(), Layout::Rgb, options)?;
    let before = picture.as_raw().clone();
    change.transform(&before, picture)
}

/// JPEG has no transparency.
pub fn on_white(picture: DynamicImage) -> DynamicImage {
    if !picture.color().has_alpha() {
        return if picture.color().has_color() { picture.to_rgb8().into() } else { picture.to_luma8().into() };
    }
    let mut flat = picture.to_rgba8();
    for pixel in flat.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in 0..3 {
            pixel[channel] = ((u32::from(pixel[channel]) * alpha + 255 * (255 - alpha)) / 255) as u8;
        }
    }
    DynamicImage::from(flat).to_rgb8().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_fit_and_have_no_transparency() {
        let picture = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(3000, 1000, image::Rgba([255, 0, 0, 0])));
        let mut png = Vec::new();
        picture.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let made = previews(png).unwrap();
        assert!(made.glimpse.len() < 30);
        let made = made.sizes;
        let open = |i: usize| image::load_from_memory(&made[i].1).unwrap();
        assert_eq!((made[0].0, open(0).dimensions()), (PreviewSize::Large, (1600, 533)));
        assert_eq!((made[1].0, open(1).dimensions()), (PreviewSize::Small, (560, 187)));
        assert!(open(1).to_rgb8().get_pixel(5, 5).0.iter().all(|c| *c > 250));
    }
}
