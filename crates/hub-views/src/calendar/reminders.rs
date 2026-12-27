//! When to remind somebody of an event, and what to say then.

use hub_protocol::{Audience, calendar::*};
use hub_words::{Region, Says, line};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use uuid::Uuid;

use super::is_bar;

/// How long before it starts an event is on the screen all the time, if its reminders do not say something else.
const SOON: i64 = 10;
/// A reminder may bring it there earlier, but not by more than this.
const SOONEST: i64 = 15;
/// Whoever is late still wants to join.
const LATE: SignedDuration = SignedDuration::from_mins(5);

/// One reminder of one occurrence.
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub at: Timestamp,
    pub occurrence: Occurrence,
}

/// What [`Due::id`] begins with.
pub const REMINDER: &str = "calendar ";

impl Due {
    /// The same for every reminder of an occurrence, because the next one makes the one before it pointless.
    pub fn id(&self) -> String {
        let Occurrence { event, starts_at, title, .. } = &self.occurrence;
        format!("{REMINDER}{} {starts_at} {title}", event.unwrap_or_default())
    }
}

/// How many minutes it takes until an occurrence starts, if that is so soon that a person wants to see it all the time.
/// 0 and less from the moment when it has started.
pub fn starts_in(occurrence: &Occurrence, person: Uuid, now: Timestamp) -> Option<i64> {
    // What somebody wants no reminder of may start without them, and a task does not start.
    let is_task = matches!(occurrence.look, Look::Task { .. });
    if occurrence.reminders.is_empty() || is_task || is_bar(occurrence) || !is_on_for(occurrence, person) {
        return None;
    }
    let left = occurrence.starts_at.duration_since(now);
    let minutes = left.as_secs().div_euclid(60) + i64::from(left.as_secs().rem_euclid(60) > 0);
    let early = occurrence.reminders.iter().map(|minutes| i64::from(*minutes)).filter(|minutes| *minutes <= SOONEST);
    let soon = early.max().unwrap_or(SOON).max(SOON);
    let is_over = -left >= LATE || occurrence.ends_at <= now;
    (minutes <= soon && !is_over).then_some(minutes)
}

fn is_on_for(occurrence: &Occurrence, person: Uuid) -> bool {
    let declined = occurrence.people.iter().any(|who| who.person == person && who.reply == Reply::No);
    // A task is only for those who do it, as long as it isn't done. If nobody has taken it, it is for everyone.
    let is_mine = match occurrence.look {
        Look::Task { done } => {
            !done && (occurrence.people.is_empty() || occurrence.people.iter().any(|who| who.person == person))
        }
        _ => true,
    };
    !declined && is_mine && occurrence.status != EventStatus::Cancelled
}

/// The reminders after one moment and until another, for a person. The latest one of each occurrence is enough.
pub fn due(occurrences: &[Occurrence], person: Uuid, after: Timestamp, until: Timestamp) -> Vec<Due> {
    let mut found: Vec<Due> = vec![];
    for occurrence in occurrences {
        if !is_on_for(occurrence, person) || occurrence.ends_at <= until {
            continue;
        }
        let moments = occurrence.reminders.iter().filter_map(|minutes| {
            occurrence.starts_at.checked_sub(SignedDuration::from_mins(i64::from(*minutes))).ok()
        });
        if let Some(at) = moments.filter(|at| after < *at && *at <= until).max() {
            found.push(Due { at, occurrence: occurrence.clone() });
        }
    }
    found.sort_by_key(|due| (due.at, due.occurrence.starts_at));
    found
}

