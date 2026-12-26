//! Other places in the world: what time it is there, and when it is light. Good to know before calling somebody.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, Loaded, PLACE_TOPICS, PlacePicked, PlaceSearch, failure, online, places_in, show_in};
use hub_client::protocol::{Location, SavedPlace, ShownIn, calendar::CalendarContent};
use hub_ui::{
    ActiveStyle, Asked, Button, Icon, Notice, Place, StyledText, Tone, close_dialog, dialog_buttons, dialog_content,
    open_dialog, region,
};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::page::CalendarPage;

/// A place whose hours are shown.
#[derive(Clone)]
pub struct Elsewhere {
    pub id: Uuid,
    pub name: SharedString,
    pub place: Place,
    pub zone: TimeZone,
}

impl Elsewhere {
    fn new(saved: &SavedPlace) -> Option<Self> {
        Some(Self {
            id: saved.id,
            name: saved.place.name.clone().into(),
            place: Place { latitude: saved.place.latitude, longitude: saved.place.longitude },
            zone: TimeZone::get(saved.time_zone.as_ref()?).ok()?,
        })
    }

    /// Such as `4 h 30 min ahead`.
    pub fn ahead(&self, now: Timestamp, here: &TimeZone) -> String {
        let offset = |zone: &TimeZone| zone.to_offset(now).seconds() / 60;
        difference(offset(&self.zone) - offset(here))
    }
}

fn difference(minutes: i32) -> String {
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    let long = match (hours, rest) {
        (0, 0) => return "same time as here".into(),
        (0, rest) => format!("{rest} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, rest) => format!("{hours} h {rest} min"),
    };
    format!("{long} {}", if minutes > 0 { "ahead" } else { "behind" })
}

impl CalendarPage {
    pub fn load_elsewhere(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = online(cx, places_in(session, ShownIn::CLOCK));
        cx.spawn(async move |this, cx| {
            // Without an answer, the hours here are all there is.
            let Ok(places) = call.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.elsewhere = places.iter().filter_map(Elsewhere::new).collect();
                cx.notify();
            });
        })
        .detach();
    }

    /// The places that this person has the weather of. Most likely they want to know the time there too.
    pub fn weather_places(&self) -> Vec<Location> {
        let place = |content: &CalendarContent| match content {
            CalendarContent::Provided { by, options } if by == "weather" => {
                serde_json::from_value(options.get("place")?.clone()).ok()
            }
            _ => None,
        };
        self.calendars.iter().filter_map(|calendar| place(&calendar.details.content)).collect()
    }
}

pub const WHAT_FOR: &str =
    "Shown next to your own time in the day and week views. Only you see these. They are also saved places on the map.";

/// Where somebody chooses them.
pub struct WorldPlaces {
    known: Loaded<Vec<SavedPlace>>,
    suggested: Vec<Location>,
    search: Entity<PlaceSearch>,
    trouble: Option<SharedString>,
    /// Whether it is a dialog, and not a part of a page.
    is_dialog: bool,
}

impl WorldPlaces {
    pub fn open(suggested: Vec<Location>, window: &mut Window, cx: &mut App) {
        let make = move |window: &mut Window, cx: &mut App| {
            let view = cx.new(|cx| Self { is_dialog: true, ..Self::new(suggested, window, cx) });
            let focus = view.read(cx).search.focus_handle(cx);
            Asked::focused(view, focus)
        };
        open_dialog("World clock", px(440.), make, window, cx);
    }

    pub fn new(suggested: Vec<Location>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            PLACE_TOPICS,
            |this: &mut Self| &mut this.known,
            |session| places_in(session, ShownIn::CLOCK),
        );
        Self { known: Loaded::Loading, suggested, search: Self::field(window, cx), trouble: None, is_dialog: false }
    }

    fn field(window: &mut Window, cx: &mut Context<Self>) -> Entity<PlaceSearch> {
        let search = cx.new(|cx| PlaceSearch::new("Add a city", "Such as Jaipur", None, window, cx));
        cx.subscribe_in(&search, window, |this, _, PlacePicked(place), window, cx| {
            if let Some(place) = place.clone() {
                this.add(place, cx);
                // Empty again, for the next one.
                this.search = Self::field(window, cx);
            }
        })
        .detach();
        search
    }

    fn add(&mut self, place: Location, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        self.change(online(cx, async move { show_in(session, place, ShownIn::CLOCK).await.map(drop) }), cx);
    }

    /// It stays a saved place.
    fn remove(&mut self, id: Uuid, shown_in: ShownIn, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        self.change(online(cx, async move { session.show_place(id, shown_in).await }), cx);
    }

    fn change(&mut self, call: impl Future<Output = Result<(), hub_client::Error>> + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn row(&self, known: &SavedPlace, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let style = cx.style();
        let place = Elsewhere::new(known)?;
        let (now, id, other) = (Timestamp::now(), known.id, known.shown_in.without(ShownIn::CLOCK));
        let time = region().time(place.zone.to_datetime(now).time());
        let remove = Button::icon_only(SharedString::from(format!("remove-{id}")), Icon::Close, "Remove")
            .on_click(cx.listener(move |this, _, _, cx| this.remove(id, other, cx)));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(6.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_body(&style).truncate().child(place.name.clone()))
                        .child(div().text_caption(&style).child(place.ahead(now, &TimeZone::system()))),
                )
                .child(div().text_subtitle(&style).child(time))
                .child(remove),
        )
    }
}

impl Render for WorldPlaces {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let known = self.known.ready().cloned().unwrap_or_default();
        let rows: Vec<_> = known.iter().filter_map(|known| self.row(known, cx)).collect();
        let is_known = |place: &Location| known.iter().any(|known| known.place.is_at(place));
        let suggested =
            self.suggested.iter().enumerate().filter(|(_, place)| !is_known(place)).map(|(index, place)| {
                let (name, added) = (place.address.split(',').next().unwrap_or_default().to_owned(), place.clone());
                Button::new(("suggested", index), name)
                    .icon(Icon::Add)
                    .on_click(cx.listener(move |this, _, _, cx| this.add(added.clone(), cx)))
            });
        let suggested: Vec<_> = suggested.collect();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .when(self.is_dialog, |this| {
                this.child(div().text_body(&style).text_color(style.colors.text_secondary).child(WHAT_FOR))
            })
            .when(!rows.is_empty(), |this| this.child(div().flex().flex_col().children(rows)))
            .child(self.search.clone())
            .when(!suggested.is_empty(), |this| this.child(div().flex().flex_wrap().gap(px(8.)).children(suggested)))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)));
        if !self.is_dialog {
            return content;
        }
        let close = Button::new("close", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        div().flex().flex_col().child(dialog_content(content, window, cx)).child(dialog_buttons(close, div(), None, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::difference;

    #[test]
    fn says_how_far_ahead_it_is() {
        assert_eq!(difference(270), "4 h 30 min ahead");
        assert_eq!(difference(-540), "9 h behind");
        assert_eq!(difference(0), "same time as here");
    }
}
