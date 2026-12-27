//! What somebody sets up once for their calendar, on the page of Calendar under Settings.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Window, div, px};
use hub_app::{Loaded, Part, Section, Seen, keep_in, seen_by};
use hub_client::{
    Error, Session,
    protocol::{
        Person,
        calendar::{Calendar, CalendarContent},
    },
};
use hub_ui::{ActiveStyle, Button, Card, Icon, page, row, section};
use jiff::ZonedDateTime;

use crate::{
    TOPICS,
    manage::CalendarEditor,
    page::Known,
    tint::Tint,
    world::{WHAT_FOR, WorldPlaces},
};

pub const CALENDAR_SETTINGS: Section =
    Section::new("calendar-settings", "Calendar", Icon::Calendar, |window, cx| CalendarSettings::of(window, cx).into())
        .seen(Seen::Each)
        .setting()
        .parts(&[
            Part::of(CALENDARS, Icon::Calendar).also("color of a calendar, rename calendar, delete calendar"),
            Part::of(WORLD_CLOCK, Icon::Clock).also("time zone, time in another country, tidssone"),
        ]);

const CALENDARS: &str = "Your calendars";
const WORLD_CLOCK: &str = "World clock";

type All = (Vec<Calendar>, Vec<Person>);

struct CalendarSettings {
    all: Loaded<All>,
    places: Entity<WorldPlaces>,
}

async fn fetch(session: Session) -> Result<All, Error> {
    let (calendars, people) = tokio::try_join!(session.calendars(), session.people())?;
    Ok((calendars, people.into_iter().map(|summary| summary.person).collect()))
}

fn known((calendars, people): &All) -> Known {
    let now = ZonedDateTime::now();
    let (calendars, people) = (Arc::new(calendars.clone()), Arc::new(people.clone()));
    Known { calendars, people, today: now.date(), zone: now.time_zone().clone() }
}

impl CalendarSettings {
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.all, fetch);
        Self { all: Loaded::Loading, places: cx.new(|cx| WorldPlaces::new(Vec::new(), window, cx)) }
    }

    fn calendars(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        self.all.show(cx, |all| {
            let rows = all.0.iter().enumerate().map(|(index, calendar)| {
                let color = Tint::of(&calendar.details.color, &style).plain;
                let front = div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(20.))
                    .child(div().size(px(14.)).rounded(px(4.)).bg(color));
                let words = match &calendar.details.content {
                    CalendarContent::Combined { .. } => "Combined calendar. Only you can see it.".to_owned(),
                    CalendarContent::Shared { .. } => "From another home".to_owned(),
                    _ => format!("Visible to: {}", seen_by(calendar.audience, cx)),
                };
                let this = cx.weak_entity();
                let edited = calendar.clone();
                let edit = Button::new(("edit", index), "Edit").on_click(move |_, window, cx| {
                    let known = this.read_with(cx, |this, _| this.all.ready().map(known)).ok().flatten();
                    if let Some(known) = known {
                        CalendarEditor::open(Some(edited.clone()), known, window, cx);
                    }
                });
                row(front, calendar.details.name.clone(), words, vec![edit.into_any_element()], index == 0, cx)
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        })
    }
}

impl Render for CalendarSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let add = Button::new("add", "Add calendar").icon(Icon::Add).disabled(self.all.ready().is_none());
        let add = add.on_click(cx.listener(|this, _, window, cx| {
            if let Some(known) = this.all.ready().map(known) {
                CalendarEditor::open(None, known, window, cx);
            }
        }));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                section(CALENDARS, "The calendars you can see, and who else can see each of them.", cx)
                    .child(self.calendars(cx))
                    .child(div().flex().child(add)),
            )
            .child(section(WORLD_CLOCK, WHAT_FOR, cx).child(Card::new().child(self.places.clone())));
        page("calendar-settings", "Calendar", "Your calendars and the world clock.", body, cx)
    }
}
