//! What the map shows besides the map, and what opens directions. Everybody chooses that for themselves, on each computer.

use std::{fs, path::PathBuf};

use gpui_kit::App;
use hub_app::own_folder;
use serde::{Deserialize, Serialize};

use crate::directions::MapApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub saved: bool,
    pub events: bool,
    pub photos: bool,
    /// What opens when somebody wants directions.
    pub directions: MapApp,
}

impl Default for Settings {
    fn default() -> Self {
        // A life of photos covers half of the map.
        Self { saved: true, events: true, photos: false, directions: MapApp::default() }
    }
}

impl Settings {
    pub fn load(cx: &App) -> Self {
        let kept = file(cx).and_then(|file| fs::read(file).ok());
        kept.and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default()
    }

    pub fn save(self, cx: &App) {
        let (Some(file), Ok(json)) = (file(cx), serde_json::to_vec(&self)) else { return };
        let folder = file.parent().map_or(Ok(()), fs::create_dir_all);
        if let Err(error) = folder.and_then(|()| fs::write(&file, json)) {
            tracing::warn!(%error, "the settings of the map could not be kept");
        }
    }
}

fn file(cx: &App) -> Option<PathBuf> {
    Some(own_folder(cx)?.join("map.json"))
}
