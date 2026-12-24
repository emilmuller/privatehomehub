//! The moon, Mars and Saturn: from where they are seen, and what they look like.

use anyhow::{Context, Result};
use hub_earth::{Camera, STARS, STARS_AROUND, Spot, VIEW, View};
use hub_gpu::{COLOUR, Gpu, Painter, Picture, Print, wgpu};
use image::ImageFormat;

use crate::{Shot, heaven};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Moon,
    Mars,
    Saturn,
}

pub(crate) struct Ball {
    kind: Kind,
    stars: Painter,
    ball: Painter,
    sampler: wgpu::Sampler,
    maps: Vec<wgpu::TextureView>,
}

impl Ball {
    pub fn new(kind: Kind, gpu: &Gpu) -> Result<Self> {
        macro_rules! map {
            ($name:literal) => {
                include_bytes!(concat!("../pictures/", $name, ".jpg")).as_slice()
            };
        }
        let (own, maps) = match kind {
            Kind::Moon => (include_str!("rock.wgsl"), vec![map!("moon"), map!("moon-east"), map!("moon-north")]),
            Kind::Mars => (include_str!("rock.wgsl"), vec![map!("mars"), map!("mars-east"), map!("mars-north")]),
            Kind::Saturn => (include_str!("saturn.wgsl"), Vec::new()),
        };
        let source = [VIEW, include_str!("ball.wgsl"), own].concat();
        std::thread::scope(|scope| {
            let ball = scope.spawn(|| gpu.over(&gpu.shader(&source), ["corner", "ball"], COLOUR));
            let stars = scope.spawn(|| gpu.painter(&gpu.shader(STARS_AROUND), ["star", "speck"], COLOUR, Some(STARS)));
            let maps: Vec<_> = maps
                .into_iter()
                .map(|map| {
                    scope.spawn(move || -> Result<_> {
                        Ok(gpu.texture(&image::load_from_memory_with_format(map, ImageFormat::Jpeg)?))
                    })
                })
                .collect();
            let maps = maps
                .into_iter()
                .map(|map| map.join().ok().context("a map could not be read")?)
                .collect::<Result<Vec<_>>>()?;
            Ok(Self {
                kind,
                stars: stars.join().ok().context("the stars cannot be drawn")?,
                ball: ball.join().ok().context("the shader does not work")?,
                sampler: gpu.sampler(false),
                maps,
            })
        })
    }

    pub fn draw(&self, gpu: &Gpu, print: &Print, shot: &Shot) -> Result<Picture> {
        let view = gpu.uniform(bytemuck::bytes_of(&self.view(shot)));
        let mut sources = vec![view.as_entire_binding()];
        if !self.maps.is_empty() {
            sources.push(wgpu::BindingResource::Sampler(&self.sampler));
            sources.extend(self.maps.iter().map(wgpu::BindingResource::TextureView));
        }
        print.paint(gpu, &[], &[(&self.stars, &[view.as_entire_binding()]), (&self.ball, &sources)])
    }

    fn view(&self, shot: &Shot) -> View {
        let sun = match self.kind {
            Kind::Moon => heaven::sun_over_moon(shot.moment),
            Kind::Mars => heaven::sun_over_mars(shot.moment),
            Kind::Saturn => Spot { latitude: heaven::sun_over_saturn(shot.moment), longitude: 0. },
        };
        let [far, near] = self.cameras(sun, shot);
        View {
            sun: sun.direction(),
            life: shot.life,
            drift: (shot.life / 2400.).fract(),
            light: f32::from(u8::from(self.kind == Kind::Mars)),
            turned: 0.4,
            ..far.towards(near, shot.down).view(shot.size)
        }
    }

    /// From where the whole ball is to be seen beside the words, and from where only its edge is.
    fn cameras(&self, sun: Spot, shot: &Shot) -> [Camera; 2] {
        const LENS: f32 = 0.2126;
        let [right, up] = shot.lean;
        // Back and forth very slowly, and at first from the side.
        let sway = 7. * (shot.life / 480. * std::f32::consts::TAU).sin() - 30. * (1. - shot.arrived) - 3. * right;
        let grows = 0.88 + 0.12 * shot.arrived;
        let over = |north: f64, west: f64, sway: f32| Spot {
            latitude: (north + f64::from(1.6 * up)).clamp(-70., 70.),
            // The sun stands to the right, so that mountains throw long shadows where the words end.
            longitude: sun.longitude - west + f64::from(sway),
        };
        let beside = |radius: f32, wide: [f32; 2], narrow: [f32; 2]| {
            let (radius, middle) = if shot.is_wide() { (radius, wide) } else { (radius * 0.85, narrow) };
            (Camera::distance_for(radius * grows, LENS), middle)
        };
        match self.kind {
            Kind::Moon | Kind::Mars => {
                let is_moon = self.kind == Kind::Moon;
                let (distance, middle) = beside(1.02, [0.50, -0.16], [0.1, 0.5]);
                let north = if is_moon { -16. } else { 12. };
                let far = Camera {
                    over: over(north, if is_moon { 64. } else { 52. }, sway),
                    distance,
                    middle,
                    lens: LENS,
                    tilt: 0.,
                    roll: if is_moon { 6. } else { 18. },
                };
                let near = Camera {
                    over: over(north - 20., if is_moon { 70. } else { 60. }, sway * 0.4),
                    distance: 1.42,
                    middle: [0., 0.],
                    lens: 0.36,
                    tilt: 34.,
                    roll: -6.,
                };
                [far, near]
            }
            Kind::Saturn => {
                // On the side of the rings that the sun shines on.
                let side = if sun.latitude < 0. { -1. } else { 1. };
                let (distance, middle) = beside(0.50, [0.42, 0.02], [0.1, 0.5]);
                let far = Camera {
                    over: over(side * 15., 38., sway * 0.5),
                    distance,
                    middle,
                    lens: LENS,
                    tilt: 0.,
                    roll: -20.,
                };
                let near = Camera {
                    over: over(side * 11., 30., sway * 0.3),
                    distance: 4.4,
                    middle: [0.30, 0.10],
                    lens: 0.32,
                    tilt: 0.,
                    roll: -14.,
                };
                [far, near]
            }
        }
    }
}
