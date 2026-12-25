//! What is beside the map: the search, and below it what it found, the place somebody looks at, or the way there. If it
//! is none of these, everything that the map can show.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Hsla, Role, SharedString, Window, div, px};
use hub_app::HomeLocation;
use hub_calendar_ui::{open_event, when};
use hub_client::protocol::{MapPlace, calendar::Audience};
use hub_map::Spot;
use hub_ui::{
    ActiveStyle, Button, Edge, Field, Icon, Kind, Notice, Picked, StyledText, Tone, menu, progress_ring, region, side,
    side_heading, side_item, side_title, switch,
};
use jiff::ZonedDateTime;

use crate::{
    layers::Layers,
    page::{AROUND, MapPage, Shown, WIDTH, looks},
};

/// The list, for [`hub_ui::side_width`].
const LIST: &str = "map-list";

impl MapPage {
    pub(crate) fn list(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let is_searching = self.found.is_some() || self.searching.is_some();
        let below = match (&self.directions, &self.shown) {
            _ if is_searching => self.results(cx),
            (Some(directions), _) => self.directions(directions, cx),
            (None, Some(shown)) => self.about(shown, cx),
            _ => self.everything(cx),
        };
        let is_way = self.directions.is_some();
        let title = if is_way { "Directions" } else { "Map" };
        let tool = match () {
            () if is_way => Some(
                Button::icon_only("end-way", Icon::Close, "Close directions")
                    .on_click(cx.listener(|this, _, _, cx| this.end_way(cx))),
            ),
            () if self.shown.is_some() => None,
            () => Some(
                Button::icon_only("begin-way", Icon::Named("directions"), "Directions")
                    .on_click(cx.listener(|this, _, window, cx| this.begin_way(window, cx))),
            ),
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, words));
        let content =
            div().size_full().flex().flex_col().child(side_title(title, div().children(tool), window, cx)).child(
                div()
                    .id("map-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap(px(10.))
                    .px(AROUND)
                    .pb(px(14.))
                    .child(Field::new(&self.words, "Search the map").icon(Icon::Search).bare())
                    .children(trouble)
                    .child(below),
            );
        side(LIST, Edge::Left, WIDTH, content, cx).into_any_element()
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
        let here = home(cx);
        let line = |(number, place): (usize, &MapPlace)| {
            let spot = Spot { latitude: place.latitude, longitude: place.longitude };
            let away = here.map(|home| region().distance(home.distance(spot)));
            let note = [&place.kind, &place.address].into_iter().filter(|part| !part.is_empty());
            let note = note.cloned().collect::<Vec<_>>().join(" · ");
            let choice = place.clone();
            div()
                .id(("found", number))
                .role(Role::Button)
                .aria_label(format!("{}. {note}", place.name))
                .flex()
                .items_center()
                .gap(px(11.))
                .px(px(8.))
                .py(px(7.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .on_click(cx.listener(move |this, _, window, cx| this.choose(choice.clone(), window, cx)))
                .child(badge(looks(place, cx), 30.))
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
                )
        };
        let lines: Vec<_> = found.iter().enumerate().map(line).collect();
        div().flex().flex_col().gap(px(1.)).children(lines).into_any_element()
    }

    /// The place that somebody clicked on.
    fn about(&self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let place = &shown.place;
        let sign = badge((shown.icon.clone(), shown.color), 42.);
        let away = home(cx).map(|home| home.distance(shown.spot())).filter(|away| *away > 30.);
        let away = away.map(|away| format!("{} from home", region().distance(away)));
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().text_subtitle(&style).child(place.name.clone()))
            .when(!place.kind.is_empty(), |this| {
                this.child(div().text_body(&style).text_color(c.text_secondary).child(place.kind.clone()))
            });
        let close = Button::icon_only("close-place", Icon::Close, "Close").kind(Kind::Subtle);
        let head = div()
            .flex()
            .items_start()
            .gap(px(12.))
            .child(sign)
            .child(words)
            .child(close.on_click(cx.listener(|this, _, _, cx| this.close(cx))));
        let way = Button::new("way-there", "Directions")
            .icon(Icon::Named("directions"))
            .primary()
            .on_click(cx.listener(|this, _, window, cx| this.begin_way(window, cx)));
        let buttons = div().flex().gap(px(8.)).child(way).child(self.keep(shown, cx));
        let fact = |icon: Icon, words: SharedString| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(8.))
                .py(px(7.))
                .rounded(style.metrics.control_radius)
                .child(icon.size(px(16.)).flex_none().text_color(c.text_secondary))
                .child(div().flex_1().min_w_0().text_body(&style).child(words))
        };
        let link = |id: &'static str, icon: Icon, words: SharedString, url: String| {
            fact(icon, words)
                .id(id)
                .role(Role::Link)
                .text_color(c.accent_text)
                .cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(move |_, _, cx| cx.open_url(&url))
        };
        let website = place.website.as_ref().and_then(|url| {
            // Anybody can write anything into the data.
            let is_web = url.starts_with("https://") || url.starts_with("http://");
            is_web.then(|| link("website", Icon::Globe, short(url).into(), url.clone()))
        });
        let phone = place.phone.as_ref().map(|phone| {
            let digits: String = phone.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
            link("phone", Icon::Named("phone"), phone.clone().into(), format!("tel:{digits}"))
        });
        let facts = div()
            .flex()
            .flex_col()
            .when(!place.address.is_empty(), |this| this.child(fact(Icon::Place, place.address.clone().into())))
            .children(away.map(|away| fact(Icon::Home, away.into())))
            .children(phone)
            .children(website)
            .when(shown.is_looking, |this| {
                this.child(div().px(px(8.)).py(px(7.)).child(progress_ring("looking", px(16.), cx)))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .pt(px(6.))
            .child(head)
            .child(buttons)
            .child(facts)
            .children(self.events_there(shown, cx))
            .into_any_element()
    }

    fn events_there(&self, shown: &Shown, cx: &mut Context<Self>) -> Option<AnyElement> {
        if shown.events.is_empty() {
            return None;
        }
        let style = cx.style();
        let today = ZonedDateTime::now().date();
        let lines = shown.events.iter().enumerate().map(|(number, event)| {
            let occurrence = event.clone();
            div()
                .id(("event-there", number))
                .role(Role::Button)
                .aria_label(event.title.clone())
                .px(px(8.))
                .py(px(6.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(style.colors.subtle_hover))
                .on_click(move |_, window, cx| open_event(occurrence.clone(), window, cx))
                .child(div().text_strong(&style).truncate().child(event.title.clone()))
                .child(
                    div().text_caption(&style).text_color(style.colors.text_secondary).child(when(&event.when, today)),
                )
        });
        let lines: Vec<_> = lines.collect();
        Some(div().flex().flex_col().child(side_heading("Upcoming events", cx)).children(lines).into_any_element())
    }

    /// Saves the place, or what can be done with it once it is saved.
    fn keep(&self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        if let Some(id) = shown.saved {
            let button = Button::new("saved", "Saved").icon(Icon::Named("bookmark")).opens_menu();
            let options =
                vec![Picked::from("Rename").icon(Icon::Named("rename")), Picked::from("Remove").icon(Icon::Delete)];
            return menu("saved-menu", button, Anchor::TopLeft, options, move |index, window, cx| {
                let _ = this.update(cx, |this, cx| match index {
                    0 => this.rename(id, window, cx),
                    _ => this.remove(id, cx),
                });
            })
            .into_any_element();
        }
        let button = Button::new("save-place", "Save").icon(Icon::Named("bookmark")).opens_menu();
        let who = vec![
            Picked::from("Family").icon(Icon::People).note("Everyone sees it"),
            Picked::from("Only me").icon(Icon::Lock).note("Private"),
        ];
        menu("save-menu", button, Anchor::TopLeft, who, move |index, _, cx| {
            let audience = if index == 0 { Audience::Family } else { Audience::OnlyMe };
            let _ = this.update(cx, |this, cx| this.save(audience, cx));
        })
        .into_any_element()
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
            let place = saved.clone();
            let is_mine = saved.audience == Audience::OnlyMe;
            let icon = if is_mine { Icon::Lock } else { Icon::Named("bookmark") };
            side_item(("saved", number), icon, saved.place.name.clone(), None, false, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.choose_saved(&place, window, cx)))
        });
        let items: Vec<_> = items.collect();
        let layers = self.layers;
        let layer = |id: &'static str, name: &'static str, on: bool, set: fn(&mut Layers, bool)| {
            let this = cx.entity().downgrade();
            let change = move |on: bool, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    let mut layers = this.layers;
                    set(&mut layers, on);
                    this.set_layers(layers, cx);
                });
            };
            div().px(px(10.)).py(px(4.)).child(switch(id, name, on, cx, change))
        };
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
            .children(items)
            .child(side_heading("Show on map", cx))
            .child(layer("layer-saved", "Saved places", layers.saved, |layers, on| layers.saved = on))
            .child(layer("layer-events", "Upcoming events", layers.events, |layers, on| layers.events = on))
            .child(layer("layer-photos", "Photos", layers.photos, |layers, on| layers.photos = on))
            .into_any_element()
    }
}

/// The icon of a place in a circle, as on the map.
fn badge((icon, color): (Icon, Hsla), size: f32) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded_full()
        .bg(color)
        .child(icon.size(px((size * 0.54).round())).plain().text_color(gpui_kit::white()))
}

fn home(cx: &App) -> Option<Spot> {
    HomeLocation::get(cx).map(|home| Spot { latitude: home.latitude, longitude: home.longitude })
}

/// `cafe.no/menu` of `https://www.cafe.no/menu/?from=map`.
fn short(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    rest.split(['?', '#']).next().unwrap_or(rest).trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_address_is_short() {
        assert_eq!(super::short("https://www.cafe.no/menu/?from=map"), "cafe.no/menu");
        assert_eq!(super::short("http://cafe.no"), "cafe.no");
    }
}
