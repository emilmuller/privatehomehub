//! Families with days that do and do not fit together.

use std::collections::HashMap;

use hub_notice::Asked;
use hub_protocol::{
    Audience,
    calendar::*,
    notices::{Does, Notice, Weight},
    weather::{Forecast, Sky, WeatherHour},
};
use jiff::{
    SignedDuration, Timestamp, ToSpan,
    civil::{Date, DateTime, date},
    tz::TimeZone,
};
use uuid::Uuid;

use crate::{
    absences::{self, Absence, Kind},
    brief::{Facts, day_to_show},
    known::{Known, Mark, Plan, Somebody},
    nature::{Nature, words_of},
    noticing,
};

const BOB: Uuid = Uuid::from_u128(1);
const ALICE: Uuid = Uuid::from_u128(2);
const LEO: Uuid = Uuid::from_u128(3);
const ROSE: Uuid = Uuid::from_u128(4);
const EMMA: Uuid = Uuid::from_u128(5);

const FAMILY: Uuid = Uuid::from_u128(10);
const WORK: Uuid = Uuid::from_u128(11);
const OWN: Uuid = Uuid::from_u128(12);

/// A Monday.
const TODAY: Date = date(2026, 12, 7);

/// The Bergs, seen by one of them on Monday at a time such as `08:00`.
fn known(me: Uuid, now: &str) -> Known {
    let zone = TimeZone::get("Europe/Copenhagen").unwrap();
    let now = moment(TODAY, now, &zone);
    let somebody = |id, name: &str, born, has_account, carers: &[Uuid]| Somebody {
        id,
        name: name.into(),
        has_account,
        birthday: Some(born),
        carers: carers.to_vec(),
    };
    Known {
        asked: Asked { user: me, person: me, now, zone, clock_24: true },
        people: vec![
            somebody(BOB, "Bob Berg", date(1986, 3, 14), true, &[]),
            somebody(ALICE, "Alice Berg", date(1988, 8, 2), true, &[]),
            somebody(LEO, "Leo Berg", date(2018, 5, 30), false, &[BOB, ALICE]),
            somebody(ROSE, "Rose Hill", date(1957, 11, 23), true, &[]),
        ],
        plans: vec![],
        marks: vec![],
        weather: None,
        invited_by: HashMap::new(),
        has_ai: true,
    }
}

fn calendar(id: Uuid) -> Calendar {
    let (name, audience, people) = match id {
        WORK => ("Alice's work", Audience::Home, vec![ALICE]),
        OWN => ("Personal", Audience::Private, vec![]),
        _ => ("Family", Audience::Home, vec![]),
    };
    let details = CalendarDetails {
        name: name.into(),
        description: String::new(),
        color: "#3F7AE0".into(),
        icon: None,
        people,
        content: CalendarContent::Events,
    };
    Calendar { id, audience, version: 1, details, to_add: None }
}

fn moment(day: Date, clock: &str, zone: &TimeZone) -> Timestamp {
    zone.to_timestamp(clock_on(day, clock)).unwrap()
}

fn clock_on(day: Date, clock: &str) -> DateTime {
    let (hour, minute) = clock.split_once(':').unwrap();
    day.at(hour.parse().unwrap(), minute.parse().unwrap(), 0, 0)
}

