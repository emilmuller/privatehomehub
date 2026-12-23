//! The microphone, the speakers and the camera that somebody chose on this computer.

use std::{fs, io, path::PathBuf};

use hub_calls::Devices;

fn file() -> Option<PathBuf> {
    Some(hub_app::folder()?.join("call-devices.json"))
}

/// Something that is not connected any more does no harm: the usual one is taken instead.
pub fn load() -> Devices {
    let read = || serde_json::from_slice(&fs::read(file()?).ok()?).ok();
    read().unwrap_or_default()
}

pub fn save(devices: &Devices) {
    let write = || {
        let file = file().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, serde_json::to_vec(devices)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "the chosen microphone and camera could not be saved");
    }
}
