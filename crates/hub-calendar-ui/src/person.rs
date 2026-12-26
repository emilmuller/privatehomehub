//! What the calendar knows about one person: what is on with them, and their birthday.

use std::{collections::HashSet, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_app::{Account, Loaded, every_minute, online};
use hub_client::{
    Error, Session,
    protocol::{Audience, Person, calendar::*},
};
use hub_ui::{ActiveStyle, FormGroup, StyledText, form_block, high};
use hub_views::calendar::{
    ahead::{Known, details, shows_what_ai_made},
    plans::{Plan, is_same, plans_on},
};
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{TOPICS, next, tasks};

/// How far ahead to look, in days, and how much of that is shown.
const AHEAD: i32 = 60;
const SHOWN: usize = 5;
/// The same where everybody is shown at once.
const IN_SHORT: usize = 2;

async fn known(session: Session) -> Result<Known, Error> {
    let (occurrences, calendars, people) = session.ahead(AHEAD).await?;
    Ok(Known { occurrences, calendars, people })
}

fn follow<V: 'static>(cx: &mut Context<V>, place: impl Fn(&mut V) -> &mut Loaded<Known> + Clone + 'static) {
    Loaded::follow_closely(cx, TOPICS, place, known, |known| shows_what_ai_made(&known.calendars));
}

/// Whom events are for.
#[derive(Clone, Copy)]
enum Whom {
    Person(Uuid),
    /// Whoever can see the calendars that they are in, such as a group.
    Everyone(Audience),
}

/// What is still to come for somebody, the first thing first. Something that repeats counts once, the next time it is
/// on.
fn with<'a>(whom: Whom, known: &'a Known, now: Timestamp, cx: &App) -> impl Iterator<Item = &'a Occurrence> + use<'a> {
    let mut seen = HashSet::new();
    let me = cx.global::<Account>().me.person.id;
    let is_for_them = move |it: &Occurrence| {
        let calendar = known.calendars.iter().find(|calendar| calendar.id == it.calendar);
        match whom {
            Whom::Person(id) => {
                it.whose(calendar, me).contains(&id) || it.guests.iter().any(|guest| guest.contact == id)
            }
            Whom::Everyone(audience) => calendar.is_some_and(|calendar| calendar.audience == audience),
        }
    };
    let is_ahead = move |it: &&Occurrence| {
        is_for_them(it)
            && it.status != EventStatus::Cancelled
            && it.look != Look::Task { done: true }
            && it.ends_at > now
    };
    known.occurrences.iter().filter(is_ahead).filter(move |it| seen.insert((it.event, it.title.clone())))
}

/// What is on with somebody in the next weeks.
pub fn next_with(person: Uuid, cx: &mut App) -> Entity<With> {
    ahead_for(Whom::Person(person), cx)
}

/// The same for the calendars of a group.
pub fn next_in(audience: Audience, cx: &mut App) -> Entity<With> {
    ahead_for(Whom::Everyone(audience), cx)
}

fn ahead_for(whom: Whom, cx: &mut App) -> Entity<With> {
    cx.new(|cx| {
        follow(cx, |this: &mut With| &mut this.known);
        With { whom, known: Loaded::Loading }
    })
}

/// What is next with somebody or a group, as a group of rows.
pub struct With {
    whom: Whom,
    known: Loaded<Known>,
}

impl With {
    /// Whether there is nothing to show, now that the hub has said so.
    pub fn is_empty(&self, cx: &App) -> bool {
        let now = ZonedDateTime::now().timestamp();
        self.known.ready().is_none_or(|known| with(self.whom, known, now, cx).next().is_none())
    }
}

impl Render for With {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = ZonedDateTime::now();
        self.known.show(cx, |known| {
            let line = |(index, it): (usize, &Occurrence)| {
                let mut found = details(known, it.clone());
                // Whose window it is, everybody knows. Only who else is there says something.
                if let Whom::Person(person) = self.whom {
                    found.people.retain(|other| other.id != person);
                }
                next::line(index, false, found, &now, cx)
            };
            let lines: Vec<_> = with(self.whom, known, now.timestamp(), cx).take(SHOWN).enumerate().map(line).collect();
            let style = cx.style();
            let nothing = lines.is_empty().then(|| {
                let words = form_block().text_body(&style).text_color(style.colors.text_secondary);
                words.child("No events in the next few weeks")
            });
            // They light up by themselves, and what can be seen of them begins where all other rows do.
            let lines = lines.into_iter().map(|line| div().w_full().px(px(2.)).py(px(2.)).child(line));
            FormGroup::new().title("Upcoming").children(lines).children(nothing).into_any_element()
        })
    }
}

