//! Units, and how devices write numbers that have one.

use serde::{Deserialize, Serialize};

/// Everything that is measured has one of these. There is only one for each kind of thing, so that nothing gets mixed
/// up. Whoever shows it converts it into what people prefer, such as °F.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Celsius,
    /// How far two temperatures are apart, which converts to °F in another way than a temperature.
    CelsiusApart,
    Percent,
    /// From 0 to 1.
    Share,
    Watt,
    VoltAmpere,
    VoltAmpereReactive,
    KilowattHour,
    KilovoltAmpereHour,
    KilovoltAmpereReactiveHour,
    Volt,
    Ampere,
    MilliampereHour,
    Hertz,
    Second,
    Lux,
    /// The color of white light. Candles have 2000, daylight 6500.
    Kelvin,
    Degree,
    Kilopascal,
    CubicMeterPerHour,
    Liter,
    RotationPerMinute,
    DecibelMilliwatt,
    Byte,
    BitPerSecond,
    KilometerPerKilowattHour,
}

impl Unit {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Celsius | Self::CelsiusApart => "°C",
            Self::Percent => "%",
            Self::Share => "",
            Self::Watt => "W",
            Self::VoltAmpere => "VA",
            Self::VoltAmpereReactive => "var",
            Self::KilowattHour => "kWh",
            Self::KilovoltAmpereHour => "kVAh",
            Self::KilovoltAmpereReactiveHour => "kvarh",
            Self::Volt => "V",
            Self::Ampere => "A",
            Self::MilliampereHour => "mAh",
            Self::Hertz => "Hz",
            Self::Second => "s",
            Self::Lux => "lx",
            Self::Kelvin => "K",
            Self::Degree => "°",
            Self::Kilopascal => "kPa",
            Self::CubicMeterPerHour => "m³/h",
            Self::Liter => "l",
            Self::RotationPerMinute => "rpm",
            Self::DecibelMilliwatt => "dBm",
            Self::Byte => "B",
            Self::BitPerSecond => "bit/s",
            Self::KilometerPerKilowattHour => "km/kWh",
        }
    }

    /// Converts a number that somebody else has written with a unit of theirs, such as 1.5 kW to 1500 W. Nothing if it is
    /// a unit for something else.
    pub fn read(self, number: f64, written: &str) -> Option<f64> {
        match (self, written) {
            (_, written) if written == self.symbol() => Some(number),
            (Self::Celsius, "°F") => Some((number - 32.) / 1.8),
            (Self::Celsius, "K") => Some(number - 273.15),
            (Self::Share, "%") => Some(number / 100.),
            (Self::Second, "min") => Some(number * 60.),
            (Self::Second, "h") => Some(number * 3600.),
            (Self::Second, "d") => Some(number * 86400.),
            (Self::Liter, "L") => Some(number),
            // A degree and a share have nothing like that.
            _ if !self.symbol().starts_with(char::is_alphabetic) => None,
            _ => {
                let ((from, thing), (to, own)) = (prefix(written), prefix(self.symbol()));
                (thing == own).then(|| number * from / to)
            }
        }
    }
}

/// Such as a thousand and `W` for `kW`.
fn prefix(symbol: &str) -> (f64, &str) {
    let factors = [("m", 1e-3), ("h", 1e2), ("k", 1e3), ("M", 1e6), ("G", 1e9)];
    let found = factors.into_iter().find_map(|(letter, factor)| {
        let rest = symbol.strip_prefix(letter).filter(|rest| !rest.is_empty() && !rest.starts_with(['³', '/', 'i']))?;
        Some((factor, rest))
    });
    found.unwrap_or((1., symbol))
}

/// How the number that a device sends becomes one with a unit.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Scale {
    /// So many of what is sent make one.
    Per(f64),
    Other(Curve),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    /// Light: 1 is 1 lx, and 10,000 more is ten times as bright. 0 is darker than the sensor can see.
    Logarithm,
    /// A million divided by it.
    Mired,
}

impl Scale {
    /// Makes one with the unit out of what a device sends.
    pub fn read(self, sent: f64) -> f64 {
        match self {
            Self::Per(per) => sent / per,
            Self::Other(Curve::Logarithm) if sent < 1.0 => 0.0,
            Self::Other(Curve::Logarithm) => 10_f64.powf((sent - 1.0) / 10_000.0),
            Self::Other(Curve::Mired) if sent <= 0.0 => 0.0,
            Self::Other(Curve::Mired) => 1e6 / sent,
        }
    }

    /// What to send to a device, the other way around. Devices only take whole numbers here.
    pub fn write(self, number: f64) -> f64 {
        match self {
            Self::Per(per) => (number * per).round(),
            Self::Other(Curve::Logarithm) if number < 1.0 => 0.0,
            Self::Other(Curve::Logarithm) => (number.log10() * 10_000.0 + 1.0).round(),
            Self::Other(Curve::Mired) if number <= 0.0 => 0.0,
            Self::Other(Curve::Mired) => (1e6 / number).round(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_of_others_are_converted() {
        assert_eq!(Unit::Watt.read(1.5, "kW"), Some(1500.));
        assert_eq!(Unit::KilowattHour.read(250., "Wh"), Some(0.25));
        assert_eq!(Unit::KilowattHour.read(2., "MWh"), Some(2000.));
        assert_eq!(Unit::Volt.read(230_000., "mV"), Some(230.));
        assert_eq!(Unit::Kilopascal.read(1013., "hPa"), Some(101.3));
        assert_eq!(Unit::Celsius.read(212., "°F"), Some(100.));
        assert_eq!(Unit::Percent.read(40., "%"), Some(40.));
        for (unit, other) in [(Unit::Watt, "Wh"), (Unit::Celsius, "%"), (Unit::Percent, "W"), (Unit::Second, "ms/s")] {
            assert_eq!(unit.read(1., other), None, "{other}");
        }
    }
}
