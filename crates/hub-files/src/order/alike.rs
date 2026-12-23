//! Photos that show nearly the same, because somebody pressed the button ten times to get one good one.

use hub_vision::Vector;
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

/// Nobody poses for longer than this without a photo in between.
pub const PAUSE: SignedDuration = SignedDuration::from_secs(45);

pub struct Shot {
    pub item: Uuid,
    pub at: Timestamp,
    pub vector: Vector,
    /// How good it is.
    pub score: f32,
    /// The best one of the photos it already belongs to.
    pub stack: Option<Uuid>,
}

/// The photos that are alike, and the best of each group first. `shots` must be from one person and in the order in
/// which they were taken. Each shot belongs to one group at most.
pub fn groups(shots: &[Shot], same: f32) -> Vec<Vec<&Shot>> {
    let mut groups: Vec<Vec<&Shot>> = Vec::new();
    for shot in shots {
        // Compared with all of them, or a slow turn of the camera would end at something else entirely.
        let fits = |group: &&mut Vec<&Shot>| {
            let last = group.last().expect("no group is empty");
            shot.at.duration_since(last.at) <= PAUSE
                && group.iter().all(|other| other.vector.similarity(&shot.vector) >= same)
        };
        // Older groups are over by then.
        match groups.iter_mut().rev().take(4).find(fits) {
            Some(group) => group.push(shot),
            None => groups.push(vec![shot]),
        }
    }
    groups.retain(|group| group.len() > 1);
    for group in &mut groups {
        // What was the best stays the best, or the wall would change while people look at it.
        let is_best = |shot: &Shot| shot.stack == Some(shot.item);
        group.sort_by(|a, b| is_best(b).cmp(&is_best(a)).then(b.score.total_cmp(&a.score)));
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(n: u8, second: i64, shows: [f32; 3], score: f32) -> Shot {
        let (item, at) = (Uuid::from_u128(n.into()), Timestamp::from_second(1_700_000_000 + second).unwrap());
        Shot { item, at, vector: Vector::new(&shows), score, stack: None }
    }

    fn numbers(shots: &[Shot]) -> Vec<Vec<u128>> {
        groups(shots, 0.95).iter().map(|group| group.iter().map(|shot| shot.item.as_u128()).collect()).collect()
    }

    #[test]
    fn the_best_of_a_burst_comes_first() {
        let (dog, cat) = ([1., 0.1, 0.], [0.1, 1., 0.]);
        let mut shots = vec![
            shot(1, 0, dog, 0.2),
            shot(2, 2, dog, 0.8),
            // The other phone in the same second.
            shot(3, 3, cat, 0.9),
            shot(4, 5, dog, 0.5),
            // Much later it is another photo.
            shot(5, 600, dog, 0.9),
        ];
        assert_eq!(numbers(&shots), [[2, 4, 1]]);
        // Somebody has seen the first one as the best already.
        shots[0].stack = Some(shots[0].item);
        assert_eq!(numbers(&shots), [[1, 2, 4]]);
    }

    #[test]
    fn a_slow_turn_does_not_end_at_something_else() {
        let turn = (0..9).map(|n| {
            let angle = f32::from(n) * 0.2;
            shot(n, i64::from(n), [angle.cos(), angle.sin(), 0.], 0.)
        });
        assert!(numbers(&turn.collect::<Vec<_>>()).iter().all(|group| group.len() <= 2));
    }
}
