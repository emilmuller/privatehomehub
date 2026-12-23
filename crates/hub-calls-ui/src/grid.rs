//! Where everybody in a group sits.

use gpui_kit::{Bounds, Pixels, Size, point, px, size};

/// Faces do not look good in a space that is wider or higher than this.
const WIDEST: f32 = 16. / 9.;
const HIGHEST: f32 = 1.;

/// Places for `count` people, all of one size and as large as possible. The last row is in the middle.
pub fn grid(count: usize, space: Size<Pixels>, gap: Pixels) -> Vec<Bounds<Pixels>> {
    let tried = (1..=count).map(|columns| {
        let rows = count.div_ceil(columns);
        let wide = (space.width - gap * (columns - 1) as f32) / columns as f32;
        let high = (space.height - gap * (rows - 1) as f32) / rows as f32;
        let each = size(wide.min(high * WIDEST).max(px(1.)), high.min(wide / HIGHEST).max(px(1.)));
        (columns, rows, each)
    });
    let area = |each: Size<Pixels>| each.width.as_f32() * each.height.as_f32();
    let best = tried.max_by(|(.., one), (.., other)| area(*one).total_cmp(&area(*other)));
    let Some((columns, rows, each)) = best else { return Vec::new() };
    let all = |many: usize, one: Pixels| one * many as f32 + gap * (many - 1) as f32;
    let top = (space.height - all(rows, each.height)) / 2.;
    (0..count)
        .map(|turn| {
            let (row, column) = (turn / columns, turn % columns);
            let in_row = columns.min(count - row * columns);
            let left = (space.width - all(in_row, each.width)) / 2.;
            let origin = point(left + (each.width + gap) * column as f32, top + (each.height + gap) * row as f32);
            Bounds { origin, size: each }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_fits_and_nobody_is_on_top_of_somebody() {
        let space = size(px(1000.), px(560.));
        assert!(grid(0, space, px(10.)).is_empty());
        for count in 1..=16 {
            let places = grid(count, space, px(10.));
            assert_eq!(places.len(), count);
            for (turn, place) in places.iter().enumerate() {
                assert!(place.left() >= px(-0.1) && place.right() <= px(1000.1), "{count}: {place:?}");
                assert!(place.top() >= px(-0.1) && place.bottom() <= px(560.1), "{count}: {place:?}");
                assert!(places[..turn].iter().all(|other| !other.intersects(place)), "{count}");
            }
        }
        // Two sit next to each other, and four in a square.
        let two = grid(2, space, px(10.));
        assert_eq!(two[0].top(), two[1].top());
        let four = grid(4, space, px(10.));
        assert_eq!((four[0].left(), four[0].top()), (four[2].left(), four[1].top()));
    }
}
