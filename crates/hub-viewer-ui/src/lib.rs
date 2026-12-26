//! Looking at one thing after the other in a window of its own.
//!
//! - [`Looker`] shows pictures and pages that aren't among the photos, such as what came with an email or was sent in a
//!   chat. A [`Source`] says what there is and brings it.
//! - The rest is what this window and the one of the photos have in common, so that they look and feel the same: the dark
//!   [`room`], the [`Bar`] at the top, the [`strip`] of small pictures and the [`arrows`], how close somebody looks
//!   ([`Zoom`]), and what goes away on a whole [`Screen`].

mod look;
mod picture;
mod room;
mod screen;
mod zoom;

pub use look::{Content, Item, Look, Looker, Source, Work, looks_at};
pub use picture::{filling, framed, light_of};
pub use room::{Bar, NARROW, STRIP, arrows, between, faint, on_dark, room, strip, tool, top_shade};
pub use screen::{Fills, Screen};
pub use zoom::{NEAREST, Zoom};

/// Where to go on after what there is has changed: with the same one, or if it is gone with the next one that is left, or
/// else the one before. `None` if none of them is left.
pub fn go_on<T, K: PartialEq>(before: &[T], index: usize, now: &[T], id: impl Fn(&T) -> K) -> Option<usize> {
    let find = |one: &T| now.iter().position(|other| id(other) == id(one));
    before[index..].iter().find_map(find).or_else(|| before[..index].iter().rev().find_map(find))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_on_with_what_is_left() {
        let at = |index, now: &[i32]| go_on(&[1, 2, 3, 4], index, now, |it| *it);
        // New ones before it move it along.
        assert_eq!(at(1, &[8, 9, 1, 2, 3, 4]), Some(3));
        // When it is gone, the next one takes its place, and after the last one there is only the one before.
        assert_eq!(at(1, &[1, 3, 4]), Some(1));
        assert_eq!(at(3, &[1, 2, 3]), Some(2));
        assert_eq!(at(2, &[]), None);
    }
}
