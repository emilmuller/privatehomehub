//! Makes something that people and programs understand out of what a device says.

use std::{
    fmt::{self, Display, Formatter, Write as _},
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};

use crate::{Field, Kind, Parts, Since, Standard, Thing, Unit, Value};

/// From 1970 to 2000, which is when Matter begins to count.
const UNTIL_2000: Duration = Duration::from_secs(946_684_800);

/// What a value means.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Meaning {
    /// The device doesn't know it, or there is none.
    Nothing,
    YesOrNo(bool),
    Whole(i128),
    Number(f64),
    Measured(f64, Unit),
    Text(String),
    Bytes(Vec<u8>),
    Time(SystemTime),
    /// One of several, by its name in the standard. A device can have choices that the standard doesn't.
    Choice(i128, Option<String>),
    /// All that are so. What the standard doesn't know has its bit as the name.
    Flags(Vec<String>),
    /// Values with a name each.
    Parts(Vec<(String, Self)>),
    List(Vec<Self>),
}

impl Meaning {
    /// What a value means that is of this kind. If it's something else, it is taken as it is.
    pub fn read(kind: &Kind, value: &Value) -> Self {
        let whole = whole(value);
        match (kind, value) {
            (_, Value::Null) => Self::Nothing,
            (Kind::Measured(unit, scale), _) => match value.as_number() {
                Some(number) => Self::Measured(scale.read(number), *unit),
                None => Self::plain(value),
            },
            (Kind::Time(since), _) => match whole.and_then(|whole| time(*since, whole)) {
                Some(time) => Self::Time(time),
                None => Self::plain(value),
            },
            (Kind::NumberOf(thing), _) => match whole {
                Some(whole) => Self::of_thing(*thing, whole),
                None => Self::plain(value),
            },
            (Kind::List(kind), Value::List(items)) => {
                Self::List(items.iter().map(|item| Self::read(kind, item)).collect())
            }
            (Kind::OneOf(name), _) => match (Standard::get().parts(name), whole, value) {
                (Some(Parts::Choices(choices)), Some(whole), _) => {
                    let name = u32::try_from(whole).ok().and_then(|number| choices.get(&number));
                    Self::Choice(whole, name.cloned())
                }
                (Some(Parts::Flags(flags)), Some(whole), _) => {
                    let mut left = whole;
                    let mut said = Vec::new();
                    for flag in flags {
                        let mask = (1 << (flag.to.unwrap_or(flag.bit) - flag.bit + 1)) - 1;
                        let part = whole >> flag.bit & mask;
                        left &= !(mask << flag.bit);
                        match (part, flag.to) {
                            (0, _) => {}
                            (_, None) => said.push(flag.name.clone()),
                            (part, Some(_)) => said.push(format!("{} {part}", flag.name)),
                        }
                    }
                    said.extend((0..64).filter(|bit| left >> bit & 1 == 1).map(|bit| format!("bit {bit}")));
                    Self::Flags(said)
                }
                (Some(Parts::Fields(known)), _, Value::Struct(fields)) => Self::fields(known, fields),
                _ => Self::plain(value),
            },
            _ => Self::plain(value),
        }
    }

    /// What an event, a command or an answer says.
    pub fn of_fields(known: &[Field], value: &Value) -> Self {
        match value {
            Value::Struct(fields) => Self::fields(known, fields),
            _ => Self::plain(value),
        }
    }

    fn fields(known: &[Field], fields: &[(u8, Value)]) -> Self {
        let read = |(id, value): &(u8, Value)| match known.iter().find(|field| field.id == u32::from(*id)) {
            Some(field) => (field.name.clone(), Self::read(&field.kind, value)),
            None => (format!("Field{id}"), Self::plain(value)),
        };
        Self::Parts(fields.iter().map(read).collect())
    }

    fn of_thing(thing: Thing, number: i128) -> Self {
        let id = u32::try_from(number).ok();
        let name = match thing {
            Thing::Cluster => id.and_then(|id| Standard::get().cluster(id)).map(|cluster| &cluster.name),
            Thing::DeviceType => id.and_then(|id| Standard::get().device_type(id)).map(|kind| &kind.name),
            Thing::Part | Thing::Device => return Self::Whole(number),
        };
        Self::Choice(number, name.cloned())
    }

