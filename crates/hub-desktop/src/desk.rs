//! All the windows together: how somebody gets in, where a click leads, and what happens to everything when they leave.
//!
//! Where widgets can lie on the desktop there is no Home: its things are there, and the pages are apps in the menu of the
//! system. So the first window is only the door, which closes behind whoever comes in, and [`open_hub`] shows the start
//! window with everything that can be opened. Everywhere else Home takes the place of the door, and so it does on a tablet
//! on the wall, see [`stand_on_wall`].

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Global, Task, WeakEntity, Window, WindowBounds, WindowOptions, px, size};
use hub_app::{
    About, Account, Destination, Earlier, Goal, GoesOn, Nudge, Openers, Opens, Says, Section, SignedOut, Things, Ways, app_id,
    begin_to_use, close_own_windows, count_window, follow_arrangement, go_to, had_start_window, is_opening, keep_in,
    keep_windows_for_later, nudge, online, open::ShowText, open_thing_from_afar, own_section, reopen_windows, show, show_and, show_window,
    shown_in, usual_place,
};
use hub_client::{
    here::{Again, Start, try_again},
    protocol::notices::ThingKind,
};
use hub_screens_ui::{Screens, section_thing};
use hub_ui::{close_dialogs, on_desktop, scroll_to_place};
use hub_views::screens::Whereabouts;

use crate::{
    NAME, as_apps, assistant_panel, at_taskbar,
    desktop::{self, Desktop},
    floating, handing, look, menus,
    pages::CUSTOMIZE,
    quick_add,
    remember::{self, Known, Person, WayIn},
    screenshots,
    search::{self, start},
    sections,
    sections::{creates, section, sections, thing},
    send_to,
    settings::Settings,
    single::Ask,
    start_by_itself, wallpaper,
    welcome::Arrival,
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

/// Home, or the door, if one of them is open.
#[derive(Default)]
struct Desk {
    home: Option<(AnyWindowHandle, WeakEntity<Desktop>)>,
    is_opening: bool,
    is_hidden: bool,
    /// Somebody asked for Home itself. For anything else the door goes away once they are in.
    wants_home: bool,
    /// What to do as soon as somebody is in.
    wanted: Option<Box<dyn FnOnce(&mut App)>>,
    /// Who should come in through the door that opens next, or why it is there.
    arrival: Option<(Arrival, Task<()>)>,
    /// Somebody comes in without a window.
    quiet: Option<Task<()>>,
    /// They are in, and the windows they had open come back when they open the app.
    is_quiet: bool,
    /// Home fills the screen, whatever its place was before.
    is_on_wall: bool,
}

impl Global for Desk {}

pub fn init(cx: &mut App) {
    let is_on_wall = look::is_on_wall(cx);
    cx.set_global(Desk { is_on_wall, ..Desk::default() });
    on_desktop::keep_free(is_on_wall, cx);
    cx.set_global(Things(sections::thing));
    cx.set_global(Ways(sections::way));
    cx.set_global(Opens { here: hub_day_ui::open, from_afar: hub_day_ui::open_from_afar });
    cx.set_global(Openers(handing::opener));
    cx.set_global(GoesOn(go_on_with));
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
                // Nobody has to see it before they open the app.
                let is_quiet = cx.global::<Desk>().is_quiet;
                let ready = remember::lock(&Account::session(cx), cx);
                go_out(Arrival::SignedOut(Some("You've been signed out on this device.".into())), ready, cx);
                if !is_quiet {
                    show_door(cx);
                }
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
    desk.home.is_some() || desk.quiet.is_some() || Account::is_in(cx)
}

/// Whether this computer shows Home, because nothing can lie on its desktop.
pub fn has_home(cx: &App) -> bool {
    !on_desktop::has_place(cx)
}

/// What somebody gets who opens the hub, and nothing in particular. Until they are in, it is the door.
pub fn open_hub(cx: &mut App) {
    if has_home(cx) { show_home(cx) } else { when_in(show_front, cx) }
}

/// The app was away for a moment, for a new version. Whoever uses it finds the same windows, and nothing over them.
pub fn go_on(cx: &mut App) {
    if has_home(cx) {
        return show_home(cx);
    }
    let bring_back = |cx: &mut App| {
        cx.global_mut::<Desk>().is_quiet = false;
        let start = if had_start_window(cx) { start::open(cx) } else { Task::ready(()) };
        cx.spawn(async move |cx| {
            // The others open over it.
            start.await;
            cx.update(reopen_windows);
        })
        .detach();
    };
    when_in(bring_back, cx);
}

/// Brings Home to the front, or opens it. Until somebody is in, it is the door.
fn show_home(cx: &mut App) {
    cx.global_mut::<Desk>().wants_home = true;
    show_door(cx);
}

/// What there is without Home: the windows that somebody had, and over them the one with everything that can be opened.
fn show_front(cx: &mut App) {
    /// Many windows take a while on a slow computer.
    const LONGEST: Duration = Duration::from_secs(20);

    let has_windows = std::mem::take(&mut cx.global_mut::<Desk>().is_quiet) && reopen_windows(cx);
    if !has_windows {
        return start::open(cx).detach();
    }
    let asked = Instant::now();
    cx.spawn(async move |cx| {
        while cx.update(|cx| is_opening(cx)) && asked.elapsed() < LONGEST {
            cx.background_executor().timer(Duration::from_millis(30)).await;
        }
        cx.update(start::open).await;
    })
    .detach();
}

/// Shows what needs somebody.
fn show_notices(cx: &mut App) {
    if has_home(cx) { show_home(cx) } else { go_to(hub_day_ui::ATTENTION.id, cx) }
}

/// Makes a tablet on the wall of this computer, or a computer again: Home fills the screen, and nothing lies on the
/// desktop.
pub fn stand_on_wall(stands: bool, cx: &mut App) {
    on_desktop::keep_free(stands, cx);
    if stands {
        cx.global_mut::<Desk>().is_on_wall = true;
        show_home(cx);
        fill_screen(true, cx);
        return;
    }
    cx.global_mut::<Desk>().is_on_wall = false;
    if has_home(cx) {
        fill_screen(false, cx);
    } else if let Some((home, _)) = cx.global::<Desk>().home.clone().filter(|_| Account::is_in(cx)) {
        cx.defer(move |cx| drop(home.update(cx, |_, window, _| window.remove_window())));
    }
}

fn fill_screen(fills: bool, cx: &mut App) {
    let Some((home, _)) = cx.global::<Desk>().home.clone() else { return };
    cx.defer(move |cx| {
        let _ = home.update(cx, |_, window, _| {
            if window.is_fullscreen() != fills {
                window.toggle_fullscreen();
            }
        });
    });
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

fn open_home(way: Way, cx: &mut App) {
    let desk = cx.global_mut::<Desk>();
    if std::mem::replace(&mut desk.is_opening, true) {
        return;
    }
    desk.is_hidden = way == Way::Hidden;
    // From here on it is up to the door who comes in.
    desk.quiet = None;
    let was_quiet = std::mem::take(&mut desk.is_quiet);
    let (arrival, ready) = desk.arrival.take().unwrap_or((Arrival::Start, Task::ready(())));
    let is_on_wall = desk.is_on_wall;
    let bounds = usual_place(HOME, size(px(1240.), px(820.)), cx);
    let bounds = if is_on_wall { WindowBounds::Fullscreen(bounds.get_bounds()) } else { bounds };
    let options = hub_ui::app_window_options(NAME.into(), app_id(), bounds, size(px(340.), px(460.)));
    let options = WindowOptions { focus: way == Way::InFront, show: way != Way::Hidden, ..options };
    let opening =
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Desktop::new(arrival, ready, window, cx)));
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
                }
                Err(error) => tracing::error!(%error, "the window could not be opened"),
            }
        });
    })
    .detach();
}

