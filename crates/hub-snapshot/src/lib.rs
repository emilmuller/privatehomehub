//! Draws a picture of what the AI has designed, so that it can look at its own work and correct it before anybody else sees
//! it.
//!
//! The apps draw a design with their own means. This writes it as a page instead, with the same rules for colors and for
//! what is as wide as what, and has the page drawn by `hub-page`. It is close enough to see whether words fit, whether
//! something is out of line and whether it looks good.
//!
//! One picture shows both ends of what a design has to stand: on a computer by day, and next to it on a phone by night.

mod chart;
mod page;
mod ready_made;

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};

use hub_design::Scheme;
use hub_page::{Look, Paper, Reading};
use hub_protocol::screens::Part;
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use jiff::Timestamp;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Tree, fontdb},
};
use ttf_parser::Face;

/// How wide an answer is on a computer, and what is there on a phone, in points.
const COMPUTER: f32 = 640.;
const PHONE: f32 = 340.;
/// Around the parts, in points.
const EDGE: f32 = 20.;
/// Nobody has to see more of it to know how it looks.
const HIGHEST: f32 = 1400.;
/// Large enough to read everything, and still small enough that no model makes it smaller.
const SCALE: f32 = 1.4;

const LETTERS: [&[u8]; 3] = [
    include_bytes!("../../hub-ui/fonts/Inter-Regular.ttf"),
    include_bytes!("../../hub-ui/fonts/Inter-Medium.ttf"),
    include_bytes!("../../hub-ui/fonts/Inter-SemiBold.ttf"),
];

/// Which side of a picture something is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// On a computer by day.
    Day,
    /// On a phone by night.
    Night,
}

impl Side {
    pub const BOTH: [Self; 2] = [Self::Day, Self::Night];

    /// How much room an answer has there, in points.
    pub fn width(self) -> f32 {
        if self == Self::Day { COMPUTER } else { PHONE }
    }

    pub fn scheme(self) -> Scheme {
        Scheme::usual(self == Self::Night)
    }
}

/// What programs look like that run on the device, by their id. They only run in a browser, so somebody else has to take
/// these.
pub type Shots = HashMap<(String, Side), Shot>;

/// A picture that fills all of the width.
#[derive(Debug, Clone)]
pub struct Shot {
    pub png: Vec<u8>,
    /// How tall it is, in points.
    pub height: f32,
}

impl Shot {
    /// A PNG with so many pixels for each point.
    pub fn new(png: Vec<u8>, scale: f32) -> Self {
        // It begins with its size.
        let height = png.get(20..24).and_then(|size| size.try_into().ok()).map_or(0, u32::from_be_bytes);
        Self { png, height: height as f32 / scale }
    }
}

/// Draws what somebody would see now, as a PNG. `outline` says in words what a ready-made part shows, because only the apps
/// know how those look. It takes some tenths of a second.
pub fn picture(parts: &[Part], outline: &dyn Fn(&Part) -> String, shots: &Shots) -> Option<Vec<u8>> {
    let now = Timestamp::now();
    let sides = Side::BOTH.map(|side| {
        let width = side.width();
        let ready = page::Ready { outline, shots, side };
        let page = page::write(parts, &side.scheme(), (width, EDGE), now, Some(ready));
        let look = place(width, SCALE);
        std::thread::spawn(move || hub_page::whole(page.html, look, page.pictures, LETTERS.to_vec(), HIGHEST))
    });
    let [day, night] = sides.map(|side| side.join().ok().flatten());
    let (day, night) = (day?, night?);
    let (width, height) = (day.0 + night.0, day.1.max(night.1));
    let mut pixels = vec![0; width as usize * height as usize * 3];
    let mut left = 0;
    for (wide, high, side) in [&day, &night] {
        let line = *wide as usize * 4;
        // The shorter one goes on in the color of its paper.
        let paper = &side[side.len() - 4..];
        for row in 0..height as usize {
            let from = side.chunks_exact(line).nth(row).filter(|_| row < *high as usize);
            let to = &mut pixels[(row * width as usize + left) * 3..][..*wide as usize * 3];
            for (x, pixel) in to.chunks_exact_mut(3).enumerate() {
                pixel.copy_from_slice(&from.map_or(paper, |from| &from[x * 4..])[..3]);
            }
        }
        left += *wide as usize;
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&pixels, width, height, ExtendedColorType::Rgb8).ok()?;
    Some(png)
}

