//! The map, and everything that is on it.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EntityId, Hsla, Pixels, SharedString, Subscription, Task, Window, div, px, rgb};
use hub_app::{
    Account, Hit, HomeLocation, Loaded, PLACE_TOPICS, can_undo, failure, gone, icon_of, keep_in, on_change, online,
    says_nothing,
};
use hub_calendar_ui::Tint;
use hub_client::{
    Error, Session,
    protocol::{
        Audience, ChangePlace, FindPlaces, MapArea, MapPlace, NewPlace, PhotosThere, PreviewSize, SavePlace,
        SavedPlace, ShownIn,
        calendar::{AgendaRequest, Occurrence},
        colors::BLUE,
    },
};
use hub_files_ui::{Pictures, show_photos};
use hub_map::{Palette, Sight, Spot};
use hub_map_ui::{MapEvent, MapView, Marker, Symbol, Wish, on_wish, show_on_map, symbol, take_wish};
use hub_messages_ui::{OnSharer, ShareWhere, Sharers, Somebody, find_people_on_map};
use hub_ui::{
    ActiveStyle, AfterClick, AskName, Icon, IconChoice, IconChosen, ListKey, ListKeys, Rows, Toolbar, close_list,
    screen_behind, with_list,
};
use jiff::{ToSpan, ZonedDateTime};
use uuid::Uuid;

use crate::{
    card::{About, Card},
    options,
    settings::Settings,
};

/// Somebody who stops typing for this long wants to see what there is. The hub answers without asking anybody.
const PAUSE: Duration = Duration::from_millis(140);
/// How many days ahead events are on the map.
const AHEAD: i32 = 30;
/// In pixels. Photos closer to each other than this are one group.
const APART: f64 = 74.;

const EVENTS: &[&str] = &["events", "entities", "calendars", "places"];

/// A place that somebody looks at more closely.
#[derive(Clone)]
pub struct Shown {
    pub place: MapPlace,
    pub icon: Symbol,
    pub color: Hsla,
    /// If it is one of the saved places.
    pub saved: Option<Uuid>,
    /// What happens there soon.
    pub events: Arc<[Occurrence]>,
    /// The hub is still looking up what it knows about it.
    pub is_looking: bool,
}

impl Shown {
    pub fn spot(&self) -> Spot {
        Spot { latitude: self.place.latitude, longitude: self.place.longitude }
    }
}

/// Events at one place.
#[derive(Clone)]
struct There {
    place: MapPlace,
    events: Arc<[Occurrence]>,
}

/// What can be selected in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Person(Uuid),
    Saved(Uuid),
    /// What the search found, by its place in the list.
    Found(usize),
}

pub struct MapPage {
    pub(crate) map: Entity<MapView>,
    pub(crate) sharers: Entity<Sharers>,
    share: Entity<ShareWhere>,
    /// The row of the list that is selected. It stays so while its card is closed.
    pub(crate) row: Option<Row>,
    pub(crate) keys: ListKeys,
    /// The one that was opened last, and its marker as long as it is open.
    card: Entity<Card>,
    card_at: Option<Uuid>,
    /// On the card of a saved place.
    pub(crate) icon_choice: Entity<IconChoice>,
    /// Somebody whose card is open, by their marker. If there is one, no place is shown.
    person: Option<Uuid>,
    pub(crate) words: Entity<InputState>,
    pub(crate) found: Option<Vec<MapPlace>>,
    pub(crate) searching: Option<Task<()>>,
    pub(crate) trouble: Option<SharedString>,
    pub(crate) shown: Option<Shown>,
    looking: Task<()>,
    pub(crate) saved: Loaded<Vec<SavedPlace>>,
    events: Loaded<Vec<There>>,
    photos: Vec<PhotosThere>,
    counting: Task<()>,
    pictures: Entity<Pictures>,
    pub(crate) settings: Settings,
    _changes: [Subscription; 8],
}

/// The same thing has the same marker, also when it is fetched again.
fn mark(sort: &str, what: impl Hash) -> Uuid {
    let number = |seed: u8| {
        let mut hasher = DefaultHasher::new();
        (seed, sort, &what).hash(&mut hasher);
        hasher.finish()
    };
    Uuid::from_u64_pair(number(0), number(1))
}

fn empty(name: impl Into<String>, spot: Spot) -> MapPlace {
    MapPlace {
        name: name.into(),
        kind: String::new(),
        address: String::new(),
        latitude: spot.latitude,
        longitude: spot.longitude,
        phone: None,
        website: None,
    }
}

fn of_saved(saved: &SavedPlace) -> MapPlace {
    let NewPlace { name, address, latitude, longitude, .. } = saved.place.clone();
    MapPlace { address, ..empty(name, Spot { latitude, longitude }) }
}

/// Whether somebody who writes these words means the saved place with this name: "the Sports Hall", or "Sports Hall, door 2".
fn is_meant(name: &str, words: &str) -> bool {
    let (name, words) = (name.trim().to_lowercase(), words.to_lowercase());
    let ends = |rest: &str| !rest.ends_with(char::is_alphanumeric);
    let begins = |rest: &str| !rest.starts_with(char::is_alphanumeric);
    !name.is_empty() && (words.strip_suffix(&name).is_some_and(ends) || words.strip_prefix(&name).is_some_and(begins))
}

