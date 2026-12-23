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
}
