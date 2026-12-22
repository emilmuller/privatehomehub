//! The screens of the calendar.
//!
//! [`page`] holds what is shown and fetches it. The views next to it only draw: [`month`], [`week`], [`agenda`] and
//! the panel on the [`side`]. [`layout`] works out where events go and draws nothing.

mod agenda;
mod backdrop;
mod details;
mod editor;
pub mod layout;
mod manage;
mod month;
mod motion;
mod page;
mod quick;
mod side;
mod sky;
mod special;
mod tint;
mod week;
mod words;

use gpui_kit::prelude::*;
use hub_app::Section;
use hub_ui::Icon;

pub const CALENDAR: Section = Section {
    id: "calendar",
    name: "Calendar",
    icon: Icon::Calendar,
    owner_only: false,
    open: |window, cx| cx.new(|cx| page::CalendarPage::new(window, cx)).into(),
};
