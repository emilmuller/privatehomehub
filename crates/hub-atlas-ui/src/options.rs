//! The button on the map that opens what else can be on it.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, WeakEntity, Window, div};
use hub_ui::{Button, FormGroup, Icon, Kind, flyout, switch, wide};

use crate::{page::MapPage, settings::Settings};

/// How wide what it opens is.
const WIDTH: f32 = 290.;

pub fn button(page: WeakEntity<MapPage>) -> AnyElement {
    let button = Button::icon_only("map-options", Icon::Named("map"), "Map options").kind(Kind::Subtle).large();
    flyout("map-options-flyout", button, Anchor::TopCenter, move |_, cx| options(&page, cx)).into_any_element()
}

fn options(page: &WeakEntity<MapPage>, cx: &mut App) -> AnyElement {
    let Some(settings) = page.upgrade().map(|page| page.read(cx).settings()) else { return div().into_any_element() };
    let change = |set: fn(&mut Settings, bool)| {
        let page = page.clone();
        move |on: bool, _: &mut Window, cx: &mut App| {
            let settings = Settings::change(|settings| set(settings, on), cx);
            let _ = page.update(cx, |page, cx| page.set_settings(settings, cx));
        }
    };
    let saved = change(|settings, on| settings.saved = on);
    let events = change(|settings, on| settings.events = on);
    let photos = change(|settings, on| settings.photos = on);
    let layers = FormGroup::new()
        .title("Show on map")
        .child(switch("layer-saved", "Saved places", settings.saved, cx, saved))
        .child(switch("layer-events", "Upcoming events", settings.events, cx, events))
        .child(switch("layer-photos", "Photos", settings.photos, cx, photos));
    div().w(wide(WIDTH)).child(layers).into_any_element()
}
