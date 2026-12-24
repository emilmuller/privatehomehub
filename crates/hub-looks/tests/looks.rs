//! Every look can be painted. A mistake in a shader only shows when it is made ready, so this makes all of them ready.
//! Computers without a graphics card, also a made-up one, have nothing to try this with.

use std::time::Duration;

use hub_looks::{Behind, Gpu, Look, Scene, Studio, wgpu::TextureFormat};
use image::{Rgba, RgbaImage};

const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

#[test]
fn every_look_can_be_painted() {
    for is_strong in [false, true] {
        let Ok(mut gpu) = Gpu::find() else { return };
        gpu.is_strong = is_strong;
        paint_all(gpu);
    }
}

fn paint_all(gpu: Gpu) {
    let mut studio = Studio::open(gpu, FORMAT).unwrap();
    let room = RgbaImage::from_fn(320, 180, |x, y| Rgba([90 + (x / 4) as u8, 80 + (y / 2) as u8, 100, 255]));
    let own = std::env::temp_dir().join(format!("hub-looks-{}.png", std::process::id()));
    RgbaImage::from_pixel(64, 64, Rgba([20, 200, 40, 255])).save(&own).unwrap();

    let behind = [Behind::Room, Behind::Soft, Behind::Blurred, Behind::Picture(own.clone())];
    let behind = behind.into_iter().chain(Scene::ALL.map(Behind::Scene));
    let looks = behind
        .flat_map(|behind| [false, true].map(|on| Look { behind: behind.clone(), light: on, soft: on, middle: on }));
    for look in looks {
        let gpu = studio.gpu();
        let (from, onto) = (gpu.take(&room, FORMAT), gpu.canvas(room.dimensions(), FORMAT));
        for turn in 0..2 {
            studio.dress(&from, &onto, &look, Duration::from_millis(33 * turn)).unwrap();
        }
        let painted = studio.gpu().bring_back(&onto).unwrap();
        let light = painted.pixels().map(|pixel| u64::from(pixel[1])).sum::<u64>() / (320 * 180);
        assert!((4..250).contains(&light), "{look:?} is {light}");
        assert!(painted.pixels().all(|pixel| pixel[3] == 255), "{look:?} has holes");
    }
    std::fs::remove_file(own).unwrap();
}