impl Known {
    /// So many days from today, such as `16:30-17:45`, or nothing for the whole day.
    fn with(mut self, calendar: Uuid, title: &str, day: i32, clock: &str, people: &[Uuid]) -> Self {
        let day = TODAY.saturating_add(day.days());
        let zone = self.asked.zone.clone();
        let (when, starts_at, ends_at) = match clock.split_once('-') {
            Some((start, end)) => {
                // Until `00:45` is in the night after, and until `+3 16:00` is three days later.
                let (days, end) = match end.split_once(' ') {
                    Some((days, end)) => (days.parse().unwrap(), end),
                    None => (i32::from(clock_on(day, end) < clock_on(day, start)), end),
                };
                let last = day.saturating_add(days.days());
                let when = When::Times {
                    start: clock_on(day, start),
                    end: clock_on(last, end),
                    time_zone: "Europe/Copenhagen".into(),
                    end_time_zone: None,
                };
                (when, moment(day, start, &zone), moment(last, end, &zone))
            }
            // `+3` is whole days until three days later.
            None => {
                let days: i32 = if clock.is_empty() { 0 } else { clock.parse().unwrap() };
                let last = day.saturating_add(days.days());
                let after = moment(last.tomorrow().unwrap(), "0:00", &zone);
                (When::Days { first: day, last }, moment(day, "0:00", &zone), after)
            }
        };
        let it = Occurrence {
            calendar,
            event: Some(Uuid::from_u128(100 + self.plans.len() as u128)),
            audience: None,
            original: None,
            title: title.into(),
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
            people: people.iter().map(|person| Participant { person: *person, reply: Reply::Yes }).collect(),
            guests: vec![],
            reminders: vec![],
            meeting: None,
        };
        let nature = Nature::guess(&words_of(&it));
        let plan = Plan::new(it, Some(&self::calendar(calendar)), self.asked.person, nature);
        self.plans.push(plan);
        self.plans.sort_by_key(|plan| plan.it.starts_at);
        self
    }

    fn last(&mut self, title: &str) -> &mut Plan {
        self.plans.iter_mut().find(|plan| plan.it.title == title).unwrap()
    }

    /// What falls from the sky, hour by hour from midnight today.
    fn weather(mut self, sky: impl Fn(i64) -> (Sky, f64, f64)) -> Self {
        let midnight = moment(TODAY, "0:00", &self.asked.zone);
        let hour = |ahead: i64| {
            let (kind, precipitation, temperature) = sky(ahead);
            let from = midnight + SignedDuration::from_hours(ahead);
            WeatherHour { precipitation, wind: 3., clouds: 1., ..WeatherHour::new(from, 1, kind, temperature) }
        };
        let hours = (0..72).map(hour).collect();
        self.weather = Some(Forecast::new("Europe/Copenhagen", midnight, hours, vec![]));
        self
    }

    fn notices(&self) -> Vec<Notice> {
        noticing::all(self)
    }

    fn kinds(&self) -> Vec<String> {
        self.notices().into_iter().map(|notice| notice.kind).collect()
    }

    fn brief(&self) -> String {
        Facts::new(self, day_to_show(self)).brief().text()
    }
}

#[test]
fn somebody_has_to_take_the_child_when_both_parents_are_busy() {
    let known = known(BOB, "08:00")
        .with(FAMILY, "Dentist with Leo", 2, "14:15-15:00", &[LEO])
        .with(WORK, "Quarterly review", 2, "13:00-14:30", &[])
        .with(OWN, "Guitar with Sam", 2, "14:00-16:00", &[]);
    let notices = known.notices();
    let [notice] = notices.as_slice() else { panic!("{notices:#?}") };
    assert_eq!(notice.title, "Nobody can take Leo to the dentist");
    assert_eq!(notice.text, "Wednesday at 14:15. You have a private event, and Alice has Quarterly review.");
    assert_eq!(notice.weight, Weight::Matters);
    let labels: Vec<&str> = notice.presses.iter().map(|press| press.label.as_str()).collect();
    assert_eq!(labels, ["Ask Rose", "I'll go"]);
    let Does::Write { to, text } = &notice.presses[0].does else { panic!("{notice:#?}") };
    assert_eq!(*to, ROSE);
    assert_eq!(text, "Could you take Leo to the dentist on Wednesday, from 14:15 to 15:00? None of us is free then.");
}

#[test]
fn it_also_counts_when_nobody_can_fetch_them() {
    let known = known(ALICE, "20:00").with(FAMILY, "Playdate with Leo", 1, "14:00-17:00", &[LEO]).with(
        FAMILY,
        "Parents' evening",
        1,
        "16:45-18:00",
        &[BOB, ALICE],
    );
    let notices = known.notices();
    assert_eq!(notices[0].title, "Nobody can pick up Leo from a playdate");
    assert_eq!(notices[0].weight, Weight::Urgent);
}

