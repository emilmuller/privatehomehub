use hub_dates::{
    DateError, catalogue, day_start, describe, describe_task, end_on, expand, happens_at, move_rule, next,
    read::{KnownPerson, read_event, read_task},
    stop_before, tidy_rule, time_zone, without_end,
};
use hub_protocol::calendar::{Anchor, DayRule, Meaning, ReadText, Repeat, Shift, When};
use jiff::civil::{Date, DateTime, date};
use uuid::Uuid;

const HOME: &str = "Europe/Copenhagen";

fn times(start: &str, end: &str) -> When {
    When::Times {
        start: start.parse().unwrap(),
        end: end.parse().unwrap(),
        time_zone: HOME.into(),
        end_time_zone: None,
    }
}

fn days(first: Date, last: Date) -> When {
    When::Days { first, last }
}

fn rule(text: &str) -> Repeat {
    Repeat::Rule { rule: text.into() }
}

fn special(id: &str) -> Repeat {
    Repeat::Days { days: catalogue::get(id).unwrap().rule.clone(), until: None }
}

/// The starts between two days.
fn starts(when: &When, repeat: &Repeat, from: Date, to: Date) -> Vec<String> {
    let zone = time_zone(HOME).unwrap();
    let found = expand(when, Some(repeat), day_start(from, &zone), day_start(to, &zone), &zone).unwrap();
    found.iter().map(|found| found.original.to_string()).collect()
}

#[test]
fn a_time_stays_the_same_when_clocks_change() {
    let zone = time_zone(HOME).unwrap();
    let when = times("2026-10-19T17:00", "2026-10-19T18:00");
    let (from, to) = (day_start(date(2026, 10, 19), &zone), day_start(date(2026, 11, 3), &zone));
    let found = expand(&when, Some(&rule("FREQ=WEEKLY")), from, to, &zone).unwrap();
    let utc: Vec<_> = found.iter().map(|found| found.starts_at.to_string()).collect();
    assert_eq!(utc, ["2026-10-19T15:00:00Z", "2026-10-26T16:00:00Z", "2026-11-02T16:00:00Z"]);
}

#[test]
fn events_that_began_earlier_still_show() {
    let holiday = days(date(2026, 7, 1), date(2026, 7, 14));
    let zone = time_zone(HOME).unwrap();
    let range = |a, b| expand(&holiday, None, day_start(a, &zone), day_start(b, &zone), &zone).unwrap().len();
    assert_eq!(range(date(2026, 7, 14), date(2026, 7, 15)), 1);
    assert_eq!(range(date(2026, 7, 15), date(2026, 7, 16)), 0);
    assert_eq!(range(date(2026, 6, 30), date(2026, 7, 1)), 0);
    let night = times("2026-07-01T23:00", "2026-07-02T07:00");
    let found = expand(
        &night,
        Some(&rule("FREQ=DAILY")),
        day_start(date(2026, 7, 5), &zone),
        day_start(date(2026, 7, 6), &zone),
        &zone,
    );
    assert_eq!(found.unwrap().len(), 2);
}

#[test]
fn special_days_move_the_start_to_the_first_one() {
    let zone = time_zone(HOME).unwrap();
    let (when, repeat) =
        tidy_rule(&days(date(2026, 12, 22), date(2026, 12, 22)), &special("full-moon"), &zone).unwrap();
    assert_eq!(when, days(date(2026, 12, 24), date(2026, 12, 24)));
    assert_eq!(describe(&when, &repeat), "Every full moon");
    let found = next(&when, &repeat, 3, &zone).unwrap();
    assert!(found.iter().all(|found| found.moment.is_some()));
    assert_eq!(
        starts(&when, &repeat, date(2027, 1, 1), date(2027, 3, 1)),
        ["2027-01-22T00:00:00", "2027-02-21T00:00:00"]
    );
}