    fn plain(value: &Value) -> Self {
        match value {
            Value::Null => Self::Nothing,
            Value::Bool(value) => Self::YesOrNo(*value),
            Value::Int(value) => Self::Whole((*value).into()),
            Value::Uint(value) => Self::Whole((*value).into()),
            Value::Single(value) => Self::Number((*value).into()),
            Value::Double(value) => Self::Number(*value),
            Value::Text(value) => Self::Text(value.clone()),
            Value::Bytes(value) => Self::Bytes(value.clone()),
            Value::List(items) => Self::List(items.iter().map(Self::plain).collect()),
            Value::Struct(fields) => Self::fields(&[], fields),
        }
    }
}

fn whole(value: &Value) -> Option<i128> {
    match value {
        Value::Int(value) => Some((*value).into()),
        Value::Uint(value) => Some((*value).into()),
        _ => None,
    }
}

fn time(since: Since, number: i128) -> Option<SystemTime> {
    let number = u64::try_from(number).ok()?;
    let after = match since {
        Since::SecondsSince2000 => UNTIL_2000 + Duration::from_secs(number),
        Since::MicrosecondsSince2000 => UNTIL_2000 + Duration::from_micros(number),
        Since::MillisecondsSince1970 => Duration::from_millis(number),
    };
    SystemTime::UNIX_EPOCH.checked_add(after)
}

impl Since {
    /// The way back: how a device says this moment.
    pub fn count(self, at: SystemTime) -> Option<u64> {
        let since_1970 = at.duration_since(SystemTime::UNIX_EPOCH).ok()?;
        match self {
            Self::SecondsSince2000 => Some(since_1970.checked_sub(UNTIL_2000)?.as_secs()),
            Self::MicrosecondsSince2000 => since_1970.checked_sub(UNTIL_2000)?.as_micros().try_into().ok(),
            Self::MillisecondsSince1970 => since_1970.as_millis().try_into().ok(),
        }
    }
}

/// Short, for people who look for a fault and for the assistant. It is English and has the names of the standard.
impl Display for Meaning {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nothing => f.write_str("unknown"),
            Self::YesOrNo(value) => f.write_str(if *value { "yes" } else { "no" }),
            Self::Whole(value) => write!(f, "{value}"),
            Self::Number(value) => write!(f, "{}", rounded(*value)),
            Self::Measured(value, unit) => {
                let space = if matches!(unit, Unit::Degree | Unit::Share) { "" } else { " " };
                write!(f, "{}{space}{}", rounded(*value), unit.symbol())
            }
            Self::Text(value) => f.write_str(value),
            Self::Bytes(value) => value.iter().try_for_each(|byte| write!(f, "{byte:02x}")),
            Self::Time(value) => match value.duration_since(SystemTime::UNIX_EPOCH) {
                Ok(since) => write!(f, "{} s since 1970", since.as_secs()),
                Err(_) => f.write_str("before 1970"),
            },
            Self::Choice(_, Some(name)) => f.write_str(&words(name)),
            Self::Choice(number, None) => write!(f, "number {number}"),
            Self::Flags(flags) if flags.is_empty() => f.write_str("none"),
            Self::Flags(flags) => {
                let flags: Vec<_> = flags.iter().map(|flag| words(flag)).collect();
                f.write_str(&flags.join(", "))
            }
            Self::Parts(parts) => {
                for (at, (name, value)) in parts.iter().enumerate() {
                    write!(f, "{}{}: {value}", if at == 0 { "" } else { "; " }, words(name))?;
                }
                Ok(())
            }
            Self::List(items) => {
                f.write_char('[')?;
                for (at, item) in items.iter().enumerate() {
                    write!(f, "{}{item}", if at == 0 { "" } else { ", " })?;
                }
                f.write_char(']')
            }
        }
    }
}

/// No device is more precise than this, and fractions of two have no end.
fn rounded(value: f64) -> f64 {
    if value.abs() < 1e9 { (value * 1000.0).round() / 1000.0 } else { value }
}

