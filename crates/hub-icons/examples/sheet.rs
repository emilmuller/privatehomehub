//! Draws icons as they look on the screen, to judge them: `cargo run -p hub-icons --example sheet -- out.png 16,24,48 home calendar`.
//! Without names it draws all. `--zoom 4` makes every pixel larger, `--dark` puts them on a dark ground, `--one` draws them
//! in one color, and `--lead 45 0.8` leads with rust instead of blue.

use hub_icons::{Layer, Lead};
use resvg::{
    tiny_skia::{Color, FilterQuality, Paint, Pixmap, PixmapPaint, Rect, Transform},
    usvg::{Options, Tree},
};

/// Twice as large and then halved, like the app does it.
fn draw(name: &str, pixels: u32, layer: Layer, tint: [f32; 3]) -> Option<Pixmap> {
    let tree = Tree::from_str(&hub_icons::svg(name, pixels, layer)?, &Options::default()).expect("it is an SVG");
    let mut large = Pixmap::new(pixels * 2, pixels * 2)?;
    resvg::render(&tree, Transform::from_scale(2., 2.), &mut large.as_mut());
    let mut small = Pixmap::new(pixels, pixels)?;
    for y in 0..pixels {
        for x in 0..pixels {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| large.pixel(x * 2 + a, y * 2 + b).unwrap());
            let mean = |part: fn(&resvg::tiny_skia::PremultipliedColorU8) -> u8| {
                four.iter().map(|four| f32::from(part(four))).sum::<f32>() / 4.
            };
            let at = ((y * pixels + x) * 4) as usize;
            let alpha = mean(|p| p.alpha());
            let color = match layer {
                Layer::Colors(_) => [mean(|p| p.red()), mean(|p| p.green()), mean(|p| p.blue())],
                _ => tint.map(|tint| tint * alpha),
            };
            for (part, value) in color.into_iter().chain([alpha]).enumerate() {
                small.data_mut()[at + part] = value.round() as u8;
            }
        }
    }
    Some(small)
}

fn main() {
    let mut given = std::env::args().skip(1).peekable();
    let out = given.next().expect("where to put the picture");
    let sizes: Vec<u32> = given.next().expect("sizes").split(',').map(|size| size.parse().expect("a size")).collect();
    let (mut zoom, mut dark, mut one, mut across, mut names) = (1, false, false, 1600, Vec::new());
    let mut lead = Lead::default();
    while let Some(word) = given.next() {
        match word.as_str() {
            "--zoom" => zoom = given.next().unwrap().parse().unwrap(),
            "--across" => across = given.next().unwrap().parse().unwrap(),
            "--dark" => dark = true,
            "--one" => one = true,
            "--lead" => {
                let [hue, strength] = [given.next(), given.next()].map(|part| part.unwrap().parse().unwrap());
                lead = Lead::new(hue, strength);
            }
            _ => names.push(word),
        }
    }
    if names.is_empty() {
        names = hub_icons::names().map(str::to_owned).collect();
    }
    let gap = 10;
    let wide = sizes.iter().map(|size| size * zoom + gap).sum::<u32>() + gap;
    let high = sizes.iter().max().unwrap() * zoom + gap;
    let columns = (across / wide).max(1).min(names.len() as u32);
    let mut sheet = Pixmap::new(columns * wide, (names.len() as u32).div_ceil(columns) * high + gap).unwrap();
    let (ground, ink, accent) = match dark {
        true => ([27, 29, 34], [0.945, 0.949, 0.96], [0.525, 0.64, 1.]),
        false => ([255, 255, 255], [0.1, 0.11, 0.133], [0.184, 0.357, 0.827]),
    };
    sheet.fill(Color::from_rgba8(ground[0], ground[1], ground[2], 255));
    for (number, name) in names.iter().enumerate() {
        let (column, row) = (number as u32 % columns, number as u32 / columns);
        if column % 2 == 1 {
            let mut paint = Paint::default();
            paint.set_color_rgba8(128, 128, 128, 14);
            let rect = Rect::from_xywh((column * wide) as f32, (row * high) as f32, wide as f32, (high + gap) as f32);
            sheet.fill_rect(rect.unwrap(), &paint, Transform::identity(), None);
        }
        let mut x = column * wide + gap;
        for size in &sizes {
            let layers: &[_] = match (one, hub_icons::is_thing(name)) {
                (true, _) => &[(Layer::Shape, ink)],
                (_, true) => &[(Layer::Colors(lead), ink)],
                (_, false) => &[(Layer::Ink, ink), (Layer::Accent, accent)],
            };
            for (layer, tint) in layers {
                let Some(icon) = draw(name, *size, *layer, *tint) else { panic!("{name} does not exist") };
                let paint = PixmapPaint { quality: FilterQuality::Nearest, ..PixmapPaint::default() };
                let place = Transform::from_row(zoom as f32, 0., 0., zoom as f32, x as f32, (row * high + gap) as f32);
                sheet.draw_pixmap(0, 0, icon.as_ref(), &paint, place, None);
            }
            x += size * zoom + gap;
        }
    }
    sheet.save_png(out).unwrap();
}
