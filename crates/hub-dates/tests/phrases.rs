//! How well typed events are understood, as a score to improve. Prints everything it got wrong:
//! `cargo test -p hub-dates --test phrases -- --nocapture`.

use hub_dates::read::{KnownPerson, read_event};
use hub_protocol::calendar::{ReadText, When};
use jiff::civil::date;
use uuid::Uuid;

const HOME: &str = "Europe/Copenhagen";

/// Returns how many parts of the events were right, in percent.
fn score(name: &str, phrases: &str) -> f64 {
    let zone = hub_dates::time_zone(HOME).unwrap();
    let emma = KnownPerson {
        id: Uuid::from_u128(1),
        name: "Emma Møller".into(),
        birthday: Some(date(2018, 5, 4)),
        is_contact: false,
    };
    let (mut right, mut all, mut perfect, mut lines) = (0, 0, 0, 0);
    for line in phrases.lines().filter(|line| !line.starts_with('#')) {
        let mut parts: Vec<&str> = line.split('|').map(str::trim).collect();
        parts.resize(6, "");
        let typed = ReadText {
            text: parts[0].into(),
            now: "2026-12-22T14:30".parse().unwrap(),
            time_zone: HOME.into(),
            clock_24: true,
        };
        let draft = read_event(&typed, std::slice::from_ref(&emma)).unwrap();
        let (start, end) = match &draft.when {
            When::Days { first, last } => (first.to_string(), last.to_string()),
            When::Times { start, end, .. } => {
                (start.strftime("%FT%H:%M").to_string(), end.strftime("%FT%H:%M").to_string())
            }
        };
        let next = draft.repeat.as_ref().map(|repeat| hub_dates::next(&draft.when, repeat, 3, &zone).unwrap());
        let next: Vec<String> =
            next.iter().flatten().map(|found| found.when.start().strftime("%m-%d").to_string()).collect();
        let found =
            [draft.title, start, if parts[3].is_empty() { String::new() } else { end }, next.join(" "), draft.location];
        let wrong: Vec<String> = found
            .iter()
            .zip(&parts[1..])
            .filter(|(found, part)| found != *part)
            .map(|(f, p)| format!("{f:?} instead of {p:?}"))
            .collect();
        if !wrong.is_empty() {
            println!("{name}: {}\n    {}", parts[0], wrong.join("\n    "));
        }
        right += 5 - wrong.len();
        all += 5;
        lines += 1;
        perfect += usize::from(wrong.is_empty());
    }
    let score = 100.0 * right as f64 / all as f64;
    println!("{name}: {score:.1} % of the parts, {perfect} of {lines} events completely right\n");
    score
}

#[test]
fn typed_events_are_understood() {
    let practice = score("practice", include_str!("phrases/practice.txt"));
    let held_back = score("held back", include_str!("phrases/held_back.txt"));
    let norwegian = score("Norwegian", include_str!("phrases/norwegian.txt"));
    let norwegian_held_back = score("Norwegian, held back", include_str!("phrases/held_back_norwegian.txt"));
    // Raise these when the score goes up, so that it never goes down again.
    assert!(practice >= 99.0 && held_back >= 98.0);
    assert!(norwegian >= 99.0 && norwegian_held_back >= 95.0);
}

#[test]
fn a_time_without_a_day_is_the_next_one() {
    let starts = |now: &str, text: &str| {
        let typed = ReadText { text: text.into(), now: now.parse().unwrap(), time_zone: HOME.into(), clock_24: true };
        read_event(&typed, &[]).unwrap().when.start().strftime("%d %H:%M").to_string()
    };
    let (afternoon, night) = ("2026-12-22T14:30", "2026-12-22T23:36");
    assert_eq!(starts(afternoon, "Coffee at 16:00"), "22 16:00");
    assert_eq!(starts(afternoon, "Coffee at 9:00"), "23 09:00");
    assert_eq!(starts(afternoon, "Lunch from 14 to 15"), "22 14:00", "it is on right now");
    assert_eq!(starts(afternoon, "Tea today at 9"), "22 09:00", "somebody said so");
    assert_eq!(starts(night, "Coffee at 23:42"), "22 23:42");
    assert_eq!(starts(night, "Coffee"), "23 00:00");
    assert_eq!(starts(night, "Call in 20 minutes"), "22 23:56");
    assert_eq!(starts(night, "Call in 30 minutes"), "23 00:06");
    assert_eq!(starts(night, "Party at midnight"), "23 00:00");
}
