//! Icons of apps, as macOS has them: a tile in one color with layers of white glass on it. Light falls on it from above, so
//! the upper edge has a bright line and the lower one a weaker one.

use std::fmt::Write as _;

use crate::{
    draw::Outline,
    read::{Icon, Icons, Paint, Shape},
};

/// How round the tile is, for a tile that is 1 wide.
const ROUND: f32 = 0.24;
/// How large the painted version of an icon is on a tile.
const INSIDE: f32 = 0.66;
/// How much larger than in the drawings things are on a tile, to be as large as on a Mac.
const LARGER: f32 = 1.05;
/// The same for the smallest tiles, where every pixel counts.
const SMALL: (u32, f32) = (24, 1.16);
/// From this size on, glass looks like glass. Smaller, all of that would only be blur.
const FINE: u32 = 30;

/// In which style icons of apps are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Look {
    /// White on a tile in the color of the app.
    #[default]
    Default,
    /// In the color of the app on a black tile.
    Dark,
    /// Without color, and what is behind the tile shows through.
    Clear,
    /// All in one color, such as `[0x00, 0x88, 0xff]`.
    Tinted([u8; 3]),
}

/// What an icon is made of in one of the styles, each from the top to the bottom.
struct Material {
    tile: [Tone; 2],
    glass: [Tone; 2],
    mist: [Tone; 2],
    pane: [Tone; 2],
    /// Whether what is painted keeps its color.
    has_colors: bool,
}

/// A color, and how opaque it is.
type Tone = ([f32; 3], f32);

const WHITE: [f32; 3] = [255.; 3];
const BLACK: [f32; 3] = [0.; 3];

fn mix(from: [f32; 3], to: [f32; 3], much: f32) -> [f32; 3] {
    [0, 1, 2].map(|part| from[part] + (to[part] - from[part]) * much)
}

/// The same color, but at least this bright, so that it stands out from black.
fn lit(color: [f32; 3], bright: f32) -> [f32; 3] {
    let [r, g, b] = color;
    let is = 0.3 * r + 0.59 * g + 0.11 * b;
    mix(color, WHITE, ((bright - is) / (255. - is)).clamp(0., 1.))
}

fn read(color: &str) -> [f32; 3] {
    let number = color.strip_prefix('#').and_then(|color| u32::from_str_radix(color, 16).ok()).unwrap_or_default();
    [16, 8, 0].map(|shift| f32::from((number >> shift) as u8))
}

impl Material {
    fn of(look: Look, tile: [[f32; 3]; 2], is_light: bool) -> Self {
        let [above, below] = tile;
        match look {
            // On a white tile, what is on it has to be in a color.
            Look::Default => Self {
                tile: [(above, 1.), (below, 1.)],
                glass: [(WHITE, 1.), (WHITE, 0.9)],
                mist: [(WHITE, 0.94), (WHITE, 0.7)],
                pane: [(WHITE, 0.62), (WHITE, 0.44)],
                has_colors: true,
            },
            Look::Dark => {
                let (above, below) = if is_light { (WHITE, [190.; 3]) } else { (lit(above, 140.), lit(below, 114.)) };
                Self {
                    tile: [([52., 52., 56.], 1.), ([18., 18., 20.], 1.)],
                    glass: [(above, 1.), (below, 1.)],
                    mist: [(above, 0.94), (below, 0.76)],
                    pane: [(above, 0.6), (below, 0.5)],
                    has_colors: true,
                }
            }
            Look::Clear => Self {
                tile: [([150., 150., 156.], 0.5), ([110., 110., 116.], 0.56)],
                glass: [(WHITE, 0.98), (WHITE, 0.82)],
                mist: [(WHITE, 0.86), (WHITE, 0.64)],
                pane: [(WHITE, 0.56), (WHITE, 0.4)],
                has_colors: false,
            },
            Look::Tinted(color) => {
                let color = color.map(f32::from);
                Self {
                    tile: [(mix(color, WHITE, 0.1), 1.), (mix(color, BLACK, 0.1), 1.)],
                    glass: [(mix(color, WHITE, 0.92), 1.), (mix(color, WHITE, 0.72), 1.)],
                    mist: [(mix(color, WHITE, 0.86), 0.92), (mix(color, WHITE, 0.66), 0.74)],
                    pane: [(mix(color, WHITE, 0.7), 0.6), (mix(color, WHITE, 0.6), 0.5)],
                    has_colors: false,
                }
            }
        }
    }
}

