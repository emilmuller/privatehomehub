//! Which town is where. All towns of the world with more than a thousand people come along, so that nobody else learns
//! where a family has been.
//!
//! The towns are from [GeoNames](https://www.geonames.org), CC BY 4.0. `data/make.py` puts them together.

use std::ops::Range;

const DATA: &[u8] = include_bytes!("../data/places.bin");

/// About how far it is from one degree of latitude to the next.
const KM: f64 = 111.2;

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub town: String,
    /// Such as Scotland or Tuscany. Empty if it is not known.
    pub region: String,
    pub country: String,
    pub inhabitants: u32,
    /// How far away it is.
    pub km: f64,
}

/// Takes about 5 MB of memory, so it is better opened when it is needed than kept.
pub struct Atlas {
    data: Vec<u8>,
    countries: Vec<Range<usize>>,
    /// The country by number, and the name.
    regions: Vec<(usize, Range<usize>)>,
    towns: Vec<Range<usize>>,
    /// Where the columns begin. The towns are in order from south to north.
    latitudes: usize,
    longitudes: usize,
    inhabitants: usize,
    region_of: usize,
}

impl Atlas {
    pub fn open() -> Self {
        let data = zstd::decode_all(DATA).expect("the towns are part of the program");
        let mut at = 0;
        let mut part = || {
            let start = at + 4;
            at = start + number(&data, at) as usize;
            start..at
        };
        let (countries, regions, towns) = (part(), part(), part());
        let [latitudes, longitudes, inhabitants, region_of] = [(); 4].map(|()| part().start);
        let regions = lines(&data, regions).into_iter().map(|line| {
            let tab = line.start + data[line.clone()].iter().position(|b| *b == b'\t').expect("a country");
            (text(&data, line.start..tab).parse().expect("a number"), tab + 1..line.end)
        });
        let (countries, regions, towns) = (lines(&data, countries), regions.collect(), lines(&data, towns));
        Self { countries, regions, towns, latitudes, longitudes, inhabitants, region_of, data }
    }

    /// What people would say when somebody asks where that was: the town, or the city if one is close by.
    pub fn name(&self, latitude: f64, longitude: f64) -> Option<Place> {
        let weight = |place: &Place| f64::from(place.inhabitants + 500).ln() - place.km / 6.;
        self.around(latitude, longitude, 60.).into_iter().max_by(|a, b| weight(a).total_cmp(&weight(b)))
    }

    /// All towns that are no further away than this, in no order.
    pub fn around(&self, latitude: f64, longitude: f64, km: f64) -> Vec<Place> {
        let degree = |column: usize, n: usize| f64::from(number(&self.data, column + n * 4).cast_signed()) / 1000.;
        let first = partition(self.towns.len(), |n| degree(self.latitudes, n) < latitude - km / KM);
        let narrow = latitude.to_radians().cos().max(0.01);
        (first..self.towns.len())
            .take_while(|n| degree(self.latitudes, *n) <= latitude + km / KM)
            .filter_map(|n| {
                let across = (degree(self.longitudes, n) - longitude + 540.).rem_euclid(360.) - 180.;
                let away = (across * narrow).hypot(degree(self.latitudes, n) - latitude) * KM;
                (away <= km).then(|| self.place(n, away))
            })
            .collect()
    }

