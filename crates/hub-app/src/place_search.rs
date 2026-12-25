//! Looking up a place on the map by its name or address.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, SharedString, Task, Window, div, px,
};
use hub_client::protocol::Location;
use hub_ui::{ActiveStyle, Field, Icon, Notice, StyledText, Tone, progress_ring, smooth};
use jiff::Timestamp;

use crate::{
    Account, SavedPicked, SavedPlaces, failure, online,
    saved_places::{location_of, place_row},
};

/// Somebody who stops typing for this long wants to see what there is.
const PAUSE: Duration = Duration::from_millis(600);

/// A field for a place, with what the map finds below it.
pub struct PlaceSearch {
    label: SharedString,
    example: SharedString,
    words: Entity<InputState>,
    chosen: Option<Location>,
    found: Option<Vec<Location>>,
    searching: Option<Task<()>>,
    trouble: Option<SharedString>,
    bare: bool,
    /// The field says by itself what is in it while it is empty, because it lies on a photo.
    on_photo: bool,
    /// Only looks for towns, which the hub knows by itself.
    towns: Option<Timestamp>,
    saved: Option<Entity<SavedPlaces>>,
}

/// Another place was picked, or the field was made empty.
pub struct PlacePicked(pub Option<Location>);

impl EventEmitter<PlacePicked> for PlaceSearch {}

impl Focusable for PlaceSearch {
    fn focus_handle(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.words.focus_handle(cx)
    }
}

impl PlaceSearch {
    /// `example` is what stands in the field while it is empty.
    pub fn new(
        label: impl Into<SharedString>,
        example: impl Into<SharedString>,
        chosen: Option<Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address = chosen.as_ref().map(|chosen| chosen.address.clone()).unwrap_or_default();
        let example = example.into();
        let words = cx.new(|cx| InputState::new(window, cx).placeholder(example.clone()).default_value(address));
        cx.subscribe_in(&words, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                let saved = this.saved.as_ref().and_then(|saved| saved.read(cx).first(cx));
                match (saved, this.found.as_deref()) {
                    (Some(saved), _) => this.choose(location_of(saved), window, cx),
                    (None, Some([first, ..])) => this.choose(first.clone(), window, cx),
                    _ => this.search(Duration::ZERO, cx),
                }
            }
            InputEvent::Change => this.search(PAUSE, cx),
            _ => {}
        })
        .detach();
        Self {
            label: label.into(),
            example,
            words,
            chosen,
            found: None,
            searching: None,
            trouble: None,
            bare: false,
            on_photo: false,
            towns: None,
            saved: None,
        }
    }

    /// Shows the places that people saved on the map as well.
    pub fn with_saved(mut self, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = cx.new(|cx| SavedPlaces::below(&self.words, window, cx));
        let pick = |this: &mut Self,
                    _: &Entity<SavedPlaces>,
                    picked: &SavedPicked,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            this.choose(location_of(picked.0.clone()), window, cx);
        };
        cx.subscribe_in(&saved, window, pick).detach();
        self.saved = Some(saved);
        self
    }

    /// Without a label, and empty again once a place was picked: a way to go somewhere, and not something to fill in.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// Looks for towns, which the hub knows without asking anybody. As long as there are no words, it shows where other
    /// photos of about this time were taken.
    pub fn towns(mut self, near: Timestamp, cx: &mut Context<Self>) -> Self {
        self.towns = Some(near);
        self.search(Duration::ZERO, cx);
        self
    }

    fn search(&mut self, pause: Duration, cx: &mut Context<Self>) {
        self.trouble = None;
        let words = self.words.read(cx).value().trim().to_owned();
        if words.is_empty() && self.chosen.take().is_some() {
            cx.emit(PlacePicked(None));
        }
        let near = self.towns;
        // The hub answers at once, so nobody has to wait for a pause.
        let (least, pause) = if near.is_some() { (0, pause.min(Duration::from_millis(80))) } else { (3, pause) };
        if words.chars().count() < least || self.chosen.as_ref().is_some_and(|chosen| chosen.address == words) {
            (self.found, self.searching) = (None, None);
            return cx.notify();
        }
        // Another search takes the place of this one.
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            let Ok(call) = this.update(cx, |_, cx| {
                let session = Account::session(cx);
                online(cx, async move {
                    match near {
                        Some(near) => session.find_towns(&words, Some(near)).await,
                        None => session.find_locations(&words).await,
                    }
                })
            }) else {
                return;
            };
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                this.searching = None;
                match answer {
                    Ok(found) => this.found = Some(found),
                    Err(error) => {
                        failure(&error, cx);
                        let words = "Map search isn't available right now. You can still enter coordinates, such as \
                                     59.91, 10.75.";
                        (this.found, this.trouble) = (None, Some(words.into()));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        let shown = if self.bare { String::new() } else { location.address.clone() };
        self.words.update(cx, |words, cx| words.set_value(shown, window, cx));
        (self.found, self.searching) = (None, None);
        self.chosen = (!self.bare).then(|| location.clone());
        cx.emit(PlacePicked(Some(location)));
        cx.notify();
    }

    fn results(&self, found: &[Location], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        if found.is_empty() && self.towns.is_some() {
            let nothing = !self.words.read(cx).value().trim().is_empty();
            let words = if nothing { "No city found. Try a larger one nearby." } else { "" };
            return div().text_body(&style).text_color(c.text_secondary).child(words).into_any_element();
        }
        if found.is_empty() {
            let words = "No results. Try a street and city, or coordinates such as 59.91, 10.75.";
            return div().text_body(&style).text_color(c.text_secondary).child(words).into_any_element();
        }
        let rows = found.iter().enumerate().map(|(index, location)| {
            let whole = (location.address.as_str(), "");
            let is_words = |(first, _): &(&str, &str)| first.chars().any(char::is_alphabetic);
            let (first, others) = location.address.split_once(", ").filter(is_words).unwrap_or(whole);
            let choice = location.clone();
            let choose = cx.listener(move |this, _: &ClickEvent, window, cx| this.choose(choice.clone(), window, cx));
            place_row(("location", index), Icon::Place, first.to_owned(), others.to_owned(), choose, cx)
        });
        // What is there before anybody has typed needs a word about where it comes from.
        let is_guess = self.towns.is_some() && self.words.read(cx).value().trim().is_empty();
        let from = is_guess.then(|| {
            let words = div().text_caption(&style).text_color(c.text_secondary);
            words.px(px(14.)).pb(px(4.)).child("Other photos from that time")
        });
        div().flex().flex_col().children(from).children(rows.collect::<Vec<_>>()).into_any_element()
    }
}

impl Render for PlaceSearch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on_photo = cx.style().on_photo;
        if self.on_photo != on_photo {
            self.on_photo = on_photo;
            let example = if on_photo { SharedString::default() } else { self.example.clone() };
            self.words.update(cx, |words, cx| words.set_placeholder(example, window, cx));
        }
        let field = Field::new(&self.words, self.label.clone()).icon(Icon::Search);
        let field = if self.bare { field.bare() } else { field };
        let field = if on_photo { field.on_photo(self.example.clone()) } else { field };
        // What the hub finds by itself is there so soon that a ring would only flicker.
        let below = if self.searching.is_some() && self.towns.is_none() {
            let ring = progress_ring("searching", px(24.), cx);
            Some(div().flex().justify_center().py(px(14.)).child(ring).into_any_element())
        } else {
            self.found.as_ref().map(|found| self.results(found, cx))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(field)
            .child(
                smooth("trouble")
                    .in_gap(px(10.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .children(self.saved.clone())
            .children(below)
    }
}
