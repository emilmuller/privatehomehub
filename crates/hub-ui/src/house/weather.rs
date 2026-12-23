use std::sync::LazyLock;

use crate::region;

/// The weather over the house. All of it from 0 to 1, where 1 is as much as there can be.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Weather {
    /// In degrees Celsius.
    pub temperature: f64,
    pub clouds: f64,
    pub rain: f64,
    pub snow: f64,
    pub fog: bool,
    pub thunder: bool,
    /// Without an answer, the season decides.
    pub snow_on_ground: Option<bool>,
}

impl Weather {
    /// Such as `It is −3° and snowing.`
    pub(crate) fn words(self) -> String {
        let is = if self.thunder {
            "there is thunder"
        } else if self.snow > 0.0 {
            "snowing"
        } else if self.rain > 0.3 {
            "raining"
        } else if self.rain > 0.0 {
            "drizzling"
        } else if self.fog {
            "foggy"
        } else if self.clouds > 0.85 {
            "cloudy"
        } else if self.clouds > 0.3 {
            "partly cloudy"
        } else {
            "clear"
        };
        format!("It is {} and {is}.", region().temperature(self.temperature))
    }

    /// `HUB_WEATHER=snow` and the like, to see what the house looks like then.
    pub(crate) fn pretended() -> Option<Self> {
        static PRETENDED: LazyLock<Option<Weather>> = LazyLock::new(|| {
            let some = Weather { snow_on_ground: Some(false), temperature: 6.0, ..Weather::default() };
            Some(match std::env::var("HUB_WEATHER").ok()?.as_str() {
                "clear" => some,
                "clouds" => Weather { clouds: 0.5, ..some },
                "overcast" => Weather { clouds: 1.0, ..some },
                "rain" => Weather { clouds: 1.0, rain: 0.6, ..some },
                "thunder" => Weather { clouds: 1.0, rain: 1.0, thunder: true, ..some },
                "fog" => Weather { clouds: 0.6, fog: true, ..some },
                "snow" => Weather { clouds: 1.0, snow: 0.8, snow_on_ground: Some(true), temperature: -3.0, ..some },
                _ => return None,
            })
        });
        *PRETENDED
    }
}
