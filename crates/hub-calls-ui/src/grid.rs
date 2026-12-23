//! Where everybody in a group sits.

use gpui_kit::{Bounds, Pixels, Size, point, px, size};

/// Faces do not look good in a space that is wider or higher than this.
const WIDEST: f32 = 16. / 9.;
const HIGHEST: f32 = 1.;
/// The least width of a face beside a screen.
const LEAST: Pixels = px(72.);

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

/// A shared screen and the faces beside it: to the right in a wide window, and above it in a high one. The more
/// there are, the smaller they get. Those who still do not fit can be heard. `top` is what the title needs, and `below` what the buttons do.
pub fn beside_screen(
    count: usize,
    view: Size<Pixels>,
    (top, below): (Pixels, Pixels),
    (edge, gap): (Pixels, Pixels),
) -> (Bounds<Pixels>, Vec<Bounds<Pixels>>) {
    if count == 0 {
        return (Bounds { origin: point(px(0.), px(0.)), size: view }, Vec::new());
    }
    let fits = |room: Pixels, each: Pixels| count.min(((room + gap) / (each + gap) + 0.001).floor().max(0.) as usize);
    if view.width > view.height * 1.15 {
        let wide = (view.width * 0.17).clamp(px(120.), px(240.));
        // As small as it takes for everybody to fit, but not smaller than a face that can be recognized.
        let room = view.height - top - below;
        let share = ((room + gap) / count as f32 - gap) * WIDEST;
        let wide = wide.min(share.max(LEAST));
        let each = size(wide, wide / WIDEST);
        let left = view.width - wide - edge;
        let screen = Bounds { origin: point(px(0.), px(0.)), size: size(left - gap, view.height) };
        let place = |turn| point(left, top + (each.height + gap) * turn as f32);
        let faces = 0..fits(room, each.height);
        return (screen, faces.map(|turn| Bounds { origin: place(turn), size: each }).collect());
    }
    let share = (view.width - edge * 2. + gap) / count as f32 - gap;
    let high = (view.height * 0.15).clamp(px(60.), px(130.)).min(share.max(LEAST) / WIDEST);
    let each = size(high * WIDEST, high);
    let many = fits(view.width - edge * 2., each.width);
    let left = (view.width - each.width * many as f32 - gap * many.saturating_sub(1) as f32) / 2.;
    let under = top + high + gap;
    let screen = Bounds { origin: point(px(0.), under), size: size(view.width, (view.height - under).max(px(1.))) };
    let place = |turn| point(left + (each.width + gap) * turn as f32, top);
    (screen, (0..many).map(|turn| Bounds { origin: place(turn), size: each }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_covers_a_screen() {
        for (wide, high) in [(1100., 700.), (560., 620.), (373., 413.), (3700., 700.), (900., 500.)] {
            for count in 0..=16 {
                let view = size(px(wide), px(high));
                let (screen, faces) = beside_screen(count, view, (px(50.), px(98.)), (px(16.), px(10.)));
                let area = |it: Size<Pixels>| it.width.as_f32() * it.height.as_f32();
                assert!(area(screen.size) > area(view) * 0.6);
                assert!(faces.len() >= count.min(4), "{wide} {high}: {} of {count}", faces.len());
                for (turn, face) in faces.iter().enumerate() {
                    assert!(!face.intersects(&screen), "{wide} {high} {count}");
                    assert!(face.right() <= view.width && face.bottom() <= view.height && face.left() >= px(0.));
                    assert!(faces[..turn].iter().all(|other| !other.intersects(face)));
                }
            }
        }
    }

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
