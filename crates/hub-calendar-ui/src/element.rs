//! Events between other things, such as the words of the AI: one of them, or what is on for some days.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, ClickEvent, Context, Div, FontWeight, Role, SharedString, Window, div, px};
use hub_app::Loaded;
use hub_client::{
    Error, Session,
    protocol::{Person, ProblemCode, calendar::*, screens::Part},
};
use hub_elements_ui::Live;
use hub_ui::{ActiveStyle, Icon, Style, StyledText, region};
use jiff::{ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{TOPICS, details::Details, layout, page::Known, quick::faces, tint::Tint, words};

/// How far ahead the next one of a repeating event is looked for.
const AHEAD: i32 = 400;
/// More than this is what the calendar itself is for.
const MOST: usize = 40;

/// Draws the parts that are about the calendar.
pub fn element(part: &Part, _: &mut Window, cx: &mut Context<Live>) -> Option<AnyView> {
    let what = match part.clone() {
        Part::Event { id, day } => What::Event { id, day },
        Part::Agenda { from, until, calendars, text } => {
            What::Days { from, until: until.unwrap_or(from).max(from), calendars, text: text.map(|t| t.to_lowercase()) }
        }
        _ => return None,
    };
    Some(Live::with(cx, |cx| {
        let wanted = what.clone();
        let fetch = move |session| fetch(session, wanted.clone());
        Loaded::follow(cx, TOPICS, |this: &mut Events| &mut this.seen, fetch);
        Events { what, seen: Loaded::Loading }
    }))
}

#[derive(Clone)]
enum What {
    Event { id: Uuid, day: Option<Date> },
    Days { from: Date, until: Date, calendars: Vec<Uuid>, text: Option<String> },
}

struct Events {
    what: What,
    seen: Loaded<Seen>,
}

struct Seen {
    occurrences: Vec<Occurrence>,
    /// How it repeats, if it is a single one.
    repeats: Option<String>,
    known: Known,
}

async fn fetch(session: Session, what: What) -> Result<Seen, Error> {
    let zone = TimeZone::system();
    let today = ZonedDateTime::now().date();
    let ask = |from: Date, to: Date, calendars: Vec<Uuid>| AgendaRequest {
        from,
        to,
        time_zone: hub_client::time_zone(),
        calendars,
    };
    let (occurrences, repeats) = match what {
        What::Event { id, day } => match session.event(id).await {
            // Deleted in the meantime, or never for whoever looks.
            Err(Error::Refused(problem)) if problem.code == ProblemCode::NotFound => (Vec::new(), None),
            Err(error) => return Err(error),
            Ok(event) => {
                let first = event.details.when.start().date();
                let from = day.unwrap_or(if event.repeats.is_some() { first.max(today) } else { first });
                // One day more on both sides, because the event may be in another time zone.
                let ahead = if event.repeats.is_some() && day.is_none() { AHEAD } else { 2 };
                let request = ask(words::days_after(from, -1), words::days_after(from, ahead), vec![]);
                let found = session.agenda(&request).await?.occurrences;
                let mut found = found
                    .into_iter()
                    .filter(|one| one.event == Some(id) && (day.is_none() || layout::days(one, &zone).1 >= from));
                (found.next().into_iter().collect(), event.repeats)
            }
        },
        What::Days { from, until, calendars, text } => {
            let mut found = session.agenda(&ask(from, words::days_after(until, 1), calendars)).await?.occurrences;
            found.retain(|one| one.look.is_happening());
            if let Some(text) = text {
                found.retain(|one| {
                    one.title.to_lowercase().contains(&text) || one.location.to_lowercase().contains(&text)
                });
            }
            (found, None)
        }
    };
    let (calendars, people) = tokio::try_join!(session.calendars(), session.people())?;
    let people = Arc::new(people.into_iter().map(|person| person.person).collect());
    let known = Known { calendars: Arc::new(calendars), people, today, zone };
    Ok(Seen { occurrences, repeats, known })
}

impl Seen {
    fn tint(&self, occurrence: &Occurrence, style: &Style) -> Tint {
        let calendar = self.known.calendar(occurrence.calendar);
        let color = occurrence.color.as_deref().or_else(|| Some(&calendar?.details.color));
        Tint::of(color.unwrap_or("#7A8794"), style)
    }

    fn open(&self, occurrence: &Occurrence) -> impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + use<> {
        let (occurrence, known) = (occurrence.clone(), self.known.clone());
        move |_, window, cx| Details::open_from_elsewhere(occurrence.clone(), known.clone(), window, cx)
    }

    /// One event with room around it: the day like on a leaf of a calendar, and next to it everything else.
    fn single(&self, occurrence: &Occurrence, style: &Style) -> AnyElement {
        let c = &style.colors;
        let tint = self.tint(occurrence, style);
        let (day, _) = layout::days(occurrence, &self.known.zone);
        let leaf = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(56.))
            .rounded(px(12.))
            .bg(tint.soft)
            .text_color(tint.text)
            .child(div().heading(style, px(22.)).text_color(tint.text).child(day.day().to_string()))
            .child(div().text_caption(style).text_color(tint.text).child(day.strftime("%b").to_string()));
        let is_off = occurrence.status == EventStatus::Cancelled;
        let when = words::when(&occurrence.when, self.known.today);
        let line = |icon: Icon, words: SharedString| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_body(style)
                .text_color(c.text_secondary)
                .child(icon.size(px(14.)).flex_none())
                .child(div().min_w_0().truncate().child(words))
        };
        let people = occurrence
            .people
            .iter()
            .filter_map(|who| self.known.people.iter().find(|one| one.id == who.person))
            .take(5);
        let people: Vec<Person> = people.cloned().collect();
        pressable("event", &occurrence.title, style)
            .on_click(self.open(occurrence))
            .flex()
            .items_center()
            .gap(px(14.))
            .p(px(12.))
            .child(leaf)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_subtitle(style)
                            .truncate()
                            .when(is_off, |this| this.line_through())
                            .child(occurrence.title.clone()),
                    )
                    .child(line(Icon::Clock, if is_off { "Cancelled".into() } else { when.into() }))
                    .when(!occurrence.location.is_empty(), |this| {
                        this.child(line(Icon::Place, occurrence.location.clone().into()))
                    })
                    .children(
                        self.repeats.as_ref().map(|repeats| line(Icon::Named("refresh"), repeats.clone().into())),
                    ),
            )
            .when(!people.is_empty(), |this| this.child(div().flex_none().child(faces(&people))))
            .into_any_element()
    }

    /// Some days, with a heading each.
    fn days(&self, from: Date, until: Date, style: &Style) -> AnyElement {
        let mut coming: Vec<(Date, &Occurrence)> = self
            .occurrences
            .iter()
            .filter_map(|one| {
                let (first, last) = layout::days(one, &self.known.zone);
                (last >= from && first <= until).then(|| (first.max(from), one))
            })
            .collect();
        coming.sort_by_key(|(day, one)| (*day, !layout::is_bar(one), one.starts_at));
        let c = &style.colors;
        let left = coming.len().saturating_sub(MOST);
        coming.truncate(MOST);
        let mut lines: Vec<AnyElement> = Vec::new();
        let mut last = None;
        for (index, (day, one)) in coming.into_iter().enumerate() {
            if last.replace(day) != Some(day) {
                let color = if day == self.known.today { c.accent_text } else { c.text_secondary };
                let heading = div()
                    .px(px(10.))
                    .pt(px(if index == 0 { 4. } else { 12. }))
                    .pb(px(2.))
                    .text_caption(style)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(words::day(day, self.known.today));
                lines.push(heading.into_any_element());
            }
            lines.push(self.line(index, day, one, style));
        }
        if left > 0 {
            let more = format!("and {left} more in the calendar");
            lines.push(div().px(px(10.)).py(px(6.)).text_caption(style).child(more).into_any_element());
        }
        if lines.is_empty() {
            return nothing("Nothing planned", style).into_any_element();
        }
        div().flex().flex_col().p(px(8.)).children(lines).into_any_element()
    }

    fn line(&self, index: usize, day: Date, occurrence: &Occurrence, style: &Style) -> AnyElement {
        let c = &style.colors;
        let when = if layout::is_bar(occurrence) {
            let (_, last) = layout::days(occurrence, &self.known.zone);
            if last > day { format!("until {}", last.strftime("%-d %b")) } else { "All day".into() }
        } else {
            region().time(self.known.zone.to_datetime(occurrence.starts_at).time())
        };
        let is_off = occurrence.status == EventStatus::Cancelled;
        pressable(("event", index), &occurrence.title, style)
            .on_click(self.open(occurrence))
            .flex()
            .items_center()
            .gap(px(10.))
            .min_h(px(34.))
            .px(px(10.))
            .child(div().flex_none().w(px(4.)).h(px(20.)).rounded_full().bg(self.tint(occurrence, style).solid))
            .child(div().flex_none().w(px(68.)).text_caption(style).child(when))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_body(style)
                    .when(is_off, |this| this.line_through().text_color(c.text_tertiary))
                    .child(occurrence.title.clone()),
            )
            .child(div().flex_1())
            .when(!occurrence.location.is_empty(), |this| {
                this.child(div().max_w(px(180.)).truncate().text_caption(style).child(occurrence.location.clone()))
            })
            .into_any_element()
    }
}

fn pressable(id: impl Into<gpui_kit::ElementId>, title: &str, style: &Style) -> gpui_kit::Stateful<Div> {
    let hover = style.colors.subtle_hover;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(title.to_owned())
        .w_full()
        .rounded(style.metrics.control_radius)
        .cursor_pointer()
        .hover(move |this| this.bg(hover))
}

fn nothing(words: &'static str, style: &Style) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .p(px(16.))
        .text_body(style)
        .text_color(style.colors.text_secondary)
        .child(Icon::Calendar.size(px(18.)))
        .child(words)
}

impl Render for Events {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        self.seen.show(cx, |seen| match &self.what {
            What::Days { from, until, .. } => seen.days(*from, *until, &style),
            What::Event { .. } => match seen.occurrences.first() {
                Some(occurrence) => seen.single(occurrence, &style),
                None => nothing("This event is not in the calendar any more", &style).into_any_element(),
            },
        })
    }
}
