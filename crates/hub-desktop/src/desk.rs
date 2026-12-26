//! All the windows together: Home, where everybody starts, where a click leads, and what happens to everything when
//! somebody leaves.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Global, Task, WeakEntity, Window, WindowOptions, px, size};
use hub_app::{
    Account, Destination, Goal, Openers, Section, SignedOut, Things, Ways, app_id, begin_to_use, close_own_windows,
    count_window, follow_arrangement, is_opening, keep_in, keep_windows_for_later, online, open::ShowText, own_section,
    reopen_windows, show, show_and, show_window, shown_in, usual_place, window_used_last,
};
use hub_screens_ui::{Screens, Whereabouts, section_thing};
use hub_ui::{close_dialogs, scroll_to_place};

use crate::{
    NAME, as_apps, assistant_panel, at_taskbar,
    desktop::{self, Desktop},
    floating, handing,
    home::front::opened,
    menus,
    pages::CUSTOMIZE,
    quick_add,
    remember::{self, Known},
    screenshots, search, sections,
    sections::{creates, section, sections, thing},
    send_to,
    settings::Settings,
    single::Ask,
    welcome::{Again, Arrival, Start, try_again},
};

/// The name of the window with Home, under which its place is remembered.
pub const HOME: &str = "home";

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

/// How Home, or the door in its place, opens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Somebody waits for it.
    InFront,
    /// Somebody may be busy in another app.
    Behind,
    /// Nobody sees it, unless they have to do something there to get in.
    Hidden,
}

/// Home, if it is open.
#[derive(Default)]
struct Desk {
    home: Option<(AnyWindowHandle, WeakEntity<Desktop>)>,
    is_opening: bool,
    is_hidden: bool,
    /// Somebody asked for Home itself. For anything else the door goes away once they are in.
    wants_home: bool,
    /// What to do as soon as somebody is in.
    wanted: Option<Box<dyn FnOnce(&mut App)>>,
    /// What to do in Home as soon as it is open.
    waiting: Vec<Then>,
    /// Somebody comes in without a window.
    quiet: Option<Task<()>>,
    /// They are in, and the windows they had open come back when they open the app.
    is_quiet: bool,
}

impl Global for Desk {}

pub fn init(cx: &mut App) {
    cx.set_global(Desk::default());
    cx.set_global(Things(sections::thing));
    cx.set_global(Ways(sections::way));
    cx.set_global(Openers(handing::opener));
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
    cx.observe_global::<SignedOut>(|cx| {
        if cx.global::<SignedOut>().0 {
            cx.global_mut::<SignedOut>().0 = false;
            if Account::is_in(cx) {
                let ready = remember::lock(&Account::session(cx), cx);
                leave(Arrival::SignedOut(Some("You've been signed out on this device.".into())), ready, cx);
            }
        }
    })
    .detach();
    cx.on_window_closed(|cx, window| {
        let desk = cx.global_mut::<Desk>();
        if desk.home.as_ref().is_some_and(|(home, _)| home.window_id() == window) {
            (desk.home, desk.wants_home) = (None, false);
        }
    })
    .detach();
}

/// Whether there is something to see, or nobody has asked for it.
pub fn has_arrived(cx: &App) -> bool {
    let desk = cx.global::<Desk>();
    desk.home.is_some() || desk.quiet.is_some() || desk.is_quiet
}

/// Brings Home to the front, or opens it. Until somebody is in, it is the door.
pub fn show_home(cx: &mut App) {
    cx.global_mut::<Desk>().wants_home = true;
    show_door(cx);
}

/// Lets people see the door, or what is in its place by now.
pub fn show_door(cx: &mut App) {
    let desk = cx.global_mut::<Desk>();
    desk.is_hidden = false;
    match desk.home {
        Some((window, _)) => show_window(window, cx),
        None => open_home(Way::InFront, cx),
    }
}

/// The door, as long as nobody sees it.
pub fn is_hidden(cx: &App) -> bool {
    cx.global::<Desk>().is_hidden
}

/// Does something in the window that somebody used last, and brings it to the front. Without any window, Home opens for it.
pub fn in_a_window(then: Then, cx: &mut App) {
    match window_used_last(cx) {
        Some(window) => cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                window.activate_window();
                then(window, cx);
            });
        }),
        None => {
            let desk = cx.global_mut::<Desk>();
            desk.waiting.push(then);
            desk.wants_home = true;
            open_home(Way::InFront, cx);
        }
    }
}