#[test]
fn rules_can_be_combined() {
    let DayRule { anchor, .. } = catalogue::get("easter-sunday").unwrap().rule.clone();
    let repeat = Repeat::Days {
        days: DayRule { anchor, shifts: vec![Shift::Days { days: -14 }] },
        until: Some(date(2028, 12, 31)),
    };
    let when = days(date(2027, 1, 1), date(2027, 1, 1));
    assert_eq!(
        starts(&when, &repeat, date(2027, 1, 1), date(2040, 1, 1)),
        ["2027-03-14T00:00:00", "2028-04-02T00:00:00"]
    );
    assert_eq!(describe(&when, &repeat), "Every year, 2 weeks before Easter Sunday, until 31 December 2028");
}

#[test]
fn birthdays_in_another_calendar() {
    let zone = time_zone("Asia/Shanghai").unwrap();
    let when = days(date(2026, 2, 17), date(2026, 2, 17));
    let (when, repeat) = tidy_rule(&when, &rule("RSCALE=CHINESE;FREQ=YEARLY"), &zone).unwrap();
    let found = next(&when, &repeat, 3, &zone).unwrap();
    let found: Vec<_> = found.iter().map(|found| found.original.date()).collect();
    assert_eq!(found, [date(2026, 2, 17), date(2027, 2, 6), date(2028, 1, 26)]);
}

#[test]
fn ends_are_understood_as_other_calendars_write_them() {
    let zone = time_zone(HOME).unwrap();
    let when = times("2026-01-05T09:00", "2026-01-05T10:00");
    // Eight in the morning in UTC is nine in Copenhagen, so the 19th still counts.
    let (when, repeat) = tidy_rule(&when, &rule("FREQ=WEEKLY;UNTIL=20260119T080000Z"), &zone).unwrap();
    assert_eq!(repeat, rule("FREQ=WEEKLY;UNTIL=20260119T090000"));
    assert_eq!(starts(&when, &repeat, date(2026, 1, 1), date(2027, 1, 1)).len(), 3);
    assert_eq!(describe(&when, &repeat), "Every Monday, until 19 January 2026");
}

#[test]
fn an_end_replaces_the_old_one() {
    let (day, last) = (date(2026, 12, 22), date(2027, 1, 2));
    let daily = rule("FREQ=DAILY;COUNT=3");
    let ends = end_on(&days(day, day), &daily, last);
    assert_eq!(ends, rule("FREQ=DAILY;UNTIL=20270102"));
    assert_eq!(without_end(&ends), (rule("FREQ=DAILY"), Some(last)));
    assert_eq!(without_end(&daily), (daily.clone(), None));
    let timed = end_on(&times("2026-12-22T17:00", "2026-12-22T18:00"), &ends, last);
    assert_eq!(timed, rule("FREQ=DAILY;UNTIL=20270102T235959"));
}

#[test]
fn splitting_keeps_every_occurrence_once() {
    let zone = time_zone(HOME).unwrap();
    let when = times("2026-01-05T09:00", "2026-01-05T10:00");
    let at: DateTime = "2026-02-02T09:00".parse().unwrap();
    for text in ["FREQ=WEEKLY;COUNT=10", "FREQ=WEEKLY;UNTIL=20260309T090000"] {
        let (before, after) = stop_before(&when, &rule(text), at, &zone).unwrap();
        let later = times("2026-02-02T09:00", "2026-02-02T10:00");
        let all = |when, repeat| starts(when, repeat, date(2026, 1, 1), date(2027, 1, 1));
        let joined = [all(&when, &before), all(&later, &after)].concat();
        assert_eq!(joined, all(&when, &rule(text)), "{text}");
        assert_eq!(joined.len(), 10);
    }
}

#[test]
fn dragging_moves_the_rule_along() {
    let (tuesday, wednesday) = (date(2026, 12, 22), date(2026, 12, 23));
    let moved = |text| move_rule(&rule(text), tuesday, wednesday);
    assert_eq!(moved("FREQ=WEEKLY;BYDAY=TU;UNTIL=20270301T090000"), rule("FREQ=WEEKLY;BYDAY=WE;UNTIL=20270301T090000"));
    assert_eq!(moved("RSCALE=CHINESE;FREQ=YEARLY"), rule("RSCALE=CHINESE;FREQ=YEARLY"));
}

