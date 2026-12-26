//! Makes the pictures of the earth that the app carries out of the large ones that NASA gives to everybody.
//!
//! ```sh
//! cargo run --release -p hub-earth --example prepare -- <folder with NASA's pictures>
//! ```
//!
//! They are in the public domain. The seasons are the Blue Marble Next Generation of 2004
//! (<https://science.nasa.gov/earth/earth-observatory/blue-marble-next-generation/base-topography-bathymetry>), and the
//! lights at night are the Black Marble of 2016 (<https://science.nasa.gov/earth/earth-observatory/earth-at-night/maps>).

use std::path::Path;

use anyhow::{Context, Result};
use image::{GrayImage, ImageReader, RgbImage, imageops::FilterType};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

const SEASONS: [(&str, &str); 4] = [
    ("world.topo.bathy.200412.3x21600x10800.jpg", "december"),
    ("world.topo.bathy.200403.3x21600x10800.jpg", "march"),
    ("world.topo.bathy.200406.3x21600x10800.jpg", "june"),
    ("world.topo.bathy.200409.3x21600x10800.jpg", "september"),
];
const LIGHTS: &str = "BlackMarble_2016_3km_gray.jpg";

fn main() -> Result<()> {
    let from = std::env::args().nth(1).context("say in which folder NASA's pictures are")?;
    let (from, to) = (Path::new(&from), Path::new(env!("CARGO_MANIFEST_DIR")).join("pictures"));
    for (name, season) in SEASONS {
        let picture = open(&from.join(name))?;
        // The eye sees detail in the light and hardly any in the colour, so the colour is half as large.
        let light = picture.resize_exact(8192, 4096, FilterType::CatmullRom).to_luma8();
        grey(&light, &to.join(format!("{season}-light.jpg")), 80)?;
        colourful(
            &picture.resize_exact(4096, 2048, FilterType::CatmullRom).to_rgb8(),
            &to.join(format!("{season}.jpg")),
            72,
        )?;
    }
    let lights = open(&from.join(LIGHTS))?.resize_exact(8192, 4096, FilterType::CatmullRom).to_luma8();
    grey(&lights, &to.join("night.jpg"), 78)
}

fn open(path: &Path) -> Result<image::DynamicImage> {
    println!("{}", path.display());
    let mut reader = ImageReader::open(path)?;
    reader.no_limits();
    Ok(reader.decode()?)
}

fn encoder(path: &Path, quality: u8) -> Result<Encoder<std::io::BufWriter<std::fs::File>>> {
    let mut encoder = Encoder::new_file(path, quality)?;
    encoder.set_optimized_huffman_tables(true);
    encoder.set_sampling_factor(SamplingFactor::F_2_2);
    Ok(encoder)
}

fn grey(picture: &GrayImage, path: &Path, quality: u8) -> Result<()> {
    Ok(encoder(path, quality)?.encode(picture, picture.width() as u16, picture.height() as u16, ColorType::Luma)?)
}

fn colourful(picture: &RgbImage, path: &Path, quality: u8) -> Result<()> {
    Ok(encoder(path, quality)?.encode(picture, picture.width() as u16, picture.height() as u16, ColorType::Rgb)?)
}
