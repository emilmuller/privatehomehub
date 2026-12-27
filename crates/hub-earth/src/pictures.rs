//! The pictures of the earth, which `examples/prepare.rs` makes from those of NASA.

use anyhow::{Context, Result};
use image::ImageFormat;
use jiff::{Timestamp, tz::TimeZone};

use hub_gpu::{Gpu, wgpu};

/// One of the pictures. A page only shows stills of the earth, and people would wait for all of these to download, so it
/// has none.
macro_rules! picture {
    ($name:expr) => {
        const { if cfg!(target_family = "wasm") { &[] as &[u8] } else { include_bytes!($name) } }
    };
}

const NIGHT: &[u8] = picture!("../pictures/night.jpg");
const CLOUDS: &[u8] = picture!("../pictures/clouds.jpg");

pub(crate) struct Pictures {
    sampler: wgpu::Sampler,
    /// How light it is in the sun, and the colours in half the size.
    day: [wgpu::TextureView; 2],
    night: wgpu::TextureView,
    clouds: wgpu::TextureView,
}

impl Pictures {
    pub fn of(moment: Timestamp, gpu: &Gpu) -> Result<Self> {
        let [light, colour] = season(moment);
        // Reading them takes longer than anything else, so all of them at once.
        std::thread::scope(|scope| {
            let [light, colour, night, clouds] = [light, colour, NIGHT, CLOUDS].map(|bytes| {
                scope.spawn(move || -> Result<_> {
                    Ok(gpu.texture(&image::load_from_memory_with_format(bytes, ImageFormat::Jpeg)?))
                })
            });
            let read = |reading: std::thread::ScopedJoinHandle<'_, Result<_>>| {
                reading.join().ok().context("a picture of the earth could not be read")?
            };
            Ok(Self {
                sampler: gpu.sampler(false),
                day: [read(light)?, read(colour)?],
                night: read(night)?,
                clouds: read(clouds)?,
            })
        })
    }

    /// In the order in which `earth.wgsl` wants them.
    pub fn with<'a>(&'a self, view: &'a wgpu::Buffer) -> [wgpu::BindingResource<'a>; 6] {
        let [light, colour] = &self.day;
        [
            view.as_entire_binding(),
            wgpu::BindingResource::Sampler(&self.sampler),
            wgpu::BindingResource::TextureView(light),
            wgpu::BindingResource::TextureView(colour),
            wgpu::BindingResource::TextureView(&self.night),
            wgpu::BindingResource::TextureView(&self.clouds),
        ]
    }
}

/// Snow and forests look the same everywhere on earth on the same day, so the place does not matter.
fn season(moment: Timestamp) -> [&'static [u8]; 2] {
    macro_rules! of {
        ($name:literal) => {
            [
                picture!(concat!("../pictures/", $name, "-light.jpg")),
                picture!(concat!("../pictures/", $name, ".jpg")),
            ]
        };
    }
    match moment.to_zoned_datetime(TimeZone::UTC).month() {
        11 | 12 | 1 => of!("december"),
        2..=4 => of!("march"),
        5..=7 => of!("june"),
        _ => of!("september"),
    }
}
