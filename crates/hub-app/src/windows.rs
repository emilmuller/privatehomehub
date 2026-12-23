//! Windows of their own. Anything can have one: a section, a chat, a photo. They come back where they were, also after
//! the app was closed, and they close when whoever opened them leaves.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::PathBuf,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, AnyWindowHandle, App, Bounds, Context, Global, Pixels, SharedString, Size, Subscription, Task, Window,
    WindowBounds, WindowId, div, point, px, size,
};
use hub_ui::{ActiveStyle, Light, Style, StyledText, app_window_options, menu_layer};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Account, HubIs, kept::window_closed};

pub const APP_ID: &str = "PrivateHomeHub";

/// Something that gets a window of its own.
pub struct OwnWindow {
    /// What it is, such as `messages:<id>`. There is one window for each, and opening it again brings that to the
    /// front. What stands before the colon is the id of a section, whose [`reopens`](crate::Section::reopens) opens it
    /// when the app starts.
    pub key: SharedString,
    /// For the taskbar.
    pub title: SharedString,
    /// How large it is the first time.
    pub size: Size<Pixels>,
    pub least: Size<Pixels>,
}

impl OwnWindow {
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>, width: f32, height: f32) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            size: size(px(width), px(height)),
            least: size(px(360.), px(320.)),
        }
    }
}

#[derive(Default)]
struct Own(HashMap<SharedString, Option<AnyWindowHandle>>);

impl Global for Own {}

/// Where a window is on the screen.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Place {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

/// Where windows were, and which ones to open again.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Places {
    windows: BTreeMap<String, Place>,
    /// By person, because others may use the same computer.
    open: HashMap<Uuid, Vec<String>>,
    sides: HashMap<String, f32>,
    #[serde(skip)]
    saving: Option<Task<()>>,
}

impl Global for Places {}

pub(crate) fn init(cx: &mut App) {
    let read = || serde_json::from_slice::<Places>(&fs::read(file()?).ok()?).ok();
    let places = read().unwrap_or_default();
    cx.set_global(hub_ui::KnownSides(places.sides.clone()));
    cx.set_global(places);
    cx.on_window_closed(|cx, window| {
        window_closed(window, cx);
        let own = &mut cx.default_global::<Own>().0;
        own.retain(|_, handle| handle.is_none_or(|handle| handle.window_id() != window));
        save_soon(cx);
    })
    .detach();
}

/// Where a window with this name was last, if that is still on a screen, or else in the middle.
pub fn usual_place(name: &str, usual: Size<Pixels>, cx: &App) -> WindowBounds {
    if let Some(place) = cx.global::<Places>().windows.get(name) {
        let bounds = Bounds {
            origin: point(px(place.x), px(place.y)),
            size: size(px(place.width), px(place.height)),
        };
        // Enough of the title bar has to be there to grab it. Screens come and go.
        let grip = Bounds { origin: bounds.origin, size: size(bounds.size.width, px(40.)) };
        let is_there = cx.displays().iter().any(|display| {
            let seen = display.visible_bounds().intersect(&grip);
            seen.size.width > px(120.) && seen.size.height > px(20.)
        });
        if is_there {
            return if place.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) };
        }
    }
    let room = cx.primary_display().map_or(usual, |display| display.visible_bounds().size);
    let fits = size(usual.width.min(room.width - px(40.)), usual.height.min(room.height - px(40.)));
    WindowBounds::Windowed(Bounds::centered(None, fits, cx))
}

/// Remembers where this window is, now and whenever it moves.
pub fn remember_window<V: 'static>(name: SharedString, window: &mut Window, cx: &mut Context<V>) -> Subscription {
    cx.observe_window_bounds(window, move |_, window, cx| {
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, true),
        };
        let place = Place {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
            maximized,
        };
        cx.global_mut::<Places>().windows.insert(name.to_string(), place);
        save_soon(cx);
    })
}

/// Opens something in a window of its own, or brings that window to the front.
pub fn open_window<V: Into<AnyView>>(
    what: OwnWindow,
    make: impl FnOnce(&mut Window, &mut App) -> V + 'static,
    cx: &mut App,
) {
    open(what, None, make, cx);
}

