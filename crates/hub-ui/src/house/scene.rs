//! Draws the house as SVG. The same drawing works in any size: tall beside the sign-in form, wide on the home
//! page. Lights are a separate layer, so the app can fade them in when somebody comes home.

use std::fmt::Write;

use super::sky::{Sky, arc, moon_path, smooth};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub width: f64,
    pub height: f64,
    /// Width of the part on the right that is always in view. Sun and moon keep to it.
    pub stage: f64,
    /// Where the middle of the house goes, from 0 on the left to 1 on the right.
    pub house_at: f64,
    /// Width of the house in pixels.
    pub house_width: f64,
    /// Where the ground under the house is, from 0 at the top to 1 at the bottom.
    pub ground: f64,
}

/// Everything except the light in the windows.
pub fn scene(sky: &Sky, frame: &Frame) -> String {
    Painter::new(sky, frame).scene()
}

/// The light in the windows and what it falls on. Transparent everywhere else.
pub fn lights(sky: &Sky, frame: &Frame) -> String {
    Painter::new(sky, frame).lights()
}

#[derive(Clone, Copy)]
struct Color(f64, f64, f64);

const fn hex(rgb: u32) -> Color {
    Color((rgb >> 16 & 255) as f64, (rgb >> 8 & 255) as f64, (rgb & 255) as f64)
}

impl Color {
    fn mix(self, other: Color, t: f64) -> Color {
        let t = t.clamp(0.0, 1.0);
        let blend = |a: f64, b: f64| a + (b - a) * t;
        Color(blend(self.0, other.0), blend(self.1, other.1), blend(self.2, other.2))
    }

    /// The colour as it looks under `light`, where white light changes nothing.
    fn under(self, light: Color) -> Color {
        Color(self.0 * light.0 / 255.0, self.1 * light.1 / 255.0, self.2 * light.2 / 255.0)
    }
}

impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
        write!(f, "#{:02x}{:02x}{:02x}", byte(self.0), byte(self.1), byte(self.2))
    }
}

/// Sun altitude, then the sky from top to horizon, then the colour of the light on everything below it.
const SKIES: [(f64, [Color; 3], Color); 7] = [
    (-16.0, [hex(0x060a1c), hex(0x0d1735), hex(0x223463)], hex(0x4c619c)),
    (-9.0, [hex(0x0b1433), hex(0x222d60), hex(0x68538a)], hex(0x5f6cae)),
    (-4.0, [hex(0x1c2b60), hex(0x614f8e), hex(0xe8907c)], hex(0x9384ba)),
    (0.5, [hex(0x3c5595), hex(0xa97ba6), hex(0xffb983)], hex(0xeebcb0)),
    (6.0, [hex(0x5387c6), hex(0xa3c1df), hex(0xffe0b8)], hex(0xfff0dc)),
    (14.0, [hex(0x4489d6), hex(0x86bdec), hex(0xdff0fa)], hex(0xfffaf2)),
    (40.0, [hex(0x2b7bd4), hex(0x6fb3ee), hex(0xcde7f8)], hex(0xffffff)),
];

struct Painter {
    sky: Sky,
    frame: Frame,
    air: [Color; 3],
    light: Color,
    svg: String,
}

