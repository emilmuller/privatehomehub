//! When a photo was taken, going by its name. Messengers throw away what the camera wrote, and screenshots never had it,
//! but nearly all of them have the day in their name.

use jiff::{
    Timestamp,
    civil::{Date, Time},
    tz::TimeZone,
};

/// Finds the time in names such as `IMG_20240312_142233.jpg` and `WhatsApp Image 2024-03-12 at 14.22.33.jpeg`.
/// Something with only a day was taken at noon, so that it is on that day everywhere.
pub fn taken_at(name: &str) -> Option<Timestamp> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let bytes = stem.as_bytes();
    let starts =
        (0..bytes.len()).filter(|at| bytes[*at].is_ascii_digit() && (*at == 0 || !bytes[at - 1].is_ascii_digit()));
    let (date, rest) = starts.filter_map(|at| day(&bytes[at..])).next()?;
    let time = clock(rest);
    // Pixel phones write the time of Greenwich.
    let zone = if stem.starts_with("PXL_") && time.is_some() { TimeZone::UTC } else { TimeZone::system() };
    let taken = zone.to_timestamp(date.to_datetime(time.unwrap_or(Time::constant(12, 0, 0, 0)))).ok()?;
    (taken < Timestamp::now()).then_some(taken)
}

fn day(text: &[u8]) -> Option<(Date, &[u8])> {
    let (year, rest) = number(text, 4)?;
    let mark = rest.first().filter(|mark| b"-_.".contains(mark));
    let (month, rest) = number(&rest[usize::from(mark.is_some())..], 2)?;
    // The same mark again, or none at all.
    let rest = match mark {
        Some(mark) => rest.strip_prefix(&[*mark])?,
        None => rest,
    };
    let (day, rest) = number(rest, 2)?;
    // Longer numbers are the names that sites give to pictures.
    let ends =
        mark.is_some() || !rest.first().is_some_and(u8::is_ascii_digit) || clock(rest).is_some() && rest.len() == 6;
    let date = Date::new(year as i16, month as i8, day as i8).ok()?;
    (ends && (1990..2100).contains(&year)).then_some((date, rest))
}

fn clock(text: &[u8]) -> Option<Time> {
    let text = text.strip_prefix(b" at ").unwrap_or(text);
    let text = text.strip_prefix(b" ").or(text.strip_prefix(b"_")).or(text.strip_prefix(b"-")).unwrap_or(text);
    let part = |text| {
        let (value, rest) = number(text, 2)?;
        Some((
            value as i8,
            rest.strip_prefix(b".").or(rest.strip_prefix(b"-")).or(rest.strip_prefix(b":")).unwrap_or(rest),
        ))
    };
    let (hour, rest) = part(text)?;
    let (minute, rest) = part(rest)?;
    let (second, _) = part(rest)?;
    Time::new(hour, minute, second, 0).ok()
}

fn number(text: &[u8], digits: usize) -> Option<(u32, &[u8])> {
    let (number, rest) = text.split_at_checked(digits)?;
    number
        .iter()
        .all(u8::is_ascii_digit)
        .then(|| (number.iter().fold(0, |sum, digit| sum * 10 + u32::from(digit - b'0')), rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_in_names() {
        let clock = |name| taken_at(name).map(|at| TimeZone::system().to_datetime(at).to_string());
        for name in [
            "IMG_20240312_142233.jpg",
            "Screenshot_20240312-142233.png",
            "Screenshot_20240312-142233_Chrome.jpg",
            "Screenshot 2024-03-12 at 14.22.33.png",
            "WhatsApp Image 2024-03-12 at 14.22.33.jpeg",
            "signal-2024-03-12-14-22-33-123.jpg",
            "20240312_142233.jpg",
            "20240312142233.jpg",
            "2024-03-12 14.22.33-1.jpg",
        ] {
            assert_eq!(clock(name).as_deref(), Some("2024-03-12T14:22:33"), "{name}");
        }
        assert_eq!(clock("IMG-20240312-WA0001.jpg").as_deref(), Some("2024-03-12T12:00:00"));
        assert_eq!(taken_at("PXL_20240312_142233123.jpg"), "2024-03-12T14:22:33Z".parse().ok());
        for name in
            ["IMG_4349.jpg", "FB_IMG_1710253353123.jpg", "20241399.jpg", "202403121422331234567_n.jpg", "2024.jpg"]
        {
            assert_eq!(clock(name), None, "{name}");
        }
    }
}
