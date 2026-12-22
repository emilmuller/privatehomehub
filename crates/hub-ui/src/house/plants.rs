//! What grows around the house.

use std::fmt::Write;

use super::{
    climate::{Land, Season},
    scene::{Color, Painter, random},
};

impl Painter {
    /// The tree, or what stands in for one, that belongs here.
    pub(super) fn plant(&mut self, x: f64, y: f64, tall: f64) {
        // The same spot always gets the same plant.
        let seed = (x.abs() * 7.0) as u32;
        match self.sky.climate.land {
            Land::Firs => self.fir(x, y, tall),
            Land::Leafy => self.leafy(x, y, tall * 0.95, seed),
            Land::Dry if seed % 5 < 3 => self.cypress(x, y, tall),
            Land::Dry => self.olive(x, y, tall * 0.55, seed),
            Land::Palms => self.palm(x, y, tall * 1.1, seed),
            Land::Desert if seed.is_multiple_of(2) => self.tuft(x, y, tall * 0.3, seed),
            Land::Desert => self.palm(x, y, tall * 0.8, seed),
            Land::Tundra => self.rock(x, y, tall * 0.2, seed),
        }
    }

    /// Bare in winter, in bloom in spring and in all colours in autumn.
    fn leafy(&mut self, x: f64, y: f64, tall: f64, seed: u32) {
        let trunk = self.lit(0x5f4a3b);
        let bare = self.sky.climate.season == Season::Winter;
        let mut wood = String::new();
        branch(&mut wood, (x, y), -90.0, tall * if bare { 0.34 } else { 0.4 }, if bare { 5 } else { 2 }, seed);
        self.add(format_args!(
            r#"<path d="{wood}" fill="none" stroke="{trunk}" stroke-width="{thin:.1}" stroke-linecap="round"/><path d="M{l:.1} {y:.1} L{l2:.1} {top:.1} L{r2:.1} {top:.1} L{r:.1} {y:.1}Z" fill="{trunk}"/>"#,
            thin = tall * 0.012,
            l = x - tall * 0.03,
            r = x + tall * 0.03,
            l2 = x - tall * 0.012,
            r2 = x + tall * 0.012,
            top = y - tall * 0.36,
        ));
        if bare {
            return;
        }
        let leaves = match self.sky.climate.season {
            Season::Spring if seed.is_multiple_of(3) => 0xeab4c4,
            Season::Spring => 0x86b858,
            Season::Autumn => [0xd58a34, 0xbf5a30, 0xdcae45][seed as usize % 3],
            _ => 0x4f8746,
        };
        let shade = self.lit(leaves).mix(self.lit(0x2b3f4a), 0.35);
        let crown = [(0.0, 0.6, 0.23), (-0.18, 0.5, 0.17), (0.19, 0.52, 0.17), (-0.1, 0.76, 0.17), (0.12, 0.78, 0.15)];
        let whole: String =
            crown.iter().map(|(dx, dy, r)| blob(x + dx * tall, y - dy * tall, r * tall, r * tall)).collect();
        let bright: String = crown
            .iter()
            .map(|(dx, dy, r)| blob(x + (dx - 0.035) * tall, y - (dy + 0.035) * tall, r * tall * 0.78, r * tall * 0.76))
            .collect();
        self.add(format_args!(
            r#"<path d="{whole}" fill="{shade}"/><path d="{bright}" fill="{leaves}"/>"#,
            leaves = self.lit(leaves),
        ));
    }

    fn cypress(&mut self, x: f64, y: f64, tall: f64) {
        let shape = |wide: f64, shift: f64| {
            format!(
                "M{:.1} {:.1} C{:.1} {:.1} {:.1} {:.1} {x:.1} {:.1} C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}Z",
                x - wide * 0.4,
                y - tall * 0.03,
                x - wide * 1.5 + shift,
                y - tall * 0.3,
                x - wide * 0.7 + shift,
                y - tall * 0.75,
                y - tall,
                x + wide * 0.7,
                y - tall * 0.75,
                x + wide * 1.5,
                y - tall * 0.3,
                x + wide * 0.4,
                y - tall * 0.03,
            )
        };
        let (dark, light) = (self.lit(0x2f5140), self.lit(0x4a7152));
        self.add(format_args!(
            r#"<path d="{whole}" fill="{dark}"/><path d="{bright}" fill="{light}" opacity=".6"/>"#,
            whole = shape(tall * 0.085, 0.0),
            bright = shape(tall * 0.045, -tall * 0.02),
        ));
    }

