//! Photographs in which something moves.

mod scenery;
mod snow;

use std::borrow::Cow;

use anyhow::{Context, Result};
use hub_gpu::{COLOUR, Gpu, LIGHT, Painter, Paper, wgpu};
use hub_protocol::background::Scene;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

use crate::{Shot, files};
use scenery::{Air, Moves};
use snow::{LAYERS, Layer};

pub(crate) use scenery::Photo;

/// How wide the sheets are for what changes softly from place to place.
const SOFT: u32 = 480;
/// How many bumps the waves are made of until they repeat, and how many dots each has.
const BUMPS: u32 = 32;
const DOTS: u32 = 8;

/// A photograph on the graphics card.
pub(crate) struct Hung {
    photo: Photo,
    /// How wide it is for its height.
    wide: f32,
    in_the_air: (Painter, wgpu::TextureView),
    in_the_wind: (Painter, wgpu::TextureView),
    picture: Painter,
    snow: Option<Painter>,
    /// The photograph, its sky, and what moves in it.
    maps: Vec<wgpu::TextureView>,
    bumps: wgpu::TextureView,
    edge: wgpu::Sampler,
    again: wgpu::Sampler,
}

/// What `shown.wgsl` calls `Shown`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Shown {
    part: [f32; 4],
    air: [f32; 4],
    gives: [f32; 4],
    waves: [f32; 4],
    lies: [f32; 4],
    snow: [Layer; LAYERS],
}

/// The photograph as it is, if it is on this computer.
pub(crate) fn file(name: &str) -> Option<Cow<'static, [u8]>> {
    files(name).ok()?.read(&format!("{name}.jpg")).ok()
}

/// The sky of the photograph. Where the air stands still, there is none.
fn air(name: &str) -> String {
    format!("{name}-air.jpg")
}

impl Hung {
    pub fn new(scene: Scene, photo: Photo, gpu: &Gpu) -> Result<Self> {
        macro_rules! shader {
            ($name:literal) => {
                gpu.shader(concat!(include_str!("shown.wgsl"), include_str!($name)))
            };
        }
        let (name, files) = (scene.id(), &files(scene.id())?);
        let read = |file: String| -> Result<DynamicImage> {
            Ok(image::load_from_memory_with_format(&files.read(&file)?, ImageFormat::Jpeg)?)
        };
        let sky = move |file: String| if files.has(&file) { read(file) } else { Ok(DynamicImage::new_rgb8(1, 1)) };
        std::thread::scope(|scope| {
            // `photos/prepare.py` makes them.
            let pictures = [
                scope.spawn(move || read(format!("{name}.jpg"))),
                scope.spawn(move || sky(air(name))),
                scope.spawn(move || read(format!("{name}-parts.jpg"))),
            ];
            // Windows takes longer to get a shader ready than it takes to read the pictures, so all of it at once.
            let picture = scope.spawn(|| gpu.painter(&shader!("picture.wgsl"), ["corner", "picture"], COLOUR, None));
            let soft = scope.spawn(|| {
                let shader = shader!("slow.wgsl");
                ["in_the_air", "in_the_wind"].map(|entry| gpu.painter(&shader, ["corner", entry], LIGHT, None))
            });
            let pictures = pictures
                .into_iter()
                .map(|picture| picture.join().ok().context("a photo could not be read")?)
                .collect::<Result<Vec<_>>>()?;
            let wide = pictures[0].width() as f32 / pictures[0].height() as f32;
            let snows = || gpu.squares(&shader!("snow.wgsl"), ["flake", "melt"], COLOUR, snow::squares(wide));
            let snow = (photo.snow > 0.).then(snows);
            let [in_the_air, in_the_wind] = soft.join().ok().context("the air cannot be drawn")?;
            let sheet = || gpu.sheet((SOFT, (SOFT as f32 / wide) as u32), LIGHT);
            Ok(Self {
                photo,
                wide,
                in_the_air: (in_the_air, sheet()),
                in_the_wind: (in_the_wind, sheet()),
                picture: picture.join().ok().context("the photo cannot be drawn")?,
                snow,
                maps: pictures.iter().map(|picture| gpu.texture(picture)).collect(),
                bumps: gpu.texture(&bumps().into()),
                edge: gpu.edge(),
                again: gpu.sampler(true),
            })
        })
    }