/// What comes next for everybody, for a page that shows them side by side.
pub struct Everybody {
    known: Loaded<Known>,
    /// What somebody has just ticked off. It stays in view for a moment.
    ticked: Vec<Occurrence>,
}

/// How long that is.
const LINGERS: Duration = Duration::from_millis(1600);

pub fn next_for_everybody(cx: &mut App) -> Entity<Everybody> {
    cx.new(|cx| {
        follow(cx, |this: &mut Everybody| &mut this.known);
        every_minute(cx);
        Everybody { known: Loaded::Loading, ticked: Vec::new() }
    })
}

impl Everybody {
    /// Always as high, so that nothing moves when it is there or when something is over.
    pub fn of(&self, person: Uuid, cx: &App) -> impl IntoElement + use<> {
        const LINE: f32 = 36.;
        let (style, now) = (cx.style(), ZonedDateTime::now());
        let known = self.known.ready();
        let lines: Vec<_> = known
            .into_iter()
            .flat_map(|known| {
                with(Whom::Person(person), known, now.timestamp(), cx).take(IN_SHORT).map(move |it| (known, it))
            })
            .enumerate()
            .map(|(index, (known, it))| next::short_line(index, details(known, it.clone()), &now, cx))
            .collect();
        let nothing = (known.is_some() && lines.is_empty()).then(|| {
            div().px(px(12.)).py(px(8.)).text_body(&style).text_color(style.colors.text_tertiary).child("No events")
        });
        div().flex().flex_col().h(high(LINE) * IN_SHORT as f32).children(lines).children(nothing)
    }
}

impl Everybody {
    /// `None` until the hub has answered.
    pub(crate) fn known(&self) -> Option<&Known> {
        self.known.ready()
    }

    pub fn is_known(&self) -> bool {
        self.known().is_some()
    }

    /// All that is on during a day, the first thing first. `None` until the hub has answered.
    pub fn on(&self, day: Date, cx: &App) -> Option<Vec<Plan>> {
        let known = self.known.ready()?;
        let me = cx.global::<Account>().me.person.id;
        Some(plans_on(day, &TimeZone::system(), &known.occurrences, &known.calendars, me))
    }

    /// Ticks something off, or takes the tick away again. It looks like that right away.
    pub fn tick(&mut self, task: &Occurrence, cx: &mut Context<Self>) {
        let Look::Task { done } = task.look else { return };
        let mark = move |this: &mut Self, task: &Occurrence, done: bool| {
            let Loaded::Ready(known) = &mut this.known else { return };
            for other in known.occurrences.iter_mut().filter(|other| is_same(other, task)) {
                other.look = Look::Task { done };
            }
        };
        mark(self, task, !done);
        self.ticked.retain(|other| !is_same(other, task));
        if !done {
            self.ticked.push(task.clone());
            let task = task.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LINGERS).await;
                let _ = this.update(cx, |this, cx| {
                    this.ticked.retain(|other| !is_same(other, &task));
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
        let call = online(cx, tasks::tick(&Account::session(cx), task));
        let task = task.clone();
        cx.spawn(async move |this, cx| {
            if call.await.is_err() {
                let _ = this.update(cx, |this, cx| {
                    mark(this, &task, done);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Whether somebody ticked it off a moment ago.
    pub(crate) fn is_just_ticked(&self, task: &Occurrence) -> bool {
        self.ticked.iter().any(|other| is_same(other, task))
    }

    /// Everybody at home, whoever is signed in first.
    pub fn people(&self, cx: &App) -> Vec<Person> {
        let me = cx.global::<Account>().me.person.id;
        let mut people: Vec<Person> = self.known.ready().into_iter().flat_map(|known| &known.people).cloned().collect();
        people.sort_by_key(|person| person.id != me);
        people
    }
}
