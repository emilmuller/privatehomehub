//! Reminds people of what is coming up, wherever they are in the app and whatever is in front of it. A nudge does that
//! at the moment they chose, and from shortly before it starts, the pill at the edge of the screen says how long it takes.

use std::{collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::{App, Context, Task};
use hub_app::{
    About, Account, Deed, Front, Live, LiveAbout, Nudge, Or, all_live, end_live, keep, nudge, nudges, on_any_change,
    on_change, online, show_live, take_back,
};
use hub_client::protocol::{
    calendar::*,
    notices::{Thing, ThingKind},
};
use hub_ui::{Icon, region};
use hub_views::calendar::{
    ahead::{done, is_made_by_ai},
    reminders::{Due, REMINDER, due, says, starts_in, when},
};
use jiff::{SignedDuration, Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{
    TOPICS,
    meetings::{self, can_join},
    open::open_event_from_afar,
    words,
};

/// How far ahead to look. The longest reminder people can choose is a week.
const DAYS: i32 = 30;
/// A computer that was asleep does not wake timers up at the right time, so the clock is looked at this often.
const LOOK: Duration = Duration::from_secs(10);
/// Whoever opens the app late still hears about what is about to begin.
const MISSED: SignedDuration = SignedDuration::from_mins(60);
const AGAIN: SignedDuration = SignedDuration::from_mins(10);
/// Many changes in a row are one.
const SOON: Duration = Duration::from_secs(3);
/// How long the pill says all of it, before it only says how long it takes.
const LARGE: Duration = Duration::from_secs(8);

/// The ids of those in the pill begin with this.
const STARTS: &str = "starts ";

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
        on_any_change(cx, |this, cx| {
            let made = this.calendars.iter().flat_map(HashMap::values).filter(|calendar| is_made_by_ai(calendar));
            let made: Vec<Uuid> = made.map(|calendar| calendar.id).collect();
            if made.is_empty() {
                return Task::ready(());
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SOON).await;
                if let Ok(loading) = this.update(cx, |this, cx| this.load_made(made, cx)) {
                    loading.await;
                }
            })
        });
        reminders
    }

    /// Without any calendars, of all of them.
    fn days(&self, calendars: Vec<Uuid>) -> AgendaRequest {
        let to = words::days_after(self.today, DAYS);
        AgendaRequest { from: self.today, to, time_zone: hub_client::time_zone(), calendars }
    }

    /// Only what these calendars have, such as the tasks. They can change with anything on the hub.
    fn load_made(&self, calendars: Vec<Uuid>, cx: &mut Context<Self>) -> Task<()> {
        let (asked, request, session) = (self.asked, self.days(calendars.clone()), Account::session(cx));
        let call = online(cx, async move { session.agenda(&request).await });
        cx.spawn(async move |this, cx| {
            let Ok(agenda) = call.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.occurrences.retain(|one| !calendars.contains(&one.calendar));
                this.occurrences.extend(agenda.occurrences);
                this.forget_what_is_gone(cx);
                this.look(cx);
            });
        })
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.today = ZonedDateTime::now().date();
        self.asked += 1;
        let asked = self.asked;
        let request = self.days(vec![]);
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

    /// Somebody deleted or moved an event while its reminder is on the screen, or did what it is about.
    fn forget_what_is_gone(&mut self, cx: &mut Context<Self>) {
        let there: Vec<String> = self
            .occurrences
            .iter()
            .filter(|occurrence| done(occurrence) != Some(true))
            .map(|occurrence| Due { at: occurrence.starts_at, occurrence: occurrence.clone() }.id())
            .collect();
        self.again.retain(|due| there.contains(&due.id()));
        for id in nudges(cx).into_iter().filter(|id| id.starts_with(REMINDER)) {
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
            then: Rc::new(move |cx: &mut App| meetings::meet(chat, true, cx)),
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
            Some(chat) => Or::Press("Join".into(), Rc::new(move |cx| meetings::meet(chat, true, cx))),
            None => Or::Press("Snooze for 10 minutes".into(), again),
        };
        let calendar = self.calendars.as_ref().and_then(|calendars| calendars.get(&occurrence.calendar));
        let icon = occurrence.icon.as_ref().or_else(|| calendar?.details.icon.as_ref());
        let when = when(occurrence, Timestamp::now(), &TimeZone::system(), region());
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
