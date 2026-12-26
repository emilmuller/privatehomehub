//! In a browser nothing is heard yet.

/// There are none here.
#[derive(Clone)]
pub enum Soundtrack {}

pub struct Playing(());

impl Soundtrack {
    pub fn of(_: Vec<u8>) -> Option<Self> {
        None
    }

    pub fn seconds(&self) -> f64 {
        match *self {}
    }

    pub fn play(&self) -> Playing {
        match *self {}
    }
}
