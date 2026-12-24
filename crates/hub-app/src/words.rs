//! One voice for the whole app: short, friendly, and always with what to do next.

use gpui_kit::SharedString;
use hub_client::{Error, protocol::ProblemCode};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

pub fn explain(error: &Error) -> SharedString {
    match error {
        Error::Unreachable => {
            "Your hub doesn't answer. Check that it is switched on and that this device is online. Away from home it \
             only answers if its owner allowed that."
        }
        Error::NotTheHub => {
            "Another computer answered instead of your hub, so the app stopped. If somebody reinstalled the hub, ask \
             them for a new link."
        }
        Error::WrongPassword => "That username and password don't match. Try again.",
        Error::NoCode => "Only your password gets you in now.",
        Error::WrongCode { left: 0 } => "Only your password gets you in now. After that, the code works again.",
        Error::WrongCode { left: 1 } => "That is not your code. You have one more try.",
        Error::WrongCode { left } => return format!("That is not your code. You have {left} more tries.").into(),
        Error::Disk(_) => "A file on this device could not be read or saved. Check that there is room for it.",
        Error::NewVersion(_) => {
            "The new version of the app was not what it should be, so this one stays. Your hub tries again later."
        }
        Error::Protocol => "The hub and this app don't understand each other. Update both and try again.",
        Error::Refused(problem) => match problem.code {
            ProblemCode::WrongPassword => "That username and password don't match. Try again.",
            ProblemCode::NoCode => "Only your password gets you in now.",
            ProblemCode::SlowDown => "Too many tries. Wait a minute, then try again.",
            ProblemCode::LinkNotValid => {
                "This link doesn't work any more. Links can be used once and only for a while. Ask for a new one."
            }
            ProblemCode::UsernameTaken => "Somebody at home already uses that name. Pick another one.",
            ProblemCode::SignedOut => "You were signed out on this device. Sign in again.",
            // The hub says why, in words for people.
            ProblemCode::NotAllowed | ProblemCode::BadRequest => {
                let why = capital(problem.title.trim_end_matches('.'));
                return format!("{why}.").into();
            }
            ProblemCode::Conflict => "Somebody changed this at the same time. Look at it again, then try once more.",
            ProblemCode::NotFound => "That isn't there any more.",
            ProblemCode::Refused => return problem.title.clone().into(),
            ProblemCode::Away => "The other home does not answer at the moment. Try again later.",
            ProblemCode::NewNonce | ProblemCode::Internal => "Something went wrong on the hub. Try again.",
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

/// When something will happen. Always a day and a time, because people plan with it.
pub fn until(moment: Timestamp) -> String {
    moment.to_zoned_datetime(TimeZone::system()).strftime("%A %-d %B at %H:%M").to_string()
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
    }

    #[test]
    fn lengths_look_like_in_a_player() {
        assert_eq!([0.2, 34.4, 95., 3725.].map(super::length), ["0:01", "0:34", "1:35", "1:02:05"]);
    }
}
