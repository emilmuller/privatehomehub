use crate::region;

/// The weather over the home. All of it from 0 to 1, where 1 is as much as there can be.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Weather {
    /// In degrees Celsius.
    pub temperature: f64,
    pub clouds: f64,
    pub rain: f64,
    pub snow: f64,
    pub fog: bool,
    pub thunder: bool,
}

impl Weather {
    /// Such as `−3°, snow`.
    pub(crate) fn words(self) -> String {
        let sky = if self.thunder {
            "thunderstorm"
        } else if self.snow > 0.0 {
            "snow"
        } else if self.rain > 0.3 {
            "rain"
        } else if self.rain > 0.0 {
            "drizzle"
        } else if self.fog {
            "fog"
        } else if self.clouds > 0.85 {
            "cloudy"
        } else if self.clouds > 0.3 {
            "partly cloudy"
        } else {
            "clear"
        };
        format!("{}, {sky}", region().temperature(self.temperature))
    }
}
