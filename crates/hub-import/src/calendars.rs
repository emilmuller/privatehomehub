//! Calendar files. Google, Apple, Outlook and nearly everybody else write them the same way (RFC 5545).

use crate::{Bundle, CalendarFile, Hints, Reader, Taken, Things};

pub struct Calendars;

impl Reader for Calendars {
    fn read(&self, bundle: &Bundle, _: &Hints, taken: &mut Taken, things: &mut Things) {
        for (id, entry) in bundle.entries.iter().enumerate() {
            if taken.has(id) || !["ics", "ical", "ifb", "icalendar"].contains(&entry.ending().as_str()) {
                continue;
            }
            taken.take(id);
            let Ok(text) = bundle.text(id) else {
                things.trouble(entry, "It cannot be read");
                continue;
            };
            let events = text.lines().filter(|line| line.trim_end().eq_ignore_ascii_case("BEGIN:VEVENT")).count();
            if events == 0 {
                continue;
            }
            let stem = entry.name().rsplit_once('.').map_or(entry.name(), |(stem, _)| stem);
            things.calendars.push(CalendarFile { name: name(&text, stem), events, file: id });
        }
    }
}

/// The first calendar of a Google account goes by its email address, which is no name for a calendar.
fn name(text: &str, stem: &str) -> String {
    // Lines go on after a break that is followed by a space.
    let unfolded = text.chars().take(20_000).collect::<String>().replace("\r\n ", "").replace("\n ", "");
    let said = unfolded
        .lines()
        .find_map(|line| line.strip_prefix("X-WR-CALNAME:"))
        .map(|name| name.trim().replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\"));
    let good = |name: &String| !name.trim().is_empty() && !name.contains('@');
    said.filter(good).or(Some(stem.to_owned()).filter(good)).unwrap_or_else(|| "My calendar".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendars_have_names_people_know() {
        assert_eq!(name("X-WR-CALNAME:Football\\, U10\r\n", "x"), "Football, U10");
        assert_eq!(name("X-WR-CALNAME:Long\r\n  name\r\n", "x"), "Long name");
        assert_eq!(name("X-WR-CALNAME:bob@gmail.com\r\n", "bob@gmail.com"), "My calendar");
        assert_eq!(name("", "Family"), "Family");
    }
}
