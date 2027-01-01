//! The screens of the calendar.
//!
//! [`page`] holds what is shown and fetches it. The views next to it only draw: [`month`], [`week`], [`agenda`],
//! [`family`] with the [`board`], and the panel on the [`side`]. [`layout`] works out where events go and draws nothing.

mod agenda;
mod ahead;
pub mod board;
mod details;
mod drag;
mod editor;
mod element;
mod elsewhere;
mod family;
mod file;
mod groups;
mod guests;
mod holidays;
mod inviting;
mod manage;
mod marks;
#[cfg_attr(target_family = "wasm", path = "meetings_in_browser.rs")]
mod meetings;
mod month;
mod next;
mod open;
mod page;
mod person;
mod photos;
mod provided;
mod pull;
mod reminders;
mod rows;
mod settings;
mod side;
mod tasks;
mod ticks;
mod to_add;
mod week;
mod which;
mod widget;
mod words;
mod world;

use std::rc::Rc;

pub use element::element;
use hub_accounts_ui::offer_part;
use hub_app::{Create, Part, Section, Seen, tint};
use hub_client::protocol::accounts;
use hub_ui::Icon;
pub use hub_views::calendar as layout;
use jiff::{ZonedDateTime, tz::TimeZone};
pub use open::{open_event, open_event_of, open_event_on};
pub use page::{fill_in, new_event_for, show_day, show_family, turn_to};
pub use person::{Everybody, With, next_for_everybody, next_in, next_with};
pub use rows::to_do;
pub use settings::CALENDAR_SETTINGS;
pub use tasks::tick;
pub use tint::Tint;
pub use to_add::{Added, ToAdd};
pub use widget::events_widget;
pub use words::{day, here, when};

/// The tables on the hub that decide what a calendar shows. A change in one of them is on the screen right away.
const TOPICS: &[&str] = &[
    "calendars",
    "events",
    "entities",
    "links",
    "people",
    "contacts",
    "places",
    "followed_calendars",
    "connected_calendars",
];

pub const CALENDAR: Section = Section::new("calendar", "Calendar", Icon::Calendar, |window, cx| {
    let page = page::CalendarPage::of(window, cx);
    page.update(cx, |page, cx| page.focus_days(window, cx));
    page.into()
})
.seen(Seen::Each)
.about("Events and birthdays")
.also("agenda, my week, schedule, plans, kalender, avtaler")
.starts(|cx| {
    reminders::start(cx);
    ahead::start(cx);
    offer_part(accounts::Part::Calendars, which::Which::new, cx);
})
.opens(|thing, _| {
    let (event, at) = (thing.is("home", "event")?, thing.at);
    let day = at.map_or_else(ZonedDateTime::now, |at| at.to_zoned_datetime(TimeZone::system())).date();
    Some(Rc::new(move |window, cx| open_event_of(event, day, window, cx)))
})
.parts(&[Part::of("Family schedule", Icon::People)
    .also("who is where, who does what, everyone's week, ukeplan")
    .entered(|window, cx| page::enter_family(ZonedDateTime::now().date(), window, cx)),
    Part::of("Print calendar", page::PRINTER)
        .also("print the month, print the week, paper, on the fridge, pdf, skriv ut kalender")
        .entered(|window, cx| {
            page::CalendarPage::of(window, cx).update(cx, |page, cx| page.print_soon(cx));
        })])
.handles(file::HANDLES)
.creates(
    Create::of("New event", |window, cx| {
        page::CalendarPage::of(window, cx).update(cx, |page, cx| page.new_event_soon(cx));
    })
    .also("add appointment, plan something, new birthday, reminder, book a time, invite to something, ny avtale, ny hendelse"),
)
.also_creates(&[Create::of("Add calendar", |window, cx| {
    page::CalendarPage::of(window, cx).update(cx, |page, cx| page.add_calendar(window, cx));
})
.also(
    "subscribe to calendar, import calendar, school calendar, work calendar, sports calendar, public holidays, ics link, ny kalender",
)]);
