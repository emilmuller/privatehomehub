//! The themes that come with the app.

use std::sync::LazyLock;

use crate::{Air, Color, Holiday, Moves, Photo, Scene, Season, Theme, Tones, When};

/// All of them, in the order in which people see them. The first one is there until somebody chooses.
pub fn themes() -> &'static [Theme] {
    static THEMES: LazyLock<Vec<Theme>> = LazyLock::new(|| {
        vec![
            theme("earth", "Earth", "The planet as it looks right now", [0x0c1422, 0xe6edf6, 0x0070f5], Scene::Earth),
            theme("moon", "Moon", "Craters in low sunlight", [0x141517, 0xebecee, 0x868c97], Scene::Moon),
            theme("mars", "Mars", "Red dust and old volcanoes", [0x1b1210, 0xf5ebe5, 0xc0603c], Scene::Mars),
            theme(
                "northern-lights",
                "Northern lights",
                "Aurora over a mountain lake",
                [0x0a1716, 0xe5f1ed, 0x14896f],
                Scene::Photo(NORTHERN_LIGHTS),
            ),
            Theme {
                when: Some(When::Season(Season::Winter)),
                ..theme("winter", "Winter", "Snowy firs at dusk", [0x131729, 0xebeef8, 0x5a6cc4], Scene::Photo(WINTER))
            },
            Theme {
                when: Some(When::Season(Season::Spring)),
                ..theme(
                    "spring",
                    "Spring",
                    "Cherry trees in the sun",
                    [0x1d1315, 0xf9efef, 0xc2557f],
                    Scene::Photo(SPRING),
                )
            },
            Theme {
                when: Some(When::Season(Season::Summer)),
                ..theme(
                    "summer",
                    "Summer",
                    "A fishing village in Lofoten",
                    [0x0d1a20, 0xe8f2f5, 0x1b7f9e],
                    Scene::Photo(SUMMER),
                )
            },
            Theme {
                when: Some(When::Season(Season::Autumn)),
                ..theme("autumn", "Autumn", "Beeches in the mist", [0x1c130c, 0xf7efe4, 0xa5452f], Scene::Photo(AUTUMN))
            },
            Theme {
                when: Some(When::Holiday(Holiday { day: "christmas-day", before: 24, after: 2 })),
                ..theme(
                    "christmas",
                    "Christmas",
                    "A church in the snow",
                    [0x0d1828, 0xeaf0f7, 0x2c7a54],
                    Scene::Photo(CHRISTMAS),
                )
            },
            Theme {
                when: Some(When::Holiday(Holiday { day: "diwali", before: 3, after: 2 })),
                ..theme(
                    "diwali",
                    "Diwali",
                    "City Palace in Udaipur",
                    [0x0b1530, 0xeef1fa, 0x8449bd],
                    Scene::Photo(DIWALI),
                )
            },
            Theme {
                id: "plain",
                name: "System",
                about: "Your system's own colors, no scene",
                tones: None,
                scene: Scene::None,
                when: None,
            },
        ]
    });
    &THEMES
}

/// Nothing if there is no such theme, or not any more.
pub fn get(id: &str) -> Option<&'static Theme> {
    themes().iter().find(|theme| theme.id == id)
}

fn theme(
    id: &'static str,
    name: &'static str,
    about: &'static str,
    [night, day, accent]: [u32; 3],
    scene: Scene,
) -> Theme {
    let tones = Tones { night: Color(night), day: Color(day), accent: Color(accent) };
    Theme { id, name, about, tones: Some(tones), scene, when: None }
}

/// One where nothing moves yet.
const STILL: Photo = Photo { name: "", focus: [0.5; 2], air: None, moves: None, lamps: 0., snow: 0. };

/// A lake in Iceland, with somebody who looks up.
const NORTHERN_LIGHTS: Photo = Photo {
    name: "northern-lights",
    focus: [0.60, 0.56],
    air: Some(Air::NorthernLights),
    moves: Some(Moves::Water { from: 0.80, waves: 0.35 }),
    ..STILL
};

const WINTER: Photo = Photo { name: "winter", focus: [0.68, 0.50], air: Some(Air::Clouds), snow: 0.55, ..STILL };

/// The low sun shines through the twigs, and flickers with them.
const SPRING: Photo = Photo { name: "spring", focus: [0.58, 0.34], moves: Some(Moves::Leaves), lamps: 0.12, ..STILL };

/// Reine in Lofoten.
const SUMMER: Photo = Photo {
    name: "summer",
    focus: [0.68, 0.36],
    air: Some(Air::Clouds),
    moves: Some(Moves::Water { from: 0.42, waves: 0.8 }),
    ..STILL
};

const AUTUMN: Photo =
    Photo { name: "autumn", focus: [0.60, 0.42], air: Some(Air::Mist), moves: Some(Moves::Leaves), ..STILL };

const CHRISTMAS: Photo =
    Photo { name: "christmas", focus: [0.67, 0.57], air: Some(Air::Mist), lamps: 0.22, snow: 1., ..STILL };

/// The City Palace in Udaipur, in Rajasthan, across Lake Pichola.
const DIWALI: Photo = Photo {
    name: "diwali",
    focus: [0.65, 0.38],
    moves: Some(Moves::Water { from: 0.465, waves: 0.9 }),
    lamps: 0.35,
    ..STILL
};
