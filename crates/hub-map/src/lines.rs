//! Puts lines together that the tiles have cut apart.
//!
//! A street ends at the edge of every tile, and often at every crossing too. Its name needs all of it to have room.

use crate::read::EXTENT;

pub(crate) type Point = (f32, f32);
pub(crate) type Line = Vec<Point>;

#[cfg(feature = "draw")]
pub(crate) fn distance(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

#[cfg(feature = "draw")]
pub(crate) fn length(line: &[Point]) -> f32 {
    line.windows(2).map(|pair| distance(pair[0], pair[1])).sum()
}

/// The parts of a line within its tile. What goes beyond the edge is in the tile next to it as well.
pub(crate) fn within_tile(line: &[Point]) -> Vec<Line> {
    let mut parts: Vec<Line> = Vec::new();
    let mut is_open = false;
    for pair in line.windows(2) {
        let Some((from, to)) = cut(pair[0], pair[1]) else {
            is_open = false;
            continue;
        };
        match parts.last_mut() {
            Some(part) if is_open => part.push(to),
            _ => parts.push(vec![from, to]),
        }
        is_open = to == pair[1];
    }
    parts
}

/// The part of a straight line within the tile (Liang and Barsky).
fn cut(from: Point, to: Point) -> Option<(Point, Point)> {
    let (across, down) = (to.0 - from.0, to.1 - from.1);
    let (mut start, mut end) = (0f32, 1f32);
    for (by, room) in [(-across, from.0), (across, EXTENT - from.0), (-down, from.1), (down, EXTENT - from.1)] {
        if by == 0. {
            if room < 0. {
                return None;
            }
        } else if by < 0. {
            start = start.max(room / by);
        } else {
            end = end.min(room / by);
        }
    }
    let at = |part: f32| (from.0 + across * part, from.1 + down * part);
    let first = if start == 0. { from } else { at(start) };
    let last = if end == 1. { to } else { at(end) };
    (start < end).then_some((first, last))
}

#[cfg(feature = "draw")]
/// Joins lines where one ends and another one begins, in whichever direction they were drawn. Where several meet, it goes
/// on as straight as it can.
pub(crate) fn join(mut lines: Vec<Line>, near: f32) -> Vec<Line> {
    lines.retain(|line| line.len() > 1);
    let mut whole = Vec::new();
    while let Some(mut line) = lines.pop() {
        for _ in 0..2 {
            while let Some((next, is_turned)) = follower(&line, &lines, near) {
                let mut next = lines.swap_remove(next);
                if is_turned {
                    next.reverse();
                }
                line.extend(next.into_iter().skip(1));
            }
            // Then the same at its other end.
            line.reverse();
        }
        whole.push(line);
    }
    whole
}

#[cfg(feature = "draw")]
/// The line that goes on at the end of this one, and whether it has to be turned around for that.
fn follower(line: &[Point], others: &[Line], near: f32) -> Option<(usize, bool)> {
    let end = *line.last()?;
    let heading = |from: Point, to: Point| (to.1 - from.1).atan2(to.0 - from.0);
    let ahead = heading(line[line.len() - 2], end);
    let mut best: Option<(usize, bool, f32)> = None;
    for (index, other) in others.iter().enumerate() {
        let count = other.len();
        for (is_turned, first, second) in [(false, other[0], other[1]), (true, other[count - 1], other[count - 2])] {
            if distance(end, first) > near {
                continue;
            }
            let bend = (heading(first, second) - ahead).sin().atan2((heading(first, second) - ahead).cos()).abs();
            // Never back the way it came, which happens where the two sides of a street end.
            if bend < 1.6 && best.is_none_or(|(.., least)| bend < least) {
                best = Some((index, is_turned, bend));
            }
        }
    }
    best.map(|(index, is_turned, _)| (index, is_turned))
}

#[cfg(all(test, feature = "draw"))]
mod tests {
    use super::*;

    #[test]
    fn a_line_ends_at_the_edge_and_goes_on_behind_it() {
        let line = [(100., 100.), (5000., 100.), (5000., 300.), (100., 300.)];
        assert_eq!(within_tile(&line), [[(100., 100.), (4096., 100.)], [(4096., 300.), (100., 300.)]]);
        assert_eq!(within_tile(&line[1..3]), Vec::<Line>::new());
    }

    #[test]
    fn a_street_in_pieces_becomes_one() {
        let pieces = vec![
            vec![(20., 0.), (10., 0.)],
            vec![(0., 0.), (10., 0.)],
            vec![(10., 0.), (10., 10.)],
            vec![(20.2, 0.), (30., 1.)],
        ];
        let mut whole = join(pieces, 1.);
        whole.sort_by_key(Vec::len);
        assert_eq!(whole.len(), 2);
        assert!((length(&whole[1]) - 30.).abs() < 0.5);
    }
}