#[test]
fn a_child_is_no_problem_when_somebody_goes_along_or_nobody_has_to() {
    let busy = |known: Known| {
        known.with(WORK, "Quarterly review", 2, "13:00-16:00", &[]).with(FAMILY, "Course", 2, "13:00-16:00", &[BOB])
    };
    assert_eq!(busy(known(BOB, "08:00")).with(FAMILY, "Zoo", 2, "14:00-15:00", &[LEO, ROSE]).kinds().len(), 0);
    assert_eq!(busy(known(BOB, "08:00")).with(FAMILY, "Homework with Leo", 2, "14:00-15:00", &[LEO]).kinds().len(), 0);
    // It is up to the parents, and not up to whoever else sees it.
    assert_eq!(busy(known(ROSE, "08:00")).with(FAMILY, "Dentist", 2, "14:00-15:00", &[LEO]).kinds().len(), 0);
}

#[test]
fn something_new_for_a_child_asks_who_goes() {
    let mut known = known(BOB, "08:00").with(FAMILY, "Dentist with Leo", 1, "14:15-15:00", &[LEO]);
    let notices = known.notices();
    assert_eq!((notices[0].title.as_str(), notices[0].text.as_str()), ("Who takes Leo?", "Dentist tomorrow at 14:15."));
    // Alice cannot, so it asks her to ask Bob.
    let for_her = self::known(ALICE, "08:00")
        .with(FAMILY, "Dentist with Leo", 1, "14:15-15:00", &[LEO])
        .with(WORK, "Quarterly review", 1, "13:00-16:00", &[])
        .notices();
    assert_eq!(for_her[0].text, "Dentist tomorrow at 14:15. You have Quarterly review.");
    assert_eq!(for_her[0].presses.iter().map(|press| press.label.as_str()).collect::<Vec<_>>(), ["Ask Bob", "I'll go"]);
    // What is on every week has found its way.
    known.last("Dentist with Leo").it.original = Some(TODAY.at(14, 15, 0, 0));
    assert!(known.notices().is_empty());
}

#[test]
fn two_things_at_once_are_noticed_unless_one_is_the_frame_of_the_other() {
    let clash =
        known(ALICE, "08:00").with(WORK, "Night shift", 1, "21:30-23:59", &[]).with(OWN, "Yoga", 1, "20:30-22:00", &[]);
    let notices = clash.notices();
    assert_eq!(notices[0].title, "You have a schedule conflict tomorrow");
    assert_eq!(notices[0].text, "Yoga ends at 22:00, and Night shift starts at 21:30.");
    assert!(notices[0].private, "one of them is nobody else's business");

    let fine = known(ALICE, "08:00")
        .with(WORK, "Work", 1, "09:00-17:00", &[])
        .with(OWN, "Lunch with Priya", 1, "12:00-13:00", &[])
        .with(OWN, "Yoga", 1, "17:00-18:00", &[])
        .with(WORK, "Project deadline", 1, "", &[])
        .with(FAMILY, "Pizza night", 1, "17:30-19:00", &[]);
    assert_eq!(fine.kinds().len(), 0);
}

#[test]
fn a_plumber_needs_somebody_at_home() {
    let known = known(BOB, "08:00")
        .with(FAMILY, "Plumber", 1, "08:00-10:00", &[])
        .with(WORK, "Conference in Lisbon", 1, "", &[])
        .with(OWN, "Run", 1, "07:30-08:30", &[]);
    let notices = known.notices();
    assert_eq!(notices[0].title, "Nobody is home tomorrow at 08:00");
    assert_eq!(notices[0].text, "Plumber. You have a private event, and Alice has Conference in Lisbon.");
}

#[test]
fn rain_matters_outdoors_and_snow_is_what_some_go_out_for() {
    let sky = |kind| move |hour: i64| if (24..48).contains(&hour) { (kind, 1.2, 6.) } else { (Sky::Cloudy, 0., 6.) };
    let plans = || {
        let known = known(BOB, "08:00").with(FAMILY, "Football", 1, "16:30-17:45", &[BOB]);
        known.with(FAMILY, "Dentist", 1, "12:00-12:30", &[BOB])
    };
    let wet = plans().weather(sky(Sky::Rain)).notices();
    assert_eq!(wet.len(), 1);
    assert_eq!((wet[0].title.as_str(), wet[0].text.as_str()), ("Rain during Football", "Tomorrow at 16:30."));
    assert!(plans().weather(sky(Sky::Snow)).notices().is_empty());
}

