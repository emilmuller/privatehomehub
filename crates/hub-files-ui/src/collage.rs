//! Photos that fill a frame of a given size together, such as what is free in a day of the calendar.

/// Between one photo and the next.
const GAP: f32 = 3.;
/// More of them would be too small to be looked at.
const MOST: usize = 6;
/// Of a photo that does not go with the frame, at least this share stays in view. Rather than less, the frame is not
/// filled to its end.
const IN_VIEW: f32 = 0.55;

/// Where one of the photos goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    /// Which of the photos it is.
    pub index: usize,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// How much of the frame has to be filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// All of it, because something else stands on the photos.
    All,
    /// All of the height. The width may be too much for the photos there are.
    Height,
}

/// Chooses how many of the photos are shown and how they are put together, so that as little as possible is cut off and
/// none of them is tiny. `shapes` says how wide each is compared to its height, with the best one first.
pub fn arrange(shapes: &[f32], width: f32, height: f32, fill: Fill) -> Vec<Tile> {
    if width <= 0. || height <= 0. {
        return Vec::new();
    }
    // Nobody can see much in a panorama that is a few pixels high.
    let shapes: Vec<f32> = shapes.iter().take(MOST).map(|shape| shape.clamp(0.5, 2.2)).collect();
    let least = (height * 0.28).clamp(24., 96.).min(height);
    let possible = (1..=shapes.len()).flat_map(together).filter_map(|part| {
        let shape = part.shape(&shapes);
        let frame = width / height;
        let used = if fill == Fill::All { frame } else { frame.min(shape / IN_VIEW) };
        let mut tiles = Vec::new();
        part.place(&shapes, (0., 0., used * height, height), &mut tiles);
        let is_tiny = |tile: &Tile| tile.width.min(tile.height) < least;
        if tiles.len() > 1 && tiles.iter().any(is_tiny) {
            return None;
        }
        let in_view = (shape / used).min(used / shape);
        let first = tiles.iter().find(|tile| tile.index == 0).map_or(0., |tile| tile.width * tile.height);
        // The best photo is the largest, and there is more to see in several. The second and third say most about a day.
        let several = 1. - 1. / tiles.len() as f32;
        let score = in_view + 0.4 * used / frame + 0.15 * first / (width * height) + 0.5 * several;
        Some((score, tiles))
    });
    possible.max_by(|(one, _), (other, _)| one.total_cmp(other)).map(|(_, tiles)| tiles).unwrap_or_default()
}

/// Photos beside each other and on top of each other.
#[derive(Debug, Clone)]
enum Part {
    One(usize),
    Row(Vec<Part>),
    Column(Vec<Part>),
}

/// The ways in which the first so many photos go together.
fn together(count: usize) -> Vec<Part> {
    let some = |from: usize, to: usize| (from..to).map(Part::One).collect::<Vec<_>>();
    if count < 2 {
        return some(0, count);
    }
    let mut all = vec![Part::Row(some(0, count)), Part::Column(some(0, count))];
    // One side with the first of them, and the others on the other side.
    for first in 1..count {
        if count - first > 1 {
            all.push(Part::Row(vec![Part::Column(some(0, first)), Part::Column(some(first, count))]));
            all.push(Part::Column(vec![Part::Row(some(0, first)), Part::Row(some(first, count))]));
        }
        if count - first > 3 {
            let middle = first + (count - first) / 2;
            let rows = vec![Part::Row(some(first, middle)), Part::Row(some(middle, count))];
            all.push(Part::Row(vec![Part::Column(some(0, first)), Part::Column(rows)]));
            let columns = vec![Part::Column(some(first, middle)), Part::Column(some(middle, count))];
            all.push(Part::Column(vec![Part::Row(some(0, first)), Part::Row(columns)]));
        }
    }
    all
}

impl Part {
    /// How wide it is compared to its height when nothing is cut off.
    fn shape(&self, shapes: &[f32]) -> f32 {
        match self {
            Self::One(index) => shapes[*index],
            Self::Row(parts) => parts.iter().map(|part| part.shape(shapes)).sum(),
            Self::Column(parts) => 1. / parts.iter().map(|part| 1. / part.shape(shapes)).sum::<f32>(),
        }
    }

    /// Everybody gives up the same share when the frame has another shape.
    fn place(&self, shapes: &[f32], (left, top, width, height): (f32, f32, f32, f32), tiles: &mut Vec<Tile>) {
        match self {
            Self::One(index) => tiles.push(Tile { index: *index, left, top, width, height }),
            Self::Row(parts) => {
                let all = width - GAP * (parts.len() - 1) as f32;
                let mut left = left;
                for part in parts {
                    let width = all * part.shape(shapes) / self.shape(shapes);
                    part.place(shapes, (left, top, width, height), tiles);
                    left += width + GAP;
                }
            }
            Self::Column(parts) => {
                let all = height - GAP * (parts.len() - 1) as f32;
                let mut top = top;
                for part in parts {
                    let height = all * self.shape(shapes) / part.shape(shapes);
                    part.place(shapes, (left, top, width, height), tiles);
                    top += height + GAP;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f32 = 1.5;
    const HIGH: f32 = 0.75;

    fn count(shapes: &[f32], width: f32, height: f32) -> usize {
        arrange(shapes, width, height, Fill::Height).len()
    }

    #[test]
    fn as_many_as_go_well_with_the_room() {
        // A day on a large screen, below a few events.
        assert_eq!(count(&[WIDE], 310., 160.), 1);
        assert!(count(&[WIDE; 6], 310., 160.) >= 3);
        // One large and two small ones say more than one alone.
        assert_eq!(count(&[WIDE, WIDE, 1.78], 282., 197.), 3);
        // On a small one there is a strip at most.
        assert_eq!(count(&[WIDE; 6], 110., 40.), 2);
        assert_eq!(count(&[HIGH, WIDE], 110., 48.), 2);
        assert_eq!(count(&[], 310., 160.), 0);
    }

    #[test]
    fn a_portrait_is_not_cut_to_a_strip() {
        let tiles = arrange(&[HIGH], 310., 160., Fill::Height);
        assert!(tiles[0].width < 230. && tiles[0].height == 160., "{tiles:?}");
        assert_eq!(arrange(&[HIGH], 310., 160., Fill::All)[0].width, 310.);
    }

    #[test]
    fn nothing_overlaps_or_leaves_the_frame() {
        let mixed = [WIDE, HIGH, 1., HIGH, WIDE, 2.];
        for (width, height) in [(310., 160.), (310., 250.), (130., 90.), (150., 36.), (90., 200.), (600., 120.)] {
            for count in 1..=mixed.len() {
                for fill in [Fill::All, Fill::Height] {
                    let tiles = arrange(&mixed[..count], width, height, fill);
                    assert!(!tiles.is_empty());
                    let mut area = 0.;
                    for (at, one) in tiles.iter().enumerate() {
                        assert!(one.left >= -0.01 && one.left + one.width <= width + 0.01, "{tiles:?}");
                        assert!(one.top >= -0.01 && one.top + one.height <= height + 0.01, "{tiles:?}");
                        area += one.width * one.height;
                        for other in &tiles[at + 1..] {
                            let beside = one.left + one.width <= other.left || other.left + other.width <= one.left;
                            let above = one.top + one.height <= other.top || other.top + other.height <= one.top;
                            assert!(beside || above, "{tiles:?}");
                        }
                    }
                    assert!(fill == Fill::Height || area > width * height * 0.85, "{tiles:?}");
                }
            }
        }
    }
}
