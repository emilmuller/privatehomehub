//! What is on the map: names that don't cover each other, and the way to a place.

use hub_map::Spot;
use serde::{Deserialize, Serialize};

/// How far below its marker a name is.
pub const BELOW: f32 = 3.;

/// A marker with the name that it would like to have under it.
pub struct Wanted<'a> {
    /// Its middle and its radius.
    pub circle: (f32, f32, f32),
    pub name: Option<&'a str>,
    /// It gets its name in any case.
    pub must: bool,
}

/// Something to write under a marker, or under several that stand next to each other.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub words: String,
    /// Its middle.
    pub x: f32,
    pub top: f32,
}

impl Tag {
    /// About as wide as it will be.
    pub fn room(&self) -> [f32; 4] {
        let half = self.words.chars().count() as f32 * 3.2 + 9.;
        [self.x - half, self.top, self.x + half, self.top + 20.]
    }
}

fn covers(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The corners of a circle are empty.
pub fn room_of((x, y, radius): (f32, f32, f32)) -> [f32; 4] {
    let wide = radius * 0.85;
    [x - wide, y - wide, x + wide, y + wide]
}

/// What to write under all of these, so that no name covers another. Those that have to be there share one tag where they
/// are too close, and the others are left out. The later ones lie on top of the others, so theirs count more.
pub fn tags(all: &[Wanted]) -> Vec<Tag> {
    let tag = |one: &Wanted| {
        let (x, y, radius) = one.circle;
        one.name.map(|words| Tag { words: words.into(), x, top: y + radius + BELOW })
    };
    // Each with everybody whose name is on it.
    let mut shared: Vec<(Tag, Vec<Tag>)> =
        all.iter().filter(|one| one.must).filter_map(tag).map(|tag| (tag.clone(), vec![tag])).collect();
    while let Some((first, second)) = (0..shared.len())
        .flat_map(|a| (a + 1..shared.len()).map(move |b| (a, b)))
        .find(|(a, b)| covers(&shared[*a].0.room(), &shared[*b].0.room()))
    {
        let (_, more) = shared.remove(second);
        let (tag, names) = &mut shared[first];
        names.extend(more);
        names.sort_by(|a, b| a.x.total_cmp(&b.x));
        let count = names.len();
        let shown: Vec<&str> = names.iter().take(if count > 3 { 2 } else { 3 }).map(|tag| &*tag.words).collect();
        let more = if count > 3 { format!(" (+{})", count - 2) } else { String::new() };
        *tag = Tag {
            words: format!("{}{more}", shown.join(", ")),
            x: names.iter().map(|tag| tag.x).sum::<f32>() / count as f32,
            top: names.iter().map(|tag| tag.top).fold(f32::MIN, f32::max),
        };
    }
    let mut tags: Vec<Tag> = shared.into_iter().map(|(tag, _)| tag).collect();
    let mut taken: Vec<_> = tags.iter().map(Tag::room).collect();
    for one in all.iter().rev() {
        if let Some(tag) = tag(one).filter(|_| !one.must)
            && !taken.iter().any(|other| covers(other, &tag.room()))
        {
            taken.push(tag.room());
            tags.push(tag);
        }
        taken.push(room_of(one.circle));
    }
    tags
}

/// Whoever is at the same place as others stands next to them, on their right. Circles are their middle and radius.
pub fn beside(others: &[(f32, f32, f32)], (mut x, y, radius): (f32, f32, f32)) -> f32 {
    // They may cover a little of each other. Each step ends further right, so this ends.
    let covers =
        |x: f32| others.iter().find(move |other| (other.0 - x).hypot(other.1 - y) < (other.2 + radius) * 0.72).copied();
    while let Some(other) = covers(x) {
        x = other.0 + (other.2 + radius) * 0.75;
    }
    x
}

/// The app that somebody uses for the way to a place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapApp {
    #[default]
    Google,
    Apple,
    Waze,
}

impl MapApp {
    pub const ALL: [Self; 3] = [Self::Google, Self::Apple, Self::Waze];

    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google Maps",
            Self::Apple => "Apple Maps",
            Self::Waze => "Waze",
        }
    }

    /// Opens the app, or its website where there is none. It learns the place and nothing else: not what the family calls
    /// it, and not where they live. The app knows by itself where somebody is.
    pub fn directions(self, to: Spot) -> String {
        let (latitude, longitude) = (to.latitude, to.longitude);
        match self {
            Self::Google => {
                format!("https://www.google.com/maps/dir/?api=1&destination={latitude:.6}%2C{longitude:.6}")
            }
            Self::Apple => format!("https://maps.apple.com/directions?destination={latitude:.6},{longitude:.6}"),
            Self::Waze => format!("https://waze.com/ul?ll={latitude:.6},{longitude:.6}&navigate=yes"),
        }
    }
}

/// `cafe.no/menu` of `https://www.cafe.no/menu/?from=map`.
pub fn short_address(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    rest.split(['?', '#']).next().unwrap_or(rest).trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_do_not_cover_each_other() {
        let one = |x: f32, y: f32, radius: f32, name: &'static str, must: bool| Wanted {
            circle: (x, y, radius),
            name: Some(name).filter(|name| !name.is_empty()),
            must,
        };
        let school = || one(100., 100., 13., "Hillside School", false);
        let words = |all: &[Wanted]| tags(all).into_iter().map(|tag| tag.words).collect::<Vec<_>>();
        assert_eq!(words(&[school(), one(100., 300., 23., "Rose", true)]), ["Rose", "Hillside School"]);
        assert_eq!(words(&[school(), one(120., 95., 23., "Rose", true)]), ["Rose"]);
        assert_eq!(words(&[school(), one(110., 105., 13., "Sports Hall", false)]), ["Sports Hall"]);
        assert!(words(&[school(), one(100., 100., 25., "", false)]).is_empty());
        // People who stand next to each other share a tag, in the order in which they stand there.
        let row = |names: &[&'static str]| {
            let place = |(at, name): (usize, &&'static str)| one(100. + 34. * at as f32, 50., 23., name, true);
            words(&names.iter().enumerate().map(place).collect::<Vec<_>>())
        };
        assert_eq!(row(&["Emma", "Rose"]), ["Emma, Rose"]);
        assert_eq!(row(&["Emma", "Rose", "Leo", "Anna"]), ["Emma, Rose (+2)"]);
    }

    #[test]
    fn those_at_the_same_place_stand_in_a_row() {
        let mut taken = Vec::new();
        for radius in [14., 23., 23., 14., 19.] {
            let x = beside(&taken, (100., 50., radius));
            assert!(taken.iter().all(|(other, _, r)| x - other >= (r + radius) * 0.72));
            taken.push((x, 50., radius));
        }
        assert_eq!(beside(&taken, (100., 200., 23.)), 100.);
    }

    #[test]
    fn a_link_has_the_place_and_nothing_else() {
        let there = Spot { latitude: 59.9138688, longitude: -0.00000012 };
        assert_eq!(
            MapApp::Google.directions(there),
            "https://www.google.com/maps/dir/?api=1&destination=59.913869%2C-0.000000"
        );
        assert_eq!(
            MapApp::Apple.directions(there),
            "https://maps.apple.com/directions?destination=59.913869,-0.000000"
        );
        assert_eq!(MapApp::Waze.directions(there), "https://waze.com/ul?ll=59.913869,-0.000000&navigate=yes");
    }

    #[test]
    fn an_address_is_short() {
        assert_eq!(short_address("https://www.cafe.no/menu/?from=map"), "cafe.no/menu");
        assert_eq!(short_address("http://cafe.no"), "cafe.no");
    }
}
