//! How people write days and times where this computer is, from its own settings.

use std::sync::LazyLock;

use jiff::{
    civil::{Time, Weekday},
    fmt::strtime,
};

pub struct Region {
    /// The day a week begins with.
    pub first_weekday: Weekday,
    /// Whether clocks count to 24.
    pub clock_24: bool,
    /// The country, as two letters such as `CA`.
    pub country: Option<String>,
}

/// Read once: people hardly ever change this, and it is asked for in every frame.
pub fn region() -> &'static Region {
    static REGION: LazyLock<Region> = LazyLock::new(|| {
        #[cfg(target_os = "windows")]
        if let Ok(region) = from_windows() {
            return region;
        }
        from_locale(&sys_locale::get_locale().unwrap_or_default())
    });
    &REGION
}

impl Region {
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

    /// Such as `−3°`.
    pub fn temperature(&self, celsius: f64) -> String {
        let degrees = if self.counts_in_fahrenheit() { celsius * 1.8 + 32.0 } else { celsius }.round() as i32;
        format!("{}{}°", if degrees < 0 { "−" } else { "" }, degrees.abs())
    }

    /// Such as `17:00`, or `5 pm`.
    pub fn time(&self, time: Time) -> String {
        let format = match (self.clock_24, time.minute()) {
            (true, _) => "%H:%M",
            (false, 0) => "%-I %P",
            (false, _) => "%-I:%M %P",
        };
        strtime::format(format, time).unwrap_or_default()
    }

    /// A full hour on a scale, such as `17`, or `5 pm`.
    pub fn hour(&self, hour: i8) -> String {
        let hour = hour.rem_euclid(24);
        if self.clock_24 { hour.to_string() } else { self.time(Time::constant(hour, 0, 0, 0)) }
    }
}

#[cfg(target_os = "windows")]
fn from_windows() -> windows::core::Result<Region> {
    use windows::System::UserProfile::GlobalizationPreferences;

    // Counts from Sunday, which is 0.
    let first = GlobalizationPreferences::WeekStartsOn()?.0 as i8;
    let clock = GlobalizationPreferences::Clocks()?.GetAt(0)?.to_string();
    Ok(Region {
        first_weekday: Weekday::from_sunday_zero_offset(first).unwrap_or(Weekday::Monday),
        clock_24: clock != "12HourClock",
        country: Some(GlobalizationPreferences::HomeGeographicRegion()?.to_string()).filter(|code| code.len() == 2),
    })
}

/// From a name such as `en-US`. The lists are those of the Unicode CLDR.
fn from_locale(locale: &str) -> Region {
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
    Region { first_weekday, clock_24, country }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_write_time_their_own_way() {
        let evening = Time::constant(17, 0, 0, 0);
        let america = from_locale("en-US");
        assert_eq!((america.first_weekday, america.time(evening)), (Weekday::Sunday, "5 pm".into()));
        let denmark = from_locale("da_DK.UTF-8");
        assert_eq!((denmark.first_weekday, denmark.time(evening)), (Weekday::Monday, "17:00".into()));
        assert_eq!(from_locale("zh-Hant-TW").first_weekday, Weekday::Sunday);
        assert_eq!(from_locale("").first_weekday, Weekday::Monday);
    }
}
