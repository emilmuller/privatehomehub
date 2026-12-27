use hub_words::Region;
use serde::{Deserialize, Serialize};

/// How whoever reads something writes times and amounts. Only their app knows, because people set it on their device. A
/// hub that is asked without it writes them the way people do in the country of the home.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reader {
    /// Whether their clocks count to 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_24: Option<bool>,
    /// The country, as two letters such as `CA`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
}

impl Reader {
    /// `home` is the country of the home.
    pub fn region(&self, home: Option<&str>) -> Region {
        let region = Region::of_country(self.country.as_deref().or(home));
        Region { clock_24: self.clock_24.unwrap_or(region.clock_24), ..region }
    }
}

impl From<&Region> for Reader {
    fn from(region: &Region) -> Self {
        Self { clock_24: Some(region.clock_24), country: region.country.clone() }
    }
}

/// Something that an app asks for, together with who reads the answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskedBy<T> {
    #[serde(flatten)]
    pub asked: T,
    #[serde(flatten)]
    pub reader: Reader,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn who_does_not_say_how_they_write_reads_it_like_their_home() {
        #[derive(Debug, PartialEq, Deserialize)]
        struct Asked {
            day: u8,
        }
        let read = |asked| serde_json::from_value::<AskedBy<Asked>>(asked).unwrap();
        let old = read(json!({ "day": 3 }));
        assert_eq!((old.asked, old.reader.clone()), (Asked { day: 3 }, Reader::default()));
        assert_eq!(old.reader.region(Some("US")), Region::of_country(Some("US")));
        let new = read(json!({ "day": 3, "clock_24": true, "country": "US" }));
        let region = new.reader.region(Some("NO"));
        assert_eq!((region.clock_24, region.counts_in_fahrenheit()), (true, true));
        assert_eq!(Reader::from(&region), new.reader);
    }
}