fn open_home(way: Way, cx: &mut App) {
    let desk = cx.global_mut::<Desk>();
    if std::mem::replace(&mut desk.is_opening, true) {
        return;
    }
    desk.is_hidden = way == Way::Hidden;
    // From here on it is up to the door who comes in.
    desk.quiet = None;
    let was_quiet = std::mem::take(&mut desk.is_quiet);
    let bounds = usual_place(HOME, size(px(1240.), px(820.)), cx);
    let options = hub_ui::app_window_options(NAME.into(), app_id(), bounds, size(px(340.), px(460.)));
    let options = WindowOptions { focus: way == Way::InFront, show: way != Way::Hidden, ..options };
    let opening = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Desktop::new(window, cx)));
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            cx.global_mut::<Desk>().is_opening = false;
            match opened {
                Ok((window, desktop)) => {
                    let desk = cx.global_mut::<Desk>();
                    desk.home = Some((window, desktop.downgrade()));
                    // Somebody may have asked for it meanwhile.
                    if way != Way::Behind && !desk.is_hidden {
                        show_window(window, cx);
                    }
                    if was_quiet && Account::is_in(cx) {
                        reopen_windows(cx);
                    }
                    for then in std::mem::take(&mut cx.global_mut::<Desk>().waiting) {
                        let _ = window.update(cx, |_, window, cx| then(window, cx));
                    }
                }
                Err(error) => tracing::error!(%error, "the window could not be opened"),
            }
        });
    })
    .detach();
}

/// Lets whoever uses this computer in without a window, so that messages and reminders come before anybody opens the app.
/// The hub may only be starting as well, so this keeps trying.
pub fn wait_quietly(cx: &mut App) {
    const FIRST: Duration = Duration::from_secs(2);
    const LONGEST: Duration = Duration::from_secs(60);
    let quiet = cx.spawn(async move |cx| {
        let people = cx.update(|cx| remember::everybody(cx)).await;
        // Nobody can tell which one of several sits there, and what is new is only for one of them.
        let [Known { saved: Some(saved), .. }] = &people[..] else { return };
        let mut wait = FIRST;
        while saved.is_open() {
            match cx.update(|cx| online(cx, try_again(Again::Session(saved.clone().into())))).await {
                Start::Inside(session, me) => {
                    return cx.update(|cx| {
                        // Dropping the task that this runs in has to wait.
                        cx.defer(|cx| cx.global_mut::<Desk>().quiet = None);
                        cx.global_mut::<Desk>().is_quiet = true;
                        Account { session, me }.enter(cx);
                        keep_windows_for_later(cx);
                        start_sections(cx);
                    });
                }
                Start::Unreachable(..) => cx.background_executor().timer(wait).await,
                // They need their password, which they find out when they open the app.
                _ => return,
            }
            wait = (wait * 2).min(LONGEST);
        }
    });
    cx.global_mut::<Desk>().quiet = Some(quiet);
}

/// Does what somebody asked for from outside of the app, such as from the taskbar: now, or as soon as they are in.
pub fn does(ask: Ask, cx: &mut App) {
    let is_home = matches!(ask, Ask::Home);
    let act = move |cx: &mut App| match ask {
        // Until somebody is in, it is the door.
        Ask::Home => show_home(cx),
        Ask::Thing(key) => open(&key, cx),
        Ask::New(id) => make_new(&id, cx),
        Ask::Search => search::open(cx),
        Ask::QuickAdd => quick_add::open(cx),
        Ask::Assistant => assistant_panel::open(cx),
        Ask::SendTo(files) => send_to::ask(files, cx),
        Ask::Open(handed) => handing::open(handed, cx),
    };
    if is_home { act(cx) } else { when_in(act, cx) }
}

