//! Puts the icons of the page into one file, and the one that a browser shows for it into another:
//! `cargo run -p hub-links --example icons`. They are the ones of the apps.

use hub_icons::{Layer, Look, app_svg, svg};

/// In lines, in the color of the text around them.
const LINES: [&str; 7] = ["chevron-left", "chevron-right", "close", "download", "link", "lock", "play"];
/// Painted, for things that are shown large.
const PAINTED: [&str; 7] = ["archive", "file", "folder", "music", "notes", "photos", "video"];

fn main() {
    let mut all = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\">\n");
    let lines = LINES.map(|name| (name, Layer::Shape));
    for (name, layer) in lines.into_iter().chain(PAINTED.map(|name| (name, Layer::Colors))) {
        let drawn = svg(name, 24, layer).expect("it is one of ours");
        let (head, shapes) = drawn.split_once('>').expect("it begins with a tag");
        let view = head.split_once("viewBox").expect("it says how large it is").1;
        let (mut head, mut shapes) = (format!("<symbol id=\"{name}\" viewBox{view}>"), shapes.to_owned());
        if layer == Layer::Shape {
            // Masks stay black and white.
            head = head.replace("#000", "currentColor");
            shapes = shapes.replace("fill=\"#000\"", "fill=\"currentColor\"").replace("<defs></defs>", "");
        }
        // What one icon refers to is called the same in all of them.
        let shapes = shapes.replace("id=\"", &format!("id=\"{name}-")).replace("url(#", &format!("url(#{name}-"));
        all.push_str(&format!("{head}{}\n", shapes.replace("</svg>", "</symbol>")));
    }
    all.push_str("</svg>\n");
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/page/icons.svg"), all).expect("the page is there");
    let icon = app_svg("photos", 32, Look::Default, 0.).expect("it is one of ours");
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/page/favicon.svg"), icon + "\n").expect("the page is there");
}
