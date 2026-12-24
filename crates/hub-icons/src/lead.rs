//! Icons in another color than blue, for an app that somebody gave a theme.

use std::borrow::Cow;

/// The color that leads in the icons. A theme can give them another one than the usual blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Lead {
    /// In whole degrees and percents. Nobody sees less than that, and an icon that is painted already can be found by it.
    hue: u16,
    strength: u8,
}

/// The hue of the blue in the drawings. The lighter ones are a little greener and the darker ones a little redder, and they
/// keep that distance.
const BLUE: u16 = 254;
/// How colorful a color is that needs all the strength there is.
const STRONG: f32 = 0.13;

impl Default for Lead {
    fn default() -> Self {
        Self { hue: BLUE, strength: 100 }
    }
}

impl Lead {
    /// `hue` is in degrees as OKLCH has them: 30 is red, 90 yellow, 145 green and 254 our blue. `strength` goes from 0, which
    /// is grey, to 1, which is as colorful as our blue.
    pub fn new(hue: f32, strength: f32) -> Self {
        Self { hue: hue.rem_euclid(360.).round() as u16 % 360, strength: (strength.clamp(0., 1.) * 100.).round() as u8 }
    }

    /// The lead that goes with a color such as `#a5452f`. On something as large as an icon, yellow and what is close to it
    /// look like mustard, so those get a warm orange.
    pub fn like(color: &str) -> Option<Self> {
        let [_, a, b] = read(color)?;
        let hue = b.atan2(a).to_degrees().rem_euclid(360.);
        let hue = if (58. ..120.).contains(&hue) { 58. } else { hue };
        Some(Self::new(hue, (a.hypot(b) / STRONG).min(1.)))
    }

    /// The same color with this lead instead of blue. It looks as light as before, so everything stays as easy to see.
    pub(crate) fn of(self, color: &str) -> Cow<'_, str> {
        if self == Self::default() {
            return Cow::Borrowed(color);
        }
        let Some([lightness, a, b]) = read(color) else { return Cow::Borrowed(color) };
        let hue = b.atan2(a) + (f32::from(self.hue) - f32::from(BLUE)).to_radians();
        let with = |chroma: f32| to_rgb([lightness, chroma * hue.cos(), chroma * hue.sin()]);
        let mut chroma = a.hypot(b) * f32::from(self.strength) / 100.;
        // A screen cannot show every color as strong as blue. It gets as much as there is, and never another lightness.
        while chroma > 0.001 && with(chroma).iter().any(|part| !(-0.001..=1.001).contains(part)) {
            chroma *= 0.97;
        }
        let [r, g, b] = with(chroma).map(|part| (part.clamp(0., 1.) * 255.).round() as u8);
        Cow::Owned(format!("#{r:02x}{g:02x}{b:02x}"))
    }
}

/// A color like `#439cf0` in OKLab: how light it is, how red or green, and how yellow or blue.
/// <https://bottosson.github.io/posts/oklab/>
fn read(color: &str) -> Option<[f32; 3]> {
    let number = u32::from_str_radix(color.strip_prefix('#')?, 16).ok()?;
    let [_, r, g, b] = number.to_be_bytes().map(|part| {
        let part = f32::from(part) / 255.;
        if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    Some([
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ])
}

/// The way back. Parts below 0 or above 1 mean that no screen has that color.
fn to_rgb([lightness, a, b]: [f32; 3]) -> [f32; 3] {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(|part| if part <= 0.003_130_8 { part * 12.92 } else { 1.055 * part.powf(1. / 2.4) - 0.055 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_with_a_color() {
        let blue = Lead::like("#1f78d8").unwrap();
        assert!(blue.hue.abs_diff(BLUE) < 6 && blue.strength == 100, "{blue:?}");
        assert!(Lead::like("#868c97").unwrap().strength < 20);
        assert_eq!(Lead::like("#a07d45").unwrap().hue, 58);
        assert_eq!(Lead::like("mustard"), None);
    }

    #[test]
    fn turns_a_color_and_keeps_how_light_it_is() {
        let lightness = |color: &str| read(color).unwrap()[0];
        for color in ["#439cf0", "#1162c6", "#b5dcfd", "#133f84", "#93a1b5"] {
            assert_eq!(Lead::default().of(color), color);
            // Not quite our blue, so it goes all the way there and back.
            assert!(lightness(&Lead::new(255., 1.).of(color)) - lightness(color) < 0.01);
            for hue in (0..360).step_by(15) {
                let turned = Lead::new(hue as f32, 1.).of(color).into_owned();
                assert!((lightness(&turned) - lightness(color)).abs() < 0.01, "{color} at {hue} is {turned}");
            }
            let grey = Lead::new(30., 0.).of(color).into_owned();
            assert!(grey[1..3] == grey[3..5] && grey[3..5] == grey[5..7], "{color} becomes {grey}");
        }
        assert_eq!(Lead::new(-106., 1.), Lead::default());
        assert_eq!(Lead::new(359.9, 1.), Lead::new(0., 1.));
    }
}
