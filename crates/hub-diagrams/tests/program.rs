//! The app and the program understand each other.

use std::{
    path::Path,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use hub_figures::{Look, Series, Words, drawn_by};

fn look() -> Look {
    let text = |text: &str| text.to_owned();
    let (dark, light) = (text("#202020"), text("#f0f0f0"));
    Look {
        is_dark: true,
        fonts: vec![text("Inter")],
        mono_font: text("Lilex"),
        size: 14,
        ground: dark.clone(),
        text: light.clone(),
        quiet_text: light.clone(),
        box_fill: dark.clone(),
        group_fill: dark.clone(),
        strong_fill: dark.clone(),
        edge: light.clone(),
        arrow: light.clone(),
        guide: light.clone(),
        series: vec![Series { line: light, fill: dark }; 8],
    }
}

#[test]
fn the_program_draws_the_same_as_the_app() {
    let (program, look) = (Path::new(env!("CARGO_BIN_EXE_homehub-diagrams")), look());
    let width = |words: Words<'_>| Some(words.text.chars().count() as f32 * words.size * 0.6);
    for source in ["graph LR\n  Home --> School[\"Skolan \\ i Å\"]", "pie title Pengar\n\"Käk\" : 45\n\"Hus\" : 55"] {
        let asked = AtomicUsize::new(0);
        let there = drawn_by(program, source, &look, |words| {
            asked.fetch_add(1, Relaxed);
            width(words)
        });
        assert!(there.is_ok(), "{there:?}");
        assert_eq!(there, hub_diagrams::diagram(source, &look, width), "{source}");
        assert!(asked.load(Relaxed) > 0, "{source}");
    }
    assert!(drawn_by(program, "Just some words", &look, width).is_err());
    // It goes on after something that it can't draw.
    assert!(drawn_by(program, "graph LR\n  A --> B", &look, width).is_ok());
    assert!(drawn_by(Path::new("/no/such/program"), "graph LR\n  A --> B", &look, width).is_ok(), "it still runs");
}
