use serde::{Deserialize, Serialize};

use crate::{Spot, Tile};

/// What a map does not say about the houses in one of its squares: which street they belong to, and who is in there.
///
/// It is for the same square as the [`crate::Piece`]s with the most detail.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Town {
    pub streets: Vec<Street>,
    pub houses: Vec<House>,
    pub businesses: Vec<Business>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Street {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub postcode: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub city: String,
    /// Two letters.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub country: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct House {
    /// Its place in [`Town::streets`].
    #[serde(rename = "s")]
    pub street: u32,
    #[serde(rename = "n")]
    pub number: String,
    #[serde(rename = "a")]
    pub at: Exact,
}

/// Shops, restaurants, offices, clubs, and everything else that somebody runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Business {
    pub name: String,
    /// Such as "Japanese restaurant".
    pub kind: String,
    pub at: Exact,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
}

/// Latitude and longitude in millionths of a degree, which is about ten centimetres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Exact(pub i32, pub i32);

impl From<Spot> for Exact {
    fn from(spot: Spot) -> Self {
        Self((spot.latitude * 1e6).round() as i32, (spot.longitude * 1e6).round() as i32)
    }
}

impl From<Exact> for Spot {
    fn from(exact: Exact) -> Self {
        Self { latitude: f64::from(exact.0) / 1e6, longitude: f64::from(exact.1) / 1e6 }
    }
}

impl Street {
    /// With the number where people there write it.
    pub fn with_number(&self, number: &str) -> String {
        const NUMBER_FIRST: [&str; 14] =
            ["AU", "CA", "FR", "GB", "HK", "IE", "IL", "IN", "LU", "MC", "NZ", "SG", "US", "ZA"];
        match NUMBER_FIRST.contains(&self.country.as_str()) {
            _ if number.is_empty() => self.name.clone(),
            true => format!("{number} {}", self.name),
            false => format!("{} {number}", self.name),
        }
    }

    /// Such as `0374 Oslo`.
    pub fn town(&self) -> String {
        const POSTCODE_LAST: [&str; 9] = ["AU", "CA", "GB", "IE", "IN", "NZ", "SG", "US", "ZA"];
        let (first, second) = match POSTCODE_LAST.contains(&self.country.as_str()) {
            true => (&self.city, &self.postcode),
            false => (&self.postcode, &self.city),
        };
        [first.as_str(), second.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
    }
}

impl Town {
    /// How many times the world is cut in half on each side for them.
    pub const LEVEL: u8 = 11;

    /// The square with this place in it.
    pub fn with(spot: Spot) -> Tile {
        Tile::at(spot.on_map(), Self::LEVEL)
    }

    /// Packed for the way to an app.
    #[cfg(feature = "read")]
    pub fn pack(&self) -> Vec<u8> {
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        serde_json::to_writer(&mut packed, self).expect("houses can be written, and memory takes everything");
        packed.finish().expect("memory takes everything")
    }

    /// `None` if this is no town.
    #[cfg(feature = "read")]
    pub fn unpack(packed: &[u8]) -> Option<Self> {
        let unpacked = std::io::Read::take(flate2::read::GzDecoder::new(packed), 256 << 20);
        serde_json::from_reader(std::io::BufReader::new(unpacked)).ok()
    }

    /// The house closest to a place, and how many metres away it is.
    pub fn nearest_house(&self, spot: Spot) -> Option<(&House, &Street, f64)> {
        let here = Exact::from(spot);
        let narrow = spot.latitude.to_radians().cos();
        let away = |house: &House| {
            let (down, across) = (f64::from(house.at.0 - here.0), f64::from(house.at.1 - here.1) * narrow);
            down * down + across * across
        };
        let house = self.houses.iter().min_by(|a, b| away(a).total_cmp(&away(b)))?;
        let street = self.streets.get(house.street as usize)?;
        Some((house, street, Spot::from(house.at).distance(spot)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_look_the_way_people_write_them_there() {
        let street = |name: &str, postcode: &str, city: &str, country: &str| Street {
            name: name.into(),
            postcode: postcode.into(),
            city: city.into(),
            country: country.into(),
        };
        let norway = street("Storgata", "0155", "Oslo", "NO");
        assert_eq!((norway.with_number("12"), norway.town()), ("Storgata 12".into(), "0155 Oslo".into()));
        let america = street("Pearl Street", "80302", "Boulder", "US");
        assert_eq!((america.with_number("12"), america.town()), ("12 Pearl Street".into(), "Boulder 80302".into()));
    }
}