/// Draws an icon as that of an app, for a square of this many pixels. Around the tile stays `air`, which is a part of the
/// square and has room for its shadow.
pub fn svg(icon: &Icon, icons: &Icons, pixels: u32, look: Look, air: f32) -> String {
    let app = icon.app.as_ref();
    let tile = app.map_or("gray", |app| app.tile);
    let color = icons.tiles[tile];
    let colors = [color.from, color.to].map(read);
    let edge = (pixels as f32 * air).round() as u32;
    let mut canvas = Canvas {
        pixels: pixels.saturating_sub(2 * edge).max(1),
        material: Material::of(look, colors, tile == "white"),
        defs: String::new(),
        drawn: String::new(),
        count: 0,
    };
    let body = body(canvas.pixels as f32);
    let ground = canvas.tone(canvas.material.tile, true);
    let ground = canvas.all_of_it(&ground);
    let has_room = |shape: &Shape| (shape.from..shape.below).contains(&canvas.pixels);
    let shapes: Vec<Shape> = match app {
        Some(app) if !app.shapes.is_empty() => app.shapes.iter().filter(|shape| has_room(shape)).cloned().collect(),
        _ => of_glass(icon, tile, has_room),
    };
    for mut shape in shapes {
        let larger = if canvas.pixels < SMALL.0 { SMALL.1 } else { LARGER };
        shape.form = shape.form.scaled(larger);
        shape.width = shape.width.map(|wide| wide * larger);
        let mut tone = None;
        if let Paint::Color(name) = shape.paint {
            let color = [icons.colors[name].from, icons.colors[name].to].map(read);
            tone = Some(color);
            // Light colors make a picture that fills a white tile. It turns dark with it, and becomes thin glass without
            // colors, on which the rest stands out.
            if tile == "white" && color[1].iter().sum::<f32>() > 480. {
                match look {
                    Look::Default => {}
                    Look::Dark => {
                        tone = Some(color.map(|part| mix(part, BLACK, if name == "white" { 0.62 } else { 0.76 })))
                    }
                    _ if name == "land" => continue,
                    _ => shape.paint = Paint::Pane,
                }
            }
        }
        canvas.layer(&shape, tone);
    }
    let light = canvas.light(&body);
    let shadow = if edge > 0 { canvas.under(&body) } else { String::new() };
    let Canvas { defs, drawn, .. } = canvas;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{pixels}" height="{pixels}" viewBox="0 0 {pixels} {pixels}" fill="none" stroke-linecap="round" stroke-linejoin="round"><defs>{defs}<clipPath id="tile"><path d="{body}"/></clipPath></defs><g transform="translate({edge} {edge})">{shadow}<g clip-path="url(#tile)">{ground}{drawn}{light}</g></g></svg>"##,
    )
}

/// The painted version of an icon as layers of glass, or its lines if it has only those. What lies on glass becomes a hole
/// in it.
fn of_glass(icon: &Icon, tile: &str, has_room: impl Fn(&Shape) -> bool) -> Vec<Shape> {
    let mut filled: Vec<([f32; 4], Paint)> = Vec::new();
    let mut shapes = Vec::new();
    let is_painted = icon.has_colors();
    for shape in icon.shapes.iter().filter(|shape| has_room(shape)) {
        let color = match shape.paint {
            Paint::Color(color) => Some(color),
            _ if is_painted => continue,
            _ => None,
        };
        let is_line = !shape.form.is_closed() || if is_painted { shape.width.is_some() } else { !shape.solid };
        let bounds @ [left, top, right, bottom] = shape.form.bounds();
        let on_glass = filled.iter().rev().find(|(there, _)| {
            left >= there[0] - 0.3 && top >= there[1] - 0.3 && right <= there[2] + 0.3 && bottom <= there[3] + 0.3
        });
        let paint = match color {
            Some("amber" | "red" | "green") if !color.is_some_and(|color| is_like(color, tile)) => shape.paint,
            _ if !shape.front && on_glass.is_some_and(|(_, paint)| *paint != Paint::Hole) => Paint::Hole,
            Some("sky" | "slate") => Paint::Pane,
            Some("deep") => Paint::Mist,
            _ => Paint::Glass,
        };
        if !is_line {
            filled.push((bounds, paint));
        }
        let form = shape.form.clone().scaled(INSIDE);
        if !is_painted && shape.wash {
            shapes.push(Shape { form: form.clone(), paint: Paint::Pane, width: None, ..*shape });
        }
        shapes.push(Shape { form, paint, width: is_line.then(|| shape.width.unwrap_or(1.7) * INSIDE), ..*shape });
    }
    shapes
}

