//! Things to do that other parts of the hub put into the calendar, such as chores. They can be ticked off and moved right
//! here, and are smaller than events, so that they do not crowd them.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Role, SharedString, div, px};
use hub_app::{Account, can_undo, failure, online};
use hub_client::{
    Session,
    protocol::calendar::{Calendar, CalendarContent, Look, Occurrence, TouchProvided, When},
};
use hub_ui::{Avatar, Icon};
use uuid::Uuid;

use crate::{
    page::{CalendarPage, place},
    tint::Tint,
};

/// Whether it is something to do, and done.
pub fn done(occurrence: &Occurrence) -> Option<bool> {
    match occurrence.look {
        Look::Task { done } => Some(done),
        _ => None,
    }
}

/// The screen that fills this calendar, if one does.
pub fn screen_of(calendar: &Calendar) -> Option<Uuid> {
    match &calendar.details.content {
        CalendarContent::Provided { by, .. } => by.strip_prefix("screen:")?.parse().ok(),
        _ => None,
    }
}

/// Whether one of them is filled by something that the AI made. That can show anything the hub knows, so nobody can say
/// which changes matter to it.
pub fn shows_what_ai_made(calendars: &[Calendar]) -> bool {
    calendars.iter().any(|calendar| match &calendar.details.content {
        CalendarContent::Live { view } => view != "calendar_birthdays",
        _ => screen_of(calendar).is_some(),
    })
}

/// Ticks it off, or takes the tick away again.
pub fn tick(session: &Session, task: &Occurrence) -> impl Future<Output = Result<(), hub_client::Error>> + use<> {
    let (session, calendar, with) = (session.clone(), task.calendar, task.check.clone().unwrap_or_default());
    let touch = TouchProvided { with, title: None, when: None, repeat: None, time_zone: hub_client::time_zone() };
    async move { session.touch_provided(calendar, &touch).await }
}

/// The circle in front of something to do. A click ticks it off.
pub fn circle(task: &Occurrence, size: f32, tint: Tint, cx: &mut Context<CalendarPage>) -> Option<AnyElement> {
    let done = done(task)?;
    let color = tint.solid;
    let name = SharedString::from(if done { "Mark as not done" } else { "Mark as done" });
    let inner = div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded_full()
        .border(px(1.5))
        .border_color(color)
        .when(done, |this| this.bg(color).child(Icon::Check.size(px(size * 0.7))).text_color(tint.on_solid));
    if task.check.is_none() {
        return Some(inner.flex_none().into_any_element());
    }
    let ticked = task.clone();
    Some(
        div()
            .id("tick")
            .role(Role::CheckBox)
            .aria_label(name)
            .flex()
            .flex_none()
            // Easier to hit than it looks.
            .p(px(3.))
            .m(px(-3.))
            .rounded_full()
            .hover(|this| this.bg(color.opacity(0.25)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.tick_off(&ticked, cx);
            }))
            .child(inner)
            .into_any_element(),
    )
}

/// The faces of those who do it.
pub fn faces(page: &CalendarPage, task: &Occurrence, size: f32) -> Vec<AnyElement> {
    let known = |id: Uuid| page.people.iter().find(|person| person.id == id);
    let people = task.people.iter().filter_map(|who| known(who.person));
    people.map(|who| Avatar::new(who.name.clone()).of(who.id).size(px(size)).into_any_element()).collect()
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
        let call = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(()) => then(cx),
                    Err(error) => this.not_moved = Some(failure(&error, cx)),
                }
                this.load(cx);
            })
        })
        .detach();
        cx.notify();
    }
}