#[test]
fn the_first_frost_is_worth_a_word() {
    let known = known(BOB, "08:00").weather(|hour| (Sky::Clear, 0., if (22..30).contains(&hour) { -2. } else { 5. }));
    let notices = known.notices();
    assert_eq!(
        (notices[0].title.as_str(), notices[0].text.as_str()),
        ("Freezing temperatures from 22:00", "Until 06:00. Roads may be slippery.")
    );
    let known = super::tests::known(BOB, "17:20");
    let known = known.weather(|hour| (Sky::Clear, 0., if (39..45).contains(&hour) { -2. } else { 5. }));
    assert_eq!(known.notices()[0].title, "Freezing temperatures tomorrow from 15:00");
    let cold = super::tests::known(BOB, "08:00").weather(|_| (Sky::Clear, 0., -2.));
    assert!(cold.notices().is_empty(), "in the cold it is nothing new");
}

#[test]
fn an_invitation_waits_for_an_answer() {
    let mut known = known(ALICE, "08:00").with(FAMILY, "Dinner at Oslo Court", 4, "19:00-21:00", &[BOB, ALICE]);
    let event = known.last("Dinner at Oslo Court").it.event.unwrap();
    known.last("Dinner at Oslo Court").it.people[1].reply = Reply::Waiting;
    known.invited_by.insert(event, BOB);
    let notices = known.notices();
    assert_eq!(notices[0].title, "Dinner at Oslo Court?");
    assert_eq!(notices[0].text, "Friday at 19:00. Bob asks if you are coming.");
    known.invited_by.insert(event, ALICE);
    assert!(known.notices().is_empty(), "nobody invites themselves");
}

#[test]
fn birthdays_come_early_enough_for_a_present() {
    let mut known = known(BOB, "08:00");
    let mark = |person, title: &str, days: i32| Mark {
        title: title.into(),
        day: TODAY.saturating_add(days.days()),
        person: Some(person),
    };
    known.marks = vec![mark(ROSE, "Rose turns 69", 0), mark(LEO, "Leo turns 8", 3), mark(BOB, "Bob turns 40", 1)];
    let notices = known.notices();
    let titles: Vec<_> = notices.iter().map(|notice| (notice.title.as_str(), notice.text.as_str())).collect();
    assert_eq!(titles, [("Rose turns 69", "Today."), ("Leo turns 8", "Thursday.")]);
    assert_eq!(notices[0].presses[0].label, "Send a message");
}

#[test]
fn the_night_the_clocks_change_is_an_hour_longer() {
    let mut known = known(BOB, "08:00");
    known.asked.now = "2026-10-24T18:00:00Z".parse().unwrap();
    let notices = known.notices();
    assert_eq!(notices[0].title, "Clocks go back an hour");
    assert_eq!(notices[0].text, "Tomorrow. You get an hour more sleep.");
}

