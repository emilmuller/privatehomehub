//! Where a click leads: to a section, a part of one, a setting, a program of this home, or one thing in any of them. Each
//! opens in the window that has it, or in a new one.

use gpui_kit::{App, Window};
use hub_app::{
    Account, Destination, Goal, Opens, Section, Sections, Things, Ways, follow_arrangement, keep_in, open::ShowText,
    own_section, show, show_and, shown_in,
};
use hub_screens_ui::{Screens, section_thing};
use hub_ui::scroll_to_place;
use hub_views::screens::Whereabouts;

use crate::{
    device::device,
    pages::CUSTOMIZE,
    sections::{self, creates, section, sections, thing},
    settings::Settings,
};

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

pub(crate) fn init(cx: &mut App) {
    cx.set_global(Sections(|| sections().collect()));
    cx.set_global(Things(sections::thing));
    cx.set_global(Ways { way: sections::way, shown: sections::shown });
    cx.set_global(Opens { here: hub_day_ui::open, from_afar: hub_day_ui::open_from_afar });
    cx.set_global(ShowText(hub_files_ui::show_sent));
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
}

/// Starts what every section does in the background, for whoever has just come in.
pub fn start_sections(cx: &mut App) {
    for section in sections() {
        if let Some(start) = section.start.filter(|_| section.is_for_me(cx)) {
            start(cx);
        }
    }
    hub_day_ui::tell_what_cannot_wait(show_notices, cx);
    follow_arrangement(cx);
    Screens::all(cx);
}

/// Shows what needs somebody.
fn show_notices(cx: &mut App) {
    if (device().has_home)(cx) {
        (device().open_hub)(cx);
    } else {
        hub_app::go_to(hub_day_ui::ATTENTION.id, cx);
    }
}

/// Makes something new in the section with this id.
pub fn make_new(id: &str, cx: &mut App) {
    if let Some(section) = section(id).filter(|section| section.is_for_me(cx))
        && let Some(create) = creates(section, cx)
    {
        go(Goal::Section(section.id), Some(Box::new(create.make)), cx);
    }
}

/// Opens whatever has this key: a feature, a part of one, one thing in it, or a screen that the AI made.
pub fn open(key: &str, cx: &mut App) {
    if let Some(section) = section(key).filter(|section| section.setting || section.within.is_some()) {
        go(Goal::Section(section.id), None, cx);
    } else if let Some(thing) = thing(key, cx) {
        hub_day_ui::opened(key, cx);
        show(thing, cx);
    } else {
        (device().open_hub)(cx);
    }
}

/// Leads to something in the window that has it, or in a new one.
fn go(goal: Goal, then: Option<Then>, cx: &mut App) {
    if !Account::is_in(cx) {
        return;
    }
    let thing = match goal {
        Goal::Section(id) => match section(id) {
            Some(section) if section.setting => return open_setting(section, then, cx),
            // What stands in for a part of a page is not in it.
            Some(part)
                if let Some(within) = part.within
                    && Screens::all(cx).read(cx).instead_of(part.id).is_none() =>
            {
                let Some(whole) = section(within.section) else { return };
                let enter: Then = Box::new(move |window, cx| {
                    (within.enter)(window, cx);
                    if let Some(then) = then {
                        then(window, cx);
                    }
                });
                return show_and(section_thing(whole, cx), Some(enter), cx);
            }
            Some(section) => Some(section_thing(section, cx)),
            None => None,
        },
        Goal::Part(id, name) => {
            let part = section(id).and_then(|section| section.parts.iter().find(|part| part.name == name));
            let enter = part.and_then(|part| part.enter).map(|enter| Box::new(enter) as Then);
            scroll_to_place(part.map_or(name, |part| part.title), cx);
            return go(Goal::Section(id), enter, cx);
        }
        Goal::Screen(id) => return go_to_program(Screens::all(cx).read(cx).whereabouts(id), then, cx),
        Goal::ScreenCalled(name) => {
            let Some(found) = Screens::all(cx).read(cx).called(&name) else { return };
            return go_to_program(found, then, cx);
        }
    };
    if let Some(thing) = thing {
        hub_day_ui::opened(&thing.key, cx);
        show_and(thing, then, cx);
    }
}

/// Leads to where a program of this home shows itself.
fn go_to_program(whereabouts: Whereabouts, then: Option<Then>, cx: &mut App) {
    match whereabouts {
        Whereabouts::Own(id) => show_and(hub_screens_ui::thing(id, cx), then, cx),
        Whereabouts::Page(page) => {
            if let Some(section) = section(&page) {
                go(Goal::Section(section.id), then, cx);
            }
        }
        Whereabouts::Background => open_settings(Some(&CUSTOMIZE), cx),
    }
}

/// Opens the settings at one of them.
pub fn open_settings(section: Option<&'static Section>, cx: &mut App) {
    match section {
        Some(section) => open_setting(section, None, cx),
        None => show(sections::settings(None), cx),
    }
}

fn open_setting(section: &'static Section, then: Option<Then>, cx: &mut App) {
    let turn: Then = Box::new(move |window, cx| {
        keep_in(window, cx, |window, cx| Settings::new(Some(section), window, cx))
            .update(cx, |settings, cx| settings.open(section, window, cx));
        if let Some(then) = then {
            then(window, cx);
        }
    });
    // One window has all of them, so what is open in it already does not matter. If one is just opening, it turns to this
    // as soon as it is there.
    let open_now = Some(section).filter(|_| !own_section(sections::SETTINGS, cx));
    show_and(sections::settings(open_now), Some(turn), cx);
}

/// Which section a window shows, for what depends on where somebody is.
pub fn section_in(window: &Window, cx: &App) -> Option<&'static Section> {
    let key = shown_in(window.window_handle().window_id(), cx)?;
    section(key.split(':').next().unwrap_or_default())
}
