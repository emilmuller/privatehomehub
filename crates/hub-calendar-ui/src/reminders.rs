//! Reminds people of what is coming up, wherever they are in the app and whatever is in front of it. A nudge does that
//! at the moment they chose, and from shortly before it starts, the pill at the edge of the screen says how long it takes.

use std::{collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::{App, Context, Task};
use hub_app::{
    About, Account, Deed, Front, Live, LiveAbout, Nudge, Or, Says, all_live, end_live, keep, line, nudge, nudges,
    on_change, online, show_live, take_back,
};
use hub_calls_ui::can_join;
use hub_client::protocol::{
    Audience,
    calendar::*,
    notices::{Thing, ThingKind},
};
use hub_ui::Icon;
use jiff::{SignedDuration, Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{TOPICS, layout, open::open_event_from_afar, words};

/// How far ahead to look. The longest reminder people can choose is a week.
const DAYS: i32 = 30;
/// A computer that was asleep does not wake timers up at the right time, so the clock is looked at this often.
const LOOK: Duration = Duration::from_secs(10);
/// Whoever opens the app late still hears about what is about to begin.
const MISSED: SignedDuration = SignedDuration::from_mins(60);
const AGAIN: SignedDuration = SignedDuration::from_mins(10);
/// How long before it starts an event is in the pill, if its reminders do not say something else.
const SOON: i64 = 10;
/// A reminder may bring it there earlier, but not by more than this.
const SOONEST: i64 = 15;
/// Whoever is late still wants to join.
const LATE: SignedDuration = SignedDuration::from_mins(5);
/// How long the pill says all of it, before it only says how long it takes.
const LARGE: Duration = Duration::from_secs(8);

/// One reminder of one occurrence.
#[derive(Debug, Clone, PartialEq)]
struct Due {
    at: Timestamp,
    occurrence: Occurrence,
}

impl Due {
    /// The same for every reminder of an occurrence, because the next one makes the one before it pointless.
    fn id(&self) -> String {
        let Occurrence { event, starts_at, title, .. } = &self.occurrence;
        format!("{ID}{} {starts_at} {title}", event.unwrap_or_default())
    }
}

const ID: &str = "calendar ";
/// The same for those in the pill.
const STARTS: &str = "starts ";

/// How many minutes it takes until an occurrence starts, if that is so soon that a person wants to see it all the time.
/// 0 and less from the moment when it has started.
fn starts_in(occurrence: &Occurrence, person: Uuid, now: Timestamp) -> Option<i64> {
    // What somebody wants no reminder of may start without them.
    if occurrence.reminders.is_empty() || layout::is_bar(occurrence) || !is_on_for(occurrence, person) {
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
    !declined && occurrence.status != EventStatus::Cancelled
}

/// The reminders after one moment and until another, for a person. The latest one of each occurrence is enough.
fn due(occurrences: &[Occurrence], person: Uuid, after: Timestamp, until: Timestamp) -> Vec<Due> {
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

/// Keeps an eye on the clock for as long as somebody is signed in.
pub struct Reminders {
    occurrences: Vec<Occurrence>,
    /// None until the hub has answered.
    calendars: Option<HashMap<Uuid, Calendar>>,
    /// Everything until here has been said.
    said: Timestamp,
    /// What somebody wants to hear again.
    again: Vec<Due>,
    today: Date,
    asked: u64,
    _clock: Task<()>,
}

pub fn start(cx: &mut App) {
    keep(cx, Reminders::new);
}

impl Reminders {
    fn new(cx: &mut Context<Self>) -> Self {
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                if this.update(cx, |this: &mut Self, cx| this.look(cx)).is_err() {
                    return;
                }
            }
        });
        let now = Timestamp::now();
        let mut reminders = Self {
            occurrences: vec![],
            calendars: None,
            said: now.checked_sub(MISSED).unwrap_or(now),
            again: vec![],
            today: Date::default(),
            asked: 0,
            _clock: clock,
        };
        reminders.load(cx);
        on_change(cx, TOPICS, |this, cx| this.load(cx));
        reminders
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.today = ZonedDateTime::now().date();
        self.asked += 1;
        let asked = self.asked;
        let request = AgendaRequest {
            from: self.today,
            to: words::days_after(self.today, DAYS),
            time_zone: hub_client::time_zone(),
            calendars: vec![],
        };
        let session = Account::session(cx);
        let call = online(cx, async move { tokio::try_join!(session.agenda(&request), session.calendars()) });
        cx.spawn(async move |this, cx| {
            // Without an answer, what is known is still better than nothing.
            let Ok((agenda, calendars)) = call.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.occurrences = agenda.occurrences;
                this.calendars = Some(calendars.into_iter().map(|calendar| (calendar.id, calendar)).collect());
                this.forget_what_is_gone(cx);
                this.look(cx);
            });
        })
        .detach();
    }

    /// Somebody deleted or moved an event while its reminder is on the screen.
    fn forget_what_is_gone(&mut self, cx: &mut Context<Self>) {
        let there: Vec<String> = self
            .occurrences
            .iter()
            .map(|occurrence| Due { at: occurrence.starts_at, occurrence: occurrence.clone() }.id())
            .collect();
        self.again.retain(|due| there.contains(&due.id()));
        for id in nudges(cx).into_iter().filter(|id| id.starts_with(ID)) {
            if !there.iter().any(|known| *known == id.as_ref()) {
                take_back(&id, cx);
            }
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let now = ZonedDateTime::now();
        if now.date() != self.today {
            self.load(cx);
        }
        let now = now.timestamp();
        // An answer that comes later may know of reminders before this moment.
        if self.calendars.is_none() {
            return;
        }
        let person = cx.global::<Account>().me.person.id;
        let mut all = due(&self.occurrences, person, self.said, now);
        self.said = self.said.max(now);
        let (again, later) = std::mem::take(&mut self.again).into_iter().partition(|due| due.at <= now);
        self.again = later;
        all.extend::<Vec<_>>(again);
        for due in all {
            self.remind(due, cx);
        }
        self.show_what_starts(person, now, cx);
    }

    /// Keeps in the pill what starts soon.
    fn show_what_starts(&self, person: Uuid, now: Timestamp, cx: &mut Context<Self>) {
        let starts = self.occurrences.iter().filter_map(|one| Some((one, starts_in(one, person, now)?)));
        let lives: Vec<_> = starts.map(|(occurrence, minutes)| self.live(occurrence, minutes, cx)).collect();
        let ids: Vec<_> = all_live(cx).into_iter().map(|shown| shown.live.id).collect();
        for id in ids.iter().filter(|id| id.starts_with(STARTS) && !lives.iter().any(|live| live.id == **id)) {
            end_live(id, cx);
        }
        for live in lives {
            show_live(live, cx);
        }
    }

    fn live(&self, occurrence: &Occurrence, minutes: i64, cx: &App) -> Live {
        let calendar = self.calendars.as_ref().and_then(|calendars| calendars.get(&occurrence.calendar));
        let icon = occurrence.icon.as_ref().or_else(|| calendar?.details.icon.as_ref());
        let (when, short) = match minutes {
            ..=0 => ("Now".to_owned(), "Now".to_owned()),
            minutes => (format!("In {minutes} min"), format!("{minutes} min")),
        };
        let join = occurrence.meeting.filter(|chat| can_join(*chat, cx)).map(|chat| Deed {
            name: "Join".into(),
            icon: Some(Icon::Video),
            then: Rc::new(move |cx: &mut App| hub_calls_ui::meet(chat, true, cx)),
        });
        let id = format!("{STARTS}{} {}", occurrence.event.unwrap_or_default(), occurrence.starts_at);
        let front = icon.map_or(Front::Icon(Icon::Calendar), |icon| Front::Emoji(icon.into()));
        let says = says(occurrence, calendar, "Upcoming event", "", &when);
        let open = {
            let occurrence = occurrence.clone();
            move |cx: &mut App| open_event_from_afar(occurrence.clone(), cx)
        };
        Live {
            short: short.into(),
            stage: u8::from(minutes <= 0),
            large_for: LARGE,
            stays: true,
            deeds: join.into_iter().collect(),
            ..Live::new(id, LiveAbout::Events, front, says, open)
        }
    }

    fn remind(&self, due: Due, cx: &mut Context<Self>) {
        let occurrence = &due.occurrence;
        let open = {
            let occurrence = occurrence.clone();
            Rc::new(move |cx: &mut App| {
                open_event_from_afar(occurrence.clone(), cx);
            })
        };
        let again = {
            let (this, due) = (cx.entity().downgrade(), due.clone());
            Rc::new(move |cx: &mut App| {
                let at = Timestamp::now().saturating_add(AGAIN).unwrap_or(Timestamp::MAX);
                let _ = this.update(cx, |this, _| this.again.push(Due { at, ..due.clone() }));
            })
        };
        // Joining is what somebody wants to do then.
        let or = match occurrence.meeting.filter(|chat| can_join(*chat, cx)) {
            Some(chat) => Or::Press("Join".into(), Rc::new(move |cx| hub_calls_ui::meet(chat, true, cx))),
            None => Or::Press("Snooze for 10 minutes".into(), again),
        };
        let calendar = self.calendars.as_ref().and_then(|calendars| calendars.get(&occurrence.calendar));
        let icon = occurrence.icon.as_ref().or_else(|| calendar?.details.icon.as_ref());
        let when = when(occurrence, Timestamp::now(), &TimeZone::system());
        nudge(
            Nudge {
                id: due.id().into(),
                about: About::Reminders,
                says: says(occurrence, calendar, "Reminder", icon.map_or("", String::as_str), &when),
                open,
                or: Some(or),
                thing: occurrence.event.map(|event| {
                    let day = occurrence.starts_at.to_zoned_datetime(TimeZone::system()).date();
                    Thing::new(ThingKind::Event, format!("{event}@{day}"))
                }),
            },
            cx,
        );
    }
}