#[test]
fn a_day_fits_into_a_sentence() {
    assert_eq!(known(BOB, "08:00").brief(), "Nothing planned today.");
    let one = || known(BOB, "08:00").with(FAMILY, "Football with Leo", 0, "16:30-17:45", &[BOB, LEO]);
    assert_eq!(one().brief(), "Football with Leo at 16:30 is the only event today.");
    let two = one().with(OWN, "Run", 0, "09:00-09:45", &[]);
    assert_eq!(two.brief(), "A private event at 09:00, then Football with Leo at 16:30.");
    let three = two.with(FAMILY, "Movie night", 0, "19:30-22:00", &[]);
    assert_eq!(three.brief(), "Three events today, from a private event at 09:00 to Movie night at 19:30.");
    let without = known(BOB, "08:00").with(FAMILY, "Swimming", 0, "15:00-16:00", &[LEO]);
    assert_eq!(without.brief(), "Nothing planned for you today. Leo has Swimming at 15:00.");
    let hers = known(BOB, "08:00").with(FAMILY, "Choir", 0, "18:00-19:00", &[ALICE]);
    assert_eq!(hers.brief(), "Nothing planned for you today.");
    let both = without.with(FAMILY, "Coffee", 0, "13:00-14:00", &[BOB]);
    assert_eq!(both.brief(), "Coffee at 13:00 is your only event today. Leo has Swimming at 15:00.");
    let late = known(BOB, "17:05").with(OWN, "Run", 0, "09:00-09:45", &[]);
    let late = late.with(FAMILY, "Football with Leo", 0, "16:30-17:45", &[LEO]);
    assert_eq!(late.brief(), "Nothing more planned for you today. Football with Leo is on until 17:45.");
    let feast = Mark { title: "Saint Nicholas Day".into(), day: TODAY, person: None };
    let known = Known { marks: vec![feast], ..known(BOB, "08:00") };
    assert_eq!(known.brief(), "Saint Nicholas Day. Nothing planned today.");
    let feast = Mark { title: "Saint Lucy's Day".into(), day: TODAY.tomorrow().unwrap(), person: None };
    let known = Known { marks: vec![feast], ..self::known(BOB, "20:10") };
    let known =
        known.with(FAMILY, "Swimming", 1, "15:00-16:00", &[BOB]).with(FAMILY, "Movie night", 1, "19:30-22:00", &[]);
    assert_eq!(known.brief(), "Tomorrow: Saint Lucy's Day. Swimming at 15:00, then Movie night at 19:30.");
}

#[test]
fn what_the_sentence_names_is_said() {
    let named = |known: &Known| Facts::new(known, day_to_show(known)).named().len();
    let one = known(BOB, "08:00").with(FAMILY, "Football with Leo", 0, "16:30-17:45", &[BOB, LEO]);
    assert_eq!(named(&one), 1);
    let many = one.with(OWN, "Run", 0, "09:00-09:45", &[]).with(FAMILY, "Movie night", 0, "19:30-22:00", &[]);
    assert_eq!(named(&many), 0);
    assert_eq!(named(&known(BOB, "08:00").with(FAMILY, "Swimming", 0, "15:00-16:00", &[LEO])), 1);
}

#[test]
fn heavy_snow_is_said_once() {
    let snow = |much: f64| {
        known(BOB, "08:00").weather(move |hour| match hour {
            20..26 => (Sky::Snow, much, -2.),
            _ => (Sky::Cloudy, 0., -2.),
        })
    };
    let facts = |known: &Known| Facts::new(known, TODAY).text();
    let (light, heavy) = (snow(0.5), snow(2.));
    assert_eq!(light.brief(), "Nothing planned today. Snow from 20:00.");
    assert!(light.kinds().is_empty() && facts(&light).contains("snow in the evening"));
    assert_eq!(heavy.brief(), "Nothing planned today.");
    assert_eq!(heavy.kinds(), ["heavy-snow"]);
    assert!(facts(&heavy).ends_with("Weather: It's freezing.\n"), "the AI does not say it again either");
}

#[test]
fn in_the_evening_it_is_about_tomorrow() {
    let known =
        |now| known(BOB, now).with(FAMILY, "Movie night", 0, "20:30-22:00", &[]).with(OWN, "Run", 1, "7:00-7:45", &[]);
    assert_eq!(known("20:10").brief(), "Movie night at 20:30 is the only event today.");
    assert_eq!(known("20:40").brief(), "A private event at 07:00 is the only event tomorrow.");
    assert_eq!(
        known("12:00").with(OWN, "Lunch", 0, "11:00-11:30", &[]).brief(),
        "Movie night at 20:30 is the last event today."
    );
}

