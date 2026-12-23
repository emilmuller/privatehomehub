//! The screens of the calendar.
//!
//! [`page`] holds what is shown and fetches it. The views next to it only draw: [`month`], [`week`], [`agenda`] and
//! the panel on the [`side`]. [`layout`] works out where events go and draws nothing.

mod agenda;
mod details;
mod drag;
mod editor;
pub mod layout;
mod manage;
mod month;
mod motion;
mod next;
mod page;
mod pull;
mod quick;
mod reminders;
mod side;
mod sky;
mod special;
mod tint;
mod week;
mod words;

use gpui_kit::prelude::*;
use hub_app::Section;
use hub_ui::Icon;

/// The tables on the hub that decide what a calendar shows. A change in one of them is on the screen right away.
const TOPICS: &[&str] = &["calendars", "events", "entities", "links", "people", "places", "followed_calendars"];

pub const CALENDAR: Section = Section::new("calendar", "Calendar", Icon::Calendar, |window, cx| {
    cx.new(|cx| page::CalendarPage::new(window, cx)).into()
})
.glance(|_, cx| cx.new(next::Next::new).into())
.starts(reminders::start);
