//! Stands in for `pictures` where this app cannot film or show anything yet. Calls have sound only.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use hub_call::{keys::Kind, talk::Picture};
use hub_video::Coding;
use uuid::Uuid;

use crate::{Place, Trouble, Views, engine::Input};

#[derive(Default)]
pub struct Showing;

impl Showing {
    pub fn set(&self, _: Place, _: u32, _: u32) {}
}

pub fn screens() -> Vec<hub_video::Choice> {
    Vec::new()
}

pub fn cameras() -> Vec<hub_video::Choice> {
    Vec::new()
}

pub fn warm_up() {}

pub fn opens() -> Vec<Coding> {
    Vec::new()
}

#[expect(dead_code, reason = "used where there are cameras")]
pub enum Source {
    Camera(Option<String>),
    Screen(String),
    Pretend,
}

pub struct Sending;

impl Sending {
    pub fn start(
        call: Uuid,
        kind: Kind,
        source: Source,
        _: Instant,
        _: &[Coding],
        inputs: &mpsc::Sender<Input>,
        _: &Views,
    ) -> Self {
        let trouble = match source {
            Source::Screen(_) => Trouble::NoScreen,
            Source::Camera(_) | Source::Pretend => Trouble::NoCamera,
        };
        _ = inputs.send(Input::NoPictures(call, kind, trouble));
        Self
    }

    pub fn tune(&self, _: u32, _: bool) {}

    pub fn want_whole(&self) {}
}

pub struct Opening;

impl Opening {
    pub fn start(_: Uuid, _: &mpsc::Sender<Input>, _: &Views) -> Self {
        Self
    }

    pub fn open(&self, _: Kind, _: Picture, _: Duration) {}
}
