//! How people write days and times in the country where they are.

use jiff::{
    civil::{Time, Weekday},
    fmt::strtime,
};

/// What an app asks its system for, or the hub the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// The day a week begins with.
    pub first_weekday: Weekday,
    /// Whether clocks count to 24.
    pub clock_24: bool,
    /// The country, as two letters such as `CA`.
    pub country: Option<String>,
}

impl Region {
    /// From a name such as `en-US`. The lists are those of the Unicode CLDR.
    pub fn from_locale(locale: &str) -> Self {
        let region = locale.split(['-', '_', '.']).skip(1).find(|part| part.len() == 2).unwrap_or_default();
        let is_in = |list: &str| list.split(' ').any(|known| known.eq_ignore_ascii_case(region));
        let first_weekday = if is_in("AE AF BH DJ DZ EG IQ IR JO KW LY OM QA SD SY") {
            Weekday::Saturday
        } else if is_in(
            "AG AS BD BR BS BT BW BZ CA CO DM DO ET GT GU HK HN ID IL IN IS JM JP KE KH KR LA MH MM MO MT MX MZ NI NP PA \
             PE PH PK PR PT PY SA SG SV TH TT TW UM US VE VI WS YE ZA ZW",
        ) {
            Weekday::Sunday
        } else {
            Weekday::Monday
        };
        let clock_24 = !is_in(
            "AE AG AU BB BD BH BM BN BS BT CA CN CO CY DJ DM DZ EG EH ER ET FJ FM GD GH GM GR GU GY HK IN IQ JM JO KH KI \
             KN KR KW KY LB LC LR LS LY MH MO MP MR MW MY NA NZ OM PG PH PK PR PS PW QA SA SB SD SG SL SO SS SY SZ TC TD \
             TN TO TT TW UM US VC VE VG VI VU WS YE ZM",
        );
        let country = (!region.is_empty()).then(|| region.to_ascii_uppercase());
        Self { first_weekday, clock_24, country }
    }

    /// The way it is done in this country.
    pub fn of_country(country: Option<&str>) -> Self {
        country.map_or_else(|| Self::from_locale(""), |country| Self::from_locale(&format!("en-{country}")))
    }

    /// Some countries do.
    pub fn counts_in_fahrenheit(&self) -> bool {
        const THERE: [&str; 11] = ["AS", "BS", "BZ", "FM", "GU", "KY", "LR", "MH", "PR", "PW", "US"];
        self.country.as_deref().is_some_and(|country| THERE.contains(&country))
    }

    /// Where roads have signs with miles on them.
    pub fn counts_in_miles(&self) -> bool {
        self.country.as_deref().is_some_and(|country| ["GB", "LR", "MM", "US"].contains(&country))
    }

    /// Such as `350 m` and `1.2 km`, or `0.7 mi`. As exact as somebody needs it on their way.
    pub fn distance(&self, metres: f64) -> String {
        let (small, large, name, of) =
            if self.counts_in_miles() { (metres * 3.28084, 1609.344, "mi", "ft") } else { (metres, 1000., "km", "m") };
        let whole = metres / large;
        match () {
            () if small < 100. => format!("{:.0} {of}", (small / 5.).round().max(1.) * 5.),
            () if small < 950. => format!("{:.0} {of}", (small / 10.).round() * 10.),
            () if whole < 9.95 => format!("{whole:.1} {name}"),
            () => format!("{whole:.0} {name}"),
        }
    }

    /// Such as `72 km/h` or `45 mph`, for metres a second.
    pub fn speed(&self, speed: f64) -> String {
        if self.counts_in_miles() { format!("{:.0} mph", speed * 2.23694) } else { format!("{:.0} km/h", speed * 3.6) }
    }

    /// Such as `−3°`.
    pub fn temperature(&self, celsius: f64) -> String {
        let degrees = if self.counts_in_fahrenheit() { celsius * 1.8 + 32.0 } else { celsius }.round() as i32;
        format!("{}{}°", if degrees < 0 { "−" } else { "" }, degrees.abs())
    }