/// What to say about an event. `kind` is all that others may know, and `icon` stands before its name.
fn says(occurrence: &Occurrence, calendar: Option<&Calendar>, kind: &'static str, icon: &str, when: &str) -> Says {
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
fn when(occurrence: &Occurrence, now: Timestamp, zone: &TimeZone) -> String {
    // The day and the hour, because "in 5 minutes" is wrong as soon as somebody reads it later.
    let starts = zone.to_datetime(occurrence.starts_at);
    let day = match (starts.date() - zone.to_datetime(now).date()).get_days() {
        ..=0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        2..7 => starts.strftime("%A").to_string(),
        _ => starts.strftime("%A %-d %B").to_string(),
    };
    let is_whole_day = layout::is_bar(occurrence);
    if is_whole_day { day } else { format!("{day} at {}", hub_ui::region().time(starts.time())) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::next;

    #[test]
    fn reminds_once_and_only_of_what_matters() {
        let at = |time: &str| format!("2026-12-22T{time}:00Z").parse::<Timestamp>().unwrap();
        let me = Uuid::from_u128(1);
        let mut dentist = next::tests::event("2026-12-22T12:00:00Z", "2026-12-22T13:00:00Z");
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
    fn says_how_long_it_takes_from_shortly_before_until_shortly_after() {
        let at = |time: &str| format!("2026-12-22T{time}Z").parse::<Timestamp>().unwrap();
        let me = Uuid::from_u128(1);
        let mut dentist = next::tests::event("2026-12-22T12:00:00Z", "2026-12-22T13:00:00Z");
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
        let mut dentist = next::tests::event("2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z");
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
            let when = when(&dentist, "2026-12-22T09:00:00Z".parse().unwrap(), &zone);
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
