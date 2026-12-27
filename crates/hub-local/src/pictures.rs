//! Pictures the AI looks at.

use std::io::Cursor;

use base64::{Engine, prelude::BASE64_STANDARD};
use hub_client::protocol::ai::computer::Picture;
use image::{ImageFormat, ImageReader, codecs::jpeg::JpegEncoder, imageops::FilterType};

/// Providers make larger ones smaller anyway.
const LONGEST_SIDE: u32 = 1568;
const LARGEST: usize = 1_500_000;

/// By its name.
pub fn is_one(path: &str) -> bool {
    ImageFormat::from_path(path).is_ok_and(|format| format.can_read())
}

/// Nothing when it is not a picture. With its real size.
pub fn read(bytes: &[u8]) -> Option<Result<(Picture, u32, u32), String>> {
    let format = image::guess_format(bytes).ok()?;
    let media_type = format.to_mime_type();
    let is_known = matches!(format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP);
    if !is_known && !format.can_read() {
        return None;
    }
    let reader = ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = match reader.into_dimensions() {
        Ok(size) => size,
        Err(error) => return Some(Err(format!("The picture can't be opened: {error}"))),
    };
    if is_known && width.max(height) <= LONGEST_SIDE && bytes.len() <= LARGEST {
        let data = BASE64_STANDARD.encode(bytes);
        return Some(Ok((Picture { media_type: media_type.into(), data, file: None }, width, height)));
    }
    let picture = image::load_from_memory_with_format(bytes, format).map_err(|error| error.to_string());
    Some(picture.and_then(|picture| Ok((shrink(&picture)?, width, height))))
}

/// A page as it was filmed for people, in as many pixels as it believes to have. More would only cost more to look at.
pub fn of_a_page(jpeg: &[u8], width: u32) -> Result<Picture, String> {
    let wrong = |error: image::ImageError| error.to_string();
    let picture = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg).map_err(wrong)?;
    if picture.width() <= width && picture.height() <= LONGEST_SIDE {
        return Ok(Picture { media_type: "image/jpeg".into(), data: BASE64_STANDARD.encode(jpeg), file: None });
    }
    let small = picture.resize(width.min(LONGEST_SIDE), LONGEST_SIDE, FilterType::Triangle);
    let mut out = Cursor::new(Vec::new());
    small.write_with_encoder(JpegEncoder::new_with_quality(&mut out, 85)).map_err(wrong)?;
    Ok(Picture { media_type: "image/jpeg".into(), data: BASE64_STANDARD.encode(out.into_inner()), file: None })
}

fn shrink(picture: &image::DynamicImage) -> Result<Picture, String> {
    let small = if picture.width().max(picture.height()) > LONGEST_SIDE {
        picture.resize(LONGEST_SIDE, LONGEST_SIDE, FilterType::CatmullRom)
    } else {
        picture.clone()
    };
    let mut out = Cursor::new(Vec::new());
    small.write_to(&mut out, ImageFormat::Png).map_err(|error| error.to_string())?;
    let mut media_type = "image/png";
    if out.get_ref().len() > LARGEST {
        out = Cursor::new(Vec::new());
        small.to_rgb8().write_to(&mut out, ImageFormat::Jpeg).map_err(|error| error.to_string())?;
        media_type = "image/jpeg";
    }
    Ok(Picture { media_type: media_type.into(), data: BASE64_STANDARD.encode(out.into_inner()), file: None })
}
