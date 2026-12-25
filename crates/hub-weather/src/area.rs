use std::str::FromStr;

/// What the weather service is told of a place: hundredths of a degree, which are about a kilometre. The forecast is
/// not finer than that, and nobody has to know an address. In the mountains and by the sea, less would be wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Area {
    latitude: i32,
    longitude: i32,
}

impl Area {
    pub fn around(latitude: f64, longitude: f64) -> Self {
        let hundredths = |degrees: f64, most: f64| (degrees.clamp(-most, most) * 100.0).round() as i32;
        Self { latitude: hundredths(latitude, 90.0), longitude: hundredths(longitude, 180.0) }
    }

    pub fn latitude(self) -> f64 {
        f64::from(self.latitude) / 100.0
    }

    pub fn longitude(self) -> f64 {
        f64::from(self.longitude) / 100.0
    }

    /// The name of its file, such as `5991_1075.json`. What is before the dot can be read again.
    pub fn file(self) -> String {
        format!("{}_{}.json", self.latitude, self.longitude)
    }
}

impl FromStr for Area {
    type Err = ();

    fn from_str(name: &str) -> Result<Self, ()> {
        let (latitude, longitude) = name.split_once('_').ok_or(())?;
        let area = Self { latitude: latitude.parse().map_err(drop)?, longitude: longitude.parse().map_err(drop)? };
        (area.latitude.abs() <= 9_000 && area.longitude.abs() <= 18_000).then_some(area).ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_learns_the_address() {
        let area = Area::around(59.913_868, 10.752_245);
        assert_eq!((area.latitude(), area.longitude()), (59.91, 10.75));
        let south = Area::around(-33.868_8, 151.209_3);
        assert_eq!(south.file().trim_end_matches(".json").parse(), Ok(south));
    }
}
