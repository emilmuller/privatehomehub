//! Writes the icon of the Windows programs, with a drawing of its own for every size that Windows asks for:
//! `cargo run -p hub-icons --example app_icon`. Run it again after a change to `homehub` in the drawings.

use hub_icons::Look;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Tree},
};

/// 16 to 64 for the title bar, the taskbar and the clock at all scales, the rest for large pictures in Explorer.
const SIZES: [u32; 16] = [16, 20, 24, 28, 30, 32, 36, 40, 48, 56, 60, 64, 72, 80, 96, 256];

fn main() {
    let pictures = SIZES.map(|size| {
        // On the taskbar and in lists every pixel counts. Larger ones have room for a shadow.
        let air = if size <= 32 { 0. } else { 0.045 };
        let svg = hub_icons::app_svg("homehub", size, Look::Default, air).expect("the app has an icon");
        let tree = Tree::from_str(&svg, &Options::default()).expect("it is an SVG");
        let mut picture = Pixmap::new(size, size).expect("it has a size");
        resvg::render(&tree, Transform::identity(), &mut picture.as_mut());
        // Windows only expects PNG for the largest.
        if size == 256 {
            picture.encode_png().expect("it can be a PNG")
        } else {
            let pixels: Vec<_> = picture.pixels().iter().map(|pixel| pixel.demultiply()).collect();
            let pixels: Vec<_> = pixels.iter().flat_map(|c| [c.red(), c.green(), c.blue(), c.alpha()]).collect();
            hub_icons::windows_bitmap(size, &pixels)
        }
    });
    let mut file = Vec::new();
    for number in [0, 1, SIZES.len() as u16] {
        file.extend(number.to_le_bytes());
    }
    let mut start = 6 + 16 * SIZES.len();
    for (size, picture) in SIZES.iter().zip(&pictures) {
        // 0 stands for 256.
        file.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
        file.extend((picture.len() as u32).to_le_bytes());
        file.extend((start as u32).to_le_bytes());
        start += picture.len();
    }
    file.extend(pictures.concat());
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../hub-desktop/windows/app.ico"), file)
        .expect("it can be saved");
}