#[test]
fn what_goes_on_past_midnight_belongs_to_the_evening() {
    let party = |now| known(BOB, now).with(FAMILY, "Party", 0, "21:30-00:45", &[]);
    assert_eq!(party("20:10").brief(), "Party at 21:30 is the only event today.");
    assert_eq!(party("22:00").brief(), "Nothing planned tomorrow.");
    let yesterday = |now| known(BOB, now).with(FAMILY, "Party", -1, "21:30-00:45", &[]);
    assert_eq!(yesterday("00:10").brief(), "Party until 00:45, then nothing else.");
    assert_eq!(yesterday("08:00").brief(), "Nothing planned today.");
    let shift = known(BOB, "22:15").with(FAMILY, "Night shift", 0, "22:00-07:00", &[]);
    assert_eq!(shift.brief(), "Tomorrow: Night shift until 07:00, then nothing else.");
}

#[test]
fn what_takes_several_days_says_so_on_each() {
    let trip = |now, day| known(BOB, now).with(FAMILY, "Cabin trip", day, "10:00-+3 16:00", &[]);
    assert_eq!(trip("12:00", 0).brief(), "Cabin trip until Thursday at 16:00, then nothing else.");
    assert_eq!(trip("08:00", -1).brief(), "Cabin trip is on today.");
    assert_eq!(trip("08:00", -3).brief(), "Cabin trip until 16:00, then nothing else.");
    let full = trip("08:00", -3).with(FAMILY, "Dinner", 0, "18:00-19:00", &[]).with(OWN, "Run", 0, "20:00-20:30", &[]);
    assert_eq!(
        full.brief(),
        "Cabin trip until 16:00, then two more events today. The last is a private event at 20:00."
    );
}

#[test]
fn the_words_of_the_ai_have_to_be_true() {
    let known = known(BOB, "08:00").with(FAMILY, "Football with Leo", 0, "16:30-17:45", &[BOB, LEO]);
    let facts = Facts::new(&known, TODAY);
    let brief = facts.read("Nothing before [football with Leo](1) at 16:30.").unwrap();
    assert_eq!(brief.text(), "Nothing before football with Leo at 16:30.");
    assert_eq!(brief.pieces.len(), 3);
    assert_eq!(brief.pieces[1].opens, known.plans[0].thing());
    for wrong in
        ["Football is at 15:30.", "Take [the bus](2) to football.", "Football [with Leo is on.", "One.\nTwo.", ""]
    {
        assert_eq!(facts.read(wrong), None, "{wrong}");
    }
}

#[test]
fn the_facts_stay_the_same_until_something_changes() {
    let known = |now| known(BOB, now).with(FAMILY, "Football with Leo", 0, "16:30-17:45", &[BOB, LEO]);
    let name = |known: Known| Facts::new(&known, TODAY).name();
    assert_eq!(name(known("08:00")), name(known("12:00")));
    assert_ne!(name(known("08:00")), name(known("18:00")));
}

/// Who it is, and the days from today.
fn absent(all: &[Absence]) -> Vec<(Option<Uuid>, Kind, i32, i32)> {
    let days = |day: Date| (day - TODAY).get_days();
    let mut found: Vec<_> =
        all.iter().map(|one| (one.person, one.kind, days(one.starts_on), days(one.back_on))).collect();
    found.sort_by_key(|(person, _, starts, _)| (*starts, *person));
    found
}

#[test]
fn whoever_is_away_or_ill_is_known_with_the_days() {
    use Kind::{Away, Unwell};
    let of = |known: &Known| absent(&absences::of_the_home(known, &[]));
    let home = known(BOB, "08:00")
        // They leave in the evening and are back for dinner, so the first day and the last are not lost.
        .with(FAMILY, "Conference in Lisbon", 1, "18:00-+3 11:00", &[BOB])
        .with(FAMILY, "Leo is ill", 2, "", &[LEO])
        .with(FAMILY, "Boat trip", 5, "09:00-18:00", &[ALICE])
        .with(WORK, "Business trip", 8, "06:00-+1 20:00", &[]);
    assert_eq!(
        of(&home),
        [
            (Some(BOB), Away, 2, 4),
            (Some(LEO), Unwell, 2, 3),
            // A calendar can say whose events it has.
            (Some(ALICE), Away, 8, 10),
        ]
    );
    // Whoever is only gone during the day can do everything at home, and so can somebody whose trip was cancelled.
    let mut home = known(BOB, "08:00").with(FAMILY, "Holiday in Spain", 3, "+13", &[BOB]);
    assert_eq!(of(&home), [(Some(BOB), Away, 3, 17)]);
    home.last("Holiday in Spain").it.status = EventStatus::Cancelled;
    assert_eq!(of(&home), []);
}

