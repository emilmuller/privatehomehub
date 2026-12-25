use hub_calendar_ui::layout::{Bar, bars, blocks, days, month_weeks};
use hub_protocol::calendar::{EventStatus, Look, Occurrence, When};
use jiff::civil::{Weekday, date};
use jiff::tz::TimeZone;
use uuid::Uuid;

fn zone() -> TimeZone {
    TimeZone::get("Europe/Copenhagen").unwrap()
}

fn occurrence(when: When) -> Occurrence {
    let moment = |time: jiff::civil::DateTime| zone().to_timestamp(time).unwrap();
    let (starts_at, ends_at) = match &when {
        When::Days { first, last } => (moment(first.at(0, 0, 0, 0)), moment(last.tomorrow().unwrap().at(0, 0, 0, 0))),
        When::Times { start, end, .. } => (moment(*start), moment(*end)),
    };
    Occurrence {
        calendar: Uuid::nil(),
        event: None,
        audience: None,
        original: None,
        title: String::new(),
        when,
        starts_at,
        ends_at,
        moment: None,
        location: String::new(),
        notes: String::new(),
        sky: None,
        color: None,
        icon: None,
        look: Look::Event,
        check: None,
        to_move: None,
        busy: true,
        status: EventStatus::Confirmed,
        people: vec![],
        guests: vec![],
        reminders: vec![],
        meeting: None,
    }
}

fn whole(from: i8, to: i8) -> Occurrence {
    occurrence(When::Days { first: date(2027, 5, from), last: date(2027, 5, to) })
}

fn timed(start: &str, end: &str) -> Occurrence {
    let (start, end) = (start.parse().unwrap(), end.parse().unwrap());
    occurrence(When::Times { start, end, time_zone: "Europe/Copenhagen".into(), end_time_zone: None })
}

#[test]
fn months_show_the_weeks_they_are_in() {
    let weeks = month_weeks(date(2027, 5, 15), Weekday::Monday);
    assert_eq!((weeks.len(), weeks[0]), (6, date(2027, 4, 26)));
    assert_eq!(month_weeks(date(2027, 5, 15), Weekday::Sunday)[0], date(2027, 4, 25));
    // February 2027 is exactly four weeks from a Monday.
    assert_eq!(month_weeks(date(2027, 2, 1), Weekday::Monday).len(), 4);
}

#[test]
fn bars_never_overlap() {
    let all = [whole(1, 4), whole(4, 5), whole(5, 20), whole(7, 7), whole(12, 12)];
    let items = all.iter().enumerate().map(|(index, occurrence)| {
        let (first, last) = days(occurrence, &zone());
        (index, first, last)
    });
    let found = bars(items, date(2027, 5, 3), 7);
    let bar = |index, lane, from, to, continues_before, continues_after| Bar {
        index,
        lane,
        from,
        to,
        continues_before,
        continues_after,
    };
    let expected = [
        bar(0, 0, 0, 1, true, false),
        bar(1, 1, 1, 2, false, false),
        bar(2, 0, 2, 6, false, true),
        bar(3, 1, 4, 4, false, false),
    ];
    assert_eq!(found, expected);
}

#[test]
fn what_overlaps_stays_readable() {
    let all = [
        timed("2027-05-04T09:00", "2027-05-04T12:00"),
        timed("2027-05-04T09:00", "2027-05-04T10:00"),
        timed("2027-05-04T10:00", "2027-05-04T11:00"),
        timed("2027-05-04T09:30", "2027-05-04T09:45"),
        timed("2027-05-04T12:00", "2027-05-04T13:00"),
        timed("2027-05-04T22:00", "2027-05-05T06:00"),
        whole(4, 4),
    ];
    let found = blocks(all.iter().enumerate(), date(2027, 5, 4), &zone());
    let of = |index| {
        let block = found.iter().find(|block| block.index == index).unwrap();
        ((block.left * 100.0).round() as i32, (block.width * 100.0).round() as i32, block.on_top)
    };
    // Three begin at about nine. The one at ten lies on the long one, and leaves its edge free.
    assert_eq!([of(0), of(1), of(3)], [(0, 33, false), (33, 33, false), (67, 33, false)]);
    assert_eq!([of(2), of(4), of(5)], [(16, 84, true), (0, 100, false), (0, 100, false)]);
    assert_eq!(found.len(), 6);
    for (n, a) in found.iter().enumerate() {
        for b in &found[n + 1..] {
            let apart = a.top + a.height <= b.top + 1e-6 || b.top + b.height <= a.top + 1e-6;
            let beside = a.left + a.width <= b.left + 1e-6 || b.left + b.width <= a.left + 1e-6;
            let name_shows = b.top - a.top >= 0.75 / 24.0 - 1e-6;
            assert!(apart || beside || (b.on_top && name_shows && b.left > a.left));
        }
    }
    // The night shift goes on the next morning.
    let next = blocks(all.iter().enumerate(), date(2027, 5, 5), &zone());
    assert_eq!((next.len(), next[0].top, next[0].height), (1, 0.0, 0.25));
    assert_eq!(days(&timed("2027-05-04T22:00", "2027-05-05T00:00"), &zone()).1, date(2027, 5, 4));
}