    /// Towns whose name begins with these words, with their latitude and longitude. After the town, there can be the
    /// region or the country: "Rome, Italy" or "paris texas". `fold` makes texts alike that people do not tell apart, such
    /// as "Tromsø" and "tromso".
    pub fn find(&self, words: &str, most: usize, fold: impl Fn(&str) -> String) -> Vec<(Place, f64, f64)> {
        let words = fold(words);
        let words: Vec<&str> = words.split_whitespace().collect();
        let Some(first) = words.first() else { return Vec::new() };
        let around: Vec<String> = (self.regions.iter())
            .map(|(country, region)| {
                let name = |range: &Range<usize>| fold(text(&self.data, range.clone()));
                format!(" {} {}", name(region), name(&self.countries[*country]))
            })
            .collect();
        let score = |n: usize| {
            let name = text(&self.data, self.towns[n].clone());
            // Most of them begin with something else, which is quick to see.
            let begins = |letter: char| !letter.is_ascii() || first.starts_with(letter.to_ascii_lowercase());
            if !name.starts_with(begins) {
                return None;
            }
            let name = fold(name);
            let at = self.region_of + n * 2;
            let region = &around[usize::from(u16::from_le_bytes([self.data[at], self.data[at + 1]]))];
            let is_there = |word: &&str| region.contains(&format!(" {word}"));
            let named = (1..=words.len()).rev().find(|count| {
                let (town, rest) = words.split_at(*count);
                name.starts_with(&town.join(" ")) && rest.iter().all(is_there)
            })?;
            let is_whole = name == words[..named].join(" ");
            let inhabitants = number(&self.data, self.inhabitants + n * 4);
            // A village with exactly this name comes before a town whose name only begins like that, but not before a city.
            Some(f64::from(inhabitants + 500).ln() + if is_whole { 4. } else { 0. })
        };
        let mut found: Vec<(f64, usize)> = (0..self.towns.len()).filter_map(|n| Some((score(n)?, n))).collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let degree = |column: usize, n: usize| f64::from(number(&self.data, column + n * 4).cast_signed()) / 1000.;
        let place = |(_, n)| (self.place(n, 0.), degree(self.latitudes, n), degree(self.longitudes, n));
        found.into_iter().take(most).map(place).collect()
    }

    fn place(&self, n: usize, km: f64) -> Place {
        let at = self.region_of + n * 2;
        let region = u16::from_le_bytes([self.data[at], self.data[at + 1]]);
        let (country, region) = &self.regions[usize::from(region)];
        Place {
            town: text(&self.data, self.towns[n].clone()).into(),
            region: text(&self.data, region.clone()).into(),
            country: text(&self.data, self.countries[*country].clone()).into(),
            inhabitants: number(&self.data, self.inhabitants + n * 4),
            km,
        }
    }
}

fn number(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes"))
}

fn text(data: &[u8], range: Range<usize>) -> &str {
    str::from_utf8(&data[range]).expect("names are text")
}

fn lines(data: &[u8], range: Range<usize>) -> Vec<Range<usize>> {
    let mut start = range.start;
    let lines = data[range].split(|b| *b == b'\n').map(|line| {
        let line = start..start + line.len();
        start = line.end + 1;
        line
    });
    lines.collect()
}

/// The first number for which something is not true any more.
fn partition(count: usize, is_before: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = usize::midpoint(low, high);
        if is_before(middle) { low = middle + 1 } else { high = middle }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_have_the_names_that_people_use() {
        let atlas = Atlas::open();
        let name = |latitude, longitude| {
            let place = atlas.name(latitude, longitude).unwrap();
            [place.town, place.region, place.country]
        };
        // The Vatican is closer to this square, but everybody was in Rome.
        assert_eq!(name(41.899, 12.473), ["Rome", "Latium", "Italy"]);
        assert_eq!(name(55.95, -3.19), ["Edinburgh", "Scotland", "United Kingdom"]);
        assert_eq!(name(57.27, -5.72)[1..], ["Scotland", "United Kingdom"]);
        // Across the line where the days begin.
        assert_eq!(name(66.32, 179.9)[0], "Egvekinot");
        assert_eq!(atlas.name(0., -30.), None);
    }

    #[test]
    fn towns_are_found_by_name() {
        let atlas = Atlas::open();
        let find = |words: &str| {
            let (place, latitude, longitude) = atlas.find(words, 8, str::to_lowercase).into_iter().next()?;
            Some((place.town, place.country, latitude.round() as i32, longitude.round() as i32))
        };
        let is =
            |town: &str, country: &str, latitude, longitude| Some((town.into(), country.into(), latitude, longitude));
        assert_eq!(find("rome"), is("Rome", "Italy", 42, 13));
        assert_eq!(find("Paris"), is("Paris", "France", 49, 2));
        assert_eq!(find("paris texas"), is("Paris", "United States", 34, -96));
        assert_eq!(find("New Yo"), is("New York City", "United States", 41, -74));
        assert_eq!(
            find("Edinb scot"),
            is("Edinburgh", "Scotland", 56, -3)
                .map(|it: (String, String, i32, i32)| { (it.0, "United Kingdom".into(), it.2, it.3) })
        );
        assert_eq!(find("qqqq"), None);
        assert_eq!(find(""), None);
    }
}