/// How people write what the standard shortens or writes like any other word.
const WRITTEN: [(&str, &str); 46] = [
    ("Ac", "AC"),
    ("Acl", "ACL"),
    ("Addr", "address"),
    ("Agc", "AGC"),
    ("Bat", "battery"),
    ("Ble", "Bluetooth"),
    ("Bssid", "BSSID"),
    ("Ca", "CA"),
    ("Cca", "CCA"),
    ("Co", "CO"),
    ("Dest", "destination"),
    ("Dns", "DNS"),
    ("Dst", "DST"),
    ("Err", "error"),
    ("Evse", "EVSE"),
    ("Fcs", "FCS"),
    ("Hdr", "HDR"),
    ("Hepa", "HEPA"),
    ("Hvac", "HVAC"),
    ("Icd", "ICD"),
    ("Id", "ID"),
    ("Ids", "IDs"),
    ("Led", "LED"),
    ("Mac", "MAC"),
    ("Nocs", "NOCs"),
    ("Ntp", "NTP"),
    ("Ota", "OTA"),
    ("Pin", "PIN"),
    ("Pir", "PIR"),
    ("Pm1", "PM1"),
    ("Pm10", "PM10"),
    ("Pm25", "PM2.5"),
    ("Rfid", "RFID"),
    ("Rms", "RMS"),
    ("Rssi", "RSSI"),
    ("Rtc", "RTC"),
    ("Rx", "RX"),
    ("Src", "source"),
    ("Ssid", "SSID"),
    ("Tc", "TC"),
    ("Temp", "temperature"),
    ("Tls", "TLS"),
    ("Tx", "TX"),
    ("Url", "URL"),
    ("Utc", "UTC"),
    ("WiFi", "Wi-Fi"),
];

/// The words that a name in the standard is made of: `LocalTemperature` is `Local` and `Temperature`.
pub fn split(name: &str) -> Vec<String> {
    let letters: Vec<char> = name.chars().collect();
    let mut parts: Vec<String> = Vec::new();
    for (at, letter) in letters.iter().enumerate() {
        let before = at.checked_sub(1).and_then(|before| letters.get(before)).copied().unwrap_or(' ');
        let is_followed_by_small = letters.get(at + 1).is_some_and(char::is_ascii_lowercase);
        let begins = letter.is_ascii_uppercase()
            && (before.is_ascii_lowercase()
                || before.is_ascii_digit()
                || (before.is_ascii_uppercase() && is_followed_by_small));
        match parts.last_mut() {
            Some(part) if !begins => part.push(*letter),
            _ => parts.push(letter.to_string()),
        }
    }
    parts
}