/// Whether a color would not stand out from a tile, or would not go with it.
fn is_like(color: &str, tile: &str) -> bool {
    matches!(
        (color, tile),
        ("amber", "yellow" | "orange" | "day" | "blue" | "cyan" | "teal" | "indigo" | "night")
            | ("red", "red" | "pink" | "orange")
            | ("green", "green" | "mint" | "teal")
    )
}

struct Canvas {
    /// How wide the tile is.
    pixels: u32,
    material: Material,
    defs: String,
    drawn: String,
    count: usize,
}

impl Canvas {
    fn part(&self, of: f32) -> f32 {
        self.pixels as f32 * of
    }

    fn name(&mut self) -> usize {
        self.count += 1;
        self.count
    }

    /// Defines a color that goes from the top to the bottom, of `box` or of the whole tile.
    fn tone(&mut self, [above, below]: [Tone; 2], whole: bool) -> String {
        let name = self.name();
        let units = if whole {
            format!(r#"gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="{}""#, self.pixels)
        } else {
            r#"x1="0" y1="0" x2="0" y2="1""#.to_owned()
        };
        let stop = |at: u8, (color, opacity): Tone| {
            let [r, g, b] = color.map(|part| part.round() as u8);
            format!(r##"<stop offset="{at}" stop-color="#{r:02x}{g:02x}{b:02x}" stop-opacity="{opacity}"/>"##)
        };
        let _ = write!(
            self.defs,
            r#"<linearGradient id="t{name}" {units}>{}{}</linearGradient>"#,
            stop(0, above),
            stop(1, below)
        );
        format!("url(#t{name})")
    }

    /// One layer on the tile.
    fn layer(&mut self, shape: &Shape, color: Option<[[f32; 3]; 2]>) {
        let outline = Outline::of(shape, self.pixels);
        let is_fine = self.pixels >= FINE;
        let is_hole = shape.paint == Paint::Hole;
        if shape.front && !is_hole {
            // A gap to what it lies on, so that glass on glass can be told apart.
            let gap = outline.wider(2. * (self.part(0.026)).max(1.));
            self.cut(&gap);
        }
        if is_hole {
            self.cut(&outline.in_color("#000"));
            return;
        }
        let tones = match (shape.paint, color) {
            (Paint::Pane, _) => self.material.pane,
            (Paint::Mist, _) => self.material.mist,
            (_, Some([above, below])) if self.material.has_colors => [(above, 1.), (below, 1.)],
            _ => self.material.glass,
        };
        let fill = self.tone(tones, outline.is_line());
        if is_fine {
            self.shadow(&outline);
        }
        self.drawn.push_str(&outline.in_color(&fill));
        if is_fine && !outline.is_line() {
            self.edge(&outline);
        }
    }

    fn all_of_it(&self, color: &str) -> String {
        format!(r#"<path d="M0 0H{0}V{0}H0Z" fill="{color}"/>"#, self.pixels)
    }

    /// Defines a mask, which lets through what is white in it.
    fn mask(&mut self, drawn: &str) -> String {
        let (name, pixels) = (self.name(), self.pixels);
        let _ = write!(
            self.defs,
            r#"<mask id="m{name}" maskUnits="userSpaceOnUse" x="0" y="0" width="{pixels}" height="{pixels}">{drawn}</mask>"#,
        );
        format!("url(#m{name})")
    }

    /// Takes something out of all layers, but not out of the tile.
    fn cut(&mut self, shape: &str) {
        if self.drawn.is_empty() {
            return;
        }
        let mask = self.mask(&format!("{}{shape}", self.all_of_it("#fff")));
        self.drawn = format!(r#"<g mask="{mask}">{}</g>"#, self.drawn);
    }

    /// A soft shadow around a layer, and none under it, because glass would show it. It is a few lines on top of each
    /// other, each wider than the one before. That looks the same as a blur and takes a tenth of the time.
    fn shadow(&mut self, outline: &Outline) {
        let mask = self.mask(&format!("{}{}", self.all_of_it("#fff"), outline.in_color("#000")));
        let lines = self.soft(0.1, 0.016, 0.15, |wide| outline.wider(wide));
        let _ = write!(self.drawn, r#"<g mask="{mask}">{lines}</g>"#);
    }

    /// The line of light along the edge of a layer.
    fn edge(&mut self, outline: &Outline) {
        let light = self.tone([(WHITE, 0.75), (WHITE, 0.25)], false);
        let mask = self.mask(&outline.in_color("#fff"));
        let line = outline.edge(&light, 2. * self.part(0.0125).max(0.5));
        let _ = write!(self.drawn, r##"<g mask="{mask}">{line}</g>"##);
    }

    /// The light on the edge of the tile: a bright line above, a weaker one below, and hardly any at the sides.
    fn light(&mut self, body: &str) -> String {
        let mut drawn = String::new();
        let line = (self.pixels as f32 / 86.).max(if self.pixels < FINE { 0.6 } else { 1. });
        let strength = if self.pixels < FINE { 0.6 } else { 1. };
        for (number, (wide, above, beside, below)) in
            [(line, 0.5, 0.1, 0.28), (line * 3., 0.14, 0.03, 0.09)].into_iter().enumerate()
        {
            let [above, beside, below] = [above, beside, below].map(|part| part * strength);
            let _ = write!(
                self.defs,
                r##"<linearGradient id="l{number}" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="{}"><stop stop-color="#fff" stop-opacity="{above}"/><stop offset=".22" stop-color="#fff" stop-opacity="{beside}"/><stop offset=".78" stop-color="#fff" stop-opacity="{beside}"/><stop offset="1" stop-color="#fff" stop-opacity="{below}"/></linearGradient>"##,
                self.pixels
            );
            let _ = write!(drawn, r##"<path d="{body}" stroke="url(#l{number})" stroke-width="{}"/>"##, wide * 2.);
        }
        drawn
    }

    /// The shadow under the tile.
    fn under(&self, body: &str) -> String {
        self.soft(0.07, 0.012, 0.3, |wide| {
            format!(r##"<path d="{body}" fill="#000" stroke="#000" stroke-width="{wide}"/>"##)
        })
    }

    /// Lines around something on top of each other, each wider than the one before. `wide`, how far `down` and how `dark`
    /// it is are parts of the tile and of black. A large one needs more of them, or one would see each.
    fn soft(&self, wide: f32, down: f32, dark: f32, line: impl Fn(f32) -> String) -> String {
        let count = (self.pixels / 14).clamp(5, 18);
        let lines: String = (1..=count).map(|step| line(self.part(wide) * step as f32 / count as f32)).collect();
        let (dark, down) = (dark / count as f32, self.part(down));
        format!(r#"<g fill-opacity="{dark}" stroke-opacity="{dark}" transform="translate(0 {down})">{lines}</g>"#)
    }
}

/// The tile. Its corners begin softly instead of going over into a circle at once, as on a Mac.
fn body(w: f32) -> String {
    let r = w * ROUND;
    // Along the upper edge into the right corner, as parts of its radius: how far from the corner, across and down.
    let corner = [
        [(1.088_493, 0.), (0.868_407, 0.), (0.669_934, 0.065_496)],
        [(0.372_824, 0.169_059), (0.169_060, 0.372_824), (0.074_911, 0.631_494)],
        [(0., 0.868_407), (0., 1.088_493), (0., 1.528_665)],
    ];
    let joint = (0.631_494, 0.074_911);
    // The same corner, turned to each of the four.
    let turned = |turns: usize, (x, y): (f32, f32)| {
        let (x, y) = (w - x * r, y * r);
        match turns {
            0 => (x, y),
            1 => (w - y, x),
            2 => (w - x, w - y),
            _ => (y, w - x),
        }
    };
    let mut path = String::new();
    for turns in 0..4 {
        let at = |point| {
            let (x, y) = turned(turns, point);
            format!("{x:.3} {y:.3}")
        };
        let _ = write!(path, "{}{}", if turns == 0 { 'M' } else { 'L' }, at((1.528_665, 0.)));
        for (number, [a, b, c]) in corner.into_iter().enumerate() {
            let _ = write!(path, "C{} {} {}", at(a), at(b), at(c));
            if number == 0 {
                let _ = write!(path, "L{}", at(joint));
            }
        }
    }
    path.push('Z');
    path
}
