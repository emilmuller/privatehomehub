//! What the title of a new event says about the rest of it, such as "Swimming with Leo every Tuesday at 5".
//!
//! Many people type the whole thing in the first field and press Save. The form follows what they type, where they see it.

use hub_dates::read::{KnownPerson, read_event_on};
use hub_protocol::{
    Person,
    calendar::{EventDraft, Meaning, ReadText, When},
};

/// The event as the title says it, for a form that shows `form` as its time. `None` if the title is only a title.
///
/// What it does not say stays as the form has it: "Dentist at 9" is on the day that somebody chose in the calendar, and
/// "Dentist on Friday" at the time.
pub fn from_title(typed: &ReadText, people: &[Person], form: &When) -> Option<EventDraft> {
    let known =
        |person: &Person| KnownPerson { id: person.id, name: person.name.clone(), birthday: None, is_contact: false };
    let known: Vec<KnownPerson> = people.iter().map(known).collect();
    let chosen = Some(form.start().date()).filter(|day| *day != typed.now.date());
    let mut draft = read_event_on(chosen, typed, &known).ok()?;
    // The day can also be what it is about, such as the Christmas dinner.
    let says_when = draft.words.iter().any(|part| {
        let words = typed.text.get(part.start..part.end).unwrap_or_default();
        matches!(part.meaning, Meaning::When | Meaning::Repeat)
            && !draft.title.split_whitespace().any(|word| word == words)
    });
    if !says_when || draft.title.is_empty() {
        return None;
    }
    if let (When::Days { first, last }, When::Times { start, end, .. }) = (&draft.when, form)
        && first == last
    {
        let start_then = first.to_datetime(start.time());
        draft.when = When::Times {
            start: start_then,
            end: start_then.saturating_add(*end - *start),
            time_zone: typed.time_zone.clone(),
            end_time_zone: None,
        };
    }
    Some(draft)
}

#[cfg(test)]
mod tests {
    use jiff::{
        ToSpan,
        civil::{DateTime, date},
    };
    use uuid::Uuid;

    use super::*;

    /// On a Saturday at half past ten, with this day and time in the form.
    fn read(text: &str, form: DateTime) -> Option<(String, String, bool, usize)> {
        let typed = ReadText {
            text: text.into(),
            now: date(2026, 12, 26).at(10, 30, 0, 0),
            time_zone: "Europe/Oslo".into(),
            clock_24: true,
        };
        let form = When::Times {
            start: form,
            end: form.saturating_add(1.hour()),
            time_zone: typed.time_zone.clone(),
            end_time_zone: None,
        };
        let leo = Person { id: Uuid::from_u128(1), name: "Leo Berg".into() };
        let draft = from_title(&typed, &[leo], &form)?;
        let when = match &draft.when {
            When::Days { first, last } => format!("{first} to {last}"),
            When::Times { start, end, .. } => format!("{} to {}", start.strftime("%F %H:%M"), end.strftime("%H:%M")),
        };
        Some((draft.title, when, draft.repeat.is_some(), draft.people.len()))
    }

    fn some(title: &str, when: &str, repeats: bool, people: usize) -> Option<(String, String, bool, usize)> {
        Some((title.into(), when.into(), repeats, people))
    }

    #[test]
    fn the_whole_event_can_be_in_the_title() {
        let today = date(2026, 12, 26).at(11, 0, 0, 0);
        let title = "Swimming with Leo every Tuesday at 17:00";
        assert_eq!(read(title, today), some("Swimming with Leo", "2026-12-29 17:00 to 18:00", true, 1));
        assert_eq!(read("Dentist tomorrow at 9", today), some("Dentist", "2026-12-27 09:00 to 10:00", false, 0));
        assert_eq!(read("Cabin 28 to 30 December", today), some("Cabin", "2026-12-28 to 2026-12-30", false, 0));
    }

    #[test]
    fn what_it_does_not_say_stays() {
        let chosen = date(2027, 1, 6).at(15, 0, 0, 0);
        assert_eq!(read("Dentist at 9", chosen), some("Dentist", "2027-01-06 09:00 to 10:00", false, 0));
        assert_eq!(read("Dentist on Friday", chosen), some("Dentist", "2027-01-01 15:00 to 16:00", false, 0));
    }

    #[test]
    fn a_title_is_only_a_title() {
        let today = date(2026, 12, 26).at(11, 0, 0, 0);
        for title in ["Dentist", "Swimming with Leo", "Christmas dinner", "Meeting 2", "Friday", ""] {
            assert_eq!(read(title, today), None, "{title}");
        }
    }
}
