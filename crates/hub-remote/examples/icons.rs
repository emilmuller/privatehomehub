//! Puts the icons of the page into one file, and the one that a browser or a phone shows for it into two others:
//! `cargo run -p hub-remote --example icons`. They are the ones of the apps.

use hub_icons::{Layer, Look, app_svg, svg};
use hub_views::house::remote::REMOTE;

/// Besides those of the buttons.
const OTHERS: [&str; 8] = ["power", "tv", "speaker", "volume", "keyboard", "skip-back", "skip-next", "pause"];

fn main() {
    let mut names: Vec<_> = REMOTE.iter().filter_map(|button| button.icon).chain(OTHERS).collect();
    names.sort_unstable();
    names.dedup();
    let mut all = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\">\n");
    for name in names {
        let drawn = svg(name, 24, Layer::Shape).expect("it is one of ours");
        let (head, shapes) = drawn.split_once('>').expect("it begins with a tag");
        let view = head.split_once("viewBox").expect("it says how large it is").1;
        // Masks stay black and white.
        let head = format!("<symbol id=\"{name}\" viewBox{view}>").replace("#000", "currentColor");
        let shapes = shapes.replace("fill=\"#000\"", "fill=\"currentColor\"").replace("<defs></defs>", "");
        // What one icon refers to is called the same in all of them.
        let shapes = shapes.replace("id=\"", &format!("id=\"{name}-")).replace("url(#", &format!("url(#{name}-"));
        all.push_str(&format!("{head}{}\n", shapes.replace("</svg>", "</symbol>")));
    }
    all.push_str("</svg>\n");
    let write = |name: &str, content: String| {
        std::fs::write(format!("{}/page/{name}", env!("CARGO_MANIFEST_DIR")), content).expect("the page is there");
    };
    write("icons.svg", all);
    write("favicon.svg", app_svg("tv", 32, Look::Default, 0.).expect("it is one of ours") + "\n");
    // Phones round the corners themselves, and take no SVG: turn this one into `touch.png` with 180 pixels.
    write("touch.svg", app_svg("tv", 180, Look::Default, 0.).expect("it is one of ours") + "\n");
}
