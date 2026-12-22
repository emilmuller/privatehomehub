//! The next thing that is on: over the calendar, and in its tile on Home.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Task, Window, div, px};
use hub_app::{Account, online};
use hub_client::protocol::{Person, calendar::*};
use hub_ui::{ActiveStyle, Avatar, StyledText, region};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

use crate::{layout, tint::Tint, words};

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
    found: Option<Found>,
    loaded: bool,
    _keep_up: Task<()>,
}

struct Found {
    occurrence: Occurrence,
    color: String,
    people: Vec<String>,
}

impl Next {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let keep_up = cx.spawn(async move |this, cx| {
            loop {
                let Ok(call) = this.update(cx, |_, cx| {
                    let session = Account::session(cx);
                    online(cx, async move {
                        let now = ZonedDateTime::now();
                        let request = AgendaRequest {
                            from: now.date(),
                            to: words::days_after(now.date(), 14),
                            time_zone: hub_client::time_zone(),
                            calendars: vec![],
                        };
                        tokio::try_join!(session.agenda(&request), session.calendars(), session.people())
                    })
                }) else {
                    return;
                };
                // Without an answer, what was there stays. The page itself says what is wrong.
                if let Ok((agenda, calendars, people)) = call.await {
                    let people: Vec<Person> = people.into_iter().map(|person| person.person).collect();
                    let found = find(&agenda, &calendars, &people);
                    let shown = this.update(cx, |this, cx| {
                        (this.found, this.loaded) = (found, true);
                        cx.notify();
                    });
                    if shown.is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(Duration::from_secs(30)).await;
            }
        });
        Self { found: None, loaded: false, _keep_up: keep_up }
    }
}

fn find(agenda: &Agenda, calendars: &[Calendar], people: &[Person]) -> Option<Found> {
    let occurrence = next(&agenda.occurrences, Timestamp::now())?.clone();
    let calendar = calendars.iter().find(|calendar| calendar.id == occurrence.calendar);
    let color = occurrence.color.clone().or_else(|| Some(calendar?.details.color.clone()));
    let name = |participant: &Participant| people.iter().find(|p| p.id == participant.person).map(|p| p.name.clone());
    let people = occurrence.people.iter().filter_map(name).collect();
    Some(Found { color: color.unwrap_or_default(), people, occurrence })
}

impl Render for Next {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let (title, text): (SharedString, String) = match &self.found {
            Some(found) => {
                let when = when(&found.occurrence, now.timestamp(), now.time_zone());
                let mut letters = when.chars();
                let when = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
                (found.occurrence.title.clone().into(), when)
            }
            None if self.loaded => ("Nothing planned".into(), "The next two weeks are all yours".into()),
            None => ("".into(), String::new()),
        };
        let bar = self.found.as_ref().map(|found| {
            div().flex_none().w(px(4.)).h(px(44.)).rounded_full().bg(Tint::of(&found.color, &style).solid)
        });
        let faces = self.found.iter().flat_map(|found| &found.people).take(4);
        let faces: Vec<_> = faces.map(|name| Avatar::new(name.clone()).size(px(26.))).collect();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .children(bar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.))
                    .child(div().text_subtitle(&style).truncate().child(title))
                    .child(div().text_caption(&style).truncate().child(text)),
            )
            .child(div().flex().flex_none().gap(px(4.)).children(faces))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_the_way_people_do() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let at = |time: &str| time.parse::<Timestamp>().unwrap();
        let event = |start: &str, end: &str| Occurrence {
            calendar: Default::default(),
            event: None,
            original: None,
            title: "Dentist".into(),
            when: When::Times {
                start: zone.to_datetime(at(start)),
                end: zone.to_datetime(at(end)),
                time_zone: "Europe/Paris".into(),
                end_time_zone: None,
            },
            starts_at: at(start),
            ends_at: at(end),
            moment: None,
            location: String::new(),
            color: None,
            busy: true,
            status: EventStatus::Confirmed,
            people: vec![],
            reminders: vec![],
        };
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
