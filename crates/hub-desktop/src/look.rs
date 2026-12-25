//! How the app looks on this computer. A small file, because it has to be right before anybody has signed in.

use std::{fs, io, path::PathBuf};

use gpui_kit::{App, BorrowAppContext, Global};
use hub_app::{Account, HomeThemes, own_folder};
use hub_themes::{Scene, Year};
use hub_ui::{Appearance, Place, TextSize, home_place, set_place};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};

use hub_app::folder;

/// In the folder of each person.
const TEXT: &str = "text-size.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Look {
    appearance: Appearance,
    /// For whoever used the app last. Everybody has their own once they are in.
    text: TextSize,
    /// Where the sun shone last, so that it does not jump when somebody comes in. Rounded, because anybody can read it.
    sky: Option<Place>,
    /// Whether somebody was told that the app goes on by the clock when all its windows are closed.
    said_it_stays: bool,
    /// Whether something else than the scene of the theme was behind Home last, such as a photo.
    no_scene_on_home: bool,
    /// The theme of whoever used the app last.
    themes: Year,
}

/// The same, while the app runs.
struct Noted {
    said_it_stays: bool,
    no_scene_on_home: bool,
}

impl Global for Noted {}

pub fn init(cx: &mut App) {
    let look = load();
    cx.set_global(look.appearance);
    cx.set_global(look.text);
    set_place(look.sky, cx);
    cx.set_global(Noted { said_it_stays: look.said_it_stays, no_scene_on_home: look.no_scene_on_home });
    HomeThemes::init(look.themes, cx);
    cx.observe_global::<HomeThemes>(|cx| save(cx)).detach();
    cx.observe_global::<Account>(|cx| {
        if Account::is_in(cx) {
            show_text(own_text(cx), cx);
        }
    })
    .detach();
}

/// The scene that the first window will show, before the app runs.
pub fn first_scene() -> Scene {
    let Look { sky, themes, .. } = load();
    let latitude = sky.unwrap_or_else(Place::of_this_computer).latitude;
    themes.on(ZonedDateTime::now().date(), latitude).scene.clone()
}

pub fn set_appearance(appearance: Appearance, cx: &mut App) {
    cx.update_global::<Appearance, _>(|current, _| *current = appearance);
    save(cx);
}

/// How large somebody wants text to be on this computer.
fn own_text(cx: &App) -> TextSize {
    let read = || serde_json::from_slice(&fs::read(own_folder(cx)?.join(TEXT)).ok()?).ok();
    read().unwrap_or_default()
}

fn show_text(size: TextSize, cx: &mut App) {
    if *cx.global::<TextSize>() != size {
        cx.set_global(size);
        save(cx);
    }
}

pub fn set_text_size(size: TextSize, cx: &mut App) {
    show_text(size, cx);
    let Some(folder) = own_folder(cx) else { return };
    let write = || {
        fs::create_dir_all(&folder)?;
        fs::write(folder.join(TEXT), serde_json::to_vec(&size)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "the size of text could not be saved");
    }
}

/// Whether it is time to say that the app goes on without a window. That is so only once.
#[cfg(target_os = "windows")]
pub fn says_it_stays(cx: &mut App) -> bool {
    let is_new = !std::mem::replace(&mut cx.global_mut::<Noted>().said_it_stays, true);
    if is_new {
        save(cx);
    }
    is_new
}

/// Whether the scene of the theme will be behind Home, as far as anybody knows before the hub has answered.
pub fn is_scene_on_home(cx: &App) -> bool {
    !cx.global::<Noted>().no_scene_on_home
}

pub fn set_scene_on_home(is_there: bool, cx: &mut App) {
    if is_scene_on_home(cx) != is_there {
        cx.global_mut::<Noted>().no_scene_on_home = !is_there;
        save(cx);
    }
}

/// Remembers what is on the screen now.
pub fn save(cx: &App) {
    let round = |degrees: f64| (degrees * 2.).round() / 2.;
    let sky = home_place(cx).map(|place| Place { latitude: round(place.latitude), longitude: round(place.longitude) });
    let Noted { said_it_stays, no_scene_on_home } = *cx.global::<Noted>();
    let themes = HomeThemes::get(cx).clone();
    let (appearance, text) = (*cx.global::<Appearance>(), *cx.global::<TextSize>());
    let look = Look { appearance, text, sky, said_it_stays, no_scene_on_home, themes };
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
