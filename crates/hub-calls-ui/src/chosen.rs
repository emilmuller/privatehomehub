//! What is chosen for calls on this computer. The microphone, the speakers and the camera are the same for everybody who
//! uses it. How somebody looks is their own.

use std::{fs, path::PathBuf};

use gpui_kit::App;
use hub_app::{folder, own_folder};
use hub_calls::{Behind, Devices, Look};
use serde::{Serialize, de::DeserializeOwned};

const DEVICES: &str = "call-devices.json";
const LOOK: &str = "call-look.json";

/// Something that is not connected any more does no harm: the usual one is taken instead.
pub fn devices() -> Devices {
    load(folder().map(|folder| folder.join(DEVICES)))
}

pub fn save_devices(devices: &Devices) {
    save(folder().map(|folder| folder.join(DEVICES)), devices);
}

pub fn look(cx: &App) -> Look {
    let look: Look = load(own_folder(cx).map(|folder| folder.join(LOOK)));
    match &look.behind {
        // Their room stays hidden, also when the picture that hid it is gone.
        Behind::Picture(picture) if !picture.exists() => Look { behind: Behind::Blurred, ..look },
        _ => look,
    }
}

pub fn save_look(look: &Look, cx: &App) {
    save(own_folder(cx).map(|folder| folder.join(LOOK)), look);
}

fn load<T: DeserializeOwned + Default>(file: Option<PathBuf>) -> T {
    let read = || serde_json::from_slice(&fs::read(file?).ok()?).ok();
    read().unwrap_or_default()
}

fn save<T: Serialize>(file: Option<PathBuf>, chosen: &T) {
    // Without a folder for app data, it lasts until the app closes.
    let Some(file) = file else { return };
    let write = || {
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(&file, serde_json::to_vec(chosen)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "what was chosen for calls could not be saved in {}", file.display());
    }
}