#[test]
fn nonsense_is_refused() {
    let zone = time_zone(HOME).unwrap();
    let when = times("2026-01-05T09:00", "2026-01-05T10:00");
    for text in [
        "",
        "FREQ=SOMETIMES",
        "FREQ=SECONDLY",
        "FREQ=DAILY;INTERVAL=0",
        "FREQ=DAILY;UNTIL=ÅÅÅÅÅ",
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30",
    ] {
        assert!(tidy_rule(&when, &rule(text), &zone).is_err(), "{text}");
    }
    assert_eq!(hub_dates::check_when(&times("2026-01-05T09:00", "2026-01-05T08:00")), Err(DateError::EndsBeforeStart));
    let far = DayRule { anchor: Anchor::Date { month: 1, day: 1 }, shifts: vec![Shift::Days { days: i32::MIN }; 9] };
    assert!(hub_dates::check_rule(&far).is_err());
    assert!(!happens_at(&when, &rule("FREQ=WEEKLY"), "2026-01-06T09:00".parse().unwrap(), &zone).unwrap());
}

/// Reads a text on Tuesday, 22 December 2026 at half past two.
fn read(text: &str) -> (String, hub_protocol::calendar::EventDraft) {
    let person = |id, name: &str, birthday| KnownPerson {
        id: Uuid::from_u128(id),
        name: name.into(),
        birthday,
        is_contact: id > 10,
    };
    let people = [
        person(1, "Emma Møller", Some(date(2018, 5, 4))),
        person(2, "Anna Berg", None),
        person(3, "Anna Lund", None),
        person(11, "Selma Vik", None),
        person(12, "May Dahl", None),
        person(13, "Emma Strand", None),
        person(14, "Dag Holm", None),
        person(15, "Oslo Dental", None),
    ];
    let typed = ReadText {
        text: text.into(),
        now: "2026-12-22T14:30".parse().unwrap(),
        time_zone: HOME.into(),
        clock_24: false,
    };
    let draft = read_event(&typed, &people).unwrap();
    let when = match &draft.when {
        When::Days { first, last } => format!("{first}..{last}"),
        When::Times { start, end, .. } => format!("{start}..{end}"),
    };
    let summary =
        format!("{} | {when} | {} | {}", draft.title, draft.repeats.as_deref().unwrap_or("once"), draft.location);
    (summary, draft)
}

