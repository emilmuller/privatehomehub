//! The themes that come with the app.

use std::sync::LazyLock;

use crate::{
    Color, Falling, Falls, Holiday, Land, Light, Scene, Season, Stands, Theme, Tones, Tree, Trees, When,
};

/// All of them, in the order in which people see them. The first one is there until somebody chooses.
pub fn themes() -> &'static [Theme] {
    static THEMES: LazyLock<Vec<Theme>> = LazyLock::new(|| {
        vec![
            theme("earth", "Earth", "The planet as it looks right now", [0x0c1422, 0xe6edf6, 0x2b7cd3], Scene::Earth),
            theme("moon", "Moon", "Craters in low sunlight", [0x141517, 0xebecee, 0x868c97], Scene::Moon),
            theme("mars", "Mars", "Red dust and old volcanoes", [0x1b1210, 0xf5ebe5, 0xc0603c], Scene::Mars),
            theme(
                "northern-lights",
                "Northern lights",
                "Aurora over a fjord",
                [0x0a1716, 0xe5f1ed, 0x14896f],
                northern_lights(),
            ),
            Theme {
                when: Some(When::Season(Season::Winter)),
                ..theme("winter", "Winter", "Snowy firs at dusk", [0x101925, 0xe9f0f6, 0x3b7fb3], winter())
            },
            Theme {
                when: Some(When::Season(Season::Spring)),
                ..theme("spring", "Spring", "Trees in blossom", [0x1b131a, 0xf9eff3, 0xc2557f], spring())
            },
            Theme {
                when: Some(When::Season(Season::Summer)),
                ..theme("summer", "Summer", "Fireflies by the lake", [0x0d1819, 0xecf4f1, 0x15868c], summer())
            },
            Theme {
                when: Some(When::Season(Season::Autumn)),
                ..theme("autumn", "Autumn", "Red leaves and mist", [0x1b1310, 0xf6eee4, 0xa5452f], autumn())
            },
            Theme {
                when: Some(When::Holiday(Holiday { day: "christmas-day", before: 24, after: 2 })),
                ..theme("christmas", "Christmas", "A lit tree in the snow", [0x0e1813, 0xf0f3ec, 0x2c7a4b], christmas())
            },
            Theme {
                when: Some(When::Holiday(Holiday { day: "diwali", before: 3, after: 2 })),
                ..theme("diwali", "Diwali", "Lamps on a palace lake", [0x181022, 0xf6eff4, 0x8a49b2], diwali())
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

fn land(land: Land) -> Scene {
    Scene::Land(Box::new(land))
}

fn pair(colors: [u32; 2]) -> [Color; 2] {
    colors.map(Color)
}

fn northern_lights() -> Scene {
    land(Land {
        sky: [Color(0x040a18), Color(0x0a1c33), Color(0x1f4a58)],
        stars: 1.,
        northern_lights: 1.,
        clouds: 0.,
        light: Light { x: 0.5, y: 0.0, size: 0., glow: 0.25, color: Color(0x2a8f7a), lit: 1. },
        horizon: -0.14,
        ridges: 6,
        steep: 0.95,
        far: Color(0x1b3a4c),
        near: Color(0x050b12),
        ground: Color(0x0a1520),
        mist: 0.35,
        snow: 0.8,
        water: Some(-0.42),
        bright: pair([0x38ff9c, 0xa35cff]),
        trees: Some(Trees { kind: Tree::Fir, colors: pair([0x050c10, 0x0a151a]), size: 0.55 }),
        ..Land::default()
    })
}

fn winter() -> Scene {
    land(Land {
        sky: [Color(0x16294a), Color(0x4a6d9a), Color(0xd9b9b8)],
        stars: 0.25,
        clouds: 0.5,
        light: Light { x: 0.62, y: 0.02, size: 0., glow: 0.7, color: Color(0xff9f7d), lit: 1. },
        horizon: -0.08,
        ridges: 7,
        steep: 0.6,
        far: Color(0x7f93b5),
        near: Color(0x1c2f48),
        ground: Color(0x9fb4d0),
        trees: Some(Trees { kind: Tree::Fir, colors: pair([0x1b2c3c, 0x2b4152]), size: 1.05 }),
        mist: 0.75,
        snow: 1.,
        falls: Some(Falls { kind: Falling::Snow, colors: pair([0xe8f0fa, 0xe8f0fa]), amount: 0.6 }),
        shape: 0,
        ..Land::default()
    })
}

fn spring() -> Scene {
    land(Land {
        sky: [Color(0x43406e), Color(0xa9799f), Color(0xffd0b8)],
        clouds: 0.6,
        light: Light { x: 0.55, y: 0.10, size: 0.085, glow: 0.8, color: Color(0xffd3a1), lit: 1. },
        horizon: -0.10,
        ridges: 7,
        steep: 0.25,
        far: Color(0xa98aae),
        near: Color(0x33334f),
        ground: Color(0x3c4a3f),
        trees: Some(Trees { kind: Tree::Round, colors: pair([0xb8587f, 0xf0a9bf]), size: 1. }),
        mist: 0.85,
        falls: Some(Falls { kind: Falling::Petals, colors: pair([0xf7b7cb, 0xffe1e8]), amount: 0.45 }),
        shape: 3,
        ..Land::default()
    })
}

fn summer() -> Scene {
    land(Land {
        sky: [Color(0x1d3a63), Color(0x5b7d9e), Color(0xffc27a)],
        stars: 0.12,
        clouds: 0.65,
        light: Light { x: 0.52, y: 0.07, size: 0.10, glow: 0.9, color: Color(0xffb35c), lit: 1. },
        horizon: -0.06,
        ridges: 6,
        steep: 0.35,
        far: Color(0x6f7f98),
        near: Color(0x10262e),
        ground: Color(0x18342c),
        trees: Some(Trees { kind: Tree::Fir, colors: pair([0x0f2a2a, 0x1c3f35]), size: 0.6 }),
        mist: 0.55,
        water: Some(-0.30),
        falls: Some(Falls { kind: Falling::Fireflies, colors: pair([0xffe08a, 0xffe08a]), amount: 0.55 }),
        shape: 5,
        ..Land::default()
    })
}

fn autumn() -> Scene {
    land(Land {
        sky: [Color(0x33364f), Color(0x8d7f8a), Color(0xf2c79a)],
        clouds: 0.5,
        light: Light { x: 0.60, y: 0.16, size: 0., glow: 0.75, color: Color(0xffbe80), lit: 1. },
        horizon: -0.04,
        ridges: 8,
        steep: 0.35,
        far: Color(0x8c7f8c),
        near: Color(0x2b1a18),
        ground: Color(0x4a2c1c),
        trees: Some(Trees { kind: Tree::Round, colors: pair([0x8c2f1c, 0xd9862e]), size: 0.95 }),
        mist: 0.9,
        falls: Some(Falls { kind: Falling::Leaves, colors: pair([0xb5401f, 0xe39a35]), amount: 0.4 }),
        shape: 8,
        ..Land::default()
    })
}

fn christmas() -> Scene {
    land(Land {
        sky: [Color(0x060d1c), Color(0x11233d), Color(0x35506e)],
        stars: 0.9,
        clouds: 0.15,
        light: Light { x: 0.5, y: 0.0, size: 0., glow: 0.2, color: Color(0x6d86a8), lit: 1. },
        horizon: -0.12,
        ridges: 6,
        steep: 0.3,
        far: Color(0x2c4460),
        near: Color(0x0b1722),
        ground: Color(0x5a7598),
        trees: Some(Trees { kind: Tree::Fir, colors: pair([0x0c1f1c, 0x16312a]), size: 1. }),
        mist: 0.55,
        snow: 1.,
        falls: Some(Falls { kind: Falling::Snow, colors: pair([0xe6eefa, 0xe6eefa]), amount: 0.65 }),
        lamps: Color(0xffb35a),
        stands: Some(Stands::DecoratedTree),
        shape: 14,
        ..Land::default()
    })
}

fn diwali() -> Scene {
    land(Land {
        sky: [Color(0x0b0720), Color(0x2a1546), Color(0x7c3a5e)],
        stars: 0.7,
        clouds: 0.1,
        light: Light { x: 0.5, y: -0.05, size: 0., glow: 0.35, color: Color(0xb0546a), lit: 1. },
        horizon: -0.14,
        ridges: 5,
        steep: 0.3,
        far: Color(0x4a2a58),
        near: Color(0x150b22),
        mist: 0.5,
        water: Some(-0.30),
        lamps: Color(0xffa63d),
        bright: pair([0xffc24a, 0xff5f9e]),
        stands: Some(Stands::Palace),
        fireworks: 0.6,
        floating_lamps: true,
        lanterns: true,
        shape: 20,
        ..Land::default()
    })
}
