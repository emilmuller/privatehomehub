//! Colors of lamps. Matter has two ways to say them, and the hub writes them like `#ffb46b`.

/// From red over green and blue, in degrees, and how strong the color is, from 0 to 1.
pub fn hex_of_hue(hue: f64, share: f64) -> String {
    let part = |shift: f64| {
        let place = (shift + hue / 60.).rem_euclid(6.);
        1. - share * place.min(4. - place).clamp(0., 1.)
    };
    hex([part(5.), part(3.), part(1.)])
}

/// The place in the chart of all colors that people can see (CIE 1931), as bright as it gets.
pub fn hex_of_xy(x: f64, y: f64) -> String {
    let y = y.max(1e-6);
    let (wide, high, deep) = (x / y, 1., (1. - x - y) / y);
    let linear = [
        3.2406 * wide - 1.5372 * high - 0.4986 * deep,
        -0.9689 * wide + 1.8758 * high + 0.0415 * deep,
        0.0557 * wide - 0.2040 * high + 1.0570 * deep,
    ];
    let brightest = linear.iter().copied().fold(1e-6, f64::max);
    hex(linear.map(|part| {
        let part = (part / brightest).clamp(0., 1.);
        if part <= 0.003_130_8 { part * 12.92 } else { 1.055 * part.powf(1. / 2.4) - 0.055 }
    }))
}

fn hex(parts: [f64; 3]) -> String {
    let [r, g, b] = parts.map(|part| (part.clamp(0., 1.) * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Each part from 0 to 1.
fn parts(hex: &str) -> Option<[f64; 3]> {
    let number = u32::from_str_radix(hex.strip_prefix('#')?, 16).ok()?;
    Some([number >> 16 & 255, number >> 8 & 255, number & 255].map(|part| f64::from(part) / 255.))
}

/// The other way around: hue in degrees and how strong it is.
pub fn hue_of(hex: &str) -> Option<(f64, f64)> {
    let [r, g, b] = parts(hex)?;
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    if range == 0. {
        return Some((0., 0.));
    }
    let hue = match () {
        () if most == r => (g - b) / range,
        () if most == g => 2. + (b - r) / range,
        () => 4. + (r - g) / range,
    };
    Some(((hue * 60.).rem_euclid(360.), range / most))
}

pub fn xy_of(hex: &str) -> Option<(f64, f64)> {
    let [r, g, b] =
        parts(hex)?.map(|part| if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) });
    let wide = 0.4124 * r + 0.3576 * g + 0.1805 * b;
    let high = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let deep = 0.0193 * r + 0.1192 * g + 0.9505 * b;
    let sum = wide + high + deep;
    // Black has no color. White is what a lamp can do instead.
    Some(if sum < 1e-6 { (0.3127, 0.329) } else { (wide / sum, high / sum) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_go_there_and_back() {
        for color in ["#ff0000", "#00ff00", "#0088ff", "#ffffff", "#ffb46b"] {
            let close = |other: &str| {
                let (one, other) = (parts(color).unwrap(), parts(other).unwrap());
                one.iter().zip(other).all(|(one, other)| (one - other).abs() < 0.02)
            };
            let (hue, share) = hue_of(color).unwrap();
            assert!(close(&hex_of_hue(hue, share)), "{color} by hue is {}", hex_of_hue(hue, share));
            let (x, y) = xy_of(color).unwrap();
            assert!(close(&hex_of_xy(x, y)), "{color} by place is {}", hex_of_xy(x, y));
        }
        assert_eq!((hue_of("red"), xy_of("#red")), (None, None));
    }
}
