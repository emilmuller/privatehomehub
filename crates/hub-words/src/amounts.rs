/// How many there are of something, such as `1 photo` or `12,431 photos`.
pub fn many(count: usize, one: &str, more: &str) -> String {
    format!("{} {}", self::count(count as u64), if count == 1 { one } else { more })
}

/// A number of things, such as `12,345`.
pub fn count(number: u64) -> String {
    let digits = number.to_string();
    let groups = digits.as_bytes().rchunks(3).rev().map(|group| String::from_utf8_lossy(group).into_owned());
    groups.collect::<Vec<_>>().join(",")
}

/// Any number the way people write it down, such as `3480` or `12.5`, and not as `3480.0`.
pub fn plain(number: f64) -> String {
    let digits = format!("{number:.6}");
    digits.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What something cost, such as `$1.20`.
pub fn dollars(amount: f64) -> String {
    money(amount, "USD")
}

/// An amount of a currency, such as `€1.20`.
pub fn money(amount: f64, currency: &str) -> String {
    let sign = match currency {
        "USD" => "$",
        "EUR" => "€",
        other => return format!("{amount:.2} {other}"),
    };
    if amount > 0. && amount < 0.01 { format!("less than {sign}0.01") } else { format!("{sign}{amount:.2}") }
}

/// Such as `48 MB`.
pub fn size(bytes: i64) -> String {
    let megabytes = bytes as f64 / 1_000_000.0;
    match megabytes {
        ..1.0 => format!("{:.0} KB", (megabytes * 1000.0).ceil()),
        1.0..1000.0 => format!("{megabytes:.0} MB"),
        1000.0..100_000.0 => format!("{:.1} GB", megabytes / 1000.0),
        100_000.0..1_000_000.0 => format!("{:.0} GB", megabytes / 1000.0),
        _ => format!("{:.1} TB", megabytes / 1_000_000.0),
    }
}

/// How long a video is, the way players write it.
pub fn length(seconds: f32) -> String {
    playback_time(seconds.round().max(1.))
}

/// A moment in a video or a recording, such as `0:00` for its start.
pub fn playback_time(seconds: f32) -> String {
    let whole = seconds as u64;
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers_have_commas() {
        assert_eq!([0, 999, 1000, 1_234_567].map(count).join(" "), "0 999 1,000 1,234,567");
        assert_eq!(many(1, "photo", "photos"), "1 photo");
        assert_eq!(many(12_431, "photo", "photos"), "12,431 photos");
    }

    #[test]
    fn a_number_has_no_more_digits_than_it_needs() {
        assert_eq!([3480., 12.5, -0.1 - 0.2, 59.9138, 0.].map(plain).join(" "), "3480 12.5 -0.3 59.9138 0");
    }

    #[test]
    fn a_little_money_is_not_nothing() {
        assert_eq!([0., 0.004, 0.01, 12.5].map(dollars).join(" "), "$0.00 less than $0.01 $0.01 $12.50");
        assert_eq!([money(1.2, "EUR"), money(1.2, "NOK")], ["€1.20", "1.20 NOK"]);
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!(size(0), "0 KB");
        assert_eq!(size(12), "1 KB");
        assert_eq!(size(48_200_000), "48 MB");
        assert_eq!(size(1_300_000_000), "1.3 GB");
        assert_eq!(size(270_600_000_000), "271 GB");
        assert_eq!(size(4_000_000_000_000), "4.0 TB");
    }

    #[test]
    fn lengths_look_like_in_a_player() {
        assert_eq!([0.2, 34.4, 95., 3725.].map(length), ["0:01", "0:34", "1:35", "1:02:05"]);
    }
}
