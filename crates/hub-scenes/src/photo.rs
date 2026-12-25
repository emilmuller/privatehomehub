//! Photographs in which something moves.

use anyhow::{Context, Result};
use hub_gpu::{COLOUR, Gpu, Painter, Paper, wgpu};
use hub_themes::{Air, Moves, Photo};
use image::{DynamicImage, ImageFormat};

use crate::Shot;

/// A photograph on the graphics card.
pub(crate) struct Hung {
    photo: Photo,
    /// How wide it is for its height.
    wide: f32,
    painter: Painter,
    sampler: wgpu::Sampler,
    maps: Vec<wgpu::TextureView>,
}

/// What `photo.wgsl` calls `Shown`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Shown([[f32; 4]; 4]);

/// The photograph as it is.
pub(crate) fn file(name: &str) -> Option<&'static [u8]> {
    files(name).map(|[photo, ..]| photo)
}

/// The photograph, its sky, and what moves in it. `photos/prepare.py` makes them.
fn files(name: &str) -> Option<[&'static [u8]; 3]> {
    macro_rules! file {
        ($($name:literal),+) => { include_bytes!(concat!("../photos/", $($name),+, ".jpg")).as_slice() };
    }
    macro_rules! files {
        ($name:literal) => {
            [file!($name), &[], file!($name, "-parts")]
        };
        ($name:literal with air) => {
            [file!($name), file!($name, "-air"), file!($name, "-parts")]
        };
    }
    Some(match name {
        "northern-lights" => files!("northern-lights" with air),
        "winter" => files!("winter" with air),
        "spring" => files!("spring"),
        "summer" => files!("summer" with air),
        "autumn" => files!("autumn" with air),
        "christmas" => files!("christmas" with air),
        "diwali" => files!("diwali"),
        _ => return None,
    })
}

impl Hung {
    pub fn new(photo: Photo, gpu: &Gpu) -> Result<Self> {
        let files = files(photo.name).with_context(|| format!("there is no photo {}", photo.name))?;
        let read = |file: &[u8]| -> Result<DynamicImage> {
            // A photo in which the air stands still has no sky of its own.
            Ok(match file {
                [] => DynamicImage::new_rgb8(1, 1),
                file => image::load_from_memory_with_format(file, ImageFormat::Jpeg)?,
            })
        };
        std::thread::scope(|scope| {
            let pictures = files.map(|file| scope.spawn(move || read(file)));
            let shader = gpu.shader(include_str!("photo.wgsl"));
            let painter = gpu.painter(&shader, ["corner", "picture"], COLOUR, None);
            let pictures = pictures
                .into_iter()
                .map(|picture| picture.join().ok().context("a photo could not be read")?)
                .collect::<Result<Vec<_>>>()?;
            let wide = pictures[0].width() as f32 / pictures[0].height() as f32;
            let maps = pictures.iter().map(|picture| gpu.texture(picture)).collect();
            Ok(Self { photo, wide, painter, sampler: gpu.edge(), maps })
        })
    }

    pub fn draw(&self, gpu: &Gpu, onto: &Paper, shot: &Shot) {
        let shown = gpu.uniform(bytemuck::bytes_of(&self.shown(shot)));
        let mut sources = vec![shown.as_entire_binding(), wgpu::BindingResource::Sampler(&self.sampler)];
        sources.extend(self.maps.iter().map(wgpu::BindingResource::TextureView));
        gpu.paint(&[], onto, &[(&self.painter, &sources)]);
    }

    fn shown(&self, shot: &Shot) -> Shown {
        let Photo { air, moves, lamps, snow, .. } = self.photo;
        let is = |kind| f32::from(u8::from(air == Some(kind)));
        let (water, from, leaves) = match moves {
            Some(Moves::Water { from, waves }) => (waves, from, 0.),
            Some(Moves::Leaves) => (0., 0., 1.),
            None => (0., 0., 0.),
        };
        Shown([
            part(self.photo.focus, self.wide, shot),
            [is(Air::NorthernLights), is(Air::Clouds), is(Air::Mist), snow],
            [water, leaves, lamps, shot.life],
            [from, self.wide, 0., 0.],
        ])
    }
}

/// Which part of a photo is seen: where it begins, and how large it is, as parts of the width and the height. It fills
/// the picture without being stretched, and has `focus` as close to the middle as that allows.
fn part(focus: [f32; 2], wide: f32, shot: &Shot) -> [f32; 4] {
    /// So much is always left at the sides, for the pointer to pull it there.
    const ROOM: f32 = 1.03;
    let window = shot.size.0 as f32 / shot.size.1 as f32;
    let whole = [(window / wide).min(1.), (wide / window).min(1.)];
    // It settles when the window opens, and comes closer when somebody signs in.
    let zoom = ROOM * (1.06 - 0.06 * shot.arrived) * (1. + 0.06 * shot.down);
    let size = whole.map(|whole| whole / zoom);
    let lean = [shot.lean[0], shot.lean[1]].map(|lean| lean * (1. - 1. / ROOM) * 0.45);
    let begins = |axis: usize| {
        let half = size[axis] / 2.;
        let still = (1. - 1. / ROOM) * 0.5;
        (focus[axis].clamp(half + still * size[axis], 1. - half - still * size[axis]) + lean[axis] * size[axis]) - half
    };
    [begins(0), begins(1), size[0], size[1]]
}

#[cfg(test)]
mod tests {
    use hub_themes::{Scene, themes};

    use super::*;

    #[test]
    fn every_photo_is_there() {
        for theme in themes() {
            if let Scene::Photo(photo) = theme.scene {
                let [picture, air, _] = files(photo.name).unwrap_or_else(|| panic!("{} has no photo", theme.id));
                assert!(!picture.is_empty());
                assert_eq!(photo.air.is_some(), !air.is_empty(), "{}", theme.id);
            }
        }
    }

    #[test]
    fn a_photo_fills_every_window() {
        for size in [(1240, 820), (2560, 700), (420, 900), (300, 300)] {
            for (arrived, down) in [(0., 0.), (1., 0.), (1., 1.)] {
                for lean in [[-1., -1.], [0., 0.], [1., 1.]] {
                    let shot = Shot {
                        size,
                        moment: jiff::Timestamp::UNIX_EPOCH,
                        home: hub_earth::Spot { latitude: 0., longitude: 0. },
                        life: 0.,
                        lean,
                        arrived,
                        down,
                    };
                    for focus in [[0., 0.], [0.5, 0.5], [1., 1.]] {
                        let [left, top, width, height] = part(focus, 1.5, &shot);
                        assert!(left >= 0. && top >= 0. && left + width <= 1. && top + height <= 1.);
                        let stretched = (width * 1.5 / height) / (size.0 as f32 / size.1 as f32);
                        assert!((stretched - 1.).abs() < 1e-3);
                    }
                }
            }
        }
    }
}
