//! The backgrounds in which something moves: the earth, the moon and Mars, drawn out of maps, and photographs. Nothing here
//! is made up, because people see that at once.

mod ball;
mod earth;
mod heaven;
mod photo;
mod small;

use anyhow::{Context, Result};
use hub_earth::Earth;
use hub_extras::{Extra, Files};
use hub_gpu::{Gpu, Paper, Scene as _};
use hub_protocol::background::Scene;
use jiff::Timestamp;

use ball::{Ball, Kind};
use photo::{Hung, Photo};

pub use hub_earth::Spot;
pub use hub_gpu::Picture;
pub use small::{small, still};

/// One picture of a scene. Every scene arrives when a window opens, moves a little with the pointer, and comes closer
/// when somebody signs in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// In pixels.
    pub size: (u32, u32),
    pub moment: Timestamp,
    pub home: Spot,
    /// Seconds, for whatever moves by itself.
    pub life: f64,
    /// Where the pointer pulls it, from -1 to 1.
    pub lean: [f32; 2],
    /// From 0 when it appears to 1.
    pub arrived: f32,
    /// From 0 for whoever has not signed in to 1 for whoever has.
    pub down: f32,
}

impl Shot {
    /// Whether there is room beside the words, and not only above them.
    pub(crate) fn is_wide(&self) -> bool {
        self.size.0 as f32 > self.size.1 as f32 * 1.05
    }
}

/// How a scene moves, which says how many pictures of it are needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Something falls through it, and nobody should see it jump.
    Falling,
    /// The wind moves something in it.
    Drifting,
    /// All of it turns very slowly.
    Turning,
}

pub fn pace(scene: Scene) -> Pace {
    match Photo::of(scene) {
        Some(photo) if photo.snow > 0. => Pace::Falling,
        Some(_) => Pace::Drifting,
        None => Pace::Turning,
    }
}

/// The pictures that a scene is made of, unless every app has them. They have to be on this computer for a [`Stage`].
pub fn extra(scene: Scene) -> Option<Extra> {
    (scene != Scene::Earth).then(|| Extra::named(scene.id())).flatten()
}

pub(crate) fn files(name: &str) -> Result<Files> {
    Extra::named(name).and_then(Extra::files).with_context(|| format!("the pictures of {name} aren't here"))
}

/// A scene with everything that the graphics card needs for it. It takes a moment to get there, so do this and
/// everything else with it in the background.
pub struct Stage(On);

enum On {
    /// The earth has a card of its own, because the app can begin with it before it knows what somebody chose.
    Earth(Box<Earth>),
    Ball(Gpu, Box<Ball>),
    Photo(Gpu, Box<Hung>),
}

impl Stage {
    /// Say what the graphics card is called that draws the window, if you know.
    pub fn new(scene: Scene, moment: Timestamp, card: Option<&str>) -> Result<Self> {
        let ball = |kind| -> Result<On> {
            let gpu = Gpu::find(card)?;
            let ball = Box::new(Ball::new(kind, &gpu)?);
            Ok(On::Ball(gpu, ball))
        };
        let stage = Self(match (scene, Photo::of(scene)) {
            (Scene::Moon, _) => ball(Kind::Moon)?,
            (Scene::Mars, _) => ball(Kind::Mars)?,
            (_, Some(photo)) => {
                let gpu = Gpu::find(card)?;
                let hung = Box::new(Hung::new(scene, photo, &gpu)?);
                On::Photo(gpu, hung)
            }
            (_, None) => On::Earth(Box::new(Earth::new(moment, card)?)),
        });
        stage.gpu().finish()?;
        Ok(stage)
    }

    /// What is behind everything that falls through the scene, for glass that lies in front of it.
    pub fn behind(&mut self, shot: &Shot) -> Result<Picture> {
        let paper = self.gpu().paper(shot.size);
        match &self.0 {
            On::Photo(gpu, hung) => hung.draw(gpu, &paper, shot, false),
            _ => self.draw(shot, &paper),
        }
        self.gpu().read(&paper)
    }
}

impl hub_gpu::Scene for Stage {
    type Shot = Shot;

    fn gpu(&self) -> &Gpu {
        match &self.0 {
            On::Earth(earth) => earth.gpu(),
            On::Ball(gpu, _) | On::Photo(gpu, _) => gpu,
        }
    }

    fn size(shot: &Shot) -> (u32, u32) {
        shot.size
    }

    fn draw(&mut self, shot: &Shot, onto: &Paper) {
        match &mut self.0 {
            On::Earth(earth) => earth.draw(&earth::seen(shot), onto),
            On::Ball(gpu, ball) => ball.draw(gpu, onto, shot),
            On::Photo(gpu, hung) => hung.draw(gpu, onto, shot, true),
        }
    }
}
