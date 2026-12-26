//! Which photographs there are, and what moves in them.

use hub_protocol::background::Scene;

/// A photograph in which only that moves what moved when it was taken.
///
/// Choose one that is calm and rather dark on the left, because words lie there, and that people may use without asking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Photo {
    /// What has to be in every window, whatever its shape: how far to the right it is and how far down, from 0 to 1.
    pub focus: [f32; 2],
    pub air: Option<Air>,
    pub moves: Option<Moves>,
    /// How much its lamps flicker, from 0 to 1.
    pub lamps: f32,
    /// How much snow falls in front of it, from 0 to 1.
    pub snow: f32,
}

/// What is in the sky, or between the trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Air {
    NorthernLights,
    Clouds,
    Mist,
}

/// What gives way to the wind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Moves {
    /// It begins this far down, from 0 to 1. The waves of a lake without wind are small, and 1 is a light breeze.
    Water {
        from: f32,
        waves: f32,
    },
    Twigs,
}

impl Photo {
    /// Nothing for the scenes that are not photographs.
    pub fn of(scene: Scene) -> Option<Self> {
        let still = |focus| Self { focus, air: None, moves: None, lamps: 0., snow: 0. };
        Some(match scene {
            Scene::Earth | Scene::Moon | Scene::Mars => return None,
            Scene::NorthernLights => Self {
                air: Some(Air::NorthernLights),
                moves: Some(Moves::Water { from: 0.80, waves: 0.35 }),
                ..still([0.60, 0.56])
            },
            Scene::SnowyChurch => Self { air: Some(Air::Mist), lamps: 0.22, snow: 1., ..still([0.67, 0.57]) },
            Scene::WinterForest => Self { air: Some(Air::Clouds), snow: 0.55, ..still([0.68, 0.50]) },
            Scene::CherryBlossoms => Self { moves: Some(Moves::Twigs), lamps: 0.12, ..still([0.58, 0.34]) },
            Scene::Lofoten => Self {
                air: Some(Air::Clouds),
                moves: Some(Moves::Water { from: 0.42, waves: 0.8 }),
                ..still([0.68, 0.36])
            },
            Scene::BeechForest => Self { air: Some(Air::Mist), moves: Some(Moves::Twigs), ..still([0.60, 0.42]) },
            Scene::Udaipur => Self {
                moves: Some(Moves::Water { from: 0.465, waves: 0.9 }),
                lamps: 0.35,
                ..still([0.65, 0.38])
            },
        })
    }
}