    /// Such as `5 m/s`, `18 km/h` or `11 mph`, for metres a second. With gusts it is `5 (9) m/s`.
    pub fn wind(&self, speed: f64, gusts: Option<f64>) -> String {
        let gusts = gusts.map(|gusts| format!(" ({})", self.wind_alone(gusts))).unwrap_or_default();
        format!("{}{gusts} {}", self.wind_alone(speed), self.wind_unit())
    }

    /// The number without its unit, where the unit is clear.
    pub fn wind_alone(&self, speed: f64) -> String {
        format!("{:.0}", (speed * self.wind_counts().1).round())
    }

    pub fn wind_unit(&self) -> &'static str {
        self.wind_counts().0
    }

    /// As in the Unicode CLDR: the unit, and how many of them are a metre a second.
    fn wind_counts(&self) -> (&'static str, f64) {
        match self.country.as_deref() {
            // Without a country, it is what the forecast has.
            None | Some("CN" | "DK" | "FI" | "JP" | "KR" | "NO" | "PL" | "RU" | "SE") => ("m/s", 1.),
            Some("GB" | "US") => ("mph", 2.23694),
            Some(_) => ("km/h", 3.6),
        }
    }

    /// Such as `0.4 mm` or `12 mm`, or `0.02 in`, for how much rain falls.
    pub fn rain(&self, millimetres: f64) -> String {
        format!("{} {}", self.rain_alone(millimetres), self.rain_unit())
    }

    /// The number without its unit, where the unit is clear.
    pub fn rain_alone(&self, millimetres: f64) -> String {
        if self.counts_in_inches() {
            return format!("{:.2}", millimetres / 25.4);
        }
        let tenths = (millimetres * 10.).round() / 10.;
        if tenths >= 10. { format!("{tenths:.0}") } else { tenths.to_string() }
    }

    pub fn rain_unit(&self) -> &'static str {
        if self.counts_in_inches() { "in" } else { "mm" }
    }

    /// Such as `Under 0.1 mm`, for rain that nobody can measure.
    pub fn hardly_any_rain(&self) -> String {
        format!("Under {}", self.rain(if self.counts_in_inches() { 0.254 } else { 0.1 }))
    }

    fn counts_in_inches(&self) -> bool {
        self.country.as_deref() == Some("US")
    }

    /// Such as `17:00`, or `5 pm`.
    pub fn time(&self, time: Time) -> String {
        clock(time, self.clock_24)
    }

    /// A full hour on a scale, such as `17`, or `5 pm`.
    pub fn hour(&self, hour: i8) -> String {
        let hour = hour.rem_euclid(24);
        if self.clock_24 { hour.to_string() } else { self.time(Time::constant(hour, 0, 0, 0)) }
    }
}

/// Such as `17:00`, or `5 pm` where clocks count to 12.
pub fn clock(time: Time, clock_24: bool) -> String {
    let format = match (clock_24, time.minute()) {
        (true, _) => "%H:%M",
        (false, 0) => "%-I %P",
        (false, _) => "%-I:%M %P",
    };
    strtime::format(format, time).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_write_time_their_own_way() {
        let evening = Time::constant(17, 0, 0, 0);
        let america = Region::from_locale("en-US");
        assert_eq!((america.first_weekday, america.time(evening)), (Weekday::Sunday, "5 pm".into()));
        let denmark = Region::from_locale("da_DK.UTF-8");
        assert_eq!((denmark.first_weekday, denmark.time(evening)), (Weekday::Monday, "17:00".into()));
        assert_eq!(Region::from_locale("zh-Hant-TW").first_weekday, Weekday::Sunday);
        assert_eq!(Region::from_locale("").first_weekday, Weekday::Monday);
    }

    #[test]
    fn regions_measure_the_weather_their_own_way() {
        let of = |country| {
            let region = Region::of_country(country);
            [region.temperature(-3.), region.wind(5., Some(9.4)), region.rain(0.44)]
        };
        assert_eq!(of(Some("NO")), ["−3°", "5 (9) m/s", "0.4 mm"]);
        assert_eq!(of(None), of(Some("NO")));
        assert_eq!(of(Some("DE")), ["−3°", "18 (34) km/h", "0.4 mm"]);
        assert_eq!(of(Some("US")), ["27°", "11 (21) mph", "0.02 in"]);
        assert_eq!(Region::of_country(Some("NO")).rain(12.4), "12 mm");
    }
}
