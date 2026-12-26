//! One voice for the whole app: short, friendly, and always with what to do next.

use gpui_kit::SharedString;
use hub_client::{Error, passkey, protocol::ProblemCode};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

pub fn explain(error: &Error) -> SharedString {
    match error {
        Error::Unreachable => {
            "Can't connect to your hub. Check that it's turned on and that this device is online. If you're not at \
             home, an administrator has to turn on remote access."
        }
        Error::NotTheHub => {
            "Blocked: this isn't the hub you signed in to. If someone reinstalled the hub, ask them for a new link."
        }
        Error::WrongPassword => "Wrong username or password. Try again.",
        Error::NoCode => "Enter your password.",
        Error::WrongCode { left: 0 } => "Enter your password. After that, you can use your PIN again.",
        Error::WrongCode { left: 1 } => "Wrong PIN. 1 try left.",
        Error::WrongCode { left } => return format!("Wrong PIN. {left} tries left.").into(),
        Error::NoPasskey => "This passkey no longer works with this hub. Sign in with your password.",
        Error::Passkey(trouble) => match trouble {
            passkey::Error::Cancelled => "The passkey wasn't used. Try again.",
            passkey::Error::AlreadyThere => "This device already has a passkey for your account.",
            passkey::Error::NoSecret if cfg!(windows) => {
                "This passkey can't unlock your encrypted data. Install the latest Windows updates, or use a phone or \
                 a security key."
            }
            passkey::Error::NoSecret => "This passkey can't unlock your encrypted data. Use another device.",
            passkey::Error::Failed(_) => "Couldn't use the passkey. Try again.",
        },
        Error::Disk(_) => "Couldn't read or save a file on this device. Check that there's enough free space.",
        Error::NewVersion(_) => "The app update was damaged and wasn't installed. Your hub will try again later.",
        Error::Protocol => "The app and the hub have incompatible versions. Update both and try again.",
        Error::Refused(problem) => match problem.code {
            ProblemCode::WrongPassword => "Wrong username or password. Try again.",
            ProblemCode::NoCode => "Enter your password.",
            ProblemCode::NoPasskey => "This passkey no longer works with this hub. Sign in with your password.",
            ProblemCode::SlowDown => "Too many attempts. Wait a minute and try again.",
            ProblemCode::LinkNotValid => "This link has expired or was already used. Ask for a new one.",
            ProblemCode::UsernameTaken => "This username is taken. Choose another one.",
            ProblemCode::SignedOut => "You've been signed out on this device. Sign in again.",
            // The hub says why, in words for people.
            ProblemCode::NotAllowed | ProblemCode::BadRequest | ProblemCode::WrongKey | ProblemCode::NotSupported => {
                let why = capital(problem.title.trim_end_matches('.'));
                return format!("{why}.").into();
            }
            ProblemCode::Conflict => "Someone else changed this at the same time. Check it and try again.",
            ProblemCode::NotFound => "This no longer exists.",
            ProblemCode::Refused => return problem.title.clone().into(),
            ProblemCode::Away => "The other home isn't available right now. Try again later.",
            ProblemCode::NewNonce | ProblemCode::Internal => "Something went wrong on your hub. Try again.",
        },
    }
    .into()
}

/// Starts a text with a capital, for where it stands on its own.
pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

/// When something happened, the way people say it.
pub fn ago(moment: Timestamp) -> String {
    ago_from(moment, &ZonedDateTime::now())
}

fn ago_from(moment: Timestamp, now: &ZonedDateTime) -> String {
    let then = moment.to_zoned_datetime(now.time_zone().clone());
    let minutes = (now.timestamp().as_second() - moment.as_second()) / 60;
    let time = then.strftime("%H:%M");
    match minutes {
        ..1 => "just now".into(),
        1 => "a minute ago".into(),
        2..60 => format!("{minutes} minutes ago"),
        _ if then.date() == now.date() => format!("today at {time}"),
        _ if now.date().yesterday().is_ok_and(|yesterday| yesterday == then.date()) => format!("yesterday at {time}"),
        _ if then.year() == now.year() => then.strftime("%-d %B at %H:%M").to_string(),
        _ => then.strftime("%-d %B %Y").to_string(),
    }
}

