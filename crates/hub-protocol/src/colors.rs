//! The colors of calendars.

use hub_colors::Hue;

/// All that somebody can pick from, as they are written down.
pub const COLORS: [&str; 13] = {
    let mut all = [""; 13];
    let mut at = 0;
    while at < all.len() {
        all[at] = Hue::ALL[at].hex();
        at += 1;
    }
    all
};

pub const BLUE: &str = Hue::Blue.hex();
pub const GRAY: &str = Hue::Gray.hex();

/// The one that is easiest to tell from those in use.
pub fn free<'a>(used: impl IntoIterator<Item = &'a str>) -> &'static str {
    let used: Vec<_> = used.into_iter().filter_map(read).collect();
    let bright = COLORS.into_iter().filter(|color| *color != GRAY).filter_map(|color| Some((color, read(color)?)));
    let bright: Vec<_> = bright.collect();
    if used.is_empty() {
        return BLUE;
    }
    let nearest = |one: &Rgb| {
        let near = bright.iter().min_by(|(_, a), (_, b)| apart(*a, *one).total_cmp(&apart(*b, *one)));
        near.map(|(color, _)| *color)
    };
    let taken: Vec<_> = used.iter().filter_map(nearest).collect();
    // How often it is there already, and how far it is from the closest of the others.
    let worth = |(color, at): &(&'static str, Rgb)| {
        let closest = used.iter().map(|other| apart(*at, *other)).fold(f64::MAX, f64::min);
        (taken.iter().filter(|other| *other == color).count(), -closest)
    };
    let best = bright.iter().map(|one| (worth(one), one.0));
    best.min_by(|((a, near), _), ((b, far), _)| a.cmp(b).then(near.total_cmp(far))).map_or(BLUE, |(_, color)| color)
}

type Rgb = [f64; 3];

fn read(color: &str) -> Option<Rgb> {
    let digits = u32::from_str_radix(color.strip_prefix('#')?, 16).ok()?;
    Some([16, 8, 0].map(|shift| f64::from(digits >> shift & 0xff)))
}

/// How different two look, after <https://www.compuphase.com/cmetric.htm>.
fn apart(a: Rgb, b: Rgb) -> f64 {
    let red = (a[0] + b[0]) / 2.;
    let [r, g, b] = [0, 1, 2].map(|at| (a[at] - b[at]).powi(2));
    ((2. + red / 256.) * r + 4. * g + (2. + (255. - red) / 256.) * b).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_calendar_gets_another_color() {
        assert_eq!(free([]), BLUE);
        let mut used = vec![BLUE, "#D9578C", "#E5534B"];
        for _ in 0..8 {
            let color = free(used.iter().copied());
            assert!(!used.contains(&color), "{color} twice in {used:?}");
            used.push(color);
        }
        // Close to one that is there is as good as taken.
        assert_ne!(free(["#0A8AFA"]), BLUE);
        assert!(COLORS.contains(&free(COLORS)));
        assert_eq!(free(["nonsense"]), BLUE);
    }
}
