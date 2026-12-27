//! Cropping, turning and straightening a photo, as far as it doesn't matter what draws it.
//!
//! A side is -1 for the left or the top one, 1 for the right or the bottom one, and 0 for neither.

use hub_protocol::{Crop, Edit, MOST_TILT};

/// Less than that cannot be cropped by hand.
const LEAST: f32 = 0.05;

/// What a crop can keep to, as its width by its height.
pub const SHAPES: [(&str, Option<f32>); 6] = [
    ("Freeform", None),
    // Whatever the photo has.
    ("Original", Some(0.)),
    ("Square", Some(1.)),
    ("4:3", Some(4. / 3.)),
    ("3:2", Some(3. / 2.)),
    ("16:9", Some(16. / 9.)),
];

/// The width by the height that the frame has to keep, in shares of the photo. `shape` is one of [`SHAPES`], and
/// `aspect` the width by the height of the whole photo as it is turned now.
pub fn kept(shape: Option<f32>, aspect: f32) -> Option<f32> {
    let wanted = match shape? {
        0. => aspect,
        // They lie or stand like the photo.
        shape if aspect < 1. => 1. / shape,
        shape => shape,
    };
    Some(wanted / aspect)
}

/// The frame with another shape: as much as possible around the same middle.
pub fn reshaped(old: Crop, kept: f32) -> Crop {
    let (width, height) = if kept > 1. { (1., 1. / kept) } else { (kept, 1.) };
    let share = (old.width / width).max(old.height / height).min(1.);
    let (width, height) = (width * share, height * share);
    let x = (old.x + (old.width - width) / 2.).clamp(0., 1. - width);
    let y = (old.y + (old.height - height) / 2.).clamp(0., 1. - height);
    Crop { x, y, width, height }
}

/// A quarter to the right. The frame turns with the photo, and what was tilted stays as straight as it was.
pub fn turned(edit: Edit) -> Edit {
    let Crop { x, y, width, height } = edit.crop;
    let crop = Crop { x: (1. - y - height).max(0.), y: x, width: height, height: width };
    Edit { turns: (edit.turns + 1) % 4, crop, ..edit }
}

/// Tenths of a degree are as much as anybody can see, and straight is easy to find.
pub fn steady(tilt: f32) -> f32 {
    let tilt = (tilt.clamp(-MOST_TILT, MOST_TILT) * 10.).round() / 10.;
    if tilt.abs() < 0.35 { 0. } else { tilt }
}

/// Which sides of a frame somebody takes at `at`, or its middle. The frame goes from its left and top to its right and
/// bottom, and can be taken from as far as `near` around its edge.
pub fn sides_at(at: (f32, f32), from: (f32, f32), to: (f32, f32), near: f32) -> Option<(i8, i8)> {
    let side = |at: f32, from: f32, to: f32| {
        // A small frame can be taken in the middle too.
        let reach = near.min((to - from) / 4.);
        match at {
            _ if at < from - near || at > to + near => None,
            _ if at < from + reach => Some(-1),
            _ if at > to - reach => Some(1),
            _ => Some(0),
        }
    };
    Some((side(at.0, from.0, to.0)?, side(at.1, from.1, to.1)?))
}

