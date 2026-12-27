//! What the map shows besides the map, and what opens directions. Everybody chooses that for themselves, on each computer.
//! What the map shows is next to the map, and the rest on the page of Map under Settings.

use std::{fs, path::PathBuf};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Window, div, px};
use hub_app::{Part, Section, Seen, own_folder};
use hub_ui::{ActiveStyle, Card, Choice, DetailRows, Details, Icon, page, row};
use hub_views::map::MapApp;
use serde::{Deserialize, Serialize};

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

    /// Changes something, and leaves the rest as it is.
    pub fn change(change: impl FnOnce(&mut Self), cx: &App) -> Self {
        let mut settings = Self::load(cx);
        change(&mut settings);
        settings.save(cx);
        settings
    }

    fn save(self, cx: &App) {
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

pub const MAP_SETTINGS: Section =
    Section::new("map-settings", "Map", Icon::Named("map"), |_, cx| cx.new(|_| MapSettings).into())
        .seen(Seen::App)
        .setting()
        .parts(&[Part::of(DIRECTIONS, Icon::Named("directions")).also("google maps, apple maps, navigation app")]);

const DIRECTIONS: &str = "Open directions in";

struct MapSettings;

impl Render for MapSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = Settings::load(cx).directions;
        let this = cx.weak_entity();
        let names = MapApp::ALL.iter().map(|app| app.name().into()).collect();
        let choice = Choice::new("map-app", names, MapApp::ALL.iter().position(|one| *one == app)).on_pick(
            move |index, _, cx| {
                Settings::change(|settings| settings.directions = MapApp::ALL[index], cx);
                let _ = this.update(cx, |_, cx| cx.notify());
            },
        );
        let icon = Icon::Named("directions").size(px(20.)).text_color(cx.style().colors.accent_text);
        let words = format!("{} opens and gets the destination, but nothing else.", app.name());
        let rows = DetailRows::new()
            .lines("Map", ["Your hub downloads whole areas from OpenStreetMap and Overture Maps, and keeps them."])
            .lines("Search", ["Your hub searches in what it has downloaded. No one outside sees what you search for."])
            .sent(["Source Cooperative, which hosts the map, and Overture Maps: which area to download"]);
        let card = Card::new()
            .flush()
            .child(row(icon, DIRECTIONS, words, vec![choice.into_any_element()], true, cx))
            .child(Details::new("map-data", rows).alone("Data and privacy"));
        page("map-settings", "Map", "Directions, and what your hub downloads for the map.", div().child(card), cx)
    }
}