/// What to say about an event. `kind` is all that others may know, and `icon` stands before its name.
pub fn says(occurrence: &Occurrence, calendar: Option<&Calendar>, kind: &'static str, icon: &str, when: &str) -> Says {
    let title = if occurrence.title.is_empty() { "Untitled" } else { &occurrence.title };
    let title = if icon.is_empty() { title.to_owned() } else { format!("{icon} {title}") };
    let place = Some(&occurrence.location).filter(|place| !place.is_empty());
    let nothing = line(kind, when.to_owned());
    Says {
        everything: line(title.clone(), place.map_or_else(|| when.to_owned(), |place| format!("{when} · {place}"))),
        // What the family has in its calendar is no secret of one of them.
        name: match calendar {
            Some(Calendar { audience: Audience::Home, .. }) => line(title, when.to_owned()),
            _ => nothing.clone(),
        },
        nothing,
    }
}

/// Such as `Today at 14:15`.
pub fn when(occurrence: &Occurrence, now: Timestamp, zone: &TimeZone, region: &Region) -> String {
    // The day and the hour, because "in 5 minutes" is wrong as soon as somebody reads it later.
    let starts = zone.to_datetime(occurrence.starts_at);
    let day = match (starts.date() - zone.to_datetime(now).date()).get_days() {
        ..=0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        2..7 => starts.strftime("%A").to_string(),
        _ => starts.strftime("%A %-d %B").to_string(),
    };
    let is_whole_day = is_bar(occurrence);
    if is_whole_day { day } else { format!("{day} at {}", region.time(starts.time())) }
}

/// What there is to choose, and how many minutes before the event that is.
pub const REMINDERS: [(&str, Option<i32>); 7] = [
    ("No reminder", None),
    ("When it starts", Some(0)),
    ("10 minutes before", Some(10)),
    ("30 minutes before", Some(30)),
    ("1 hour before", Some(60)),
    ("1 day before", Some(24 * 60)),
    ("1 week before", Some(7 * 24 * 60)),
];

/// Whole days start at midnight.
pub const DAY_REMINDERS: [(&str, Option<i32>); 5] = [
    ("No reminder", None),
    ("On the day at 9:00", Some(-9 * 60)),
    ("The day before at 9:00", Some(15 * 60)),
    ("The day before at 18:00", Some(6 * 60)),
    ("1 week before", Some(7 * 24 * 60 - 9 * 60)),
];