/// Whether Home or the door is on its way.
#[cfg(target_os = "linux")]
pub fn is_opening_home(cx: &App) -> bool {
    cx.global::<Desk>().is_opening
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
                // Without a word, they would wait for messages that never come.
                _ => return cx.update(ask_to_sign_in),
            }
            wait = (wait * 2).min(LONGEST);
        }
    });
    cx.global_mut::<Desk>().quiet = Some(quiet);
}

fn ask_to_sign_in(cx: &mut App) {
    let words = "You're signed out on this computer, so you won't get messages and reminders here.";
    let asks = Nudge {
        id: "sign-in".into(),
        about: About::App,
        says: Says::openly("Sign in again to get notifications", words),
        open: Rc::new(open_hub),
        or: None,
        thing: None,
    };
    nudge(asks, cx);
}

/// Does what somebody asked for from outside of the app, such as from the taskbar: now, or as soon as they are in.
pub fn does(ask: Ask, cx: &mut App) {
    // These two know what to do until somebody is in.
    match ask {
        Ask::Hub => return open_hub(cx),
        Ask::Wall => return stand_on_wall(true, cx),
        _ => {}
    }
    let act = move |cx: &mut App| match ask {
        Ask::Hub | Ask::Wall => {}
        Ask::Thing(key) => open(&key, cx),
        Ask::New(id) => make_new(&id, cx),
        Ask::Search => search::open(cx),
        Ask::QuickAdd => quick_add::open(cx),
        Ask::Assistant => assistant_panel::open(cx),
        Ask::SendTo(files) => send_to::ask(files, cx),
        Ask::Open(handed) => handing::open(handed, cx),
    };
    when_in(act, cx);
}