/// The frame after somebody pulled at one of its sides or corners. `shape` is its width by its height if it keeps that.
pub fn dragged(crop: Crop, (x, y): (i8, i8), by: (f32, f32), shape: Option<f32>) -> Crop {
    let Crop { x: left, y: top, width, height } = crop;
    if (x, y) == (0, 0) {
        return Crop { x: (left + by.0).clamp(0., 1. - width), y: (top + by.1).clamp(0., 1. - height), ..crop };
    }
    // How large it wants to be, and how large it can be with the other side where it is.
    let wish = |side: i8, by: f32, size: f32| size + by * f32::from(side);
    let most = |side: i8, from: f32, size: f32| match side {
        -1 => from + size,
        1 => 1. - from,
        // It grows on both sides.
        _ => 2. * (from + size / 2.).min(1. - from - size / 2.),
    };
    let (most_wide, most_high) = (most(x, left, width), most(y, top, height));
    let (mut wide, mut high) = (wish(x, by.0, width), wish(y, by.1, height));
    match shape {
        Some(shape) => {
            // The side that moved decides, and at a corner the one that moved further.
            let by_height = x == 0 || (y != 0 && (high / height - 1.).abs() > (wide / width - 1.).abs());
            let wanted = if by_height { high * shape } else { wide };
            let least = LEAST.max(LEAST * shape);
            let most = most_wide.min(most_high * shape);
            wide = wanted.clamp(least.min(most), most);
            high = wide / shape;
        }
        None => {
            wide = if x == 0 { width } else { wide.clamp(LEAST.min(most_wide), most_wide) };
            high = if y == 0 { height } else { high.clamp(LEAST.min(most_high), most_high) };
        }
    }
    let place = |side: i8, from: f32, before: f32, after: f32| match side {
        -1 => from + before - after,
        1 => from,
        _ => from + (before - after) / 2.,
    };
    Crop { x: place(x, left, width, wide).max(0.), y: place(y, top, height, high).max(0.), width: wide, height: high }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_stay_inside_and_keep_their_shape() {
        let crop = Crop { x: 0.2, y: 0.2, width: 0.4, height: 0.4 };
        for side in [(-1, -1), (0, -1), (1, 0), (1, 1), (-1, 1), (0, 0)] {
            for by in [(0.9, 0.9), (-0.9, 0.3), (0.05, -0.02), (-2., -2.)] {
                for shape in [None, Some(1.), Some(1.5), Some(0.4)] {
                    let start = shape.map_or(crop, |shape: f32| Crop {
                        height: 0.4 / shape.max(1.),
                        width: 0.4 * shape.min(1.),
                        ..crop
                    });
                    let new = dragged(start, side, by, shape);
                    let inside =
                        new.x >= 0. && new.y >= 0. && new.x + new.width <= 1.0001 && new.y + new.height <= 1.0001;
                    assert!(inside && new.width > 0.01 && new.height > 0.01, "{side:?} {by:?} {shape:?}: {new:?}");
                    if let Some(shape) = shape {
                        assert!(
                            (new.width / new.height / shape - 1.).abs() < 0.001,
                            "{side:?} {by:?} {shape}: {new:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_new_shape_stays_around_the_same_middle() {
        // A photo that lies, so a square is as high as the photo and two thirds as wide.
        let square = kept(Some(1.), 1.5).unwrap();
        let whole = reshaped(Crop::default(), square);
        assert!((whole.width - 2. / 3.).abs() < 1e-6 && whole.height == 1. && (whole.x - 1. / 6.).abs() < 1e-6);
        // It lies in a photo that lies, and stands in one that stands.
        assert_eq!(kept(Some(1.5), 1.5), Some(1.));
        assert_eq!(kept(Some(1.5), 1. / 1.5), Some(1.));
        assert_eq!(kept(None, 1.5), None);
    }

    #[test]
    fn four_quarters_are_nothing() {
        let edit = Edit { crop: Crop { x: 0.125, y: 0.25, width: 0.5, height: 0.25 }, ..Edit::default() };
        assert_eq!(turned(edit).crop, Crop { x: 0.5, y: 0.125, width: 0.25, height: 0.5 });
        assert_eq!((0..4).fold(edit, |edit, _| turned(edit)), edit);
        assert_eq!((steady(0.3), steady(1.26), steady(-90.)), (0., 1.3, -45.));
    }

    #[test]
    fn a_frame_is_taken_at_its_corners_and_sides() {
        let at = |x, y| sides_at((x, y), (100., 100.), (300., 200.), 18.);
        assert_eq!(at(95., 90.), Some((-1, -1)));
        assert_eq!(at(200., 210.), Some((0, 1)));
        assert_eq!(at(200., 150.), Some((0, 0)));
        assert_eq!(at(330., 150.), None);
    }
}