    fn olive(&mut self, x: f64, y: f64, tall: f64, seed: u32) {
        let mut wood = String::new();
        branch(&mut wood, (x, y), -96.0, tall * 0.42, 2, seed);
        let crown = [(0.0, 0.74, 0.3, 0.2), (-0.27, 0.6, 0.22, 0.16), (0.27, 0.62, 0.23, 0.17)];
        let shaped = |shrink: f64, up: f64| -> String {
            crown
                .iter()
                .map(|(dx, dy, a, b)| blob(x + dx * tall, y - (dy + up) * tall, a * tall * shrink, b * tall * shrink))
                .collect()
        };
        self.add(format_args!(
            r#"<path d="{wood}" fill="none" stroke="{trunk}" stroke-width="{thick:.1}" stroke-linecap="round"/><path d="{whole}" fill="{dark}"/><path d="{bright}" fill="{light}"/>"#,
            trunk = self.lit(0x6d5b49),
            thick = tall * 0.06,
            whole = shaped(1.0, 0.0),
            bright = shaped(0.78, 0.04),
            dark = self.lit(0x66774f),
            light = self.lit(0x93a273),
        ));
    }

    fn palm(&mut self, x: f64, y: f64, tall: f64, seed: u32) {
        let lean = tall * 0.14 * if seed.is_multiple_of(2) { 1.0 } else { -1.0 };
        let (cx, cy) = (x + lean, y - tall * 0.78);
        let thick = tall * 0.026;
        self.add(format_args!(
            r#"<path d="M{l:.1} {y:.1} Q{ql:.1} {qy:.1} {tl:.1} {cy:.1} L{tr:.1} {cy:.1} Q{qr:.1} {qy:.1} {r:.1} {y:.1}Z" fill="{trunk}"/>"#,
            trunk = self.lit(0x8a6d4c),
            l = x - thick * 1.4,
            r = x + thick * 1.4,
            ql = x + lean * 0.25 - thick,
            qr = x + lean * 0.25 + thick,
            tl = cx - thick * 0.7,
            tr = cx + thick * 0.7,
            qy = y - tall * 0.45,
        ));
        let (dark, light) = (self.lit(0x2c6b45), self.lit(0x57994f));
        let mut frond = |angle: f64, long: f64, color: Color| {
            let (dy, dx) = angle.to_radians().sin_cos();
            let long = long * tall;
            let (tx, ty) = (cx + dx * long, cy + dy * long * 0.75 + dx.abs() * long * 0.42);
            let (mx, my) = (cx + dx * long * 0.55, cy + dy * long - long * 0.16);
            self.add(format_args!(
                r#"<path d="M{cx:.1} {cy:.1} Q{mx:.1} {my:.1} {tx:.1} {ty:.1} Q{mx:.1} {low:.1} {cx:.1} {cy:.1}Z" fill="{color}"/>"#,
                low = my + long * 0.27,
            ));
        };
        for (angle, long) in [(-178.0, 0.3), (-2.0, 0.3), (-150.0, 0.36), (-30.0, 0.36), (-95.0, 0.24)] {
            frond(angle, long, dark);
        }
        for (angle, long) in [(-165.0, 0.34), (-14.0, 0.33), (-124.0, 0.3), (-58.0, 0.31)] {
            frond(angle, long, light);
        }
    }