impl Painter {
    fn new(sky: &Sky, frame: &Frame) -> Self {
        let after = SKIES.iter().position(|(altitude, ..)| *altitude > sky.sun_altitude);
        let (from, to) = match after {
            Some(0) => (SKIES[0], SKIES[0]),
            Some(i) => (SKIES[i - 1], SKIES[i]),
            None => (SKIES[SKIES.len() - 1], SKIES[SKIES.len() - 1]),
        };
        let t = if from.0 == to.0 { 0.0 } else { (sky.sun_altitude - from.0) / (to.0 - from.0) };
        let air = std::array::from_fn(|i| from.1[i].mix(to.1[i], t));
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#,
            w = frame.width,
            h = frame.height
        );
        Self { sky: *sky, frame: *frame, air, light: from.2.mix(to.2, t), svg }
    }

    fn ground(&self) -> f64 {
        self.frame.height * self.frame.ground
    }

    fn scale(&self) -> f64 {
        self.frame.house_width / HOUSE_WIDTH
    }

    /// The far shore of the lake.
    fn shore(&self) -> f64 {
        self.ground() - 92.0 * self.scale()
    }

    fn lit(&self, color: u32) -> Color {
        hex(color).under(self.light)
    }

    /// Things far away take on the colour of the sky.
    fn hazy(&self, color: u32, distance: f64) -> Color {
        self.lit(color).mix(self.air[2].mix(self.air[1], 0.35), distance)
    }

    fn add(&mut self, piece: std::fmt::Arguments<'_>) {
        self.svg.write_fmt(piece).expect("writing to a string cannot fail");
    }

    fn scene(mut self) -> String {
        self.definitions();
        self.heavens();
        self.landscape();
        self.house();
        self.foreground();
        self.svg.push_str("</svg>");
        self.svg
    }

    fn definitions(&mut self) {
        let [top, middle, low] = self.air;
        let (near, far) = (self.ground_color(0.0), self.ground_color(1.0));
        let lake = low.mix(self.air[0], 0.25);
        let lake_near = self.air[1].mix(self.air[0], 0.55);
        let warm = low.mix(hex(0xfff3d6), 0.55);
        let share = self.shore() / self.frame.height;
        self.add(format_args!(
            r#"<defs>
<linearGradient id="sky" x1="0" y1="0" x2="0" y2="{share:.3}"><stop offset="0" stop-color="{top}"/><stop offset=".55" stop-color="{middle}"/><stop offset="1" stop-color="{low}"/></linearGradient>
<linearGradient id="lake" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{lake}"/><stop offset="1" stop-color="{lake_near}"/></linearGradient>
<linearGradient id="ground" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{far}"/><stop offset="1" stop-color="{near}"/></linearGradient>
<radialGradient id="glow"><stop offset="0" stop-color="{warm}" stop-opacity=".95"/><stop offset=".25" stop-color="{warm}" stop-opacity=".45"/><stop offset="1" stop-color="{warm}" stop-opacity="0"/></radialGradient>
<radialGradient id="moonlight"><stop offset="0" stop-color="{blue}" stop-opacity=".5"/><stop offset=".3" stop-color="{blue}" stop-opacity=".16"/><stop offset="1" stop-color="{blue}" stop-opacity="0"/></radialGradient>
<filter id="soft" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="{blur:.1}"/></filter>
</defs>"#,
            blue = hex(0xdfe9ff),
            blur = 5.0 * self.scale(),
        ));
    }

    fn ground_color(&self, distance: f64) -> Color {
        if self.sky.snow {
            self.lit(0xf6f9ff).mix(self.lit(0xc3d2ee), distance)
        } else {
            self.lit(0x6f9b4f).mix(self.lit(0x8db36a), distance)
        }
    }

    fn heavens(&mut self) {
        let Frame { width, height, .. } = self.frame;
        let shore = self.shore();
        self.add(format_args!(r#"<rect width="{width}" height="{height}" fill="url(#sky)"/>"#));

        let dark = smooth((self.sky.darkness() - 0.35) / 0.65);
        if dark > 0.0 {
            let stars = (width * height / 3600.0) as u32;
            for i in 0..stars {
                let (x, y) = (random(i, 1) * width, random(i, 2).powf(1.3) * shore * 0.92);
                let size = 0.45 + random(i, 3).powi(6) * 1.5;
                let alpha = dark * (0.3 + 0.7 * random(i, 4)) * (1.0 - (y / shore).powi(3));
                self.add(format_args!(
                    r#"<circle cx="{x:.1}" cy="{y:.1}" r="{size:.2}" fill="{white}" opacity="{alpha:.2}"/>"#,
                    white = hex(0xf4f7ff)
                ));
            }
        }

        let size = 15.0 * self.scale().max(0.8);
        let high = arc(self.sky.progress);
        let stage = |share: f64| width - self.frame.stage * (1.0 - share);
        let across = stage(0.12 + 0.76 * self.sky.progress);
        if self.sky.sun_altitude > -7.0 {
            let y = shore - (self.sky.sun_altitude / 60.0).min(1.0) * shore * 0.85;
            // Just after sunset the sun is at the end of its path, just before sunrise at the start.
            let x = if self.sky.sun_altitude > 0.0 {
                across
            } else if self.sky.progress < 0.5 {
                stage(0.88)
            } else {
                stage(0.12)
            };
            let reach = size * (9.0 + 7.0 * self.sky.glow());
            self.add(format_args!(
                r##"<circle cx="{x:.1}" cy="{y:.1}" r="{reach:.1}" fill="url(#glow)"/><circle cx="{x:.1}" cy="{y:.1}" r="{size:.1}" fill="#fff6dc"/>"##
            ));
        }
        if self.sky.sun_altitude < -5.0 {
            let y = shore * (0.62 - 0.42 * high);
            let brightness = 1.0 - (self.sky.moon_phase * std::f64::consts::TAU).cos().max(-1.0) * 0.5 - 0.5;
            let r = size * 1.15;
            let whole = self.air[0].mix(hex(0xb9c8ee), 0.16);
            self.add(format_args!(
                r##"<g transform="translate({across:.1} {y:.1})"><circle r="{halo:.1}" fill="url(#moonlight)" opacity="{glow:.2}"/><circle r="{r:.1}" fill="{whole}"/><path d="{lit}" fill="#f5f3e6"/></g>"##,
                halo = r * 7.0,
                glow = 0.25 + 0.75 * brightness,
                lit = moon_path(self.sky.moon_phase, r),
            ));
        }

        // Thin bands of cloud that catch the light of a low sun.
        let cloud = self.air[2].mix(hex(0xffffff), 0.35 * (1.0 - self.sky.darkness()));
        for i in 0..5 {
            let x = random(i, 11) * width;
            let y = shore * (0.42 + 0.42 * random(i, 12));
            let length = width.min(900.0) * (0.16 + 0.2 * random(i, 13));
            let opacity = (0.16 + 0.34 * self.sky.glow()) * (0.5 + 0.5 * random(i, 14));
            self.add(format_args!(
                r#"<g fill="{cloud}" opacity="{opacity:.2}" filter="url(#soft)"><ellipse cx="{x:.0}" cy="{y:.0}" rx="{length:.0}" ry="{thin:.1}"/><ellipse cx="{x2:.0}" cy="{y2:.0}" rx="{short:.0}" ry="{thin:.1}"/></g>"#,
                thin = 3.2 * self.scale(),
                x2 = x + length * 0.4,
                y2 = y - 7.0 * self.scale(),
                short = length * 0.5,
            ));
        }
    }

    fn landscape(&mut self) {
        let Frame { width, height, .. } = self.frame;
        let (shore, scale) = (self.shore(), self.scale());
        let snow = self.sky.snow;

        let far = self.hazy(if snow { 0xb9c9e8 } else { 0x8fa7c4 }, 0.62);
        let middle = self.hazy(if snow { 0x8ea6cf } else { 0x5f8a78 }, 0.4);
        let near = self.hazy(if snow { 0x4a6288 } else { 0x3d6b4c }, 0.2);
        let peaks = ridge(width, shore, 150.0 * scale, 46.0 * scale, 3, true);
        self.add(format_args!(r#"<path d="{peaks}" fill="{far}"/>"#));
        if snow {
            let caps = far.mix(self.lit(0xffffff), 0.35);
            let lower = ridge(width, shore, 120.0 * scale, 40.0 * scale, 5, true);
            self.add(format_args!(r#"<path d="{lower}" fill="{caps}" opacity=".5"/>"#));
        }
        let hills = ridge(width, shore, 74.0 * scale, 26.0 * scale, 8, false);
        self.add(format_args!(r#"<path d="{hills}" fill="{middle}"/>"#));

        // A forest on the far shore.
        let mut forest = String::new();
        let mut x = -10.0;
        let mut i = 0;
        while x < width + 10.0 {
            let tall = (16.0 + 26.0 * random(i, 21) + 14.0 * (x / (90.0 * scale) + 1.0).sin().max(0.0)) * scale;
            forest += &tree(x, shore + 2.0, tall, 0.36);
            x += (5.0 + 7.0 * random(i, 22)) * scale;
            i += 1;
        }
        self.add(format_args!(r#"<path d="{forest}" fill="{near}"/>"#));

        let deep = height - shore;
        self.add(format_args!(
            r#"<rect x="0" y="{shore:.1}" width="{width}" height="{deep:.1}" fill="url(#lake)"/><rect x="0" y="{shore:.1}" width="{width}" height="{dim:.1}" fill="{near}" opacity=".45" filter="url(#soft)"/>"#,
            dim = 14.0 * scale,
        ));
        let glint = self.air[2].mix(hex(0xffffff), 0.5);
        for i in 0..26 {
            let x = random(i, 31) * width;
            let y = shore + (16.0 + 60.0 * random(i, 32)) * scale;
            let length = (12.0 + 46.0 * random(i, 33)) * scale;
            self.add(format_args!(
                r#"<rect x="{x:.0}" y="{y:.1}" width="{length:.0}" height="{thick:.1}" rx=".8" fill="{glint}" opacity="{alpha:.2}"/>"#,
                thick = 1.3 * scale,
                alpha = 0.1 + 0.25 * random(i, 34),
            ));
        }

        // The rise the house stands on.
        let ground = self.ground();
        let centre = width * self.frame.house_at;
        let half = self.frame.house_width;
        self.add(format_args!(
            r#"<path d="M0 {left:.1} C{a:.1} {left:.1} {b:.1} {top:.1} {c:.1} {top:.1} L{d:.1} {top:.1} C{e:.1} {top:.1} {f:.1} {right:.1} {width} {right:.1} L{width} {height} L0 {height}Z" fill="url(#ground)"/>"#,
            left = ground + 16.0 * scale,
            right = ground + 10.0 * scale,
            top = ground - 7.0 * scale,
            a = centre - half * 1.3,
            b = centre - half * 0.95,
            c = centre - half * 0.6,
            d = centre + half * 0.6,
            e = centre + half * 0.95,
            f = centre + half * 1.3,
        ));

        // Trees that keep the house company.
        let left = centre - half * 0.5;
        let right = centre + half * 0.5;
        for (x, y, tall) in [
            (left - 74.0 * scale, -2.0, 168.0),
            (left - 34.0 * scale, -5.0, 122.0),
            (right + 30.0 * scale, -5.0, 146.0),
            (right + 72.0 * scale, -2.0, 196.0),
            (right + 112.0 * scale, 2.0, 128.0),
        ] {
            self.fir(x, ground + y * scale, tall * scale);
        }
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
            if self.sky.snow {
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

    /// Puts what follows in the coordinates of the house: x to the right from its left wall, y up from the ground
    /// as negative numbers.
    fn open_house(&mut self) {
        let x = self.frame.width * self.frame.house_at - self.frame.house_width / 2.0;
        self.add(format_args!(r#"<g transform="translate({x:.1} {:.1}) scale({:.4})">"#, self.ground(), self.scale()));
    }

    fn house(&mut self) {
        let snow = self.sky.snow;
        let wall = self.lit(0xb5402f);
        let shaded = self.lit(0x9a3427);
        let boards = self.lit(0x7c281e);
        let trim = self.lit(0xfbf5ea);
        let roof = self.lit(0x3d4250);
        let roof_edge = self.lit(0x2c303b);
        let stone = self.lit(0x8b8791);
        let door = self.lit(0x2f5d62);
        let white = self.lit(0xf8fbff);
        let shade = self.lit(0xc8d6f0);
        let glass_top = self.air[0].mix(hex(0x141b30), 0.45);
        let glass_low = self.air[1].mix(hex(0x1a2340), 0.4);
        self.open_house();
        self.add(format_args!(
            r##"<defs><linearGradient id="glass" x1="0" y1="0" x2=".4" y2="1"><stop offset="0" stop-color="{glass_top}"/><stop offset="1" stop-color="{glass_low}"/></linearGradient></defs><ellipse cx="182" cy="3" rx="205" ry="9" fill="#0b1026" opacity=".22" filter="url(#soft)"/>"##
        ));

        // Chimney and smoke.
        let smoke = self.air[2].mix(hex(0xffffff), 0.45);
        self.add(format_args!(
            r#"<path d="M274 -204 C262 -226 292 -238 280 -262 C268 -288 304 -300 292 -330 C286 -350 304 -362 308 -378" fill="none" stroke="{smoke}" stroke-width="11" stroke-linecap="round" opacity=".26" filter="url(#soft)"/><rect x="262" y="-194" width="24" height="50" fill="{stone}"/><rect x="278" y="-194" width="8" height="50" fill="{boards}" opacity=".18"/><rect x="258" y="-199" width="32" height="8" rx="1.5" fill="{stone}"/>"#
        ));
        if snow {
            self.add(format_args!(
                r#"<path d="M257 -198 Q258 -207 266 -206 Q274 -210 282 -206 Q291 -207 291 -198Z" fill="{white}"/>"#
            ));
        }

        // The wing on the right.
        self.add(format_args!(
            r#"<rect x="160" y="-98" width="200" height="98" fill="{shaded}"/><path d="{lines}" stroke="{boards}" stroke-width="1" opacity=".45" fill="none"/><rect x="354" y="-98" width="7" height="98" fill="{trim}"/><rect x="160" y="-5" width="201" height="6" fill="{stone}"/><path d="M118 -166 L346 -166 L376 -92 L118 -92Z" fill="{roof}"/><path d="M118 -96 L375 -96 L378 -89 L118 -89Z" fill="{roof_edge}"/>"#,
            lines = boarding(170, 354, -98),
        ));
        if snow {
            self.add(format_args!(
                r#"<path d="M118 -169 Q230 -174 347 -169 L372 -106 Q374 -98 364 -99 Q352 -92 340 -99 Q318 -104 300 -98 Q284 -92 268 -99 Q240 -104 222 -98 Q206 -93 190 -99 L118 -99Z" fill="{white}"/><path d="M190 -99 Q206 -93 222 -98 Q240 -104 268 -99 Q284 -92 300 -98 Q318 -104 340 -99 Q352 -92 364 -99 Q374 -98 372 -106 Q352 -112 330 -110 Q290 -114 250 -110 Q220 -113 190 -110Z" fill="{shade}" opacity=".7"/>"#
            ));
        }

        // The gable in front.
        self.add(format_args!(
            r#"<path d="M0 0 L0 -130 L86 -214 L172 -130 L172 0Z" fill="{wall}"/><path d="{lines}" stroke="{boards}" stroke-width="1" opacity=".4" fill="none"/><path d="M0 0 L0 -128 L7 -135 L7 0Z M165 0 L165 -135 L172 -128 L172 0Z" fill="{trim}"/><rect x="0" y="-5" width="172" height="6" fill="{stone}"/><path d="M-17 -113 L86 -214 L189 -113" fill="none" stroke="{trim}" stroke-width="9"/><path d="M-20 -117 L86 -221 L192 -117" fill="none" stroke="{roof_edge}" stroke-width="7" stroke-linejoin="round"/>"#,
            lines = gable_boarding(),
        ));
        if snow {
            self.add(format_args!(
                r#"<path d="M-26 -114 Q-30 -122 -22 -128 L78 -228 Q86 -236 94 -228 L194 -128 Q202 -122 198 -114 Q190 -112 186 -119 L86 -219 L-14 -119 Q-18 -112 -26 -114Z" fill="{white}"/><path d="M-14 -119 L86 -219 L186 -119 L190 -123 L86 -226 L-18 -123Z" fill="{shade}" opacity=".6"/>"#
            ));
        }

        // Windows, before anybody turns on the light.
        for window in WINDOWS {
            self.add(format_args!("{}", window.draw("url(#glass)", &trim.to_string(), 1.0)));
            if snow {
                let Window { x, y, width, .. } = window;
                self.add(format_args!(
                    r#"<path d="M{:.1} {:.1} q{:.1} -8 {:.1} -4 q{:.1} -4 {:.1} 4Z" fill="{white}"/>"#,
                    x - 5.0,
                    y + window.height + 3.5,
                    width * 0.25,
                    width * 0.5 + 5.0,
                    width * 0.3,
                    width * 0.5 + 5.0,
                ));
            }
        }

        // Door, porch lamp and steps.
        self.add(format_args!(
            r#"<rect x="21" y="-83" width="40" height="83" fill="{trim}"/><rect x="25" y="-79" width="32" height="79" fill="{door}"/><path d="M29 -34 h11 v26 h-11Z M42 -34 h11 v26 h-11Z" fill="{boards}" opacity=".22"/><rect x="31" y="-72" width="20" height="28" rx="1" fill="url(#glass)"/><path d="M41 -72 v28 M31 -58 h20" stroke="{trim}" stroke-width="1.6"/><circle cx="53" cy="-37" r="1.7" fill="{brass}"/><path d="M12 -90 L70 -90 L64 -98 L18 -98Z" fill="{roof}"/><rect x="12" y="-91" width="58" height="4" fill="{trim}"/><rect x="66" y="-70" width="5" height="9" rx="1" fill="{roof_edge}"/><rect x="15" y="-4" width="52" height="5" fill="{step}"/><rect x="9" y="0" width="64" height="5" rx="1" fill="{step_low}"/>"#,
            brass = self.lit(0xe0b35a),
            step = self.lit(0xa7a3ab),
            step_low = self.lit(0x918d97),
        ));
        if snow {
            self.add(format_args!(
                r#"<path d="M10 -90 Q14 -103 24 -102 Q40 -106 58 -102 Q69 -102 72 -90 Q41 -95 10 -90Z" fill="{white}"/>"#
            ));
            // A wreath for the season.
            self.add(format_args!(
                r#"<circle cx="41" cy="-58" r="8" fill="none" stroke="{green}" stroke-width="4.6"/><circle cx="35" cy="-53" r="1.2" fill="{berry}"/><circle cx="47" cy="-62" r="1.2" fill="{berry}"/><circle cx="37" cy="-64" r="1.2" fill="{berry}"/><path d="M41 -50 l-5 6 l5 -2 l5 2Z" fill="{berry}"/>"#,
                green = self.lit(0x2f6b45),
                berry = self.lit(0xd8443c),
            ));
        }
        self.svg.push_str("</g>");
    }

    fn foreground(&mut self) {
        let Frame { width, height, .. } = self.frame;
        let scale = self.scale();
        let ground = self.ground();
        let door = width * self.frame.house_at - self.frame.house_width / 2.0 + 41.0 * scale;
        let path = if self.sky.snow { self.lit(0xb7c6e2) } else { self.lit(0xcbb894) };
        let deep = height - ground;
        self.add(format_args!(
            r#"<path d="M{a:.1} {top:.1} C{b:.1} {y1:.1} {c:.1} {y2:.1} {d:.1} {height} L{e:.1} {height} C{f:.1} {y2:.1} {g:.1} {y1:.1} {h:.1} {top:.1}Z" fill="{path}" opacity=".75"/>"#,
            a = door - 27.0 * scale,
            h = door + 27.0 * scale,
            top = ground + 5.0 * scale,
            y1 = ground + deep * 0.35,
            y2 = ground + deep * 0.55,
            b = door - 34.0 * scale,
            c = door + 6.0 * scale,
            d = door - 58.0 * scale,
            e = door + 62.0 * scale,
            f = door + 92.0 * scale,
            g = door + 22.0 * scale,
        ));

        // A soft bank in front to frame the picture.
        let bank = self.ground_color(0.0).mix(self.lit(0x8fa5cf), if self.sky.snow { 0.28 } else { 0.0 });
        self.add(format_args!(
            r#"<path d="M0 {l:.1} C{x1:.1} {l2:.1} {x2:.1} {height} {x3:.1} {height} L0 {height}Z M{width} {r:.1} C{x4:.1} {r2:.1} {x5:.1} {height} {x6:.1} {height} L{width} {height}Z" fill="{bank}"/>"#,
            l = height - deep * 0.55,
            l2 = height - deep * 0.6,
            r = height - deep * 0.4,
            r2 = height - deep * 0.46,
            x1 = width * 0.16,
            x2 = width * 0.22,
            x3 = width * 0.36,
            x4 = width * 0.86,
            x5 = width * 0.8,
            x6 = width * 0.68,
        ));
        if deep > 90.0 * scale {
            self.fir(width * 0.045, height - deep * 0.36, 210.0 * scale);
            self.fir(width * 0.965, height - deep * 0.22, 170.0 * scale);
        }
        if self.sky.snow {
            let flakes = (width * height / 9000.0) as u32;
            for i in 0..flakes {
                self.add(format_args!(
                    r##"<circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="#ffffff" opacity="{:.2}"/>"##,
                    random(i, 41) * width,
                    random(i, 42) * height,
                    (0.7 + 1.6 * random(i, 43).powi(2)) * scale.clamp(0.7, 1.2),
                    0.25 + 0.5 * random(i, 44),
                ));
            }
        }
    }

    fn lights(mut self) -> String {
        // In daylight a lamp is something you notice. At night it fills the garden.
        let strength = 0.25 + 0.75 * self.sky.darkness();
        self.add(format_args!(
            r##"<defs>
<linearGradient id="lamp" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff1c4"/><stop offset=".6" stop-color="#ffcf73"/><stop offset="1" stop-color="#ffb04a"/></linearGradient>
<radialGradient id="warm"><stop offset="0" stop-color="#ffcf7a" stop-opacity=".75"/><stop offset=".4" stop-color="#ffb65a" stop-opacity=".28"/><stop offset="1" stop-color="#ffa53f" stop-opacity="0"/></radialGradient>
<linearGradient id="spill" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ffd58a" stop-opacity=".62"/><stop offset="1" stop-color="#ffb65a" stop-opacity="0"/></linearGradient>
<filter id="wide" x="-60%" y="-60%" width="220%" height="220%"><feGaussianBlur stdDeviation="3.5"/></filter>
</defs>"##
        ));
        self.open_house();
        let trim = self.lit(0xfbf5ea).mix(hex(0xffe2a8), 0.45);
        self.add(format_args!(
            r#"<g opacity="{strength:.2}"><ellipse cx="150" cy="-60" rx="330" ry="180" fill="url(#warm)" opacity=".55"/><g fill="url(#spill)" filter="url(#wide)"><path d="M80 3 L150 3 L176 74 L66 74Z"/><path d="M200 3 L244 3 L262 56 L196 56Z"/><path d="M272 3 L316 3 L342 56 L276 56Z"/><path d="M20 5 L62 5 L74 60 L10 60Z" opacity=".7"/></g></g>"#
        ));
        for window in WINDOWS {
            let Window { x, y, width, height, .. } = window;
            self.add(format_args!(
                r#"<ellipse cx="{:.1}" cy="{:.1}" rx="{:.1}" ry="{:.1}" fill="url(#warm)" opacity="{strength:.2}"/>"#,
                x + width / 2.0,
                y + height / 2.0,
                width * 1.25,
                height * 1.15,
            ));
            self.add(format_args!("{}", window.draw("url(#lamp)", &trim.to_string(), 1.0)));
        }
        // Curtains, a plant and a table lamp: somebody lives here.
        self.svg.push_str(
            r##"<path d="M80 -86 h13 q-2 28 -13 40Z M148 -86 h-13 q2 28 13 40Z" fill="#fff8e6" opacity=".55"/><path d="M106 -30 v-13 M101 -43 l3.500 -9 h9 l3.500 9Z" stroke="#b9702a" stroke-width="1.500" fill="#fff6d8"/><path d="M286 -34 q-7 -10 -3 -17 q4 6 3 17 q1 -14 8 -16 q0 9 -8 16Z" fill="#5f7a3c" opacity=".8"/>"##,
        );
        self.add(format_args!(
            r##"<rect x="31" y="-72" width="20" height="28" rx="1" fill="url(#lamp)" opacity=".92"/><path d="M41 -72 v28 M31 -58 h20" stroke="{trim}" stroke-width="1.600"/><circle cx="68.500" cy="-65" r="24" fill="url(#warm)" opacity="{strength:.2}"/><rect x="66.500" y="-69" width="4" height="7" rx="1" fill="#fff3cf"/>"##
        ));
        if self.sky.snow {
            self.add(format_args!(
                r##"<circle cx="41" cy="-58" r="8" fill="none" stroke="{green}" stroke-width="4.600"/><circle cx="35" cy="-53" r="1.200" fill="#e2574a"/><circle cx="47" cy="-62" r="1.200" fill="#e2574a"/><circle cx="37" cy="-64" r="1.200" fill="#e2574a"/>"##,
                green = self.lit(0x2f6b45).mix(hex(0x6b5a2a), 0.35),
            ));
        }
        self.svg.push_str("</g></svg>");
        self.svg
    }
}

const HOUSE_WIDTH: f64 = 364.0;

#[derive(Clone, Copy)]
struct Window {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    columns: u32,
    rows: u32,
}

const WINDOWS: [Window; 4] = [
    Window { x: 80.0, y: -88.0, width: 68.0, height: 58.0, columns: 3, rows: 2 },
    Window { x: 66.0, y: -172.0, width: 40.0, height: 40.0, columns: 2, rows: 2 },
    Window { x: 200.0, y: -76.0, width: 42.0, height: 44.0, columns: 2, rows: 2 },
    Window { x: 274.0, y: -76.0, width: 42.0, height: 44.0, columns: 2, rows: 2 },
];

impl Window {
    fn draw(&self, glass: &str, trim: &str, opacity: f64) -> String {
        let Self { x, y, width, height, columns, rows } = *self;
        let mut bars = String::new();
        for i in 1..columns {
            let _ = write!(bars, "M{:.1} {y:.1} v{height:.1} ", x + width * f64::from(i) / f64::from(columns));
        }
        for i in 1..rows {
            let _ = write!(bars, "M{x:.1} {:.1} h{width:.1} ", y + height * f64::from(i) / f64::from(rows));
        }
        format!(
            r#"<g opacity="{opacity}"><rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{trim}"/><rect x="{x:.1}" y="{y:.1}" width="{width:.1}" height="{height:.1}" fill="{glass}"/><path d="{bars}" stroke="{trim}" stroke-width="2.2" fill="none"/></g>"#,
            x - 4.0,
            y - 4.0,
            width + 8.0,
            height + 8.0,
        )
    }
}

fn boarding(from: u32, to: u32, top: i32) -> String {
    (from..to).step_by(11).fold(String::new(), |mut path, x| {
        let _ = write!(path, "M{x} {top} V0 ");
        path
    })
}

fn gable_boarding() -> String {
    (15..165).step_by(11).fold(String::new(), |mut path, x| {
        let top = -130.0 - (86.0 - (f64::from(x) - 86.0).abs()) * 84.0 / 86.0;
        let _ = write!(path, "M{x} {top:.1} V0 ");
        path
    })
}

/// A line of hills from the left edge to the right, `high` above the shore on average.
fn ridge(width: f64, shore: f64, high: f64, vary: f64, seed: u32, jagged: bool) -> String {
    let phase = |i| random(seed, i) * std::f64::consts::TAU;
    let long = vary * 6.5;
    let mut path = format!("M0 {:.1} ", shore + 2.0);
    let step = if jagged { vary * 0.28 } else { vary * 0.7 };
    let mut x = 0.0;
    let mut i = 0;
    while x < width + step {
        let mut y = (x / long + phase(1)).sin() * 0.6 + (x / long * 2.3 + phase(2)).sin() * 0.4;
        if jagged {
            y += ((x / long * 5.1 + phase(3)).sin().abs() - 0.5) * 0.55 + (random(i, seed) - 0.5) * 0.2;
        }
        let _ = write!(path, "L{x:.1} {:.1} ", shore - high * 0.62 - vary * y);
        x += step;
        i += 1;
    }
    let _ = write!(path, "L{width} {:.1}Z", shore + 2.0);
    path
}

/// Top and bottom of each layer of branches as a share of the height, and how far it reaches.
const TREE_TIERS: [(f64, f64, f64); 4] = [(0.0, 0.34, 0.46), (0.2, 0.58, 0.68), (0.42, 0.8, 0.86), (0.62, 1.0, 1.0)];

fn tree(x: f64, y: f64, tall: f64, spread: f64) -> String {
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

/// The same number between 0 and 1 for the same input, so the stars stay where they are.
fn random(index: u32, salt: u32) -> f64 {
    let mut n = u64::from(index) << 32 | u64::from(salt);
    n = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (n ^ (n >> 31)) as f64 / u64::MAX as f64
}