/// Makes words for people out of a name in the standard: `LocalTemperature` becomes `Local temperature`.
pub fn words(name: &str) -> String {
    let mut parts = split(name);
    if let Some(at) = parts.windows(2).position(|two| two == ["Wi", "Fi"]) {
        parts.splice(at..at + 2, ["WiFi".to_owned()]);
    }
    let mut words = String::with_capacity(name.len() + 8);
    for part in parts {
        let written = WRITTEN.iter().find(|(short, _)| *short == part).map(|(_, written)| *written);
        // `DC` stays as it is, while other words get small unless they are the first one.
        let is_word = part.chars().nth(1).is_some_and(|second| second.is_ascii_lowercase());
        let word = match written {
            Some(written) => written.to_owned(),
            None if is_word => part.to_lowercase(),
            None => part,
        };
        if words.is_empty() && name.starts_with(|first: char| first.is_ascii_uppercase()) {
            let mut letters = word.chars();
            words.extend(letters.next().map(|first| first.to_ascii_uppercase()));
            words.push_str(letters.as_str());
        } else {
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(&word);
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(cluster: u32, attribute: u32, value: Value) -> String {
        Standard::get().cluster(cluster).unwrap().read(attribute, &value).to_string()
    }

    #[test]
    fn says_what_a_value_means() {
        assert_eq!(read(0x402, 0, Value::Int(2150)), "21.5 °C");
        assert_eq!(read(0x402, 0, Value::Int(-1234)), "-12.34 °C");
        assert_eq!(read(0x402, 0, Value::Null), "unknown");
        assert_eq!(read(0x405, 0, Value::Uint(4711)), "47.11 %");
        assert_eq!(read(0x90, 8, Value::Int(12_345)), "12.345 W");
        assert_eq!(read(0x400, 0, Value::Uint(20_001)), "100 lx");
        assert_eq!(read(0x300, 7, Value::Uint(250)), "4000 K");
        assert_eq!(read(0x08, 0, Value::Uint(254)), "100 %");
        assert_eq!(read(0x2F, 12, Value::Uint(151)), "75.5 %");
        assert_eq!(read(0x06, 0, Value::Bool(true)), "yes");
        assert_eq!(read(0x201, 0x1C, Value::Uint(4)), "Heat");
        assert_eq!(read(0x201, 0x1C, Value::Uint(200)), "number 200");
        let energy = Value::Struct(vec![(0, Value::Int(1_234_567)), (3, Value::Uint(1000))]);
        assert_eq!(read(0x91, 1, energy), "Energy: 1.235 kWh; Start systime: 1 s");
        let types = Value::List(vec![Value::Struct(vec![(0, Value::Uint(0x10A)), (1, Value::Uint(3))])]);
        assert_eq!(read(0x1D, 0, types), "[Device type: On off plug in unit; Revision: 3]");
    }

    #[test]
    fn what_the_standard_doesnt_know_stays() {
        assert_eq!(read(0x06, 0x1234, Value::Uint(7)), "7");
        assert_eq!(read(0x402, 0, Value::Text("warm".into())), "warm");
        assert_eq!(read(0x406, 0, Value::Uint(0b101)), "Occupied, bit 2");
        assert_eq!(read(0x102, 10, Value::Uint(0b0110)), "Global 2, Lift 1");
        assert!(Standard::get().cluster(0xFFF1_0001).is_none());
    }

    #[test]
    fn numbers_go_both_ways() {
        for cluster in Standard::get().clusters() {
            for attribute in &cluster.attributes {
                if let Kind::Measured(_, scale) = attribute.kind {
                    for sent in [1.0, 100.0, 20_000.0] {
                        assert!((scale.write(scale.read(sent)) - sent).abs() < 0.5, "{} {scale:?}", attribute.name);
                    }
                }
            }
        }
    }

    #[test]
    fn everything_that_is_named_is_there() {
        fn check(standard: &Standard, fields: &[Field]) {
            for field in fields {
                let mut kind = &field.kind;
                while let Kind::List(inner) = kind {
                    kind = inner;
                }
                if let Kind::OneOf(name) = kind {
                    assert!(standard.parts(name).is_some(), "{name}");
                }
            }
        }
        let standard = Standard::get();
        assert!(standard.clusters().count() > 130);
        for cluster in standard.clusters() {
            check(standard, &cluster.attributes);
            cluster.commands.iter().for_each(|one| check(standard, &one.fields));
            cluster.events.iter().for_each(|one| check(standard, &one.fields));
        }
        for parts in standard.types.values() {
            if let Parts::Fields(fields) = parts {
                check(standard, fields);
            }
        }
        for kind in standard.device_types() {
            assert!(kind.clusters.iter().all(|cluster| standard.cluster(*cluster).is_some()), "{}", kind.name);
        }
        assert_eq!(standard.tag(8, 0), Some("Left"));
    }

    #[test]
    fn makes_words() {
        assert_eq!(words("LocalTemperature"), "Local temperature");
        assert_eq!(words("ACPhase1"), "AC phase1");
        assert_eq!(words("DC"), "DC");
        assert_eq!(words("BatPercentRemaining"), "Battery percent remaining");
        assert_eq!(words("WiFiNetworkDiagnostics"), "Wi-Fi network diagnostics");
        assert_eq!(words("SupportedWiFiBands"), "Supported Wi-Fi bands");
        assert_eq!(words("VendorId"), "Vendor ID");
        assert_eq!(split("WiFiBand"), ["Wi", "Fi", "Band"]);
    }
}
