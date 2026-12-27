//! What somebody sets up once for their calendar, on the page of Calendar under Settings.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Loaded, Part, Section, Seen, keep_in, words::listed};
use hub_client::{
    Error, Session,
    protocol::{
        Person,
        calendar::{Calendar, CalendarContent},
    },
};
use hub_ui::{ActiveStyle, Button, CARD_EDGE, Card, Icon, Picture, high, leads_to, page, row, section};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    TOPICS,
    groups::in_groups,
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
            let groups = in_groups(&all.0, cx).into_iter().map(|group| {
                let rows = group.calendars.iter().enumerate().map(|(index, calendar)| {
                    let words = match &calendar.details.content {
                        CalendarContent::Combined { calendars } => names(calendars, &all.0),
                        _ => String::new(),
                    };
                    let name = calendar.details.name.clone();
                    let line = row(front(calendar, cx), name.clone(), words, vec![], index == 0, cx);
                    let line = line.min_h(high(44.)).py(px(7.));
                    leads_to(
                        line,
                        SharedString::from(format!("edit-{}", calendar.id)),
                        name,
                        self.edit(calendar, cx),
                        cx,
                    )
                });
                let card = Card::new().flush().children(rows.collect::<Vec<_>>());
                let heading = div().px(CARD_EDGE).child(group.heading(&style));
                div().flex().flex_col().gap(px(8.)).child(heading).child(card)
            });
            div().flex().flex_col().gap(px(18.)).children(groups.collect::<Vec<_>>()).into_any_element()
        })
    }

    fn edit(&self, calendar: &Calendar, cx: &Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
        let (this, edited) = (cx.weak_entity(), calendar.clone());
        move |_, window, cx| {
            let known = this.read_with(cx, |this, _| this.all.ready().map(known)).ok().flatten();
            if let Some(known) = known {
                CalendarEditor::open(Some(edited.clone()), known, window, cx);
            }
        }
    }
}

/// Its color, with the emoji that stands for its events.
fn front(calendar: &Calendar, cx: &App) -> Div {
    let tint = Tint::of(&calendar.details.color, &cx.style());
    let emoji = calendar.details.icon.as_ref().map(|emoji| Picture::new(emoji).size(px(16.)).into_any_element());
    let sign = emoji.unwrap_or_else(|| Icon::Calendar.size(px(16.)).text_color(tint.text).into_any_element());
    div().flex().flex_none().items_center().justify_center().size(px(28.)).rounded(px(7.)).bg(tint.whole).child(sign)
}

/// What is in a combined one.
fn names(ids: &[Uuid], all: &[Calendar]) -> String {
    let named = ids.iter().filter_map(|id| all.iter().find(|calendar| calendar.id == *id));
    listed(named.map(|calendar| calendar.details.name.as_str()))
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
                section(CALENDARS, "All calendars that you can see, by who else can see them.", cx)
                    .child(self.calendars(cx))
                    .child(div().flex().child(add)),
            )
            .child(section(WORLD_CLOCK, WHAT_FOR, cx).child(Card::new().child(self.places.clone())));
        page("calendar-settings", "Calendar", "Your calendars and the world clock.", body, cx)
    }
}
