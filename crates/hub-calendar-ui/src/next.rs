//! The next thing that is on: over the calendar, and in its tile on Home.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Task, Window, div, px};
use hub_app::{Account, Loaded, on_change, online};
use hub_client::protocol::{Person, calendar::*};
use hub_ui::{ActiveStyle, Avatar, StyledText, region};
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};

use crate::{TOPICS, layout, tint::Tint, words};

/// What is on now or comes next. Things that take whole days only count if there is nothing else.
pub fn next(occurrences: &[Occurrence], now: Timestamp) -> Option<&Occurrence> {
    let ahead = occurrences.iter().filter(|o| o.status != EventStatus::Cancelled && o.ends_at > now);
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
        1 => "in a minute".into(),
        minutes @ 2..60 => format!("in {minutes} minutes"),
        _ if days == 0 => format!("at {time}"),
        _ => format!("{day} at {time}"),
    }
}

/// The tile on Home.
pub struct Next {
    known: Loaded<Known>,
    /// The day it was fetched on. A tablet on the wall can stay on Home for weeks.
    today: Date,
    asked: u64,
    _clock: Task<()>,
}

struct Known {
    occurrences: Vec<Occurrence>,
    calendars: Vec<Calendar>,
    people: Vec<Person>,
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

struct Found {
    occurrence: Occurrence,
    color: String,
    people: Vec<String>,
}

fn find(known: &Known, now: Timestamp) -> Option<Found> {
    let occurrence = next(&known.occurrences, now)?.clone();
    let calendar = known.calendars.iter().find(|calendar| calendar.id == occurrence.calendar);
    let color = occurrence.color.clone().or_else(|| Some(calendar?.details.color.clone()));
    let name = |who: &Participant| known.people.iter().find(|person| person.id == who.person).map(|p| p.name.clone());
    let people = occurrence.people.iter().filter_map(name).collect();
    Some(Found { color: color.unwrap_or_default(), people, occurrence })
}

impl Render for Next {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let found = self.known.ready().and_then(|known| find(known, now.timestamp()));
        let (title, text): (SharedString, String) = match &found {
            Some(found) => {
                let when = when(&found.occurrence, now.timestamp(), now.time_zone());
                (found.occurrence.title.clone().into(), words::capital(&when))
            }
            None if self.known.ready().is_some() => {
                ("Nothing planned".into(), "The next two weeks are all yours".into())
            }
            None => ("".into(), String::new()),
        };
        let bar = found.as_ref().map(|found| {
            div().flex_none().w(px(4.)).h(px(44.)).rounded_full().bg(Tint::of(&found.color, &style).solid)
        });
        let faces = found.iter().flat_map(|found| &found.people).take(4);
        let faces: Vec<_> = faces.map(|name| Avatar::new(name.clone()).size(px(22.))).collect();
        div().flex().items_center().gap(px(12.)).children(bar).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(5.))
                .child(div().text_subtitle(&style).line_clamp(2).child(title))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(22.))
                        .child(div().flex_1().min_w_0().text_caption(&style).truncate().child(text))
                        .child(div().flex().flex_none().gap(px(3.)).children(faces)),
                ),
        )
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
            color: None,
            busy: true,
            status: EventStatus::Confirmed,
            people: vec![],
            reminders: vec![],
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
