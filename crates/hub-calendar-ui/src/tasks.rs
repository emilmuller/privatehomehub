//! Things to do that other parts of the hub put into the calendar, such as chores. They can be ticked off and moved right
//! here, and are smaller than events, so that they do not crowd them.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Window, div, px};
use hub_app::{Account, AskHub, can_undo, failure};
use hub_client::{
    Session,
    protocol::{
        Person,
        calendar::{Look, Occurrence, TouchProvided, When},
    },
};
use hub_ui::{ActiveStyle, Avatar, LEAST_FACE, StyledText, Tick};
use hub_views::{
    calendar::{ahead::done, changes::place},
    chat::first_name,
};
use uuid::Uuid;

use crate::{page::CalendarPage, tint::Tint};

/// Ticks it off, or takes the tick away again.
pub fn tick(session: &Session, task: &Occurrence) -> impl Future<Output = Result<(), hub_client::Error>> + use<> {
    let (session, calendar, with) = (session.clone(), task.calendar, task.check.clone().unwrap_or_default());
    let touch = TouchProvided { with, title: None, when: None, repeat: None, time_zone: hub_client::time_zone() };
    async move { session.touch_provided(calendar, &touch).await }
}

/// The circle in front of something to do, in the color of its calendar. A click ticks it off.
pub fn circle(task: &Occurrence, size: f32, tint: Tint, cx: &mut Context<CalendarPage>) -> Option<AnyElement> {
    let done = done(task)?;
    let name = if done { "Mark as not done" } else { "Mark as done" };
    let shown = if done { tint.faded(&cx.style()) } else { tint };
    let circle = Tick::new("tick", name, done).size(px(size)).color(shown.plain, shown.on_plain).sparks(tint.plain);
    if task.check.is_none() {
        return Some(circle.into_any_element());
    }
    let (page, ticked) = (cx.weak_entity(), task.clone());
    let tick = move |_, _: &mut Window, cx: &mut App| {
        let _ = page.update(cx, |page, cx| page.tick_off(&ticked, cx));
    };
    Some(circle.on_change(tick).into_any_element())
}

/// Those who do it.
fn doers<'a>(page: &'a CalendarPage, task: &'a Occurrence) -> impl Iterator<Item = &'a Person> {
    let known = |id: Uuid| page.people.iter().find(|person| person.id == id);
    task.people.iter().filter_map(move |who| known(who.person))
}

pub fn faces(page: &CalendarPage, task: &Occurrence) -> Vec<Avatar> {
    doers(page, task).map(|who| Avatar::new(who.name.clone()).of(who.id).size(LEAST_FACE)).collect()
}

pub fn first_names(page: &CalendarPage, task: &Occurrence) -> Vec<String> {
    doers(page, task).map(|who| first_name(&who.name).to_owned()).collect()
}

/// The same in words, for a line that is too low for a face.
pub fn names(page: &CalendarPage, task: &Occurrence, cx: &App) -> Option<Div> {
    let style = cx.style();
    let words = match &first_names(page, task)[..] {
        [] => return None,
        [one] => one.to_owned(),
        [first, others @ ..] => format!("{first} +{}", others.len()),
    };
    Some(div().flex_none().text_fine(&style).text_color(style.colors.text_secondary).child(words))
}

impl CalendarPage {
    pub fn tick_off(&mut self, task: &Occurrence, cx: &mut Context<Self>) {
        let Some(is_done) = done(task) else { return };
        // Shown right away. The hub has the last word.
        self.change_shown(task, |shown| shown.look = Look::Task { done: !is_done });
        let call = tick(&Account::session(cx), task);
        self.settle(call, |_| {}, cx);
    }

    /// Moves something that another part of the hub put here.
    pub fn move_task(&mut self, task: &Occurrence, when: When, cx: &mut Context<Self>) {
        let Some(with) = task.to_move.clone() else { return };
        let (calendar, before) = (task.calendar, task.when.clone());
        let zone = self.zone.clone();
        self.change_shown(task, |shown| place(shown, &when, &zone));
        let touch = move |when| TouchProvided {
            with: with.clone(),
            title: None,
            when: Some(when),
            repeat: None,
            time_zone: hub_client::time_zone(),
        };
        let session = Account::session(cx);
        let there = touch(when);
        let call = async move { session.touch_provided(calendar, &there).await };
        let back = touch(before);
        let undo = move |cx: &mut App| {
            can_undo(move |session| async move { session.touch_provided(calendar, &back).await }, cx);
        };
        self.settle(call, undo, cx);
    }

    fn settle(
        &mut self,
        call: impl Future<Output = Result<(), hub_client::Error>> + Send + 'static,
        then: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.not_moved = None;
        // An answer that is on its way does not know about this yet.
        self.asked += 1;
        cx.ask(call, |this, answer, cx| {
            match answer {
                Ok(()) => then(cx),
                Err(error) => this.not_moved = Some(failure(&error, cx)),
            }
            this.load(cx);
        })
        .detach();
        cx.notify();
    }
}
