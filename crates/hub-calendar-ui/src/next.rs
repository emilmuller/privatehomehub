//! The next thing that is on: over the calendar, and on Home.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Context, Task, Window, div, px};
use hub_app::{Account, Loaded, go_to, on_change, online};
use hub_client::protocol::{Person, calendar::*};
use hub_ui::{
    ActiveStyle, Avatar, Icon, Picture, StyledText, Tile, front, glance, plate, region, two_lines, words_below,
};
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};

use crate::{CALENDAR, TOPICS, layout, open_event, tint::Tint, words};

/// What is on now or comes next. Things that take whole days only count if there is nothing else.
pub fn next(occurrences: &[Occurrence], now: Timestamp) -> Option<&Occurrence> {
    let ahead =
        occurrences.iter().filter(|o| o.look.is_happening() && o.status != EventStatus::Cancelled && o.ends_at > now);
    ahead.min_by_key(|o| (layout::is_bar(o), o.starts_at))
}

/// When that is, seen from now, such as `in 20 minutes` or `tomorrow at 14:15`.
pub fn when(occurrence: &Occurrence, now: Timestamp, zone: &TimeZone) -> String {
    let starts = zone.to_datetime(occurrence.starts_at);
    let days = (starts.date() - zone.to_datetime(now).date()).get_days();
    let day = match days {
        ..=0 => "today".into(),
        1 => "tomorrow".into(),
        2..7 => starts.strftime("%A").to_string(),
        _ => starts.strftime("%A %-d %B").to_string(),
    };
    if layout::is_bar(occurrence) {
        return day;
    }
    let time = region().time(starts.time());
    match (occurrence.starts_at.as_second() - now.as_second() + 59) / 60 {
        ..=0 => format!("until {}", region().time(zone.to_datetime(occurrence.ends_at).time())),
        1 => "in 1 minute".into(),
        minutes @ 2..60 => format!("in {minutes} minutes"),
        _ if days == 0 => format!("at {time}"),
        _ => format!("{day} at {time}"),
    }
}

/// The part of Home about it.
pub struct Next {
    known: Loaded<Known>,
    /// The day it was fetched on. A tablet on the wall can stay on Home for weeks.
    today: Date,
    asked: u64,
    _clock: Task<()>,
}

pub(crate) struct Known {
    pub occurrences: Vec<Occurrence>,
    pub calendars: Vec<Calendar>,
    pub people: Vec<Person>,
}

