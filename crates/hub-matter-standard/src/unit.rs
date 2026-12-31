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