/// The same for something that stays on the screen, where “a minute ago” would soon be wrong.
pub fn at(moment: Timestamp) -> String {
    at_from(moment, &ZonedDateTime::now())
}

fn at_from(moment: Timestamp, now: &ZonedDateTime) -> String {
    let then = moment.to_zoned_datetime(now.time_zone().clone());
    let time = then.strftime("%H:%M");
    match () {
        () if then.date() == now.date() => format!("at {time}"),
        () if then.year() == now.year() => then.strftime("on %-d %B at %H:%M").to_string(),
        () => then.strftime("on %-d %B %Y").to_string(),
    }
}

/// When something will happen. Always a day and a time, because people plan with it.
pub fn until(moment: Timestamp) -> String {
    moment.to_zoned_datetime(TimeZone::system()).strftime("%A %-d %B at %H:%M").to_string()
}

/// The same where the time is not certain.
pub fn day(moment: Timestamp) -> String {
    moment.to_zoned_datetime(TimeZone::system()).strftime("%A %-d %B").to_string()
}

/// Such as “Alice, Bob and Leo”. `None` if there is nobody.
pub fn and(names: &[impl AsRef<str>]) -> Option<String> {
    let (last, others) = names.split_last()?;
    let others: Vec<_> = others.iter().map(AsRef::as_ref).collect();
    let last = last.as_ref();
    Some(if others.is_empty() { last.to_owned() } else { format!("{} and {last}", others.join(", ")) })
}

/// How many there are of something, such as `1 photo` or `12,431 photos`.
pub fn many(count: usize, one: &str, more: &str) -> String {
    let digits = count.to_string();
    let mut words = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            words.push(',');
        }
        words.push(digit);
    }
    format!("{words} {}", if count == 1 { one } else { more })
}

/// A number of things, such as `12,345`.
pub fn count(number: u64) -> String {
    let digits = number.to_string();
    let groups = digits.as_bytes().rchunks(3).rev().map(|group| String::from_utf8_lossy(group).into_owned());
    groups.collect::<Vec<_>>().join(",")
}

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
    let whole = seconds.round().max(1.) as u64;
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers_have_commas() {
        assert_eq!([0, 999, 1000, 1_234_567].map(count).join(" "), "0 999 1,000 1,234,567");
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
    fn time_reads_like_people_talk() {
        let now: ZonedDateTime = "2026-12-22T21:40[Europe/Oslo]".parse().unwrap();
        let ago =
            |then: &str| ago_from(format!("{then}[Europe/Oslo]").parse::<ZonedDateTime>().unwrap().timestamp(), &now);
        assert_eq!(ago("2026-12-22T21:39:40"), "just now");
        assert_eq!(ago("2026-12-22T21:35"), "5 minutes ago");
        assert_eq!(ago("2026-12-22T08:05"), "today at 08:05");
        assert_eq!(ago("2026-12-21T23:59"), "yesterday at 23:59");
        assert_eq!(ago("2026-12-05T09:00"), "5 December at 09:00");
        assert_eq!(ago("2025-06-01T09:00"), "1 June 2025");
        let at =
            |then: &str| at_from(format!("{then}[Europe/Oslo]").parse::<ZonedDateTime>().unwrap().timestamp(), &now);
        assert_eq!(at("2026-12-22T21:35"), "at 21:35");
        assert_eq!(at("2026-12-21T23:59"), "on 21 December at 23:59");
        assert_eq!(at("2025-06-01T09:00"), "on 1 June 2025");
    }

    #[test]
    fn lengths_look_like_in_a_player() {
        assert_eq!([0.2, 34.4, 95., 3725.].map(super::length), ["0:01", "0:34", "1:35", "1:02:05"]);
    }
}
