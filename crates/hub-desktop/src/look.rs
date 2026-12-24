//! How the app looks on this computer. A small file, because it has to be right before anybody has signed in.

use std::{fs, io, path::PathBuf};

use gpui_kit::{App, BorrowAppContext, Global};
use hub_app::HomeThemes;
use hub_themes::{Scene, Themes};
use hub_ui::{Appearance, Place, home_place, set_place};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};

use hub_app::folder;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Look {
    appearance: Appearance,
    /// Where the sun shone last, so that it does not jump when somebody comes in. Rounded, because anybody can read it.
    sky: Option<Place>,
    /// Whether somebody was told that the app goes on by the clock when all its windows are closed.
    said_it_stays: bool,
    /// The themes of whoever used the app last.
    themes: Option<Themes>,
}

/// The same, while the app runs.
struct SaidItStays(bool);

impl Global for SaidItStays {}

pub fn init(cx: &mut App) {
    let look = load();
    cx.set_global(look.appearance);
    set_place(look.sky, cx);
    cx.set_global(SaidItStays(look.said_it_stays));
    HomeThemes::init(look.themes, cx);
    cx.observe_global::<HomeThemes>(|cx| save(cx)).detach();
}

/// The scene that the first window will show, before the app runs.
pub fn first_scene() -> Scene {
    let Look { sky, themes, .. } = load();
    let latitude = sky.unwrap_or_else(Place::of_this_computer).latitude;
    let themes = themes.unwrap_or_else(Themes::first);
    themes.on(ZonedDateTime::now().date(), latitude).map(|theme| theme.scene.clone()).unwrap_or_default()
}

pub fn set_appearance(appearance: Appearance, cx: &mut App) {
    cx.update_global::<Appearance, _>(|current, _| *current = appearance);
    save(cx);
}

/// Whether it is time to say that the app goes on without a window. That is so only once.
#[cfg(target_os = "windows")]
pub fn says_it_stays(cx: &mut App) -> bool {
    let is_new = !std::mem::replace(&mut cx.global_mut::<SaidItStays>().0, true);
    if is_new {
        save(cx);
    }
    is_new
}

/// Remembers what is on the screen now.
pub fn save(cx: &App) {
    let round = |degrees: f64| (degrees * 2.).round() / 2.;
    let sky = home_place(cx).map(|place| Place { latitude: round(place.latitude), longitude: round(place.longitude) });
    let said_it_stays = cx.global::<SaidItStays>().0;
    let themes = Some(HomeThemes::get(cx).clone());
    let look = Look { appearance: *cx.global::<Appearance>(), sky, said_it_stays, themes };
    let write = || {
        let file = file().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, serde_json::to_vec_pretty(&look)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "the look of the app could not be saved");
    }
}

fn load() -> Look {
    let read = || serde_json::from_slice(&fs::read(file()?).ok()?).ok();
    read().unwrap_or_default()
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("look.json"))
}
