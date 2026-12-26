//! Where a click leads. Everything opens in a window inside the page, like everywhere else on the desktop.
//!
//! What a browser can show so far is in [`SECTIONS`]. More of the app joins it there.

use gpui_kit::{App, Window};
use hub_app::{
    Account, Destination, Go, Goal, Reference, Section, SignedOut, Thing, Things, Ways, begin_to_use, say_here, show,
    show_and,
};
use hub_calendar_ui::CALENDAR;

use crate::inside::start_again;

pub static SECTIONS: &[Section] = &[CALENDAR];

pub fn init(cx: &mut App) {
    cx.set_global(Things(thing));
    cx.set_global(Ways(way));
    cx.observe_global::<Destination>(|cx| {
        // Taking it is a change too, which leads here once more.
        if cx.global::<Destination>().0.is_none() {
            return;
        }
        if let Some((goal, then)) = cx.global_mut::<Destination>().0.take() {
            go(goal, then, cx);
        }
    })
    .detach();
    cx.observe_global::<SignedOut>(|cx| {
        if cx.global::<SignedOut>().0 {
            start_again();
        }
    })
    .detach();
}

/// Starts what every section does in the background.
pub fn come_in(cx: &mut App) {
    begin_to_use(cx);
    for section in SECTIONS {
        if let Some(start) = section.start.filter(|_| section.is_for_me(cx)) {
            start(cx);
        }
    }
}

fn section(id: &str) -> Option<&'static Section> {
    SECTIONS.iter().find(|section| section.id == id)
}

fn whole(section: &'static Section) -> Thing {
    section.thing_at(section.id, section.open)
}

fn thing(key: &str, cx: &mut App) -> Option<Thing> {
    let (id, rest) = key.split_once(':').unwrap_or((key, ""));
    let section = section(id).filter(|section| section.is_for_me(cx))?;
    if rest.is_empty() { Some(whole(section)) } else { (section.things?)(rest, cx) }
}

fn way(thing: &Reference, cx: &App) -> Option<Go> {
    SECTIONS.iter().filter(|section| section.is_for_me(cx)).find_map(|section| (section.opens?)(thing, cx))
}

pub fn open(section: &'static Section, cx: &mut App) {
    show(whole(section), cx);
}

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

fn go(goal: Goal, then: Option<Then>, cx: &mut App) {
    if !Account::is_in(cx) {
        return;
    }
    let (id, then) = match goal {
        Goal::Section(id) => (Some(id), then),
        Goal::Part(id, name) => {
            let part = section(id).and_then(|section| section.parts.iter().find(|part| part.name == name));
            (Some(id), part.and_then(|part| part.enter).map(|enter| Box::new(enter) as Then))
        }
        Goal::Screen(_) | Goal::ScreenCalled(_) => (None, None),
    };
    match id.and_then(section) {
        Some(section) => show_and(whole(section), then, cx),
        None => say_here("This isn't available in a browser yet. Open it in the app.".into(), cx),
    }
}