    pub fn draw(&self, gpu: &Gpu, onto: &Paper, shot: &Shot, snows: bool) {
        let shown = gpu.uniform(bytemuck::bytes_of(&self.shown(shot)));
        let shown = shown.as_entire_binding();
        let [edge, again] = [&self.edge, &self.again].map(wgpu::BindingResource::Sampler);
        let [photo, sky, parts] = [0, 1, 2].map(|map| wgpu::BindingResource::TextureView(&self.maps[map]));
        let (air, in_the_air) = &self.in_the_air;
        let (wind, in_the_wind) = &self.in_the_wind;
        let [on_air, on_wind, bumps] =
            [in_the_air, in_the_wind, &self.bumps].map(wgpu::BindingResource::TextureView);
        let mut steps: Vec<hub_gpu::Step<'_>> = Vec::new();
        let picture = [shown.clone(), edge.clone(), again, photo, sky.clone(), parts, on_air, on_wind, bumps];
        steps.push((&self.picture, &picture));
        let snow = [shown.clone()];
        steps.extend(self.snow.as_ref().filter(|_| snows).map(|painter| (painter, snow.as_slice())));
        gpu.paint(
            &[(in_the_air, &[(air, &[shown.clone(), edge, sky])]), (in_the_wind, &[(wind, &[shown])])],
            onto,
            &steps,
        );
    }

    fn shown(&self, shot: &Shot) -> Shown {
        /// How long clouds go on before they begin again.
        const CLOUDS: f64 = 56.;
        let Photo { air, moves, lamps, snow, .. } = self.photo;
        let is = |kind| f32::from(u8::from(air == Some(kind)));
        let (water, from, twigs) = match moves {
            Some(Moves::Water { from, waves }) => (waves, from, 0.),
            Some(Moves::Twigs) => (0., 0., 1.),
            None => (0., 0., 0.),
        };
        let part = part(self.photo.focus, self.wide, shot);
        let life = shot.life;
        Shown {
            part,
            air: [is(Air::NorthernLights), is(Air::Clouds), is(Air::Mist), snow],
            gives: [water, twigs, lamps, life as f32],
            // The large ones and the small ones, which run the other way.
            waves: [0.22, 0.55, -0.45, -0.60].map(|speed| (life * speed / f64::from(BUMPS)).fract() as f32),
            lies: [from, self.wide, (life / CLOUDS).fract() as f32, part[3] / shot.size.1 as f32],
            snow: snow::layers(self.wide, life),
        }
    }
}

/// Two kinds of bumps without any order, which fit to themselves at the sides. Waves are made of them.
fn bumps() -> RgbImage {
    let chance = |x: u32, y: u32, kind: u32| {
        // As good as any other, and the same every time.
        let mut n = (x % BUMPS) + (y % BUMPS) * BUMPS + kind * 7919;
        n = (n ^ 61 ^ (n >> 16)).wrapping_mul(9);
        n = (n ^ (n >> 4)).wrapping_mul(0x27d4_eb2d);
        ((n ^ (n >> 15)) & 0xffff) as f32 / 65_535.
    };
    let soft = |x: f32, y: f32, kind: u32| {
        let ease = |f: f32| f * f * f * (f * (f * 6. - 15.) + 10.);
        let (left, top) = (x.floor(), y.floor());
        let (over, under) = (ease(x - left), ease(y - top));
        let (left, top) = (left as u32, top as u32);
        let row = |y| chance(left, y, kind) * (1. - over) + chance(left + 1, y, kind) * over;
        row(top) * (1. - under) + row(top + 1) * under
    };
    RgbImage::from_fn(BUMPS * DOTS, BUMPS * DOTS, |x, y| {
        let [x, y] = [x, y].map(|dot| (dot as f32 + 0.5) / DOTS as f32);
        Rgb([0, 1, 2].map(|kind| (soft(x, y, kind) * 255.).round() as u8))
    })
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
    use super::*;

    #[test]
    fn every_photo_is_there() {
        for scene in Scene::ALL {
            let Some(photo) = Photo::of(scene) else { continue };
            let name = scene.id();
            let files = files(name).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(files.has(&format!("{name}.jpg")), "{name}");
            assert_eq!(photo.air.is_some(), files.has(&air(name)), "{name}");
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
