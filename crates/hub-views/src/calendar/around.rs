//! Where somebody is: which holidays their country has, and how far ahead the clocks of another place are.

use hub_protocol::{Location, calendar::*};
use hub_words::search_key;

/// What there is in a country besides the public holidays.
pub fn offered(country: &Country, region: Option<&str>) -> Vec<ReadyMade> {
    let there = country.regions.iter().filter(|known| Some(known.code.as_str()) == region);
    country.more.iter().chain(there.flat_map(|region| &region.more)).cloned().collect()
}

/// The country a place is in, and the region if its address says so.
pub fn around<'a>(countries: &'a [Country], place: &Location) -> Option<(&'a Country, Option<(&'a str, &'a str)>)> {
    let country = countries.iter().find(|known| Some(&known.code) == place.country.as_ref())?;
    let parts: Vec<_> = place.address.split(',').map(|part| search_key(part.trim())).collect();
    let region = country.regions.iter().find(|region| parts.contains(&search_key(&region.name)));
    Some((country, region.map(|region| (region.code.as_str(), region.name.as_str()))))
}

/// The two letters of a country as its flag.
pub fn flag(country: &str) -> String {
    let letter = |letter: char| char::from_u32(0x1f1e6 + (letter.to_ascii_uppercase() as u32).checked_sub(0x41)?);
    country.chars().filter_map(letter).collect()
}

/// How far ahead the clocks somewhere else are, such as `4 h 30 min ahead`.
pub fn difference(minutes: i32) -> String {
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    let long = match (hours, rest) {
        (0, 0) => return "same time as here".into(),
        (0, rest) => format!("{rest} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, rest) => format!("{hours} h {rest} min"),
    };
    format!("{long} {}", if minutes > 0 { "ahead" } else { "behind" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_state_from_the_address() {
        let rajasthan = Region { code: "RJ".into(), name: "Rajasthan".into(), more: vec![] };
        let india = Country { code: "IN".into(), name: "India".into(), regions: vec![rajasthan], more: vec![] };
        let place = |address: &str| Location {
            address: address.into(),
            latitude: 26.9,
            longitude: 75.8,
            country: Some("IN".into()),
        };
        let countries = [india];
        let region = |address: &str| around(&countries, &place(address)).unwrap().1.map(|region| region.0);
        assert_eq!(region("Jaipur, Rajasthan, India"), Some("RJ"));
        assert_eq!(region("Jaipur, Rājasthān, India"), Some("RJ"));
        assert_eq!(region("Delhi, India"), None);
    }

    #[test]
    fn says_how_far_ahead_it_is() {
        assert_eq!(difference(270), "4 h 30 min ahead");
        assert_eq!(difference(-540), "9 h behind");
        assert_eq!(difference(0), "same time as here");
    }
}