/// The words in designs that nobody can read, because there is no room for them or they are cut off, in words for the AI.
/// It takes some milliseconds, because nothing is drawn.
pub fn unread(parts: &[Part]) -> Vec<String> {
    if !parts.iter().any(|part| page::has(part, &|part| matches!(part, Part::Design(_)))) {
        return vec![];
    }
    let now = Timestamp::now();
    let [computer, phone] = [COMPUTER, PHONE]
        .map(|width| {
            let page = page::write(parts, &Scheme::usual(false), (width, EDGE), now, None);
            std::thread::spawn(move || hub_page::unread(page.html, place(width, 1.), LETTERS.to_vec()))
        })
        .map(|side| side.join().ok().flatten().unwrap_or_default());
    let on_both: Vec<_> = computer.iter().filter(|words| phone.contains(words)).cloned().collect();
    let only = |all: Vec<String>| all.into_iter().filter(|words| !on_both.contains(words)).collect::<Vec<_>>();
    let (computer, phone) = (only(computer), only(phone));
    [("", on_both), (" on a computer", computer), (" on a phone", phone)]
        .into_iter()
        .filter(|(_, words)| !words.is_empty())
        .map(|(place, mut words)| {
            words.dedup();
            let more = words.len().saturating_sub(MOST_NAMED);
            let named: Vec<_> = words.iter().take(MOST_NAMED).map(|words| format!("“{}”", start(words))).collect();
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            format!(
                "Nobody can read {}{more}{place}, because there is no room for it or it is cut off. Look at the widths \
                 around it, or let it wrap",
                named.join(", ")
            )
        })
        .collect()
}

/// Several pictures of the same thing, one after another, with what has happened before each of them. Nothing if one of
/// them can't be read.
pub fn story(shots: &[(String, Shot)]) -> Option<Vec<u8>> {
    let page = page::story(shots, &Side::Day.scheme(), EDGE);
    let look = place(page::STORY, SCALE);
    let (width, height, pixels) = hub_page::whole(page.html, look, page.pictures, LETTERS.to_vec(), HIGHEST)?;
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&pixels, width, height, ExtendedColorType::Rgba8).ok()?;
    Some(png)
}

/// Whether there is nothing to see on a picture, because all of it has the same color.
pub fn is_empty(png: &[u8]) -> bool {
    image::load_from_memory(png).is_ok_and(|picture| {
        let picture = picture.into_rgb8();
        let first = picture.pixels().next().copied();
        picture.pixels().all(|pixel| Some(*pixel) == first)
    })
}

/// One of the fonts of the app by the name of its file, for programs that run on a device.
pub fn font(file: &str) -> Option<&'static [u8]> {
    const BOLD: &[u8] = include_bytes!("../../hub-ui/fonts/Inter-Bold.ttf");
    let [regular, medium, semibold] = LETTERS;
    let all = [
        ("Inter-Regular.ttf", regular),
        ("Inter-Medium.ttf", medium),
        ("Inter-SemiBold.ttf", semibold),
        ("Inter-Bold.ttf", BOLD),
    ];
    all.into_iter().find_map(|(name, font)| (name == file).then_some(font))
}

/// So many texts are enough to find what is wrong.
const MOST_NAMED: usize = 4;

fn start(words: &str) -> String {
    const LONGEST: usize = 40;
    match words.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &words[..end]),
        None => words.to_owned(),
    }
}

/// Where a design is shown that is this wide.
fn place(width: f32, scale: f32) -> Look {
    Look {
        width: width + 2. * EDGE,
        scale,
        text: 1.,
        // Only matters without paper.
        reading: Reading {
            size: hub_design::BODY,
            small: hub_design::BODY / 2.,
            line: width,
            font: None,
            link: [0; 3],
        },
        paper: Paper::White,
        hides_earlier: false,
    }
}