/// Such as `30 minutes before`. Other calendar programs know more kinds than the form has.
pub fn reminder(minutes: i32, whole_days: bool) -> String {
    let known: &[(&str, Option<i32>)] = if whole_days { &DAY_REMINDERS } else { &REMINDERS };
    if let Some((name, _)) = known.iter().find(|(_, known)| *known == Some(minutes)) {
        return (*name).into();
    }
    let side = if minutes < 0 { "after it starts" } else { "before" };
    let (count, unit) = match minutes.abs() {
        minutes if minutes % (24 * 60) == 0 => (minutes / (24 * 60), "day"),
        minutes if minutes % 60 == 0 => (minutes / 60, "hour"),
        minutes => (minutes, "minute"),
    };
    format!("{count} {unit}{} {side}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::ahead::tests::event;

    #[test]
    fn reminds_once_and_only_of_what_matters() {
        let at = |time: &str| format!("2026-12-22T{time}:00Z").parse::<Timestamp>().unwrap();
        let me = Uuid::from_u128(1);
        let mut dentist = event("2026-12-22T12:00:00Z", "2026-12-22T13:00:00Z");
        dentist.reminders = vec![60, 10];
        let list = [dentist.clone()];
        let found = |list: &[Occurrence], after: &str, until: &str| {
            due(list, me, at(after), at(until)).into_iter().map(|due| due.at).collect::<Vec<_>>()
        };
        assert_eq!(found(&list, "10:30", "11:00"), [at("11:00")]);
        assert!(found(&list, "11:00", "11:49").is_empty(), "it was said already");
        // After a long sleep, the last one says it all.
        assert_eq!(found(&list, "10:30", "11:55"), [at("11:50")]);
        assert!(found(&list, "10:30", "13:00").is_empty(), "it is over");

        dentist.people = vec![Participant { person: me, reply: Reply::No }];
        assert!(found(&[dentist], "10:30", "11:55").is_empty());
    }

    #[test]
    fn a_task_reminds_those_who_do_it_until_it_is_done() {
        let at = |time: &str| format!("2026-12-22T{time}:00Z").parse::<Timestamp>().unwrap();
        let (me, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut task = event("2026-12-22T12:00:00Z", "2026-12-22T12:30:00Z");
        (task.reminders, task.look) = (vec![0], Look::Task { done: false });
        let count = |task: &Occurrence| due(std::slice::from_ref(task), me, at("11:59"), at("12:00")).len();
        assert_eq!((count(&task), starts_in(&task, me, at("12:00"))), (1, None), "it does not start");
        let does = |person| vec![Participant { person, reply: Reply::Waiting }];
        task.people = does(other);
        assert_eq!(count(&task), 0);
        task.people = does(me);
        assert_eq!(count(&task), 1);
        task.look = Look::Task { done: true };
        assert_eq!(count(&task), 0);
    }

    #[test]
    fn says_how_long_it_takes_from_shortly_before_until_shortly_after() {
        let at = |time: &str| format!("2026-12-22T{time}Z").parse::<Timestamp>().unwrap();
        let me = Uuid::from_u128(1);
        let mut dentist = event("2026-12-22T12:00:00Z", "2026-12-22T13:00:00Z");
        dentist.reminders = vec![1440, 0];
        let takes = |event: &Occurrence, now: &str| starts_in(event, me, at(now));
        assert_eq!(takes(&dentist, "11:49:59"), None);
        assert_eq!(takes(&dentist, "11:50:00"), Some(10));
        assert_eq!(takes(&dentist, "11:58:30"), Some(2));
        assert_eq!(takes(&dentist, "11:59:59"), Some(1));
        assert_eq!(takes(&dentist, "12:00:00"), Some(0));
        assert!(takes(&dentist, "12:04:00").is_some_and(|minutes| minutes <= 0));
        assert_eq!(takes(&dentist, "12:05:00"), None);

        dentist.reminders = vec![60, 15];
        assert_eq!(takes(&dentist, "11:45:00"), Some(15), "together with its reminder");
        dentist.people = vec![Participant { person: me, reply: Reply::No }];
        assert_eq!(takes(&dentist, "11:55:00"), None);
        (dentist.people, dentist.reminders) = (vec![], vec![]);
        assert_eq!(takes(&dentist, "11:55:00"), None);
    }

    #[test]
    fn says_when_and_where_but_not_what_is_private() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let mut dentist = event("2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z");
        (dentist.title, dentist.location) = ("Dentist".into(), "Main Street 1".into());
        let mut calendar = Calendar {
            id: dentist.calendar,
            audience: Audience::Home,
            version: 1,
            to_add: None,
            details: CalendarDetails {
                name: "Home".into(),
                description: String::new(),
                color: "#3F7AE0".into(),
                icon: Some("🦷".into()),
                people: vec![],
                content: CalendarContent::Events,
            },
        };
        let says = |calendar: Option<&Calendar>| {
            let when = when(&dentist, "2026-12-22T09:00:00Z".parse().unwrap(), &zone, &Region::from_locale("nb-NO"));
            super::says(&dentist, calendar, "Reminder", "🦷", &when)
        };

        let all = says(Some(&calendar));
        assert_eq!(all.everything.title, "🦷 Dentist");
        let words = &all.everything.words;
        assert!(words.starts_with("Today at 10:20") && words.ends_with(" · Main Street 1"), "{words}");
        assert_eq!(all.name.title, "🦷 Dentist");
        assert!(!all.name.words.contains("Main Street"));
        assert_eq!(all.nothing.title, "Reminder");

        calendar.audience = Audience::Private;
        assert_eq!(says(Some(&calendar)).name, all.nothing);
        assert_eq!(says(None).name, all.nothing, "nobody knows whose it is");
    }
}
