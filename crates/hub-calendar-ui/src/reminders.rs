//! Reminds people of what is coming up, wherever they are in the app and whatever is in front of it.

use std::{collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::{App, Context, SharedString, Task};
use hub_app::{About, Account, Nudge, Says, keep, line, nudge, nudges, on_change, online, take_back};
use hub_calls_ui::can_join;
use hub_client::protocol::{Audience, calendar::*};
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

/// The reminders after one moment and until another, for a person. The latest one of each occurrence is enough.
fn due(occurrences: &[Occurrence], person: Uuid, after: Timestamp, until: Timestamp) -> Vec<Due> {
    let mut found: Vec<Due> = vec![];
    for occurrence in occurrences {
        let declined = occurrence.people.iter().any(|who| who.person == person && who.reply == Reply::No);
        if declined || occurrence.status == EventStatus::Cancelled || occurrence.ends_at <= until {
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
        let or: (SharedString, Rc<dyn Fn(&mut App)>) = match occurrence.meeting.filter(|chat| can_join(*chat, cx)) {
            Some(chat) => ("Join".into(), Rc::new(move |cx: &mut App| hub_calls_ui::meet(chat, true, cx))),
            None => ("Snooze for 10 minutes".into(), again),
        };
        let calendar = self.calendars.as_ref().and_then(|calendars| calendars.get(&occurrence.calendar));
        nudge(
            Nudge {
                id: due.id().into(),
                about: About::Reminders,
                says: says(occurrence, calendar, Timestamp::now(), &TimeZone::system()),
                open,
                or: Some(or),
            },
            cx,
        );
    }
}

fn says(occurrence: &Occurrence, calendar: Option<&Calendar>, now: Timestamp, zone: &TimeZone) -> Says {
    let title = if occurrence.title.is_empty() { "Untitled" } else { &occurrence.title };
    let icon = occurrence.icon.as_ref().or_else(|| calendar?.details.icon.as_ref());
    let title = icon.map_or_else(|| title.to_owned(), |icon| format!("{icon} {title}"));
    let when = when(occurrence, now, zone);
    let place = Some(&occurrence.location).filter(|place| !place.is_empty());
    let nothing = line("Reminder", when.clone());
    Says {
        everything: line(title.clone(), place.map_or_else(|| when.clone(), |place| format!("{when} · {place}"))),
        // What the family has in its calendar is no secret of one of them.
        name: match calendar {
            Some(Calendar { audience: Audience::Home, .. }) => line(title, when),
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
            super::says(&dentist, calendar, "2026-12-22T09:00:00Z".parse().unwrap(), &zone)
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
