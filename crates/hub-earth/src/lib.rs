//! The earth as it looks from space right now: the sun where it stands, the lights of the cities where it is night, and
//! the stars where they are. The graphics card draws it from the pictures that NASA took.

mod heaven;
mod pictures;
mod shot;

use std::thread;

use anyhow::{Context, Result};
use glam::Vec3;
use jiff::Timestamp;

use hub_gpu::{COLOUR, Gpu, LIGHT, Painter, Print, wgpu};
use pictures::Pictures;

pub use heaven::{Spot, sun_over};
pub use hub_astronomy::STARS;
pub use hub_gpu::Picture;
pub use shot::{Camera, Shot};

/// Everything that is needed to draw it, on the graphics card. It takes a moment to get there, so do this and
/// [`Earth::draw`] in the background.
pub struct Earth {
    gpu: Gpu,
    ball: Painter,
    finish: Painter,
    stars: Painter,
    pictures: Pictures,
    /// How much light there is, before it is a picture, and the picture.
    canvas: Option<(wgpu::TextureView, Print)>,
}

/// What `view.wgsl` calls `View`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct View {
    eye: Vec3,
    high: f32,
    right: Vec3,
    wide: f32,
    up: Vec3,
    life: f32,
    ahead: Vec3,
    drift: f32,
    sun: Vec3,
    light: f32,
    middle: [f32; 2],
    pixel: f32,
    turned: f32,
}

impl Earth {
    /// With the colours that the season has at that moment. A computer can have several graphics cards, and the one that
    /// draws the window is awake anyway, so say what it is called if you know. Without any, there is no earth.
    pub fn new(moment: Timestamp, card: Option<&str>) -> Result<Self> {
        let gpu = Gpu::find(card)?;
        macro_rules! shader {
            ($name:literal) => {
                gpu.shader(concat!(include_str!("view.wgsl"), include_str!($name)))
            };
        }
        // Windows takes longer to get a shader ready than it takes to read the pictures, so all of it at once.
        let specks = Some(STARS);
        let (ball, finish, stars, pictures) = thread::scope(|scope| {
            let ball = scope.spawn(|| gpu.painter(&shader!("earth.wgsl"), ["corner", "ball"], LIGHT, None));
            let finish = scope.spawn(|| gpu.painter(&shader!("finish.wgsl"), ["corner", "finish"], COLOUR, None));
            let stars = scope.spawn(|| gpu.painter(&shader!("stars.wgsl"), ["star", "speck"], COLOUR, specks));
            let pictures = Pictures::of(moment, &gpu);
            (ball.join(), finish.join(), stars.join(), pictures)
        });
        let ready = |painter: thread::Result<Painter>| painter.ok().context("a shader of the earth does not work");
        let (ball, finish, stars) = (ready(ball)?, ready(finish)?, ready(stars)?);
        Ok(Self { gpu, ball, finish, stars, pictures: pictures?, canvas: None })
    }

    /// What the graphics card that draws it is called.
    pub fn card(&self) -> &str {
        &self.gpu.name
    }

    /// Whether a graphics card draws it. The processor can as well, but needs all of its strength for it.
    pub fn is_light_work(&self) -> bool {
        self.gpu.is_real
    }

    pub fn draw(&mut self, shot: &Shot) -> Result<Picture> {
        let canvas = self.canvas.take().filter(|(_, print)| print.size == shot.size);
        let (light, print) =
            canvas.unwrap_or_else(|| (self.gpu.sheet(shot.size, LIGHT), Print::new(&self.gpu, shot.size)));
        let view = self.gpu.uniform(bytemuck::bytes_of(&shot.view()));
        let seen = wgpu::BindingResource::TextureView(&light);
        let picture = print.paint(
            &self.gpu,
            &[(&light, &[(&self.ball, &self.pictures.with(&view))])],
            &[(&self.finish, &[view.as_entire_binding(), seen]), (&self.stars, &[view.as_entire_binding()])],
        );
        self.canvas = Some((light, print));
        picture
    }
}
