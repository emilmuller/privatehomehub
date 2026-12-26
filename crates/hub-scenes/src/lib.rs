//! The places that a theme can show: the earth, the moon and Mars, drawn out of maps, and photographs in which something
//! moves. Nothing here is made up, because people see that at once.

mod ball;
mod earth;
mod heaven;
mod photo;
mod small;

use anyhow::{Context, Result, bail};
use hub_earth::Earth;
use hub_extras::{Extra, Files};
use hub_gpu::{Gpu, Paper, Scene as _};
use hub_themes::Scene;
use jiff::Timestamp;

use ball::{Ball, Kind};
use photo::Hung;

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
    pub life: f32,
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

/// The pictures that a scene is made of, unless every app has them. They have to be on this computer for a [`Stage`].
pub fn extra(scene: &Scene) -> Option<Extra> {
    Extra::named(match scene {
        Scene::None | Scene::Earth => return None,
        Scene::Moon => "moon",
        Scene::Mars => "mars",
        Scene::Photo(photo) => photo.name,
    })
}

pub(crate) fn files(name: &str) -> Result<Files> {
    Extra::named(name).and_then(Extra::files).with_context(|| format!("the pictures of {name} aren't here"))
}

/// A scene with everything that the graphics card needs for it. It takes a moment to get there, so do this and
/// everything else with it in the background.
pub struct Stage(On);

enum On {
    /// The earth has a card of its own, because the app can begin with it before it knows which theme there is.
    Earth(Box<Earth>),
    Ball(Gpu, Box<Ball>),
    Photo(Gpu, Box<Hung>),
}

impl Stage {
    /// Say what the graphics card is called that draws the window, if you know. A scene that shows nothing is an error.
    pub fn new(scene: &Scene, moment: Timestamp, card: Option<&str>) -> Result<Self> {
        let ball = |kind| -> Result<On> {
            let gpu = Gpu::find(card)?;
            let ball = Box::new(Ball::new(kind, &gpu)?);
            Ok(On::Ball(gpu, ball))
        };
        let stage = Self(match scene {
            Scene::None => bail!("there is nothing to see"),
            Scene::Earth => On::Earth(Box::new(Earth::new(moment, card)?)),
            Scene::Moon => ball(Kind::Moon)?,
            Scene::Mars => ball(Kind::Mars)?,
            Scene::Photo(photo) => {
                let gpu = Gpu::find(card)?;
                let hung = Box::new(Hung::new(*photo, &gpu)?);
                On::Photo(gpu, hung)
            }
        });
        stage.gpu().finish()?;
        Ok(stage)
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
            On::Photo(gpu, hung) => hung.draw(gpu, onto, shot),
        }
    }
}
