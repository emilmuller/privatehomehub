//! Makes the small pictures of the scenes, for choosing one. Run it after a scene has changed.
//!
//! ```sh
//! cargo run --release -p hub-scenes --example small
//! ```
//!
//! With a folder behind that, it puts them there instead, as large as a screen. `pictures/for_pages.py` makes the ones for
//! the web app out of those.

use std::{env, fs, path::Path};

use anyhow::Result;
use hub_gpu::{Picture, Scene as _};
use hub_protocol::background::Scene;
use hub_scenes::{Shot, Spot, Stage};
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder, imageops};

const SIZE: (u32, u32) = (640, 360);
const SCREEN: (u32, u32) = (3840, 2160);

fn main() -> Result<()> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("pictures/small");
    fs::create_dir_all(&folder)?;
    let for_screens = env::args_os().nth(1);
    let shot = Shot {
        size: if for_screens.is_some() { SCREEN } else { (SIZE.0 * 2, SIZE.1 * 2) },
        // An evening in Europe, with the lights of the cities.
        moment: "2026-09-21T17:10:00Z".parse()?,
        home: Spot { latitude: 44., longitude: 12. },
        life: 41.,
        lean: [0.; 2],
        arrived: 1.,
        down: 0.,
    };
    for scene in Scene::ALL {
        let Picture { size: (width, height), bytes, stride } = Stage::new(scene, shot.moment, None)?.picture(&shot)?;
        let pixel = |x, y| {
            let at = (y * stride + x * 4) as usize;
            Rgb([bytes[at + 2], bytes[at + 1], bytes[at]])
        };
        let large = RgbImage::from_fn(width, height, pixel);
        if let Some(folder) = &for_screens {
            fs::create_dir_all(folder)?;
            large.save(Path::new(folder).join(format!("{}.png", scene.id())))?;
            continue;
        }
        let small = imageops::resize(&large, SIZE.0, SIZE.1, imageops::FilterType::Lanczos3);
        let file = fs::File::create(folder.join(format!("{}.jpg", scene.id())))?;
        small.write_with_encoder(JpegEncoder::new_with_quality(file, 80))?;
    }
    Ok(())
}