impl Next {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(20)).await;
                let there = this.update(cx, |this: &mut Self, cx| {
                    if this.today != ZonedDateTime::now().date() {
                        this.load(cx);
                    }
                    cx.notify();
                });
                if there.is_err() {
                    return;
                }
            }
        });
        let mut next = Self { known: Loaded::Loading, today: Date::default(), asked: 0, _clock: clock };
        next.load(cx);
        on_change(cx, TOPICS, |this, cx| this.load(cx));
        next
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.today = ZonedDateTime::now().date();
        self.asked += 1;
        let asked = self.asked;
        let request = AgendaRequest {
            from: self.today,
            to: words::days_after(self.today, 14),
            time_zone: hub_client::time_zone(),
            calendars: vec![],
        };
        let session = Account::session(cx);
        let call =
            online(
                cx,
                async move { tokio::try_join!(session.agenda(&request), session.calendars(), session.people()) },
            );
        cx.spawn(async move |this, cx| {
            // Without an answer, what was there stays. The page itself says what is wrong.
            let Ok((agenda, calendars, people)) = call.await else { return };
            let people = people.into_iter().map(|person| person.person).collect();
            let _ = this.update(cx, |this, cx| {
                if this.asked == asked {
                    this.known = Loaded::Ready(Known { occurrences: agenda.occurrences, calendars, people });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

pub(crate) struct Found {
    pub occurrence: Occurrence,
    /// What to call it, see [`Self::covered`].
    pub title: String,
    pub color: String,
    pub icon: Option<String>,
    pub people: Vec<Person>,
    /// Whether only the one who is signed in can see it.
    pub is_private: bool,
}

impl Found {
    /// The same where anybody in the room can read along: when a private one is, but not what.
    pub fn covered(self) -> Self {
        if !self.is_private {
            return self;
        }
        Self { title: covered_title(&self.occurrence).into(), icon: None, people: vec![], ..self }
    }
}

/// What a private one is called where anybody can read it.
pub(crate) fn covered_title(occurrence: &Occurrence) -> &'static str {
    if matches!(occurrence.look, Look::Task { .. }) { "Private task" } else { "Private event" }
}

/// What is on now or comes next, and what comes after that, for Home.
fn find(known: &Known, now: Timestamp) -> Vec<Found> {
    let mut found = Vec::new();
    if let Some(first) = next(&known.occurrences, now) {
        found.push(first);
        let rest: Vec<_> = known.occurrences.iter().filter(|other| !std::ptr::eq(*other, first)).cloned().collect();
        let second = next(&rest, now).and_then(|second| {
            known.occurrences.iter().find(|other| other.starts_at == second.starts_at && other.title == second.title)
        });
        found.extend(second);
    }
    found.into_iter().map(|occurrence| details(known, occurrence.clone()).covered()).collect()
}

pub(crate) fn details(known: &Known, occurrence: Occurrence) -> Found {
    let calendar = known.calendars.iter().find(|calendar| calendar.id == occurrence.calendar);
    let color = occurrence.color.clone().or_else(|| Some(calendar?.details.color.clone()));
    let icon = occurrence.icon.clone().or_else(|| calendar?.details.icon.clone());
    let person = |who: &Participant| known.people.iter().find(|person| person.id == who.person).cloned();
    let people = occurrence.people.iter().filter_map(person).collect();
    let is_private = calendar.is_some_and(|calendar| calendar.audience == Audience::OnlyMe);
    Found { title: occurrence.title.clone(), color: color.unwrap_or_default(), icon, people, is_private, occurrence }
}

/// One thing that is on. A click opens it.
pub(crate) fn line(index: usize, strong: bool, found: Found, now: &ZonedDateTime, cx: &App) -> Tile {
    let style = cx.style();
    let is_covered = found.title != found.occurrence.title;
    let Found { occurrence, title, color, icon, people, .. } = found;
    let it = occurrence.clone();
    let go = move |_: &ClickEvent, window: &mut Window, cx: &mut App| open_event(it.clone(), window, cx);
    let when = words::capital(&when(&occurrence, now.timestamp(), now.time_zone()));
    let face = |person: &Person| Avatar::new(person.name.clone()).of(person.id).size(px(22.));
    let faces: Vec<_> = people.iter().take(4).map(face).collect();
    let sign = match icon {
        Some(icon) => Picture::new(&icon).size(px(20.)).into_any_element(),
        None if is_covered => Icon::Named("lock").size(px(18.)).into_any_element(),
        // Without a picture of its own it is a leaf of the calendar.
        None => {
            let day = now.time_zone().to_datetime(occurrence.starts_at).day();
            div().text_strong(&style).text_size(px(15.)).child(day.to_string()).into_any_element()
        }
    };
    let sign = plate(sign, Tint::of(&color, &style).solid.opacity(0.42));
    Tile::new(("next", index), format!("{title}. {when}"), go).child(
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(sign)
            .child(words_below(title, when, strong, cx))
            .child(div().flex().flex_none().gap(px(3.)).children(faces)),
    )
}

/// The same day in a word or two, for where there is little room, such as `16:30` or `Tomorrow 14:00`.
fn soon(occurrence: &Occurrence, now: &ZonedDateTime) -> String {
    let starts = now.time_zone().to_datetime(occurrence.starts_at);
    let days = (starts.date() - now.date()).get_days();
    let is_long = layout::is_bar(occurrence);
    let day = match days {
        ..=0 if is_long => return "Today".into(),
        ..=0 if occurrence.starts_at <= now.timestamp() => return "Now".into(),
        ..=0 => return region().time(starts.time()),
        1 => "Tomorrow".into(),
        2..7 => starts.strftime("%A").to_string(),
        _ => return starts.strftime("%-d %B").to_string(),
    };
    if is_long { day } else { format!("{day} {}", region().time(starts.time())) }
}

/// One thing that is on, in a single line.
pub(crate) fn short_line(index: usize, found: Found, now: &ZonedDateTime, cx: &App) -> Tile {
    let style = cx.style();
    let c = &style.colors;
    let Found { occurrence, color, icon, .. } = found;
    let it = occurrence.clone();
    let go = move |_: &ClickEvent, window: &mut Window, cx: &mut App| open_event(it.clone(), window, cx);
    let when = soon(&occurrence, now);
    let front = match icon {
        Some(icon) => Picture::new(&icon).size(px(16.)).into_any_element(),
        None => div().size(px(8.)).rounded_full().bg(Tint::of(&color, &style).solid).into_any_element(),
    };
    Tile::new(("soon", index), format!("{}. {when}", occurrence.title), go).child(
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex().flex_none().items_center().justify_center().size(px(16.)).child(front))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).child(occurrence.title.clone()))
            .child(div().flex_none().text_caption(&style).text_color(c.text_secondary).child(when)),
    )
}

impl Render for Next {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = ZonedDateTime::now();
        let found = self.known.ready().map(|known| find(known, now.timestamp()));
        let is_free = found.as_ref().is_some_and(Vec::is_empty);
        let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(CALENDAR.id, cx);
        let lines: Vec<_> = found
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, found)| line(index, index == 0, found, &now, cx))
            .collect();
        glance("Upcoming", cx).children(lines).when(is_free, |this| {
            let picture = front(CALENDAR.icon.size(px(32.)));
            let words = two_lines(picture, "No events", "No events in the next two weeks", false, cx);
            this.child(Tile::new("nothing", "No events", go).child(words))
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn event(start: &str, end: &str) -> Occurrence {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let (starts_at, ends_at): (Timestamp, Timestamp) = (start.parse().unwrap(), end.parse().unwrap());
        Occurrence {
            calendar: Default::default(),
            event: None,
            original: None,
            title: "Dentist".into(),
            when: When::Times {
                start: zone.to_datetime(starts_at),
                end: zone.to_datetime(ends_at),
                time_zone: "Europe/Paris".into(),
                end_time_zone: None,
            },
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
            reminders: vec![],
            meeting: None,
        }
    }

    #[test]
    fn says_when_the_way_people_do() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let at = |time: &str| time.parse::<Timestamp>().unwrap();
        let now = at("2026-12-22T09:00:00Z");
        let dentist = event("2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z");
        assert_eq!(when(&dentist, now, &zone), "in 20 minutes");
        assert!(when(&dentist, at("2026-12-22T09:30:00Z"), &zone).starts_with("until "));
        // Eleven in the evening in London is already the next day in Paris.
        let late = event("2026-12-22T23:30:00Z", "2026-12-23T00:30:00Z");
        assert!(when(&late, now, &zone).starts_with("tomorrow at "));
        assert_eq!(next(&[late, dentist], now).unwrap().starts_at, at("2026-12-22T09:20:00Z"));
    }
}
