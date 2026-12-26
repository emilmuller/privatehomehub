//! Puts the icons of the page into one file, and the one that a browser shows for it into another:
//! `cargo run -p hub-guests --example icons`. They are the ones of the apps.

use hub_icons::{Layer, Look, app_svg, svg};

const ICONS: [&str; 8] =
    ["mic-on", "mic-off", "video-call", "video-off", "screen-share", "screen-small", "hang-up", "lock"];

fn main() {
    let mut all = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\">\n");
    for name in ICONS {
        let drawn = svg(name, 24, Layer::Shape).expect("it is one of ours");
        let (head, shapes) = drawn.split_once('>').expect("it begins with a tag");
        let view = head.split_once("viewBox").expect("it says how large it is").1;
        // The color is that of the text around it. Masks stay black and white.
        let head = format!("<symbol id=\"{name}\" viewBox{view}>").replace("#000", "currentColor");
        let shapes = shapes.replace("fill=\"#000\"", "fill=\"currentColor\"").replace("<defs></defs>", "");
        let shapes = shapes.replace("id=\"m", &format!("id=\"{name}-")).replace("url(#m", &format!("url(#{name}-"));
        all.push_str(&format!("{head}{}\n", shapes.replace("</svg>", "</symbol>")));
    }
    all.push_str("</svg>\n");
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/page/icons.svg"), all).expect("the page is there");
    let icon = app_svg("video-call", 32, Look::Default, 0.).expect("it is one of ours");
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/page/favicon.svg"), icon + "\n").expect("the page is there");
}
