//! Makes the small pictures of the themes that come with the app, for choosing one. Run it after a scene has changed.
//!
//! ```sh
//! cargo run --release -p hub-scenes --example small
//! ```

use std::{fs, path::Path};

use anyhow::Result;
use hub_gpu::Picture;
use hub_scenes::{Shot, Spot, Stage};
use hub_themes::{Scene, builtin};
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder, imageops};

const SIZE: (u32, u32) = (640, 360);

fn main() -> Result<()> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("pictures/small");
    fs::create_dir_all(&folder)?;
    let shot = Shot {
        size: (SIZE.0 * 2, SIZE.1 * 2),
        // An evening in Europe, with the lights of the cities.
        moment: "2026-09-21T17:10:00Z".parse()?,
        home: Spot { latitude: 44., longitude: 12. },
        life: 41.,
        lean: [0.; 2],
        arrived: 1.,
        down: 0.,
    };
    for theme in builtin().into_iter().filter(|theme| theme.scene != Scene::None) {
        let Picture { size: (width, height), bytes, stride } =
            Stage::new(&theme.scene, shot.moment, None)?.draw(&shot)?;
        let pixel = |x, y| {
            let at = (y * stride + x * 4) as usize;
            Rgb([bytes[at + 2], bytes[at + 1], bytes[at]])
        };
        let large = RgbImage::from_fn(width, height, pixel);
        let small = imageops::resize(&large, SIZE.0, SIZE.1, imageops::FilterType::Lanczos3);
        let file = fs::File::create(folder.join(format!("{}.jpg", theme.id)))?;
        small.write_with_encoder(JpegEncoder::new_with_quality(file, 80))?;
    }
    Ok(())
}