    /// Stiff leaves from one point, like the grasses and agaves of dry places.
    fn tuft(&mut self, x: f64, y: f64, tall: f64, seed: u32) {
        for (count, long, color) in [(9, 1.0, 0x6f8a55), (6, 0.72, 0xa3b074)] {
            let mut leaves = String::new();
            for i in 0..count {
                let share = f64::from(i) / f64::from(count - 1);
                let angle = (-165.0 + 150.0 * share + 8.0 * random(seed + i, 54)).to_radians();
                let long = tall * long * (0.75 + 0.35 * random(seed + i, 55));
                let (tx, ty) = (x + angle.cos() * long, y + angle.sin() * long);
                let thick = tall * 0.055;
                let _ = write!(leaves, "M{:.1} {y:.1} L{tx:.1} {ty:.1} L{:.1} {y:.1}Z ", x - thick, x + thick);
            }
            let color = self.lit(color);
            self.add(format_args!(r#"<path d="{leaves}" fill="{color}"/>"#));
        }
    }

    fn rock(&mut self, x: f64, y: f64, tall: f64, seed: u32) {
        let lean = (random(seed, 51) - 0.5) * tall;
        self.add(format_args!(
            r#"<path d="M{l:.1} {y:.1} L{a:.1} {t2:.1} L{b:.1} {top:.1} L{c:.1} {t3:.1} L{r:.1} {y:.1}Z" fill="{stone}"/><path d="M{l:.1} {y:.1} L{a:.1} {t2:.1} L{b:.1} {top:.1} L{b2:.1} {y:.1}Z" fill="{light}"/>"#,
            stone = self.lit(0x6f7480),
            light = self.lit(if self.sky.climate.snow { 0xdfe8f6 } else { 0x959aa4 }),
            l = x - tall * 1.3,
            r = x + tall * 1.4,
            a = x - tall * 0.8 + lean * 0.3,
            b = x + lean,
            b2 = x + lean * 0.4,
            c = x + tall * 0.9,
            t2 = y - tall * 0.7,
            t3 = y - tall * 0.6,
            top = y - tall,
        ));
    }

    fn fir(&mut self, x: f64, y: f64, tall: f64) {
        let dark = self.lit(0x27503f);
        let light = self.lit(0x3a6b52);
        let trunk = self.lit(0x5b4334);
        self.add(format_args!(
            r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{trunk}"/>"#,
            x - tall * 0.025,
            y - tall * 0.12,
            tall * 0.05,
            tall * 0.13,
        ));
        let whole = tree(x, y - tall * 0.08, tall * 0.92, 0.3);
        self.add(format_args!(r#"<path d="{whole}" fill="{dark}"/>"#));
        let snow = self.lit(0xf4f8ff);
        for (i, (top, bottom, half)) in TREE_TIERS.into_iter().enumerate() {
            let at = |share: f64| y - tall * 0.08 - tall * 0.92 * (1.0 - share);
            let half = half * tall * 0.92 * 0.3;
            let (top, bottom) = (at(top), at(bottom));
            // The side that faces the light.
            self.add(format_args!(
                r#"<path d="M{x:.1} {top:.1} L{:.1} {bottom:.1} Q{:.1} {:.1} {x:.1} {:.1}Z" fill="{light}" opacity=".55"/>"#,
                x - half,
                x - half * 0.5,
                bottom + tall * 0.02,
                bottom - tall * 0.02,
            ));
            if self.sky.climate.snow {
                let reach = 0.62 - 0.06 * i as f64;
                let low = top + (bottom - top) * reach;
                self.add(format_args!(
                    r#"<path d="M{x:.1} {top:.1} L{:.1} {low:.1} Q{:.1} {:.1} {:.1} {:.1} Q{x:.1} {:.1} {:.1} {:.1} Q{:.1} {:.1} {:.1} {low:.1}Z" fill="{snow}"/>"#,
                    x - half * reach,
                    x - half * reach * 0.6,
                    low + tall * 0.012,
                    x - half * reach * 0.36,
                    low - tall * 0.03,
                    low + tall * 0.02,
                    x + half * reach * 0.3,
                    low - tall * 0.035,
                    x + half * reach * 0.6,
                    low + tall * 0.01,
                    x + half * reach * 0.94,
                ));
            }
        }
    }
}

/// Top and bottom of each layer of branches as a share of the height, and how far it reaches.
const TREE_TIERS: [(f64, f64, f64); 4] = [(0.0, 0.34, 0.46), (0.2, 0.58, 0.68), (0.42, 0.8, 0.86), (0.62, 1.0, 1.0)];

pub(super) fn tree(x: f64, y: f64, tall: f64, spread: f64) -> String {
    TREE_TIERS.into_iter().fold(String::new(), |mut path, (top, bottom, half)| {
        let half = half * tall * spread;
        let _ = write!(
            path,
            "M{x:.1} {:.1} L{:.1} {:.1} Q{x:.1} {:.1} {:.1} {:.1}Z ",
            y - tall * (1.0 - top),
            x + half,
            y - tall * (1.0 - bottom),
            y - tall * (1.0 - bottom) + tall * 0.035,
            x - half,
            y - tall * (1.0 - bottom),
        );
        path
    })
}

/// An oval around a point, as part of a path.
pub(super) fn blob(x: f64, y: f64, half_width: f64, half_height: f64) -> String {
    format!(
        "M{:.1} {y:.1} a{half_width:.1} {half_height:.1} 0 1 0 {:.1} 0 a{half_width:.1} {half_height:.1} 0 1 0 {:.1} 0Z ",
        x - half_width,
        half_width * 2.0,
        -half_width * 2.0,
    )
}

/// Draws a branch and the ones that grow from it.
fn branch(path: &mut String, (x, y): (f64, f64), angle: f64, long: f64, levels: u32, seed: u32) {
    let (dy, dx) = angle.to_radians().sin_cos();
    let end = (x + dx * long, y + dy * long);
    let _ = write!(path, "M{x:.1} {y:.1} L{:.1} {:.1} ", end.0, end.1);
    if levels > 0 {
        for (i, side) in [-1.0, 1.0].into_iter().enumerate() {
            let seed = seed.wrapping_mul(2).wrapping_add(i as u32 + 1);
            let turn = side * (16.0 + 22.0 * random(seed, 52));
            branch(path, end, angle + turn, long * (0.62 + 0.18 * random(seed, 53)), levels - 1, seed);
        }
    }
}