/// The next events with a location that is on the map. Those at the same place are together.
async fn events(session: Session, home: Option<Spot>) -> Result<Vec<There>, Error> {
    let today = ZonedDateTime::now().date();
    let request = AgendaRequest {
        from: today,
        to: today.saturating_add(AHEAD.days()),
        time_zone: hub_client::time_zone(),
        calendars: Vec::new(),
    };
    let mut all: Vec<(String, Vec<Occurrence>)> = Vec::new();
    for occurrence in session.agenda(&request).await?.occurrences {
        let words = occurrence.location.trim();
        if words.is_empty() {
            continue;
        }
        match all.iter_mut().find(|(other, _)| other.eq_ignore_ascii_case(words)) {
            // Every Tuesday in the same hall is one place, and nobody wants to read all of them.
            Some((_, events)) if events.len() < 5 => events.push(occurrence),
            Some(_) => {}
            None => all.push((words.to_owned(), vec![occurrence])),
        }
    }
    all.truncate(60);
    let saved = session.saved_places().await?;
    let known = |words: &str| {
        let saved = saved.iter().find(|saved| is_meant(&saved.place.name, words))?;
        let NewPlace { name, address, latitude, longitude, .. } = saved.place.clone();
        Some(MapPlace { address, ..empty(name, Spot { latitude, longitude }) })
    };
    let Some(here) = home else {
        let there = |(words, events): (String, Vec<_>)| Some(There { place: known(&words)?, events: events.into() });
        return Ok(all.into_iter().filter_map(there).collect());
    };
    let unknown: Vec<String> =
        all.iter().map(|(words, _)| words.clone()).filter(|words| known(words).is_none()).collect();
    let found = match unknown.is_empty() {
        true => Vec::new(),
        false => {
            let asked = FindPlaces { places: unknown, latitude: here.latitude, longitude: here.longitude };
            session.find_places(&asked).await?
        }
    };
    let mut found = found.into_iter();
    let there = |(words, events): (String, Vec<_>)| {
        Some(There { place: known(&words).or_else(|| found.next().flatten())?, events: events.into() })
    };
    Ok(all.into_iter().filter_map(there).collect())
}

fn palette(cx: &App) -> &'static Palette {
    if cx.style().dark { &Palette::DARK } else { &Palette::LIGHT }
}

/// The icon and color that the map has for places of this kind.
fn looks(place: &MapPlace, cx: &App) -> (Symbol, Hsla) {
    match symbol(&place.kind) {
        Some((group, icon)) => (Icon::Named(icon).into(), rgb(palette(cx).disc(group)).into()),
        None => (Icon::Place.into(), cx.style().colors.accent),
    }
}

fn saved_symbol(place: &NewPlace, cx: &App) -> Symbol {
    icon_of(place, cx).map_or(Symbol::Icon(Icon::Named("bookmark")), Symbol::Emoji)
}

fn chosen_mark(spot: Spot) -> Uuid {
    // Every place has a pin of its own. A pin that went from one to the next would cross the whole map.
    mark("shown", (spot.latitude.to_bits(), spot.longitude.to_bits()))
}

pub(crate) fn home_spot(cx: &App) -> Option<Spot> {
    HomeLocation::get(cx).map(|home| Spot { latitude: home.latitude, longitude: home.longitude })
}

