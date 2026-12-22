//! How the app looks on this computer. A small file, because it has to be right before anybody has signed in.

use std::{fs, io, path::PathBuf};

use gpui_kit::{App, BorrowAppContext};
use hub_ui::{Appearance, Place, home_place, set_place};
use serde::{Deserialize, Serialize};

use crate::remember::folder;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Look {
    appearance: Appearance,
    /// Where the sun shone last, so that it does not jump when somebody comes in. Rounded, because anybody can read it.
    sky: Option<Place>,
}

pub fn init(cx: &mut App) {
    let look = load();
    cx.set_global(look.appearance);
    set_place(look.sky, cx);
}

pub fn set_appearance(appearance: Appearance, cx: &mut App) {
    cx.update_global::<Appearance, _>(|current, _| *current = appearance);
    save(cx);
}

/// Remembers what is on the screen now.
pub fn save(cx: &App) {
    let round = |degrees: f64| (degrees * 2.).round() / 2.;
    let sky = home_place(cx).map(|place| Place { latitude: round(place.latitude), longitude: round(place.longitude) });
    let look = Look { appearance: *cx.global::<Appearance>(), sky };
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
