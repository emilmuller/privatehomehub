//! The places that a theme can show: the earth, the moon and Mars, drawn out of maps, and photographs in which something
//! moves. Nothing here is made up, because people see that at once.

mod ball;
mod earth;
mod heaven;
mod photo;
mod small;

use anyhow::{Result, bail};
use hub_earth::Earth;
use hub_gpu::{Gpu, Print};
use hub_themes::Scene;
use jiff::Timestamp;

use ball::{Ball, Kind};
use photo::Hung;

pub use hub_earth::Spot;
pub use hub_gpu::Picture;
pub use small::small;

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

/// A scene with everything that the graphics card needs for it. It takes a moment to get there, so do this and
/// [`Stage::draw`] in the background.
pub struct Stage(On);

enum On {
    /// The earth has a card of its own, because the app can begin with it before it knows which theme there is.
    Earth(Box<Earth>),
    Ball(Gpu, Box<Ball>, Option<Print>),
    Photo(Gpu, Box<Hung>, Option<Print>),
}

impl Stage {
    /// Say what the graphics card is called that draws the window, if you know. A scene that shows nothing is an error.
    pub fn new(scene: &Scene, moment: Timestamp, card: Option<&str>) -> Result<Self> {
        let ball = |kind| -> Result<On> {
            let gpu = Gpu::find(card)?;
            let ball = Box::new(Ball::new(kind, &gpu)?);
            Ok(On::Ball(gpu, ball, None))
        };
        Ok(Self(match scene {
            Scene::None => bail!("there is nothing to see"),
            Scene::Earth => On::Earth(Box::new(Earth::new(moment, card)?)),
            Scene::Moon => ball(Kind::Moon)?,
            Scene::Mars => ball(Kind::Mars)?,
            Scene::Photo(photo) => {
                let gpu = Gpu::find(card)?;
                let hung = Box::new(Hung::new(*photo, &gpu)?);
                On::Photo(gpu, hung, None)
            }
        }))
    }

    /// What the graphics card that draws it is called.
    pub fn card(&self) -> &str {
        match &self.0 {
            On::Earth(earth) => earth.card(),
            On::Ball(gpu, ..) | On::Photo(gpu, ..) => &gpu.name,
        }
    }

    /// Whether a graphics card draws it. The processor can as well, but needs all of its strength for it.
    pub fn is_light_work(&self) -> bool {
        match &self.0 {
            On::Earth(earth) => earth.is_light_work(),
            On::Ball(gpu, ..) | On::Photo(gpu, ..) => gpu.is_real,
        }
    }

    pub fn draw(&mut self, shot: &Shot) -> Result<Picture> {
        let fit = |print: &mut Option<Print>, gpu: &Gpu| {
            if print.as_ref().is_none_or(|print| print.size != shot.size) {
                *print = Some(Print::new(gpu, shot.size));
            }
        };
        match &mut self.0 {
            On::Earth(earth) => earth.draw(&earth::seen(shot)),
            On::Ball(gpu, ball, print) => {
                fit(print, gpu);
                ball.draw(gpu, print.as_ref().expect("it was just made"), shot)
            }
            On::Photo(gpu, hung, print) => {
                fit(print, gpu);
                hung.draw(gpu, print.as_ref().expect("it was just made"), shot)
            }
        }
    }
}
