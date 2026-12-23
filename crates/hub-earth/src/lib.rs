//! The earth as it looks from space right now: the sun where it stands, the lights of the cities where it is night, and
//! the stars where they are. The graphics card draws it from the pictures that NASA took.

mod gpu;
mod heaven;
mod pictures;
mod shot;

use std::thread;

use anyhow::{Context, Result};
use glam::Vec3;
use jiff::Timestamp;

use gpu::{Canvas, Gpu, Painter};
use pictures::Pictures;

pub use heaven::{Spot, sun_over};
pub use shot::{Camera, Shot};

/// Everything that is needed to draw it, on the graphics card. It takes a moment to get there, so do this and
/// [`Earth::draw`] in the background.
pub struct Earth {
    gpu: Gpu,
    ball: Painter,
    stars: Painter,
    pictures: Pictures,
    canvas: Option<Canvas>,
}

/// A picture as blue, green, red and alpha, with the length of a line in bytes.
pub struct Picture {
    pub size: (u32, u32),
    pub bytes: Vec<u8>,
    pub stride: u32,
}

/// What `earth.wgsl` calls `View`.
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
        let shader = gpu.shader(include_str!("earth.wgsl"));
        // Some drivers take as long to get the shader ready as it takes to read the pictures.
        let (ball, stars, pictures) = thread::scope(|scope| {
            let ball = scope.spawn(|| gpu.painter(&shader, "corner", "picture", None));
            let stars = scope.spawn(|| gpu.painter(&shader, "star", "speck", Some(heaven::STARS)));
            let pictures = Pictures::of(moment, &gpu);
            (ball.join(), stars.join(), pictures)
        });
        let ready = |painter: thread::Result<Painter>| painter.ok().context("the shader of the earth does not work");
        let (ball, stars, pictures) = (ready(ball)?, ready(stars)?, pictures?);
        Ok(Self { gpu, ball, stars, pictures, canvas: None })
    }

    /// Whether a graphics card draws it. The processor can as well, but needs all of its strength for it.
    pub fn is_light_work(&self) -> bool {
        self.gpu.is_real
    }

    pub fn draw(&mut self, shot: &Shot) -> Result<Picture> {
        if self.canvas.as_ref().is_none_or(|canvas| canvas.size != shot.size) {
            self.canvas = Some(Canvas::new(&self.gpu, shot.size));
        }
        let view = self.gpu.uniform(bytemuck::bytes_of(&shot.view()));
        let canvas = self.canvas.as_ref().expect("it was just made");
        canvas.paint(&self.gpu, &[(&self.ball, &self.pictures.with(&view)), (&self.stars, &[view.as_entire_binding()])])
    }
}
