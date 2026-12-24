//! The stars, and the figures that people see in them.

use std::sync::LazyLock;

use crate::Point;

/// All that people can see without help, the brightest first. Each has 8 bytes: right ascension, declination, magnitude
/// and colour index, of the year 2000.
pub const STARS: &[u8] = include_bytes!("../data/stars.bin");

static FIGURES: &str = include_str!("../data/figures.txt");

#[derive(Debug, Clone, Copy)]
pub struct Star {
    pub at: Point,
    /// The smaller, the brighter: −1.4 for Sirius, and 6 for what is hard to see.
    pub magnitude: f64,
    /// Blue ones are around 0, white ones at 0.3, and orange ones over 1.
    pub color: f64,
}

/// Some stars with lines between them, such as Orion.
#[derive(Debug)]
pub struct Figure {
    pub name: &'static str,
    /// Where the name goes.
    pub at: Point,
    /// Each goes from one star to the next.
    pub lines: Vec<Vec<Point>>,
}

#[derive(Debug)]
pub struct NamedStar {
    pub name: &'static str,
    pub at: Point,
}

/// Down to a magnitude, the brightest first.
pub fn stars(faintest: f64) -> impl Iterator<Item = Star> {
    let all = STARS.as_chunks::<8>().0.iter().map(|&[a, b, c, d, e, f, g, h]| {
        let signed = |low, high| f64::from(i16::from_le_bytes([low, high])) / f64::from(i16::MAX);
        let share = |low, high| f64::from(u16::from_le_bytes([low, high])) / f64::from(u16::MAX);
        let at = Point::new(signed(a, b) * 180., signed(c, d) * 90.);
        Star { at, magnitude: share(e, f) * 8. - 1.5, color: share(g, h) * 2.5 - 0.4 }
    });
    all.take_while(move |star| star.magnitude <= faintest)
}

pub fn figures() -> &'static [Figure] {
    static ALL: LazyLock<Vec<Figure>> = LazyLock::new(|| {
        let mut all: Vec<Figure> = vec![];
        for line in FIGURES.lines().filter(|line| !line.is_empty() && !line.starts_with(['#', 's'])) {
            if let Some(figure) = line.strip_prefix("figure ") {
                let (at, name) = point(figure);
                all.push(Figure { name, at, lines: vec![] });
            } else if let Some(figure) = all.last_mut() {
                figure.lines.push(line.split(", ").map(|at| point(at).0).collect());
            }
        }
        all
    });
    &ALL
}

/// The brightest ones, and the one that shows where north is.
pub fn named_stars() -> &'static [NamedStar] {
    static ALL: LazyLock<Vec<NamedStar>> = LazyLock::new(|| {
        let stars = FIGURES.lines().filter_map(|line| line.strip_prefix("star ")).map(point);
        stars.map(|(at, name)| NamedStar { name, at }).collect()
    });
    &ALL
}

/// Two numbers in degrees, and what comes after them.
fn point(line: &'static str) -> (Point, &'static str) {
    let mut parts = line.splitn(3, ' ');
    let mut degrees = || parts.next().and_then(|part| part.parse().ok()).expect("the figures begin with two numbers");
    let at = Point::new(degrees(), degrees());
    (at, parts.next().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalogue_can_be_read() {
        let brightest = stars(1.).next().unwrap();
        let sirius = named_stars().iter().find(|star| star.name == "Sirius").unwrap();
        assert!(brightest.at.apart(sirius.at).to_degrees() < 0.02 && brightest.magnitude < -1.4);
        assert!((400..600).contains(&stars(4.).count()));
        // The lines go from star to star. Mira in Cetus is one of them, and too faint most of the time.
        let is_star = |at: &&Point| stars(6.6).any(|star| star.at.apart(**at).to_degrees() < 0.1);
        let corners: Vec<_> = figures().iter().flat_map(|figure| figure.lines.iter().flatten()).collect();
        let missing = corners.iter().filter(|at| !is_star(at)).count();
        assert!(missing <= 2, "{missing} of {} corners are nowhere", corners.len());
        assert!(figures().iter().any(|figure| figure.name == "Orion" && figure.lines.len() > 2));
    }
}