/// The same ones, to measure words.
static FACES: LazyLock<[Face<'static>; 3]> =
    LazyLock::new(|| LETTERS.map(|font| Face::parse(font, 0).expect("the fonts are part of the program")));

static FONTS: LazyLock<Arc<fontdb::Database>> = LazyLock::new(|| {
    let mut fonts = fontdb::Database::new();
    LETTERS.iter().for_each(|font| fonts.load_font_data(font.to_vec()));
    fonts.set_sans_serif_family("Inter");
    fonts.set_serif_family("Inter");
    fonts.set_monospace_family("Inter");
    Arc::new(fonts)
});

/// Draws an SVG that is this many pixels along its longer side, as a PNG.
fn drawn(svg: &str, longest: f32) -> Option<Vec<u8>> {
    let options = Options { fontdb: FONTS.clone(), font_family: "Inter".into(), ..Options::default() };
    let tree = Tree::from_str(svg, &options).ok()?;
    let size = tree.size();
    let scale = longest / size.width().max(size.height()).max(0.01);
    let mut map =
        Pixmap::new((size.width() * scale).round().max(1.) as u32, (size.height() * scale).round().max(1.) as u32)?;
    resvg::render(&tree, Transform::from_scale(scale, scale), &mut map.as_mut());
    map.encode_png().ok()
}

#[cfg(test)]
mod tests {
    use hub_design::{Reader, settle};
    use jiff::tz::TimeZone;
    use serde_json::json;

    use super::*;

    fn parts(html: serde_json::Value) -> Vec<Part> {
        let mut parts = json!([{ "part": "html", "inside": [html] }]);
        settle(&mut parts, &mut Reader::new(&TimeZone::UTC)).unwrap();
        serde_json::from_value(parts).unwrap()
    }

    #[test]
    fn words_without_room_are_found() {
        let words = |class: &str, text: &str| json!({ "tag": "div", "attrs": { "class": class }, "inside": [text] });
        let around = |class: &str, inside: Vec<serde_json::Value>| json!({ "tag": "div", "attrs": { "class": class }, "inside": inside });
        let row = |name: &str| {
            around(
                "flex items-center gap-4",
                vec![words("w-10 shrink-0", "31"), words("min-w-0 flex-1 truncate", name), words("shrink-0", "3 min")],
            )
        };
        // As wide as it may be, so everything has room.
        assert_eq!(unread(&parts(around("mx-auto max-w-md p-5", vec![row("Fornebu")]))), Vec::<String>::new());
        assert_eq!(unread(&parts(row(&"A very long name of a stop ".repeat(9)))), Vec::<String>::new());
        // As narrow as what is in it, and the name says that it needs nothing.
        let narrow = unread(&parts(around("flex flex-col items-center", vec![row("Fornebu")])));
        assert!(matches!(&narrow[..], [one] if one.starts_with("Nobody can read “Fornebu”, because")), "{narrow:?}");
        let wide = around(
            "overflow-hidden",
            vec![around("w-[500px] flex justify-between", vec![words("", "Left"), words("", "Right")])],
        );
        let wide = unread(&parts(wide));
        assert!(matches!(&wide[..], [one] if one.starts_with("Nobody can read “Right” on a phone")), "{wide:?}");
        let scrolls = around("overflow-x-auto", vec![words("w-[900px] text-right", "Far away")]);
        assert_eq!(unread(&parts(scrolls)), Vec::<String>::new());
    }

    #[test]
    fn icons_are_painted_where_the_app_paints_them() {
        let colors = |class: &str| {
            let icon = json!({ "tag": "icon", "attrs": { "name": "fire", "class": class }, "inside": [] });
            let png = picture(&parts(icon), &|_| "text".into(), &Shots::new()).unwrap();
            let seen = image::load_from_memory(&png).unwrap().to_rgb8();
            seen.pixels().any(|pixel| pixel.0[0] > pixel.0[2].saturating_add(80))
        };
        let seen = ["size-9", "size-5", "size-9 text-quiet", "size-9 rotate-12"].map(colors);
        assert_eq!(seen, [true, false, false, false]);
    }

    /// `KEEP=folder` keeps the picture, to look at it.
    #[test]
    fn a_design_becomes_a_picture() {
        let icon = json!({ "tag": "icon", "attrs": { "name": "plane", "class": "size-5 text-white" }, "inside": [] });
        let words = |class: &str, text: &str| json!({ "tag": "div", "attrs": { "class": class }, "inside": [text] });
        let card = json!({
            "tag": "div",
            "attrs": { "class": "rounded-2xl bg-gradient-to-br from-sky-600 to-indigo-700 p-5 text-white" },
            "inside": [
                { "tag": "div", "attrs": { "class": "flex items-center justify-between" }, "inside": [
                    words("text-3xl font-semibold", "CPH"), icon, words("text-3xl font-semibold", "LHR"),
                ] },
                words("mt-2 text-sm text-white/70", "Boards in 25 minutes 🎉"),
                { "tag": "svg", "attrs": { "viewBox": "0 0 100 10", "class": "mt-3 w-full" }, "inside": [
                    { "tag": "circle", "attrs": { "cx": "5", "cy": "5", "r": "4", "class": "fill-amber-300" }, "inside": [] },
                ] },
            ],
        });
        let mut parts = json!([{ "part": "html", "inside": [card] }, { "part": "text", "text": "Below it" }]);
        settle(&mut parts, &mut Reader::new(&TimeZone::UTC)).unwrap();
        let parts: Vec<Part> = serde_json::from_value(parts).unwrap();
        let png = picture(&parts, &|_| "text".into(), &Shots::new()).unwrap();
        if let Ok(folder) = std::env::var("KEEP") {
            std::fs::write(format!("{folder}/design.png"), &png).unwrap();
        }
        let seen = image::load_from_memory(&png).unwrap().to_rgb8();
        let colors: std::collections::HashSet<_> = seen.pixels().map(|pixel| pixel.0.map(|part| part / 32)).collect();
        assert!(seen.width() < 1568 && colors.len() > 30, "{} wide, {} colors", seen.width(), colors.len());
    }
}