#[test]
fn plain_english_becomes_events() {
    let mut wrong = Vec::new();
    for (text, expected) in [
        (
            "Lunch with Anna on Friday at 1 at Noma",
            "Lunch with Anna | 2026-12-25T13:00:00..2026-12-25T14:00:00 | once | Noma",
        ),
        ("Swimming every Tuesday 5pm-6pm", "Swimming | 2026-12-22T17:00:00..2026-12-22T18:00:00 | Every Tuesday | "),
        ("Moon walk every full moon", "Moon walk | 2026-12-24..2026-12-24 | Every full moon | "),
        (
            "Moon walk every full moon at 9pm",
            "Moon walk | 2026-12-24T21:00:00..2026-12-24T22:00:00 | Every full moon | ",
        ),
        ("Brunch every Easter", "Brunch | 2027-03-28T11:00:00..2027-03-28T12:30:00 | Every Easter Sunday | "),
        ("Bake a cake the day before Mother's Day", "Bake a cake | 2027-05-08..2027-05-08 | once | "),
        (
            "Order flowers a week before each Mother's Day",
            "Order flowers | 2027-05-02..2027-05-02 | Every year, a week before Mother's Day | ",
        ),
        ("Fasting during Ramadan", "Fasting | 2027-02-08..2027-03-08 | once | "),
        ("Party on Emma's birthday", "Party | 2027-05-04..2027-05-04 | once | "),
        (
            "Pay rent on the last day of every month",
            "Pay rent | 2026-12-31..2026-12-31 | Every month on the last day | ",
        ),
        ("Call grandma", "Call grandma | 2026-12-22T15:00:00..2026-12-22T16:00:00 | once | "),
        ("", " | 2026-12-22T15:00:00..2026-12-22T16:00:00 | once | "),
    ] {
        let (summary, _) = read(text);
        if summary != expected {
            wrong.push(format!("{text}: {summary}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn people_are_recognised_when_it_is_clear_who() {
    let (_, draft) = read("Dentist with Emma tomorrow at 10");
    assert_eq!(draft.people, [Uuid::from_u128(1)]);
    assert!(draft.words.iter().any(|word| word.meaning == Meaning::Person));
    // There are two called Anna.
    assert!(read("Dentist with Anna tomorrow at 10").1.people.is_empty());
    assert_eq!(read("Dentist with Anna Lund tomorrow at 10").1.people, [Uuid::from_u128(3)]);
}

#[test]
fn contacts_come_along_when_something_is_with_them() {
    let mut wrong = Vec::new();
    for (text, people, guests) in [
        ("Lunch with Selma on Friday at 12", vec![], vec!["Selma Vik"]),
        ("Lunsj med Selma og Dag på fredag kl 12", vec![], vec!["Selma Vik", "Dag Holm"]),
        ("Dinner with Emma, Selma and May on Friday", vec![1], vec!["Selma Vik", "May Dahl"]),
        // Whoever lives here is meant before somebody else with the same first name.
        ("Dinner with Emma on Friday", vec![1], vec![]),
        ("Dinner with Emma Strand on Friday", vec![], vec!["Emma Strand"]),
        ("Holiday in May", vec![], vec![]),
        ("Write to Selma on Friday", vec![], vec![]),
        ("Leo to the dentist at Oslo Dental tomorrow at 9", vec![], vec![]),
    ] {
        let (summary, draft) = read(text);
        let found: Vec<&str> = draft.guests.iter().map(|guest| guest.name.as_str()).collect();
        if draft.people != people.into_iter().map(Uuid::from_u128).collect::<Vec<_>>() || found != guests {
            wrong.push(format!("{text}: {summary}, with {:?} and {found:?}", draft.people));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let (summary, _) = read("Lunch with May on Friday at 12");
    assert_eq!(summary, "Lunch with May | 2026-12-25T12:00:00..2026-12-25T13:00:00 | once | ");
}

#[test]
fn a_task_can_count_from_when_it_was_done() {
    let read = |text: &str| {
        let typed = ReadText {
            text: text.into(),
            now: date(2026, 12, 26).at(0, 0, 0, 0),
            time_zone: "UTC".into(),
            clock_24: true,
        };
        let (draft, repeat) = read_task(&typed, &[]).unwrap();
        let said = repeat.map(|repeat| describe_task(&repeat, draft.when.start().date())).unwrap_or_default();
        (draft.title, said)
    };
    for (text, title, repeats) in [
        ("Clean the filter 3 months after completion", "Clean the filter", "3 months after completion"),
        ("Clean the filter three months after it was last done", "Clean the filter", "3 months after completion"),
        ("Cut the grass every week after it\u{2019}s done", "Cut the grass", "1 week after completion"),
        ("Water the plants 10 days after someone did it", "Water the plants", "10 days after completion"),
        ("Descale the kettle a month after we've done it", "Descale the kettle", "1 month after completion"),
        ("Rense filteret 3 måneder etter at det ble gjort", "Rense filteret", "3 months after completion"),
        ("Vaske bilen to uker etter fullføring", "Vaske bilen", "2 weeks after completion"),
        ("Water the plants every Monday", "Water the plants", "Every Monday"),
        ("Call the dentist a week after the operation", "", ""),
    ] {
        let found = read(text);
        assert_eq!(found.1, repeats, "{text}");
        if !title.is_empty() {
            assert_eq!(found.0, title, "{text}");
        }
    }
    assert_eq!(read("3 months after completion"), (String::new(), "3 months after completion".into()));
}

#[test]
fn every_other_week_begins_with_the_next_one() {
    let first = |text: &str| {
        let now = date(2026, 12, 26).at(0, 0, 0, 0);
        let typed = ReadText { text: text.into(), now, time_zone: "UTC".into(), clock_24: true };
        read_event(&typed, &[]).unwrap().when.start().date()
    };
    assert_eq!(first("Bins every other Friday"), date(2027, 1, 1));
    assert_eq!(first("Change the sheets every 2 weeks on Saturday"), date(2026, 12, 26));
    assert_eq!(first("Pay rent every 2 months on the 1st"), date(2027, 1, 1));
}
