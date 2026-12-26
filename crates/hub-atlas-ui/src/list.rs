//! What is beside the map: the search, and below it what it found, or else everything that the map can show. It
//! stays as it is when somebody selects a row: the card on the map tells more, see [`crate::card`].

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, MouseButton, MouseDownEvent, Window, div, px};
use hub_app::icon_of;
use hub_client::protocol::{Audience, MapPlace};
use hub_map::Spot;
use hub_ui::{
    ActiveStyle, Choice, DetailRows, Details, Edge, Field, Icon, Notice, Picture, Rows, Scrolls, Side, StyledText,
    Tone, Tools, in_order, progress_ring, region, side, side_heading, side_icon, side_title, switch, wide,
};

use crate::{
    directions::MapApp,
    page::{AROUND, MapPage, Row, WIDTH, home_spot},
    settings::Settings,
};

/// The list, for [`hub_ui::side_width`].
const LIST: &str = "map-list";

impl MapPage {
    pub(crate) fn list(&self, window: &Window, cx: &mut Context<Self>) -> Side {
        let below = if self.is_searching() { self.results(cx) } else { self.everything(cx) };
        let (this, that) = (cx.entity().downgrade(), cx.entity().downgrade());
        let on_key = move |key, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.on_key(key, window, cx));
        };
        let clear = move |window: &mut Window, cx: &mut App| {
            let _ = that.update(cx, |this, cx| this.clear_search(window, cx));
        };
        let field = Field::new(&self.words, "Search the map").icon(Icon::Search).bare();
        let field = self.keys.field(div(), Rows::new(self.rows(cx).len(), None), on_key, clear).child(field);
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, words));
        let content = div().size_full().flex().flex_col().child(side_title("Map", Tools::new(), window, cx)).child(
            div()
                .id("map-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .scrolls()
                .track_scroll(self.keys.scroll())
                .gap(px(10.))
                .px(AROUND)
                .pb(px(14.))
                .child(field)
                .children(trouble)
                .child(below),
        );
        side(LIST, Edge::Left, WIDTH, content, cx)
    }

    /// A right click is about the row under the pointer, and leaves alone what is selected.
    fn asks(&self, row: Row, cx: &Context<Self>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + use<> {
        let this = cx.weak_entity();
        move |event, window, cx| {
            cx.stop_propagation();
            let _ = this.update(cx, |this, cx| {
                if let Some(about) = this.about_row(row, cx) {
                    this.offer(about, event.position, window, cx);
                }
            });
        }
    }

    fn results(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let Some(found) = &self.found else {
            let ring = progress_ring("searching-map", px(22.), cx);
            return div().flex().justify_center().py(px(16.)).child(ring).into_any_element();
        };
        if found.is_empty() {
            let words = "No results";
            return div().px(px(4.)).text_body(&style).text_color(c.text_secondary).child(words).into_any_element();
        }
        let here = home_spot(cx);
        let line = |(number, place): (usize, &MapPlace)| {
            let spot = Spot { latitude: place.latitude, longitude: place.longitude };
            let away = here.map(|home| region().distance(home.distance(spot)));
            let note = [&place.kind, &place.address].into_iter().filter(|part| !part.is_empty());
            let note = note.cloned().collect::<Vec<_>>().join(" · ");
            let (icon, color) = self.sign(place, cx);
            let (row, is_here) = (Row::Found(number), self.row == Some(Row::Found(number)));
            let line = div()
                .id(("found", number))
                .aria_label(format!("{}. {note}", place.name))
                .flex()
                .items_center()
                .gap(px(11.))
                .px(px(8.))
                .py(px(7.))
                .on_click(cx.listener(move |this, _, window, cx| this.select(row, window, cx)))
                .on_mouse_down(MouseButton::Right, self.asks(row, cx))
                .child(icon.badge(color, px(30.), cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_strong(&style).truncate().child(place.name.clone()))
                        .when(!note.is_empty(), |this| {
                            this.child(div().text_caption(&style).truncate().text_color(c.text_secondary).child(note))
                        }),
                )
                .children(
                    away.map(|away| div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(away)),
                );
            self.keys.row(line, is_here, cx)
        };
        let lines: Vec<_> = found.iter().enumerate().map(line).collect();
        div().flex().flex_col().gap(px(1.)).children(lines).into_any_element()
    }

    /// People, saved places, and what else can be on the map.
    fn everything(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let nobody = self.sharers.read(cx).is_empty();
        let quiet = |words: &'static str| {
            div().px(px(10.)).text_body(&style).text_color(style.colors.text_secondary).child(words)
        };
        let saved = self.saved.ready().map(Vec::as_slice).unwrap_or_default();
        let items = saved.iter().enumerate().map(|(number, saved)| {
            let (row, is_here) = (Row::Saved(saved.id), self.row == Some(Row::Saved(saved.id)));
            let is_mine = saved.audience == Audience::Private;
            let icon = match icon_of(&saved.place, cx) {
                Some(emoji) => Picture::new(&emoji).size(wide(18.)).into_any_element(),
                None => side_icon(Icon::Named("bookmark"), cx).into_any_element(),
            };
            let line = self
                .keys
                .item_with(("saved", number), icon, saved.place.name.clone(), None, is_here, cx)
                .when(is_mine, |this| {
                    this.child(Icon::Lock.size(px(14.)).flex_none().text_color(style.colors.text_tertiary))
                })
                .on_click(cx.listener(move |this, _, window, cx| this.select(row, window, cx)))
                .on_mouse_down(MouseButton::Right, self.asks(row, cx));
            (saved.id, line)
        });
        let items: Vec<_> = items.collect();
        let settings = self.settings;
        let layer = |id: &'static str, name: &'static str, on: bool, set: fn(&mut Settings, bool)| {
            let this = cx.entity().downgrade();
            let change = move |on: bool, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    let mut settings = this.settings;
                    set(&mut settings, on);
                    this.set_settings(settings, cx);
                });
            };
            div().px(px(10.)).py(px(4.)).child(switch(id, name, on, cx, change))
        };
        let this = cx.entity().downgrade();
        let chosen = MapApp::ALL.iter().position(|app| *app == settings.directions);
        let names = MapApp::ALL.iter().map(|app| app.name().into()).collect();
        let app = Choice::new("map-app", names, chosen).on_pick(move |index, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.set_settings(Settings { directions: MapApp::ALL[index], ..this.settings }, cx);
            });
        });
        let details = DetailRows::new()
            .lines("Map", ["Your hub downloads whole areas from OpenStreetMap and Overture Maps, and keeps them."])
            .lines("Search", ["Your hub searches in what it has downloaded. No one outside sees what you search for."])
            .lines(
                "Directions",
                [format!("{} opens and gets the destination, but nothing else.", settings.directions.name())],
            )
            .sent(["Source Cooperative, which hosts the map, and Overture Maps: which area to download"]);
        div()
            .flex()
            .flex_col()
            .child(side_heading("People", cx))
            .map(|this| match nobody {
                true => this.child(quiet("No one is sharing their location")),
                false => this.child(self.sharers.clone()),
            })
            .child(side_heading("Saved places", cx))
            .when(items.is_empty(), |this| this.child(quiet("Click on a place to save it")))
            .child(in_order("saved", px(0.), items))
            .child(side_heading("Show on map", cx))
            .child(layer("layer-saved", "Saved places", settings.saved, |settings, on| settings.saved = on))
            .child(layer("layer-events", "Upcoming events", settings.events, |settings, on| settings.events = on))
            .child(layer("layer-photos", "Photos", settings.photos, |settings, on| settings.photos = on))
            .child(side_heading("Open directions in", cx))
            .child(div().px(px(10.)).child(app))
            .child(div().pt(px(12.)).child(Details::new("map-data", details).alone("Data and privacy").in_list()))
            .into_any_element()
    }
}
