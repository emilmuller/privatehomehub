//! What somebody chose for their calls on this computer: the microphone, the speakers and the camera, and how they look.

use std::{fs, io, path::PathBuf};

use hub_calls::{Behind, Devices, Look};
use serde::{Serialize, de::DeserializeOwned};

const DEVICES: &str = "call-devices.json";
const LOOK: &str = "call-look.json";

/// Something that is not connected any more does no harm: the usual one is taken instead.
pub fn devices() -> Devices {
    load(DEVICES)
}

pub fn save_devices(devices: &Devices) {
    save(DEVICES, devices);
}

pub fn look() -> Look {
    let look: Look = load(LOOK);
    match &look.behind {
        // Their room stays hidden, also when the picture that hid it is gone.
        Behind::Picture(picture) if !picture.exists() => Look { behind: Behind::Blurred, ..look },
        _ => look,
    }
}

pub fn save_look(look: &Look) {
    save(LOOK, look);
}

fn file(name: &str) -> io::Result<PathBuf> {
    let folder = hub_app::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
    Ok(folder.join(name))
}

fn load<T: DeserializeOwned + Default>(name: &str) -> T {
    let read = || serde_json::from_slice(&fs::read(file(name).ok()?).ok()?).ok();
    read().unwrap_or_default()
}

fn save<T: Serialize>(name: &str, chosen: &T) {
    let write = || {
        let file = file(name)?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, serde_json::to_vec(chosen)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, name, "what was chosen for calls could not be saved");
    }
}