impl MapPage {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let keys = ListKeys::new(cx);
        keys.focus(window, cx);
        let page = cx.entity().downgrade();
        let options = {
            let page = page.clone();
            move |_: &mut Window, _: &mut App| options::button(page.clone())
        };
        let map = cx.new(|cx| MapView::new(cx).whole_page().with_options(options));
        let sharers = cx.new(|cx| Sharers::new(keys.clone(), cx));
        let card = cx.new(|cx| Card::new(page, cx));
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search for a place or address"));
        let pictures = Pictures::of(cx);
        let icon_choice = cx.new(|cx| {
            let draw = |emoji: Option<&str>, cx: &App| {
                let bookmark = Symbol::Icon(Icon::Named("bookmark"));
                let symbol = emoji.map_or(bookmark, |emoji| Symbol::Emoji(emoji.to_owned().into()));
                symbol.badge(cx.style().colors.accent, px(38.), cx).into_any_element()
            };
            IconChoice::new(None, window, cx).looks(draw).without("Automatic")
        });
        let changes = [
            cx.subscribe(&icon_choice, |this, choice, _: &IconChosen, cx| {
                let icon = choice.read(cx).icon();
                if let Some(id) = this.shown.as_ref().and_then(|shown| shown.saved) {
                    this.change(id, |place| place.icon = icon, cx);
                }
            }),
            cx.subscribe_in(&map, window, |this, _, event, window, cx| this.on_map(event, window, cx)),
            cx.observe(&sharers, |this, _, cx| this.arrange(cx)),
            cx.subscribe_in(&sharers, window, |this, _, event, window, cx| match event {
                OnSharer::Selected(who) => this.select(Row::Person(*who), window, cx),
                OnSharer::Asked(who, at) => this.offer(About::Person(*who), *at, window, cx),
            }),
            cx.subscribe_in(&words, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    if this.found.as_ref().is_some_and(|found| !found.is_empty()) {
                        this.select(Row::Found(0), window, cx);
                    }
                }
                InputEvent::Change => this.search(cx),
                _ => {}
            }),
            cx.observe(&pictures, |this, _, cx| {
                if this.settings.photos {
                    this.arrange(cx);
                }
            }),
            cx.observe_global::<HomeLocation>(|this, cx| {
                this.arrange(cx);
                this.fetch_events(cx);
            }),
            on_wish(cx, |this, wish, cx| this.fulfil(wish, cx)),
        ];
        on_change(cx, PLACE_TOPICS, |this, cx| this.fetch_saved(cx));
        on_change(cx, EVENTS, |this, cx| this.fetch_events(cx));
        on_change(cx, &["photos", "files"], |this, cx| this.count_photos(cx));
        let share = cx.new(ShareWhere::new);
        let mut this = Self {
            map,
            sharers,
            share,
            row: None,
            keys,
            card,
            card_at: None,
            icon_choice,
            person: None,
            words,
            found: None,
            searching: None,
            trouble: None,
            shown: None,
            looking: Task::ready(()),
            saved: Loaded::Loading,
            events: Loaded::Loading,
            photos: Vec::new(),
            counting: Task::ready(()),
            pictures,
            settings: Settings::load(cx),
            _changes: changes,
        };
        this.arrange(cx);
        this.fetch_saved(cx);
        this.fetch_events(cx);
        if let Some(wish) = take_wish(cx) {
            this.fulfil(wish, cx);
        }
        this
    }

    fn fulfil(&mut self, wish: Wish, cx: &mut Context<Self>) {
        match wish {
            Wish::Everyone => {
                self.row = None;
                self.close(cx);
                self.map.update(cx, |map, cx| map.show_all(cx));
            }
            Wish::Somebody(who) => {
                self.show_person(who, cx);
            }
            Wish::Place { name, address, spot } => {
                let place = MapPlace { address: address.into(), ..empty(name, spot) };
                self.show(self.as_shown(place, cx), cx);
            }
            Wish::Search(words) => {
                let session = Account::session(cx);
                let here = self.here(cx);
                let asked =
                    FindPlaces { places: vec![words.to_string()], latitude: here.latitude, longitude: here.longitude };
                let call = online(cx, async move { session.find_places(&asked).await });
                self.looking = cx.spawn(async move |this, cx| {
                    let found = call.await;
                    let _ = this.update(cx, |this, cx| match found.map(|found| found.into_iter().next().flatten()) {
                        Ok(Some(place)) => this.show(this.as_shown(place, cx), cx),
                        Ok(None) => {
                            this.trouble = Some(format!("Couldn't find “{words}” on the map.").into());
                            cx.notify();
                        }
                        Err(error) => {
                            this.trouble = Some(failure(&error, cx));
                            cx.notify();
                        }
                    });
                });
            }
        }
    }

    /// Where whoever searches means, if they do not say it.
    fn here(&self, cx: &App) -> Spot {
        let looks = self.map.read(cx).center().filter(|(_, zoom)| *zoom > 7.).map(|(spot, _)| spot);
        looks.or(home_spot(cx)).unwrap_or(Spot { latitude: 0., longitude: 0. })
    }

    // What the hub has

    fn fetch_saved(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = online(cx, async move { session.saved_places().await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(saved) => this.saved = Loaded::Ready(saved),
                    Err(error) if this.saved.ready().is_none() => this.saved = Loaded::Failed(failure(&error, cx)),
                    Err(_) => {}
                }
                this.arrange(cx);
            });
        })
        .detach();
    }

    fn fetch_events(&mut self, cx: &mut Context<Self>) {
        if !self.settings.events {
            return;
        }
        let (session, home) = (Account::session(cx), home_spot(cx));
        let call = online(cx, events(session, home));
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(events) => this.events = Loaded::Ready(events),
                    Err(error) => tracing::debug!(%error, "the events are not on the map"),
                }
                this.arrange(cx);
            });
        })
        .detach();
    }

    /// Asks for the photos in and around what is in view.
    fn count_photos(&mut self, cx: &mut Context<Self>) {
        let map = self.map.read(cx);
        let (true, Some((low, high)), Some((_, zoom))) = (self.settings.photos, map.corners(), map.center()) else {
            return;
        };
        // In whole steps, so that the groups do not change with every little movement.
        let apart = 360. / (512. * (zoom * 2.).round().div_euclid(2.).exp2()) * APART;
        let area =
            MapArea { south: low.latitude, west: low.longitude, north: high.latitude, east: high.longitude, apart };
        let session = Account::session(cx);
        let call = online(cx, async move { session.photos_on_map(&area).await });
        self.counting = cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(photos) => {
                    this.photos = photos;
                    this.arrange(cx);
                }
                Err(error) => tracing::debug!(%error, "the photos are not on the map"),
            });
        });
    }

    /// Puts everything on the map that should be there.
    pub(crate) fn arrange(&mut self, cx: &mut Context<Self>) {
        let c = cx.style().colors.clone();
        let mut markers = Vec::new();
        // Whoever stopped sharing is not on the map any more.
        if self.somebody(cx).is_none() {
            self.person = None;
        }
        self.refresh_card(cx);
        let at = self.shown.as_ref().map(|shown| chosen_mark(shown.spot())).or(self.person);
        if at != self.card_at {
            self.card_at = at;
            self.icon_choice.update(cx, |choice, cx| choice.close(cx));
            if at.is_some() {
                let page = cx.entity().downgrade();
                self.card = cx.new(|cx| Card::new(page, cx));
            }
        }
        let card = at.map(|id| (id, self.card.clone().into()));
        self.map.update(cx, |map, cx| map.set_card(card, cx));
        let person = self.row.and_then(|row| if let Row::Person(who) = row { Some(who) } else { None });
        self.sharers.update(cx, |sharers, cx| sharers.set_selected(person, cx));
        let chosen = self.shown.as_ref().map(Shown::spot);
        let is_free = |spot: Spot| chosen.is_none_or(|chosen| chosen.distance(spot) > 3.);
        if self.settings.photos {
            let pictures = self.pictures.clone();
            for group in &self.photos {
                let picture = pictures.update(cx, |all, cx| all.get(group.photo, PreviewSize::Small, cx));
                let spot = Spot { latitude: group.latitude, longitude: group.longitude };
                markers.push(Marker::photos(
                    mark("photo", group.photo),
                    spot,
                    picture.map(|picture| picture.image),
                    group.count,
                ));
            }
        }
        let events = self.events.ready().filter(|_| self.settings.events).into_iter().flatten();
        let events: Vec<Spot> =
            events.map(|there| Spot { latitude: there.place.latitude, longitude: there.place.longitude }).collect();
        // What happens at a saved place says more than its name.
        let is_quiet = |spot: Spot| events.iter().all(|event| event.distance(spot) > 3.);
        if self.settings.saved {
            for saved in self.saved.ready().into_iter().flatten() {
                let spot = Spot { latitude: saved.place.latitude, longitude: saved.place.longitude };
                if is_free(spot) && is_quiet(spot) {
                    let name = saved.place.name.clone();
                    markers.push(Marker::place(saved.id, spot, saved_symbol(&saved.place, cx), c.accent, name));
                }
            }
        }
        if self.settings.events {
            for (number, there) in self.events.ready().into_iter().flatten().enumerate() {
                let spot = Spot { latitude: there.place.latitude, longitude: there.place.longitude };
                if is_free(spot) {
                    let (first, color) = (&there.events[0], self.color(&there.events[0], cx));
                    let title = match there.events.len() {
                        1 => first.title.clone(),
                        more => format!("{} (+{})", first.title, more - 1),
                    };
                    markers.push(Marker::place(mark("event", number), spot, Icon::Calendar, color, title));
                }
            }
        }
        markers.extend(home_spot(cx).map(Marker::home));
        markers.extend(self.sharers.read(cx).markers());
        if let Some(shown) = &self.shown {
            // The icons of the map would say the same twice, but people know their own places by them.
            let icon = if shown.saved.is_some() { shown.icon.clone() } else { Icon::Place.into() };
            let (at, name) = (shown.spot(), shown.place.name.clone());
            markers.push(Marker::chosen(chosen_mark(at), at, icon, c.critical, name));
        }
        self.map.update(cx, |map, cx| map.set_markers(markers, cx));
        cx.notify();
    }

    fn color(&self, event: &Occurrence, cx: &App) -> Hsla {
        Tint::of(event.color.as_deref().unwrap_or(BLUE), &cx.style()).plain
    }

    pub(crate) fn settings(&self) -> Settings {
        self.settings
    }

    pub(crate) fn set_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        self.settings = settings;
        self.fetch_events(cx);
        self.count_photos(cx);
        self.arrange(cx);
    }

    // What people do

    fn on_map(&mut self, event: &MapEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            MapEvent::Picked(id) => self.pick_marker(*id, window, cx),
            MapEvent::Clicked(spot, sight) => self.click(*spot, sight.clone(), window, cx),
            MapEvent::Asked { marker, spot, sight, at } => {
                let about = match marker {
                    Some(id) => self.about_marker(*id, cx),
                    // A pin shows which place the menu is about.
                    None => {
                        self.pick_spot(*spot, sight.clone(), window, cx);
                        self.about_shown()
                    }
                };
                if let Some(about) = about {
                    self.offer(about, *at, window, cx);
                }
            }
            MapEvent::Moved => self.count_photos(cx),
            MapEvent::Opened => {}
        }
    }

    // What is selected

    /// Whose card is open.
    pub(crate) fn somebody<'a>(&self, cx: &'a App) -> Option<&'a Somebody> {
        self.sharers.read(cx).get(self.person?)
    }

    /// What the list shows at the moment, from top to bottom.
    pub(crate) fn rows(&self, cx: &App) -> Vec<Row> {
        if self.is_searching() {
            return (0..self.found.as_ref().map_or(0, Vec::len)).map(Row::Found).collect();
        }
        let people = self.sharers.read(cx).markers().map(|marker| Row::Person(marker.id));
        people.chain(self.saved.ready().into_iter().flatten().map(|saved| Row::Saved(saved.id))).collect()
    }

    fn name_of(&self, row: Row, cx: &App) -> SharedString {
        match self.about_row(row, cx) {
            Some(About::Place(shown)) => shown.place.name.into(),
            Some(About::Person(who)) => self.sharers.read(cx).get(who).map(Somebody::called).unwrap_or_default(),
            None => SharedString::default(),
        }
    }

    pub(crate) fn about_row(&self, row: Row, cx: &App) -> Option<About> {
        let place = match row {
            Row::Person(who) => return Some(About::Person(who)),
            Row::Saved(id) => of_saved(self.saved.ready()?.iter().find(|saved| saved.id == id)?),
            Row::Found(number) => self.found.as_ref()?.get(number)?.clone(),
        };
        Some(About::Place(Box::new(self.as_shown(place, cx))))
    }

    pub(crate) fn about_shown(&self) -> Option<About> {
        let shown = self.shown.clone().map(|shown| About::Place(Box::new(shown)));
        shown.or(self.person.map(About::Person))
    }

    /// Nothing for photos: all that can be done with those is to look at them.
    fn about_marker(&self, id: Uuid, cx: &App) -> Option<About> {
        if self.sharers.read(cx).get(id).is_some() {
            return Some(About::Person(id));
        }
        if self.shown.as_ref().is_some_and(|shown| chosen_mark(shown.spot()) == id) {
            return self.about_shown();
        }
        self.about_row(Row::Saved(id), cx).or_else(|| Some(About::Place(Box::new(self.at_marker(id, cx)?))))
    }

    pub(crate) fn is_searching(&self) -> bool {
        self.found.is_some() || self.searching.is_some()
    }

    /// Marks a row and shows on the map what it is about. The list stays as it is.
    pub(crate) fn select(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            Row::Person(who) => {
                self.show_person(who, cx);
                self.keys.focus(window, cx);
                // Where the list hangs over the map, it would cover it.
                close_list(window, cx);
            }
            Row::Saved(id) => {
                let saved = self.saved.ready().and_then(|all| all.iter().find(|saved| saved.id == id)).cloned();
                if let Some(saved) = saved {
                    self.choose_saved(&saved, window, cx);
                }
            }
            Row::Found(number) => {
                let place = self.found.as_ref().and_then(|found| found.get(number)).cloned();
                if let Some(place) = place {
                    self.choose(place, window, cx);
                    self.row = Some(row);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn on_key(&mut self, key: ListKey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            ListKey::Select(number) => {
                if let Some(row) = self.rows(cx).get(number) {
                    self.select(*row, window, cx);
                }
            }
            ListKey::Open(number) => {
                if let Some(row) = self.rows(cx).get(number) {
                    self.select(*row, window, cx);
                    self.card.update(cx, |card, cx| card.focus(window, cx));
                }
            }
            ListKey::Rename(number) => {
                if let Some(Row::Saved(id)) = self.rows(cx).get(number) {
                    self.rename(*id, window, cx);
                }
            }
            ListKey::Delete(number) => {
                if let Some(Row::Saved(id)) = self.rows(cx).get(number) {
                    self.remove(*id, cx);
                }
            }
            ListKey::Close if self.shown.is_some() || self.person.is_some() => self.close(cx),
            ListKey::Close => {
                self.row = None;
                self.arrange(cx);
            }
            // All rows are on one level.
            ListKey::Fold(_) | ListKey::Unfold(_) => {}
        }
    }

    fn show_person(&mut self, who: Uuid, cx: &mut Context<Self>) {
        (self.shown, self.trouble) = (None, None);
        (self.person, self.row) = (Some(who), Some(Row::Person(who)));
        self.arrange(cx);
        self.lead_to(who, cx);
    }

    fn lead_to(&mut self, who: Uuid, cx: &mut Context<Self>) {
        self.map.update(cx, |map, cx| map.lead_to(who, cx));
    }

    fn pick_marker(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.sharers.read(cx).get(id).is_some() {
            return self.select(Row::Person(id), window, cx);
        }
        let saved = self.saved.ready().and_then(|all| all.iter().find(|saved| saved.id == id)).cloned();
        if let Some(saved) = saved {
            return self.choose_saved(&saved, window, cx);
        }
        if let Some(shown) = self.at_marker(id, cx) {
            return self.take(shown, window, cx);
        }
        let group = self.photos.iter().find(|group| mark("photo", group.photo) == id).cloned();
        if let Some(group) = group {
            self.open_photos(&group, cx);
        }
    }

    /// The home or an event.
    fn at_marker(&self, id: Uuid, cx: &App) -> Option<Shown> {
        if id.is_nil() {
            let home = HomeLocation::get(cx)?.clone();
            let spot = Spot { latitude: home.latitude, longitude: home.longitude };
            return Some(self.as_shown(MapPlace { address: home.address, ..empty("Home", spot) }, cx));
        }
        let mut events = self.events.ready()?.iter().enumerate();
        let there = events.find(|(number, _)| mark("event", number) == id)?.1.clone();
        let color = self.color(&there.events[0], cx);
        Some(Shown { icon: Icon::Calendar.into(), color, events: there.events, ..self.as_shown(there.place, cx) })
    }

    fn open_photos(&mut self, group: &PhotosThere, cx: &mut Context<Self>) {
        let (session, area, first) = (Account::session(cx), group.area, group.photo);
        let call = online(cx, async move { session.photos_from(&area).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(photos) => show_photos(photos, first, cx),
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn click(&mut self, spot: Spot, sight: Option<Sight>, window: &mut Window, cx: &mut Context<Self>) {
        // The first click on the map only puts away what somebody looked at.
        if sight.is_none() && (self.shown.is_some() || self.person.is_some()) {
            self.row = None;
            return self.close(cx);
        }
        self.pick_spot(spot, sight, window, cx);
    }

    fn pick_spot(&mut self, spot: Spot, sight: Option<Sight>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sight) = sight else {
            let shown = Shown { is_looking: true, ..self.as_shown(empty("Selected location", spot), cx) };
            self.take(shown, window, cx);
            return self.look(spot, "", cx);
        };
        let (color, at) = (rgb(palette(cx).disc(sight.group)).into(), sight.at.spot());
        let name = if sight.name.is_empty() { sight.kind.to_owned() } else { sight.name.clone() };
        let kind = if sight.name.is_empty() { String::new() } else { sight.kind.to_owned() };
        let place = MapPlace { kind, ..empty(name, at) };
        let icon = Icon::Named(sight.icon).into();
        self.take(Shown { icon, color, is_looking: true, ..self.as_shown(place, cx) }, window, cx);
        self.look(at, &sight.name, cx);
    }

    /// Asks the hub what it knows about the place that is shown.
    fn look(&mut self, spot: Spot, name: &str, cx: &mut Context<Self>) {
        let (session, name) = (Account::session(cx), name.to_owned());
        let is_known = !name.is_empty();
        let call = online(cx, async move { session.look_at_map(spot, &name).await });
        self.looking = cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(shown) = this.shown.as_mut().filter(|shown| shown.spot() == spot) {
                    shown.is_looking = false;
                    if let Ok(found) = answer {
                        let place = &mut shown.place;
                        if !is_known && !found.name.is_empty() {
                            place.name = found.name;
                        }
                        if place.kind.is_empty() {
                            place.kind = found.kind;
                        }
                        (place.address, place.phone, place.website) = (found.address, found.phone, found.website);
                    }
                }
                this.arrange(cx);
            });
        });
    }

    /// Something that somebody searched for, or a place that was saved.
    fn as_shown(&self, place: MapPlace, cx: &App) -> Shown {
        let spot = Spot { latitude: place.latitude, longitude: place.longitude };
        let saved = self.saved_at(spot).map(|saved| saved.id);
        let events = self.events_at(spot);
        let (icon, color) = self.sign(&place, cx);
        Shown { place, icon, color, saved, events, is_looking: false }
    }

    /// What happens there soon.
    fn events_at(&self, spot: Spot) -> Arc<[Occurrence]> {
        let is_there = |there: &&There| {
            Spot { latitude: there.place.latitude, longitude: there.place.longitude }.distance(spot) < 3.
        };
        let all = self.events.ready().filter(|_| self.settings.events);
        all.and_then(|all| all.iter().find(is_there)).map(|there| there.events.clone()).unwrap_or_default()
    }

    fn saved_at(&self, spot: Spot) -> Option<&SavedPlace> {
        let is_it = |saved: &&SavedPlace| {
            let there = Spot { latitude: saved.place.latitude, longitude: saved.place.longitude };
            there.distance(spot) < 3.
        };
        self.saved.ready()?.iter().find(is_it)
    }

    /// The icon and the color of a place: its own if it is saved.
    pub(crate) fn sign(&self, place: &MapPlace, cx: &App) -> (Symbol, Hsla) {
        match self.saved_at(Spot { latitude: place.latitude, longitude: place.longitude }) {
            Some(saved) => (saved_symbol(&saved.place, cx), cx.style().colors.accent),
            None => looks(place, cx),
        }
    }

    /// Whether this is the card that is open, and not one that closes.
    pub(crate) fn is_open(&self, card: EntityId) -> bool {
        self.card_at.is_some() && self.card.entity_id() == card
    }

    pub(crate) fn choose(&mut self, place: MapPlace, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.as_shown(place, cx);
        self.take(shown, window, cx);
    }

    pub(crate) fn choose_saved(&mut self, saved: &SavedPlace, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(of_saved(saved), window, cx);
    }

    /// Shows a place that somebody picked.
    fn take(&mut self, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        self.show(shown, cx);
        self.keys.focus(window, cx);
        // Where the list hangs over the map, it would cover it.
        close_list(window, cx);
    }

    fn show(&mut self, shown: Shown, cx: &mut Context<Self>) {
        let spot = shown.spot();
        let is_large = ["City", "Town"].contains(&shown.place.kind.as_str());
        self.looking = Task::ready(());
        self.row = shown.saved.map(Row::Saved);
        (self.shown, self.person) = (Some(shown), None);
        self.trouble = None;
        self.arrange(cx);
        self.map.update(cx, |map, cx| match is_large {
            true => map.visit_within(&[spot], 12., cx),
            false => map.visit(&[spot], cx),
        });
    }

    /// Closes the card, and the keys go to the list again.
    pub(crate) fn leave_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
        self.keys.focus(window, cx);
    }

    /// Closes the card.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        (self.shown, self.person, self.trouble) = (None, None, None);
        self.arrange(cx);
    }

    // Search

    pub(crate) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.found, self.searching) = (None, None);
        self.forget_found();
        if !self.words.read(cx).value().is_empty() {
            self.words.update(cx, |words, cx| words.set_value("", window, cx));
        }
    }

    /// Other words find other places, so the row that was selected is not there any more.
    fn forget_found(&mut self) {
        self.row = self.row.filter(|row| !matches!(row, Row::Found(_)));
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.trouble = None;
        let words = self.words.read(cx).value().trim().to_owned();
        if words.chars().count() < 2 {
            (self.found, self.searching) = (None, None);
            return cx.notify();
        }
        let (session, here) = (Account::session(cx), self.here(cx));
        // Another search takes the place of this one.
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let asked = words.clone();
            let ask = async move { session.search_map(&asked, here.latitude, here.longitude).await };
            let Ok(call) = this.update(cx, |_, cx| online(cx, ask)) else { return };
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                this.searching = None;
                match answer {
                    Ok(mut found) => {
                        this.forget_found();
                        // Their own places come first.
                        let begin = words.to_lowercase();
                        let saved = this.saved.ready().into_iter().flatten().map(|saved| saved.place.clone());
                        let saved = saved.filter(|place| place.name.to_lowercase().contains(&begin));
                        let saved = saved.map(|NewPlace { name, address, latitude, longitude, .. }| MapPlace {
                            address,
                            ..empty(name, Spot { latitude, longitude })
                        });
                        found.splice(0..0, saved);
                        this.found = Some(found);
                    }
                    Err(error) => (this.found, this.trouble) = (None, Some(failure(&error, cx))),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    // Saved places

    pub(crate) fn save(&mut self, place: MapPlace, audience: Audience, cx: &mut Context<Self>) {
        let MapPlace { name, address, latitude, longitude, .. } = place;
        let new =
            SavePlace { audience, place: NewPlace { name, address, latitude, longitude, icon: None, country: None } };
        let session = Account::session(cx);
        let call = online(cx, async move { session.save_place(&new).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(saved) => {
                        let (id, spot) = (saved.id, (saved.place.latitude, saved.place.longitude));
                        let is_it = |shown: &&mut Shown| (shown.place.latitude, shown.place.longitude) == spot;
                        if let Some(shown) = this.shown.as_mut().filter(is_it) {
                            shown.saved = Some(id);
                        }
                        can_undo(move |session: Session| async move { session.remove_place(id).await }, cx);
                        this.fetch_saved(cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn rename(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = self.saved.ready().and_then(|all| all.iter().find(|saved| saved.id == id)) else { return };
        let (now, this) = (saved.place.name.clone(), cx.entity().downgrade());
        let save = move |name: String, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.change(id, |place| place.name = name, cx));
            Task::ready(Ok(()))
        };
        AskName::new("Rename place", "Name", "Save").now(now).ask(save, |(), _, _| {}, window, cx);
    }

    /// Changes a saved place, here at once and then on the hub.
    fn change(&mut self, id: Uuid, change: impl FnOnce(&mut NewPlace), cx: &mut Context<Self>) {
        let Loaded::Ready(all) = &mut self.saved else { return };
        let Some(saved) = all.iter_mut().find(|saved| saved.id == id) else { return };
        change(&mut saved.place);
        let NewPlace { name, icon, .. } = saved.place.clone();
        self.arrange(cx);
        let session = Account::session(cx);
        let call = online(cx, async move { session.change_place(id, &ChangePlace { name, icon }).await });
        self.after(call, cx);
    }

    pub(crate) fn saved_place(&self, id: Uuid) -> Option<&SavedPlace> {
        self.saved.ready().and_then(|all| all.iter().find(|saved| saved.id == id))
    }

    /// Where whoever is signed in sees a saved place besides the map.
    pub(crate) fn show_in(&mut self, id: Uuid, shown_in: ShownIn, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = online(cx, async move { session.show_place(id, shown_in).await });
        self.after(call, cx);
    }

    /// Shows the place with all the icons that it can have.
    pub(crate) fn ask_for_icon(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown.as_ref().and_then(|shown| shown.saved) != Some(id) {
            self.select(Row::Saved(id), window, cx);
        }
        self.icon_choice.update(cx, |choice, cx| choice.open(window, cx));
    }

    /// The card that is open changes with what the hub has. The icons that it offers are those that fit the place.
    fn refresh_card(&mut self, cx: &mut Context<Self>) {
        let Some(spot) = self.shown.as_ref().map(Shown::spot) else { return };
        let events = self.events_at(spot);
        if let Some(shown) = &mut self.shown {
            shown.events = events;
        }
        let Some(id) = self.shown.as_ref().and_then(|shown| shown.saved) else { return };
        let saved = self.saved.ready().and_then(|all| all.iter().find(|saved| saved.id == id));
        let Some(place) = saved.map(|saved| saved.place.clone()) else { return };
        let symbol = saved_symbol(&place, cx);
        if let Some(shown) = &mut self.shown {
            (shown.icon, shown.color) = (symbol, cx.style().colors.accent);
            shown.place.name = place.name.clone();
        }
        let guess = icon_of(&NewPlace { icon: None, ..place.clone() }, cx);
        let quiet: Vec<String> = says_nothing(cx).into_iter().map(str::to_owned).collect();
        let quiet: Vec<&str> = quiet.iter().map(String::as_str).collect();
        self.icon_choice.update(cx, |choice, cx| {
            choice.set_name(&place.name, &quiet, cx);
            choice.set_inherited(guess.as_deref(), cx);
            choice.set_icon(place.icon.as_deref().unwrap_or_default(), cx);
        });
    }

    pub(crate) fn remove(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(saved) = self.saved.ready().and_then(|all| all.iter().find(|saved| saved.id == id)).cloned() else {
            return;
        };
        if let Some(shown) = self.shown.as_mut().filter(|shown| shown.saved == Some(id)) {
            (shown.saved, shown.icon) = (None, Icon::Place.into());
        }
        let session = Account::session(cx);
        let call = online(cx, async move {
            session.remove_place(id).await?;
            Ok(())
        });
        let words = format!("Removed {}", saved.place.name);
        let (again, shown_in) = (SavePlace { audience: saved.audience, place: saved.place }, saved.shown_in);
        let back = move |session: Session| async move {
            let saved = session.save_place(&again).await?;
            session.show_place(saved.id, shown_in).await
        };
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(()) => {
                    this.fetch_saved(cx);
                    gone(words, back, cx);
                }
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn after(&mut self, call: impl Future<Output = Result<(), Error>> + 'static, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                }
                this.fetch_saved(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for MapPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = Toolbar::new("").inner().places("Map").right(self.share.clone());
        let page =
            screen_behind(bar, div().relative().size_full().overflow_hidden().child(self.map.clone()), window, cx);
        let page = with_list(self.list(window, cx), page, AfterClick::Stays, window, cx);
        let rows = self.rows(cx);
        let at = self.row.and_then(|row| rows.iter().position(|other| *other == row));
        let this = cx.entity().downgrade();
        let on_key = move |key, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.on_key(key, window, cx));
        };
        let names: Vec<SharedString> = rows.iter().map(|row| self.name_of(*row, cx)).collect();
        let rows = Rows::new(rows.len(), at).named(move |row, _| names[row].clone());
        self.keys.around(div().size_full(), rows, on_key).child(page)
    }
}

/// For the search for everything: people who share where they are, and saved places.
pub fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let (people, words) = (find_people_on_map(words, cx), words.to_owned());
    let session = Account::session(cx);
    let call = online(cx, async move { session.saved_places().await });
    cx.spawn(async move |_| {
        let mut hits = people.await;
        let saved = call.await.unwrap_or_default().into_iter();
        for SavedPlace { place, .. } in saved.filter(|saved| saved.place.name.to_lowercase().contains(&words)) {
            let spot = Spot { latitude: place.latitude, longitude: place.longitude };
            let wish = Wish::Place { name: place.name.clone().into(), address: place.address.clone().into(), spot };
            hits.push(Hit::new(Icon::Named("bookmark"), place.name, place.address, move |_, cx| {
                show_on_map(wish.clone(), cx);
            }));
        }
        hits
    })
}

/// How wide the list is.
pub const WIDTH: f32 = 320.;
/// Around everything in it.
pub const AROUND: Pixels = px(12.);

#[cfg(test)]
mod tests {
    use super::is_meant;

    #[test]
    fn events_are_at_saved_places() {
        assert!(is_meant("Sports Hall", "the sports hall"));
        assert!(is_meant("Sports Hall", "Sports Hall, door 2"));
        assert!(is_meant("Rose's place", "Rose's place"));
        assert!(!is_meant("Hall", "Shall"));
        assert!(!is_meant("Bar", "Barcelona"));
    }
}