/// Does it now, or as soon as somebody is in.
fn when_in(act: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    /// How long nobody sees anything. Somebody who stays signed in is in sooner than that.
    const SOON: Duration = Duration::from_millis(900);

    if Account::is_in(cx) {
        return act(cx);
    }
    let desk = cx.global_mut::<Desk>();
    desk.wanted = Some(Box::new(act));
    if desk.home.is_some() {
        return show_door(cx);
    }
    open_home(Way::Hidden, cx);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SOON).await;
        cx.update(|cx| {
            if is_hidden(cx) && !Account::is_in(cx) {
                show_door(cx);
            }
        });
    })
    .detach();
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
        opened(key, cx);
        show(thing, cx);
    } else {
        show_home(cx);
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
        opened(&thing.key, cx);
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

/// Somebody came in: starts what every section does in the background, puts their windows back, and does what they came
/// for. True if Home takes the place of the door. Otherwise that goes as soon as there is something else to see.
pub fn come_in(cx: &mut App) -> bool {
    begin_to_use(cx);
    start_sections(cx);
    let desk = cx.global_mut::<Desk>();
    let (wanted, wants_home) = (desk.wanted.take(), desk.wants_home);
    let door = desk.home.as_ref().map(|(door, _)| *door);
    if let Some(door) = door.filter(|_| !wants_home) {
        count_window(door, false, cx);
    }
    let is_enough = if wanted.is_some() && !wants_home {
        // They asked for one thing and get only that. The rest comes with Home.
        keep_windows_for_later(cx);
        cx.global_mut::<Desk>().is_quiet = true;
        true
    } else {
        reopen_windows(cx)
    };
    if let Some(act) = wanted {
        act(cx);
    }
    // Something that is no longer there leads Home, too.
    let desk = cx.global_mut::<Desk>();
    if std::mem::take(&mut desk.wants_home) || !is_enough {
        desk.is_quiet = false;
        if let Some(door) = door {
            count_window(door, true, cx);
        }
        return true;
    }
    if let Some(door) = door {
        close(door, cx);
    }
    false
}

/// Closes the door behind somebody, once what they came for is there.
fn close(door: AnyWindowHandle, cx: &mut App) {
    const LONGEST: Duration = Duration::from_secs(5);

    let asked = Instant::now();
    cx.spawn(async move |cx| {
        while cx.update(|cx| is_opening(cx) || cx.windows().len() < 2) && asked.elapsed() < LONGEST {
            cx.background_executor().timer(Duration::from_millis(30)).await;
        }
        let wants_home = cx.update(|cx| cx.global::<Desk>().wants_home);
        let _ = door.update(cx, |_, window, _| window.remove_window());
        if wants_home {
            cx.update(show_home);
        }
    })
    .detach();
}

fn start_sections(cx: &mut App) {
    remember::keep_up(cx);
    for section in sections() {
        if let Some(start) = section.start.filter(|_| section.is_for_me(cx)) {
            start(cx);
        }
    }
    hub_day_ui::tell_what_cannot_wait(show_home, cx);
    follow_arrangement(cx);
    Screens::all(cx);
    menus::fill(cx);
    as_apps::start(cx);
    at_taskbar::start(cx);
    screenshots::start(cx);
}

/// Somebody leaves. Nothing of theirs stays on the screen, in any window, and Home goes back to being the door. `ready`
/// is done when they have put their things away.
pub fn leave(arrival: Arrival, ready: Task<()>, cx: &mut App) {
    // Whoever comes next finds the door. Nobody has to see it before they open the app.
    if !go_out(arrival, ready, cx) && !cx.global::<Desk>().is_quiet {
        show_home(cx);
    }
    cx.global_mut::<Desk>().is_quiet = false;
}

/// The same when nobody is there. They come back with their code or their passkey.
pub fn lock(cx: &mut App) {
    let Some(person) = remember::known(&Account::session(cx)) else { return };
    let had_windows = !cx.windows().is_empty();
    let ready = desktop::sign_out(cx);
    if !go_out(Arrival::Locked(person), ready, cx) && had_windows {
        // Where there was something of theirs, they see how to get back to it.
        open_home(Way::Behind, cx);
    }
}

/// Closes everything. False if there is no Home that could be the door.
fn go_out(arrival: Arrival, ready: Task<()>, cx: &mut App) -> bool {
    close_own_windows(cx);
    floating::close_all(cx);
    at_taskbar::stop(cx);
    close_dialogs(cx);
    Account::leave(cx);
    let desk = cx.global_mut::<Desk>();
    desk.waiting.clear();
    let Some((window, desktop)) = desk.home.clone() else {
        ready.detach();
        return false;
    };
    // It was open, so it is again for whoever comes in.
    desk.wants_home = true;
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            desktop.update(cx, |desktop, cx| desktop.to_the_door(arrival, ready, window, cx))
        });
    });
    true
}