/// Goes on with a notification from before the app was closed.
fn go_on_with(Earlier { app, thing, reply }: Earlier, cx: &mut App) {
    let act = move |cx: &mut App| match (thing, reply) {
        (Some(chat), Some(words)) if chat.kind == ThingKind::Conversation => {
            if let Ok(id) = chat.id.parse() {
                hub_messages_ui::reply(id, words, cx);
            }
        }
        (Some(thing), _) => open_thing_from_afar(&thing, cx),
        (None, _) => open(app.as_deref().unwrap_or_default(), cx),
    };
    when_in(act, cx);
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
        hub_day_ui::opened(key, cx);
        show(thing, cx);
    } else {
        open_hub(cx);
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

/// Somebody came in: starts what every section does in the background, puts their windows back, and does what they came
/// for. True if Home takes the place of the door. Otherwise the door goes as soon as there is something else to see.
pub fn come_in(cx: &mut App) -> bool {
    begin_to_use(cx);
    start_sections(cx);
    let has_home = has_home(cx);
    let desk = cx.global_mut::<Desk>();
    let (wanted, wants_home) = (desk.wanted.take(), desk.wants_home && has_home);
    let door = desk.home.as_ref().map(|(door, _)| *door);
    if let Some(door) = door.filter(|_| !wants_home) {
        count_window(door, false, cx);
    }
    let is_enough = if wanted.is_some() && !wants_home {
        // They asked for one thing and get only that. The rest comes when they open the hub.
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
    let wants_home = std::mem::take(&mut cx.global_mut::<Desk>().wants_home);
    if !has_home {
        if !is_enough {
            show_front(cx);
        }
    } else if wants_home || !is_enough {
        cx.global_mut::<Desk>().is_quiet = false;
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
        while cx.update(|cx| is_opening(cx) || on_desktop::other_windows(cx) < 2) && asked.elapsed() < LONGEST {
            cx.background_executor().timer(Duration::from_millis(30)).await;
        }
        let wants_home = cx.update(|cx| cx.global::<Desk>().wants_home);
        let _ = door.update(cx, |_, window, _| window.remove_window());
        if wants_home {
            cx.update(open_hub);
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
    hub_day_ui::tell_what_cannot_wait(show_notices, cx);
    follow_arrangement(cx);
    Screens::all(cx);
    menus::fill(cx);
    as_apps::start(cx);
    at_taskbar::start(cx);
    wallpaper::start(cx);
    screenshots::start(cx);
    start_by_itself::begin(cx);
}

/// Out of the hub, and next time with whatever they chose.
pub fn sign_out(cx: &mut App) {
    let ready = desktop::sign_out(cx);
    go_out(Arrival::SignedOut(None), ready, cx);
    show_door(cx);
}

/// Somebody who used this computer before takes over, or somebody new to it.
pub fn switch_user(to: Option<Person>, cx: &mut App) {
    let session = Account::session(cx);
    let arrival = to.map_or_else(|| Arrival::Somebody(session.hub().clone()), Arrival::Person);
    // Whoever does not want others to get in is signed out.
    let is_open = remember::way_in(&session) == Some(WayIn::Open);
    let ready = if is_open { Task::ready(()) } else { desktop::sign_out(cx) };
    go_out(arrival, ready, cx);
    show_door(cx);
}

/// The same when nobody is there. They come back with their code or their passkey.
pub fn lock(cx: &mut App) {
    let Some(person) = remember::known(&Account::session(cx)) else { return };
    let had_windows = on_desktop::other_windows(cx) > 0;
    // They stay on the desktop, without anything in them, and are a way back, too.
    hub_widgets_ui::lock(show_door, cx);
    let ready = desktop::sign_out(cx);
    go_out(Arrival::Locked(person), ready, cx);
    if cx.global::<Desk>().home.is_none() && had_windows {
        // Where there was something of theirs, they see how to get back to it.
        open_home(Way::Behind, cx);
    }
}

/// Nothing of whoever leaves stays on the screen, in any window. Home goes back to being the door, or else the next one that
/// opens knows how it came to that. `ready` is done when they have put their things away.
fn go_out(arrival: Arrival, ready: Task<()>, cx: &mut App) {
    close_own_windows(cx);
    floating::close_all(cx);
    start::close(cx);
    at_taskbar::stop(cx);
    wallpaper::stop(matches!(arrival, Arrival::Locked(_)), cx);
    close_dialogs(cx);
    Account::leave(cx);
    let desk = cx.global_mut::<Desk>();
    desk.is_quiet = false;
    let Some((window, desktop)) = desk.home.clone() else {
        return desk.arrival = Some((arrival, ready));
    };
    // It was open, so it is again for whoever comes in.
    desk.wants_home = true;
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            desktop.update(cx, |desktop, cx| desktop.to_the_door(arrival, ready, window, cx))
        });
    });
}
