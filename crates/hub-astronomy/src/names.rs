/// Something in a picture of the sky, and its name beside it. In the units of the picture, from the top and from the
/// middle between its sides.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub words: &'static str,
    pub x: f64,
    pub y: f64,
    /// What the picture is about always has its name.
    pub is_main: bool,
    /// How far the name is from the middle of the thing.
    pub gap: f64,
    /// On the left of it instead of the right.
    pub is_left: bool,
}

impl Named {
    pub fn new(words: &'static str, (x, y): (f64, f64)) -> Self {
        Self { words, x, y, is_main: false, gap: 9., is_left: false }
    }
}

/// Where in a picture there can be names.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    /// So far to each side from the middle.
    pub half: f64,
    /// How wide an average letter is.
    pub letter: f64,
    /// How much of the corner at the top right something else takes up.
    pub corner: f64,
}

impl Room {
    /// Finds a place for the names, so that none is on another. The bright things get theirs first, and what has no room
    /// for its name goes without one.
    pub fn arrange(&self, bright: Vec<Named>, faint: impl IntoIterator<Item = Named>) -> Vec<Named> {
        let places: Vec<_> = bright.iter().map(|named| (named.x, named.y)).collect();
        let (mut names, others): (Vec<_>, Vec<_>) = bright.into_iter().partition(|named| named.is_main);
        self.stack(&mut names);
        for named in others.into_iter().chain(faint) {
            let left = Named { is_left: true, ..named.clone() };
            let fits = |named: &Named| {
                self.is_whole(named)
                    && !names.iter().any(|other| self.is_on(named, other))
                    && !places.iter().any(|at| self.hides(named, *at))
            };
            let named = [named, left].into_iter().find(fits);
            names.extend(named);
        }
        names
    }

    /// Puts a name under the one before if that is in the way, and both at the same distance from the side.
    fn stack(&self, names: &mut [Named]) {
        names.sort_by(|a, b| a.y.total_cmp(&b.y));
        for at in 1..names.len() {
            let [above, named] = &mut names[at - 1..=at] else { continue };
            if self.is_on(named, above) {
                named.y = above.y + 16.;
                named.gap = named.gap.max(above.x + above.gap - named.x);
            }
        }
        for at in (1..names.len()).rev() {
            let [above, named] = &mut names[at - 1..=at] else { continue };
            if named.y - above.y < 16.5 {
                above.gap = named.x + named.gap - above.x;
            }
        }
    }

    /// From where to where a name goes.
    fn sides(&self, named: &Named) -> (f64, f64) {
        let long = named.words.chars().count() as f64 * self.letter;
        match named.is_left {
            true => (named.x - named.gap - long, named.x - named.gap),
            false => (named.x + named.gap, named.x + named.gap + long),
        }
    }

    fn is_whole(&self, named: &Named) -> bool {
        let (left, right) = self.sides(named);
        left > -self.half && right < self.half && (named.y > self.corner || right < self.half - self.corner)
    }

    /// Whether a name goes over something bright that has a name of its own.
    fn hides(&self, named: &Named, (x, y): (f64, f64)) -> bool {
        let (left, right) = self.sides(named);
        x > left - 4. && x < right + 4. && (named.y - y).abs() < 11.
    }

    fn is_on(&self, named: &Named, other: &Named) -> bool {
        let ((left, right), (from, to)) = (self.sides(named), self.sides(other));
        left < to + 8. && from < right + 8. && (named.y - other.y).abs() < 16.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room { half: 184., letter: 6.7, corner: 0. };

    fn main(words: &'static str, at: (f64, f64)) -> Named {
        Named { is_main: true, ..Named::new(words, at) }
    }

    #[test]
    fn what_it_is_about_always_has_its_name() {
        let names = ROOM.arrange(vec![main("Venus", (0., 100.)), main("Jupiter", (4., 104.))], []);
        assert_eq!((names[0].y, names[1].y), (100., 116.), "one is under the other");
        assert_eq!(names[0].x + names[0].gap, names[1].x + names[1].gap, "and they begin at the same place");
    }

    #[test]
    fn no_name_is_on_another() {
        let bright = vec![main("Moon", (0., 100.)), Named::new("Mars", (20., 102.))];
        let faint =
            [Named::new("Leo", (-60., 100.)), Named::new("Regulus", (2., 101.)), Named::new("Spica", (0., 20.))];
        let names = ROOM.arrange(bright, faint);
        for (at, named) in names.iter().enumerate() {
            assert!(names[..at].iter().all(|other| !ROOM.is_on(named, other)), "{} is on another", named.words);
        }
        assert!(names.iter().any(|named| named.words == "Spica"));
        assert!(names.iter().all(|named| named.words != "Regulus"), "there is no room on either side");
    }

    #[test]
    fn a_name_at_the_edge_goes_to_the_other_side() {
        let names = ROOM.arrange(vec![], [Named::new("Aldebaran", (150., 100.))]);
        assert!(names[0].is_left);
        let covered = Room { corner: 120., ..ROOM };
        assert!(covered.arrange(vec![], [Named::new("Vega", (100., 50.))]).is_empty(), "something else is there");
    }
}