#[test]
fn nobody_is_at_home_when_all_who_live_there_are_away() {
    use Kind::Away;
    let of = |known: &Known, off: &[_]| absent(&absences::of_the_home(known, off));
    // Rose does not live here, and Leo comes along.
    let together = known(BOB, "08:00").with(FAMILY, "Holiday in Spain", 3, "+13", &[BOB, ALICE]);
    assert_eq!(
        of(&together, &[]),
        [(None, Away, 3, 17), (Some(BOB), Away, 3, 17), (Some(ALICE), Away, 3, 17), (Some(LEO), Away, 3, 17),]
    );
    // An account does not make somebody old enough to stay alone for two weeks.
    let with_emma = |born| {
        let mut known = known(BOB, "08:00").with(FAMILY, "Holiday in Spain", 3, "+13", &[BOB, ALICE]);
        known.people.push(Somebody {
            id: EMMA,
            name: "Emma Berg".into(),
            has_account: true,
            birthday: Some(born),
            carers: vec![BOB, ALICE],
        });
        of(&known, &[]).contains(&(Some(EMMA), Away, 3, 17))
    };
    assert_eq!([date(2012, 1, 9), date(2009, 1, 9)].map(with_emma), [true, false]);
    // Each for themselves, and only at the same time for some days.
    let apart = known(BOB, "08:00").with(FAMILY, "Conference in Lisbon", 1, "+3", &[BOB]).with(
        WORK,
        "Business trip",
        3,
        "+5",
        &[],
    );
    let source = |known: &Known, title| {
        let it = &known.plans.iter().find(|plan| plan.it.title == title).unwrap().it;
        (it.event.unwrap(), it.original)
    };
    assert_eq!(
        of(&apart, &[]),
        [(Some(BOB), Away, 1, 5), (None, Away, 3, 5), (Some(ALICE), Away, 3, 9), (Some(LEO), Away, 3, 5),]
    );
    // Somebody said that everything goes on during one of them, so somebody is there.
    assert_eq!(of(&apart, &[source(&apart, "Conference in Lisbon")]).len(), 2);
}

#[test]
fn what_only_one_of_them_can_see_does_not_reach_the_others() {
    let bob = known(BOB, "08:00").with(OWN, "Weekend trip for our anniversary", 4, "+2", &[]);
    assert_eq!(absences::of_the_home(&bob, &[]), []);
    assert_eq!(absent(&absences::of_one(&bob)), [(Some(BOB), Kind::Away, 4, 7)]);
    // In their own calendar it can also be about somebody else, and that is not them.
    let bob = known(BOB, "08:00").with(OWN, "Holiday of Alice", 4, "+2", &[ALICE]);
    assert_eq!(absences::of_one(&bob), []);
}

#[test]
fn it_only_asks_who_is_away_when_nobody_can_tell() {
    let trip = |me, people: &[Uuid]| known(me, "08:00").with(FAMILY, "Holiday in Spain", 5, "+13", people).notices();
    assert_eq!(trip(BOB, &[ALICE]).len(), 0);
    let notices = trip(BOB, &[]);
    let [notice] = notices.as_slice() else { panic!("{notices:#?}") };
    assert_eq!(notice.title, "Who's going to Holiday in Spain?");
    assert_eq!(notice.text, "Starts on Saturday. Their tasks at home can then wait or go to someone else.");
    let labels: Vec<&str> = notice.presses.iter().map(|press| press.label.as_str()).collect();
    assert_eq!(labels, ["Everyone", "Just me", "Alice"]);
    let everyone = format!("{:?}", notice.presses[0].does);
    assert_eq!([BOB, ALICE, LEO, ROSE].map(|one| everyone.contains(&one.to_string())), [true, true, true, false]);
    assert_eq!(trip(ROSE, &[]).len(), 0, "it is not her home");
}
