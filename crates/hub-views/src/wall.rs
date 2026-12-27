//! Where every photo goes. Draws nothing.

use std::ops::Range;

use hub_protocol::WallPhoto;
use jiff::{civil::Date, tz::TimeZone};

/// Between photos.
pub const GAP: f32 = 4.0;
const HEADING: f32 = 92.0;

/// A strip of the wall, from one edge to the other.
#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    pub top: f32,
    pub height: f32,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// The first day of a month, and which photos are from it.
    Month(Date, Range<usize>),
    Photos(Vec<Cell>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// Which photo.
    pub index: usize,
    pub left: f32,
    pub width: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wall {
    pub strips: Vec<Strip>,
    pub height: f32,
}

impl Wall {
    /// Puts photos side by side so that every row fills the width and no photo is cut. Rows are about `row` high.
    /// With `months`, each month starts on a line of its own.
    pub fn new(photos: &[WallPhoto], width: f32, row: f32, months: bool, zone: &TimeZone) -> Self {
        let mut wall = Self::default();
        if !months {
            wall.fill(photos, 0, width, row);
            return wall;
        }
        let month = |photo: &WallPhoto| photo.taken_at.to_zoned_datetime(zone.clone()).date().first_of_month();
        let mut first = 0;
        while first < photos.len() {
            let this = month(&photos[first]);
            let count = photos[first..].iter().take_while(|photo| month(photo) == this).count();
            wall.add(HEADING, What::Month(this, first..first + count));
            wall.fill(&photos[first..first + count], first, width, row);
            first += count;
        }
        wall
    }

    fn add(&mut self, height: f32, what: What) {
        self.strips.push(Strip { top: self.height, height, what });
        self.height += height;
    }

    fn fill(&mut self, photos: &[WallPhoto], first: usize, width: f32, row: f32) {
        let mut start = 0;
        while start < photos.len() {
            let mut shapes = 0.0;
            let mut end = start;
            // One more as long as that brings the row closer to the wanted height.
            while end < photos.len() {
                let more = shapes + shape(&photos[end]);
                let height = |shapes: f32, count: usize| (width - GAP * (count - 1) as f32) / shapes;
                if end > start {
                    let (now, then) = (height(shapes, end - start), height(more, end - start + 1));
                    if now <= row || (then < row && (row / then) > (now / row)) {
                        break;
                    }
                }
                shapes = more;
                end += 1;
            }
            let gaps = GAP * (end - start - 1) as f32;
            // The last row stays as it is instead of growing to twice the size.
            let height = ((width - gaps) / shapes).min(if end == photos.len() { row * 1.15 } else { row * 1.8 });
            let mut left = 0.0;
            let cells = (start..end)
                .map(|n| {
                    let cell = Cell { index: first + n, left, width: height * shape(&photos[n]) };
                    left += cell.width + GAP;
                    cell
                })
                .collect();
            self.add(height + GAP, What::Photos(cells));
            start = end;
        }
    }

    /// The strips between two heights.
    pub fn between(&self, top: f32, bottom: f32) -> &[Strip] {
        let first = self.strips.partition_point(|strip| strip.top + strip.height < top);
        let last = self.strips.partition_point(|strip| strip.top <= bottom);
        &self.strips[first.min(last)..last]
    }

    /// The photos that an area touches, from its upper left to its lower right corner.
    pub fn touched(&self, (left, top): (f32, f32), (right, bottom): (f32, f32)) -> impl Iterator<Item = usize> {
        let strips = self.between(top, bottom).iter().filter(move |strip| strip.top + strip.height - GAP >= top);
        let cells = strips.flat_map(|strip| match &strip.what {
            What::Photos(cells) => cells.as_slice(),
            What::Month(..) => &[],
        });
        cells.filter(move |cell| cell.left <= right && cell.left + cell.width >= left).map(|cell| cell.index)
    }

    /// Where a photo is: left, top, width and height.
    pub fn find(&self, index: usize) -> Option<(f32, f32, f32, f32)> {
        self.strips.iter().find_map(|strip| {
            let What::Photos(cells) = &strip.what else { return None };
            let cell = cells.iter().find(|cell| cell.index == index)?;
            Some((cell.left, strip.top, cell.width, strip.height - GAP))
        })
    }

    /// The photo above (`way` is negative) or below another one: the one that is closest to it in the next row, or in the
    /// row that is at least so far away. None if there are no more rows.
    pub fn beyond(&self, index: usize, way: f32) -> Option<usize> {
        let (left, top, width, height) = self.find(index)?;
        let middle = left + width / 2.;
        let closest = |strip: &Strip| match &strip.what {
            What::Photos(cells) => {
                let away = |cell: &Cell| (cell.left + cell.width / 2. - middle).abs();
                cells.iter().min_by(|a, b| away(a).total_cmp(&away(b))).map(|cell| cell.index)
            }
            What::Month(..) => None,
        };
        let there = top + height / 2. + way;
        if way < 0. {
            let above = |strip: &&Strip| strip.top < top && strip.top <= there;
            self.strips.iter().rev().filter(above).find_map(closest)
        } else {
            let below = |strip: &&Strip| strip.top > top && strip.top + strip.height >= there;
            self.strips.iter().filter(below).find_map(closest)
        }
    }

    /// The month at some height.
    pub fn month_at(&self, y: f32) -> Option<Date> {
        let end = self.strips.partition_point(|strip| strip.top <= y).max(1).min(self.strips.len());
        self.strips[..end].iter().rev().find_map(|strip| match strip.what {
            What::Month(month, _) => Some(month),
            What::Photos(_) => None,
        })
    }
}

/// Width divided by height, within reason. A panorama would otherwise be a thin line.
fn shape(photo: &WallPhoto) -> f32 {
    match (photo.width, photo.height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => (width as f32 / height as f32).clamp(0.5, 2.6),
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::Audience;
    use uuid::Uuid;

    use super::*;

    fn photo(taken: &str, width: u32, height: u32) -> WallPhoto {
        WallPhoto {
            id: Uuid::from_u128(1),
            space: Audience::Home,
            video: false,
            seconds: None,
            width: Some(width),
            height: Some(height),
            taken_at: taken.parse().unwrap(),
            glimpse: None,
            moves: false,
            alike: 0,
            away: false,
            within: None,
            focus: None,
        }
    }

    #[test]
    fn rows_fill_the_width() {
        let shapes = [(4, 3), (3, 4), (16, 9), (1, 1), (3, 2), (2, 3), (4, 3), (4, 3), (9, 16), (3, 2), (3, 2)];
        let photos: Vec<WallPhoto> = shapes.iter().map(|(w, h)| photo("2026-08-01T10:00:00Z", *w, *h)).collect();
        let wall = Wall::new(&photos, 1000.0, 200.0, false, &TimeZone::UTC);
        let mut seen = Vec::new();
        for (n, strip) in wall.strips.iter().enumerate() {
            let What::Photos(cells) = &strip.what else { panic!("no headings were asked for") };
            seen.extend(cells.iter().map(|cell| cell.index));
            let last = cells.last().unwrap();
            assert!(last.left + last.width < 1000.1);
            if n + 1 < wall.strips.len() {
                assert!((last.left + last.width - 1000.0).abs() < 0.1);
                assert!((120.0..320.0).contains(&strip.height), "{}", strip.height);
            }
        }
        assert_eq!(seen, (0..photos.len()).collect::<Vec<_>>());
        let (left, top, width, height) = wall.find(4).unwrap();
        assert!((width / height - 1.5).abs() < 0.01 && left >= 0.0 && top >= 0.0);
        // Every step down ends in the next row, near where it began, and the way up leads back.
        let (mut at, mut rows) = (0, 1);
        while let Some(next) = wall.beyond(at, 1.0) {
            assert!(wall.find(next).unwrap().1 > wall.find(at).unwrap().1);
            (at, rows) = (next, rows + 1);
        }
        assert_eq!(rows, wall.strips.len());
        assert_eq!(wall.beyond(at, -5000.0), None);
        assert_eq!(std::iter::successors(Some(at), |at| wall.beyond(*at, -1.0)).count(), rows);
        // A frame within one photo, one over everything, and one in the gap after a photo.
        let touched = |a, b| wall.touched(a, b).collect::<Vec<_>>();
        assert_eq!(touched((left + 1.0, top + 1.0), (left + 2.0, top + 2.0)), [4]);
        assert_eq!(touched((-50.0, -50.0), (2000.0, 9000.0)), seen);
        assert!(touched((0.0, top + height + 1.0), (1000.0, top + height + 2.0)).is_empty());
    }

    #[test]
    fn months_start_on_their_own_line() {
        let photos = ["2026-08-02T10:00:00Z", "2026-08-01T10:00:00Z", "2026-07-31T23:30:00Z", "2025-07-01T10:00:00Z"]
            .map(|taken| photo(taken, 4, 3));
        let oslo = TimeZone::get("Europe/Oslo").unwrap();
        let wall = Wall::new(&photos, 1000.0, 200.0, true, &oslo);
        let months: Vec<_> = wall
            .strips
            .iter()
            .filter_map(|strip| match &strip.what {
                What::Month(month, photos) => Some((month.to_string(), photos.len())),
                What::Photos(_) => None,
            })
            .collect();
        // The third one was taken after midnight in Oslo.
        assert_eq!(months, [("2026-08-01".into(), 3), ("2025-07-01".into(), 1)]);
        assert_eq!(wall.month_at(0.0).unwrap().to_string(), "2026-08-01");
        assert_eq!(wall.month_at(wall.height).unwrap().to_string(), "2025-07-01");
        assert_eq!(wall.between(0.0, 50.0).len(), 1);
    }

    #[test]
    fn nothing_to_show() {
        let wall = Wall::new(&[], 1000.0, 200.0, true, &TimeZone::UTC);
        assert_eq!((wall.height, wall.month_at(10.0)), (0.0, None));
        assert!(wall.between(0.0, 100.0).is_empty());
    }
}