/// `at` is where its title bar should be, on the screen.
fn open<V: Into<AnyView>>(
    what: OwnWindow,
    at: Option<gpui_kit::Point<Pixels>>,
    make: impl FnOnce(&mut Window, &mut App) -> V + 'static,
    cx: &mut App,
) {
    if let Some(there) = own_window(&what.key, cx) {
        show_window(there, cx);
        return;
    }
    // It is opening at this very moment.
    if cx.default_global::<Own>().0.insert(what.key.clone(), None).is_some() {
        return;
    }
    let mut place = usual_place(&what.key, what.size, cx);
    if let (Some(at), WindowBounds::Windowed(bounds)) = (at, &mut place) {
        bounds.origin = at - point(px(90.), px(20.));
    }
    let options = app_window_options(what.title.clone(), APP_ID, place, what.least);
    let key = what.key.clone();
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = make(window, cx).into();
        cx.new(|cx| OwnFrame {
            view,
            _follows: Style::follow_system(window, cx),
            _place: remember_window(what.key, window, cx),
            _hub: cx.observe_global::<HubIs>(|_, cx| cx.notify()),
        })
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            match opened {
                Ok((handle, _)) => {
                    cx.default_global::<Own>().0.insert(key, Some(handle));
                    show_window(handle, cx);
                }
                Err(error) => {
                    tracing::error!(%error, "a window could not be opened");
                    cx.default_global::<Own>().0.remove(&key);
                }
            }
            save_soon(cx);
        });
    })
    .detach();
}

/// The same as [`open_window`], under the pointer of somebody who pulled it out of another window.
pub fn tear_off<V: Into<AnyView>>(
    what: OwnWindow,
    at: gpui_kit::Point<Pixels>,
    make: impl FnOnce(&mut Window, &mut App) -> V + 'static,
    cx: &mut App,
) {
    open(what, Some(at), make, cx);
}

/// The window that shows this, if there is one.
pub fn own_window(key: &str, cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<Own>()?.0.get(key).copied().flatten()
}

/// Brings a window to the front.
pub fn show_window(window: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.activate_window())));
}

/// Closes all of them, because whoever they are for has left. They come back when that person does.
pub fn close_own_windows(cx: &mut App) {
    save(cx);
    let own = std::mem::take(&mut cx.default_global::<Own>().0);
    for window in own.into_values().flatten() {
        cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
    }
}

/// What this person had open when they left or closed the app.
pub fn windows_to_reopen(cx: &mut App) -> Vec<String> {
    let me = cx.global::<Account>().me.user_id;
    cx.global_mut::<Places>().open.remove(&me).unwrap_or_default()
}

fn save_soon(cx: &mut App) {
    let saving = cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(500)).await;
        cx.update(save);
    });
    cx.global_mut::<Places>().saving = Some(saving);
}

fn save(cx: &mut App) {
    // Whoever is not signed in has nothing open. That is not what they left.
    if !Account::is_in(cx) {
        return;
    }
    let me = cx.global::<Account>().me.user_id;
    let open = cx.default_global::<Own>().0.keys().map(ToString::to_string).collect();
    let sides = hub_ui::side_widths(cx);
    let places = cx.global_mut::<Places>();
    places.open.insert(me, open);
    places.sides.extend(sides);
    let write = || {
        let file = file().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, serde_json::to_vec_pretty(&*places)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "the places of the windows could not be saved");
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::folder()?.join("windows.json"))
}

struct OwnFrame {
    view: AnyView,
    _follows: [Subscription; 4],
    _place: Subscription,
    _hub: Subscription,
}

impl Render for OwnFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        frame(div().size_full().child(self.view.clone()), window, cx)
    }
}

/// What every window has around what it shows: the font, menus, and a line when the hub does not answer.
pub fn frame(content: impl IntoElement, window: &Window, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    let c = &style.colors;
    let looking = (*cx.global::<HubIs>() == HubIs::Away && Account::is_in(cx)).then(|| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .h(px(28.))
            .bg(c.caution_background)
            .text_caption(&style)
            .text_color(c.text)
            .child(Light::new("looking", px(10.)).working(true))
            .child("Your hub does not answer. Looking for it.")
    });
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .bg(c.window)
        .font_family(style.text_font.clone())
        .text_body(&style)
        .child(div().flex_1().min_h_0().w_full().child(content))
        .children(looking)
        .children(menu_layer(window, cx))
}

/// What this window shows, if [`open_window`] made it.
pub fn shown_in(window: WindowId, cx: &App) -> Option<SharedString> {
    let own = &cx.try_global::<Own>()?.0;
    let is_it = |handle: &Option<AnyWindowHandle>| handle.is_some_and(|handle| handle.window_id() == window);
    own.iter().find(|(_, handle)| is_it(handle)).map(|(key, _)| key.clone())
}

/// Writes down where everything is, before the app closes.
pub fn save_windows(cx: &mut App) {
    save(cx);
}
