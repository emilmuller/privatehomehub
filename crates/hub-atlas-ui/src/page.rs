//! The map, and everything that is on it.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Hsla, Pixels, SharedString, Subscription, Task, Window, div, px, rgb};
use hub_app::{Account, Hit, HomeLocation, HomePeople, Loaded, can_undo, failure, gone, keep_in, on_change, online};
use hub_calendar_ui::Tint;
use hub_client::{
    Error, Session,
    protocol::{
        FindPlaces, MapArea, MapPlace, NewPlace, PhotosThere, PreviewSize, SavePlace, SavedPlace,
        calendar::{AgendaRequest, Audience, Occurrence},
    },
};
use hub_files_ui::{Pictures, show_photos};
use hub_map::{Palette, Sight, Spot};
use hub_map_ui::{MapEvent, MapView, Marker, Wish, on_wish, show_on_map, symbol, take_wish};
use hub_messages_ui::{FindOnMap, ShareWhere, Sharers, find_people_on_map};
use hub_ui::{ActiveStyle, AfterClick, Icon, NameForm, Toolbar, ask_name, close_dialog, open_list, screen, with_list};
use jiff::{ToSpan, ZonedDateTime};
use uuid::Uuid;

use crate::{
    layers::Layers,
    way::{Directions, End, Side, home},
};

/// Somebody who stops typing for this long wants to see what there is. The hub answers without asking anybody.
const PAUSE: Duration = Duration::from_millis(140);
/// How many days ahead events are on the map.
const AHEAD: i32 = 30;
/// In pixels. Photos closer to each other than this are one group.
const APART: f64 = 74.;

/// What the hub says when saved places changed.
const PLACES: &[&str] = &["places", "entities"];
const EVENTS: &[&str] = &["events", "entities", "calendars", "places"];

/// A place that somebody looks at more closely.
#[derive(Clone)]
pub struct Shown {
    pub place: MapPlace,
    pub icon: Icon,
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

    fn end(&self) -> End {
        End { name: self.place.name.clone().into(), spot: self.spot() }
    }
}

/// Events at one place.
#[derive(Clone)]
struct There {
    place: MapPlace,
    events: Arc<[Occurrence]>,
}

pub struct MapPage {
    pub(crate) map: Entity<MapView>,
    pub(crate) sharers: Entity<Sharers>,
    share: Entity<ShareWhere>,
    pub(crate) words: Entity<InputState>,
    pub(crate) found: Option<Vec<MapPlace>>,
    pub(crate) searching: Option<Task<()>>,
    pub(crate) trouble: Option<SharedString>,
    pub(crate) shown: Option<Shown>,
    looking: Task<()>,
    pub(crate) directions: Option<Directions>,
    pub(crate) saved: Loaded<Vec<SavedPlace>>,
    events: Loaded<Vec<There>>,
    photos: Vec<PhotosThere>,
    counting: Task<()>,
    pictures: Entity<Pictures>,
    pub(crate) layers: Layers,
    _changes: [Subscription; 7],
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
        let NewPlace { name, address, latitude, longitude } = saved.place.clone();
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
pub(crate) fn looks(place: &MapPlace, cx: &App) -> (Icon, Hsla) {
    match symbol(&place.kind) {
        Some((group, icon)) => (Icon::Named(icon), rgb(palette(cx).disc(group)).into()),
        None => (Icon::Place, cx.style().colors.accent),
    }
}

fn home_spot(cx: &App) -> Option<Spot> {
    home(cx).map(|home| home.spot)
}

impl MapPage {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (map, sharers) = (cx.new(MapView::new), cx.new(Sharers::new));
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search for a place or address"));
        let pictures = Pictures::of(cx);
        let changes = [
            cx.subscribe_in(&map, window, |this, _, event, window, cx| this.on_map(event, window, cx)),
            cx.observe(&sharers, |this, _, cx| this.arrange(cx)),
            cx.subscribe(&sharers, |this, _, FindOnMap(who), cx| this.lead_to(*who, cx)),
            cx.subscribe_in(&words, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    if let Some(first) = this.found.as_ref().and_then(|found| found.first()).cloned() {
                        this.choose(first, window, cx);
                    }
                }
                InputEvent::Change => this.search(cx),
                _ => {}
            }),
            cx.observe(&pictures, |this, _, cx| {
                if this.layers.photos {
                    this.arrange(cx);
                }
            }),
            cx.observe_global::<HomeLocation>(|this, cx| {
                this.arrange(cx);
                this.fetch_events(cx);
            }),
            on_wish(cx, |this, wish, cx| this.fulfil(wish, cx)),
        ];
        on_change(cx, PLACES, |this, cx| this.fetch_saved(cx));
        on_change(cx, EVENTS, |this, cx| this.fetch_events(cx));
        on_change(cx, &["photos", "files"], |this, cx| this.count_photos(cx));
        let share = cx.new(ShareWhere::new);
        let mut this = Self {
            map,
            sharers,
            share,
            words,
            found: None,
            searching: None,
            trouble: None,
            shown: None,
            looking: Task::ready(()),
            directions: None,
            saved: Loaded::Loading,
            events: Loaded::Loading,
            photos: Vec::new(),
            counting: Task::ready(()),
            pictures,
            layers: Layers::load(cx),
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
                self.close(cx);
                self.map.update(cx, |map, cx| map.show_all(cx));
            }
            Wish::Somebody(who) => {
                self.close(cx);
                self.lead_to(who, cx);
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
        if !self.layers.events {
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
        let (true, Some((low, high)), Some((_, zoom))) = (self.layers.photos, map.corners(), map.center()) else {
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
        let chosen = self.shown.as_ref().filter(|_| self.directions.is_none()).map(Shown::spot);
        let is_free = |spot: Spot| chosen.is_none_or(|chosen| chosen.distance(spot) > 3.);
        if self.layers.photos {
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
        let events = self.events.ready().filter(|_| self.layers.events).into_iter().flatten();
        let events: Vec<Spot> =
            events.map(|there| Spot { latitude: there.place.latitude, longitude: there.place.longitude }).collect();
        // What happens at a saved place says more than its name.
        let is_quiet = |spot: Spot| events.iter().all(|event| event.distance(spot) > 3.);
        if self.layers.saved {
            for saved in self.saved.ready().into_iter().flatten() {
                let spot = Spot { latitude: saved.place.latitude, longitude: saved.place.longitude };
                if is_free(spot) && is_quiet(spot) {
                    let name = saved.place.name.clone();
                    markers.push(Marker::place(saved.id, spot, Icon::Named("bookmark"), c.accent, name));
                }
            }
        }
        if self.layers.events {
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
        match (&self.directions, &self.shown) {
            (Some(directions), _) => markers.extend(directions.ends().map(|(side, end)| {
                let id = mark("end", side == Side::From);
                match side {
                    Side::From => Marker::place(id, end.spot, Icon::Named("directions"), c.accent, end.name.clone()),
                    Side::To => Marker::chosen(id, end.spot, c.critical, end.name.clone()),
                }
            })),
            (None, Some(shown)) => {
                markers.push(Marker::chosen(mark("shown", 0), shown.spot(), c.critical, shown.place.name.clone()));
            }
            _ => {}
        }
        self.map.update(cx, |map, cx| map.set_markers(markers, cx));
        cx.notify();
    }

    fn color(&self, event: &Occurrence, cx: &App) -> Hsla {
        Tint::of(event.color.as_deref().unwrap_or("#3f7ae0"), &cx.style()).solid
    }

    pub(crate) fn set_layers(&mut self, layers: Layers, cx: &mut Context<Self>) {
        self.layers = layers;
        layers.save(cx);
        self.fetch_events(cx);
        self.count_photos(cx);
        self.arrange(cx);
    }

    // What people do

    fn on_map(&mut self, event: &MapEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            MapEvent::Picked(id) => self.pick_marker(*id, window, cx),
            MapEvent::Clicked(spot, sight) => self.click(*spot, sight.clone(), window, cx),
            MapEvent::Moved => self.count_photos(cx),
            MapEvent::Opened => {}
        }
        let leading = self.map.read(cx).leading();
        self.sharers.update(cx, |sharers, cx| sharers.set_leading(leading, cx));
    }

    fn lead_to(&mut self, who: Uuid, cx: &mut Context<Self>) {
        self.map.update(cx, |map, cx| map.lead_to(who, cx));
        self.sharers.update(cx, |sharers, cx| sharers.set_leading(Some(who), cx));
    }

    fn pick_marker(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.saved.ready().and_then(|all| all.iter().find(|saved| saved.id == id)).cloned();
        if let Some(saved) = saved {
            return self.choose_saved(&saved, window, cx);
        }
        if id.is_nil()
            && let Some(home) = HomeLocation::get(cx).cloned()
        {
            let spot = Spot { latitude: home.latitude, longitude: home.longitude };
            let place = MapPlace { address: home.address, ..empty("Home", spot) };
            return self.choose(place, window, cx);
        }
        let events = self.events.ready().into_iter().flatten().enumerate();
        let there = events.into_iter().find(|(number, _)| mark("event", number) == id).map(|(_, there)| there.clone());
        if let Some(there) = there {
            let color = self.color(&there.events[0], cx);
            let shown = Shown { icon: Icon::Calendar, color, events: there.events, ..self.as_shown(there.place, cx) };
            return self.take(shown, window, cx);
        }
        let group = self.photos.iter().find(|group| mark("photo", group.photo) == id).cloned();
        if let Some(group) = group {
            self.open_photos(&group, cx);
        }
    }

    fn open_photos(&mut self, group: &PhotosThere, cx: &mut Context<Self>) {
        let (session, area, first) = (Account::session(cx), group.area, group.photo);
        let call = online(cx, async move { session.photos_from(&area).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(photos) => show_photos(photos, first, HomePeople::all(cx).to_vec(), cx),
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn click(&mut self, spot: Spot, sight: Option<Sight>, window: &mut Window, cx: &mut Context<Self>) {
        let is_picking = self.directions.as_ref().is_some_and(|directions| directions.picking.is_some());
        let Some(sight) = sight else {
            if self.directions.is_some() && !is_picking {
                return;
            }
            // The first click on the map only puts away what somebody looked at.
            if self.shown.is_some() && !is_picking {
                return self.close(cx);
            }
            let shown = Shown { is_looking: true, ..self.as_shown(empty("Selected location", spot), cx) };
            self.take(shown, window, cx);
            return self.look(spot, "", cx);
        };
        let (color, at) = (rgb(palette(cx).disc(sight.group)).into(), sight.at.spot());
        let name = if sight.name.is_empty() { sight.kind.to_owned() } else { sight.name.clone() };
        let kind = if sight.name.is_empty() { String::new() } else { sight.kind.to_owned() };
        let place = MapPlace { kind, ..empty(name, at) };
        let icon = Icon::Named(sight.icon);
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
                if let Ok(found) = &answer
                    && !is_known
                    && let Some(directions) = &mut this.directions
                {
                    // Somebody clicked on the map to start or to end there.
                    let is_it = |end: &&mut End| end.spot == spot;
                    let ends = [directions.from.as_mut(), directions.to.as_mut()];
                    if let Some(end) = ends.into_iter().flatten().find(is_it)
                        && !found.name.is_empty()
                    {
                        end.name = found.name.clone().into();
                    }
                }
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
        let is_it = |saved: &&SavedPlace| {
            let there = Spot { latitude: saved.place.latitude, longitude: saved.place.longitude };
            there.distance(spot) < 3.
        };
        let saved = self.saved.ready().and_then(|all| all.iter().find(is_it)).map(|saved| saved.id);
        let (icon, color) = match saved {
            Some(_) => (Icon::Named("bookmark"), cx.style().colors.accent),
            None => looks(&place, cx),
        };
        Shown { place, icon, color, saved, events: Arc::default(), is_looking: false }
    }

    pub(crate) fn choose(&mut self, place: MapPlace, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.as_shown(place, cx);
        self.take(shown, window, cx);
    }

    pub(crate) fn choose_saved(&mut self, saved: &SavedPlace, window: &mut Window, cx: &mut Context<Self>) {
        let NewPlace { name, address, latitude, longitude } = saved.place.clone();
        self.choose(MapPlace { address, ..empty(name, Spot { latitude, longitude }) }, window, cx);
    }

    /// Shows a place, or uses it for the directions if those wait for one.
    fn take(&mut self, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_search(window, cx);
        match &mut self.directions {
            Some(directions) if directions.picking.is_some() => {
                directions.pick(shown.end());
                self.find_way(cx);
            }
            _ => {
                self.directions = None;
                self.map.update(cx, |map, cx| map.set_line([], cx));
                self.show(shown, cx);
            }
        }
        open_list(window, cx);
    }

    fn show(&mut self, shown: Shown, cx: &mut Context<Self>) {
        let spot = shown.spot();
        let is_large = ["City", "Town"].contains(&shown.place.kind.as_str());
        self.looking = Task::ready(());
        self.shown = Some(shown);
        self.trouble = None;
        self.arrange(cx);
        self.map.update(cx, |map, cx| match is_large {
            true => map.visit_within(&[spot], 12., cx),
            false => map.visit(&[spot], cx),
        });
    }

    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        (self.shown, self.directions, self.trouble) = (None, None, None);
        self.map.update(cx, |map, cx| map.set_line([], cx));
        self.arrange(cx);
    }

    // Search

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.found, self.searching) = (None, None);
        if !self.words.read(cx).value().is_empty() {
            self.words.update(cx, |words, cx| words.set_value("", window, cx));
        }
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
                        // Their own places come first.
                        let begin = words.to_lowercase();
                        let saved = this.saved.ready().into_iter().flatten().map(|saved| saved.place.clone());
                        let saved = saved.filter(|place| place.name.to_lowercase().contains(&begin));
                        let saved = saved.map(|NewPlace { name, address, latitude, longitude }| MapPlace {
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

    pub(crate) fn save(&mut self, audience: Audience, cx: &mut Context<Self>) {
        let Some(MapPlace { name, address, latitude, longitude, .. }) = self.shown.as_ref().map(|it| it.place.clone())
        else {
            return;
        };
        let new = SavePlace { audience, place: NewPlace { name, address, latitude, longitude } };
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
        let make = move |window: &mut Window, cx: &mut Context<NameForm>| {
            let form = NameForm::new("Name", "Save", window, cx, move |name, window, cx| {
                close_dialog(window, cx);
                let _ = this.update(cx, |this, cx| this.give_name(id, name, cx));
            });
            form.starting_with(&now, window, cx)
        };
        ask_name("Rename place", make, window, cx);
    }

    fn give_name(&mut self, id: Uuid, name: String, cx: &mut Context<Self>) {
        if let Some(shown) = self.shown.as_mut().filter(|shown| shown.saved == Some(id)) {
            shown.place.name = name.clone();
        }
        let session = Account::session(cx);
        let call = online(cx, async move { session.rename_place(id, &name).await });
        self.after(call, cx);
    }

    pub(crate) fn remove(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(saved) = self.saved.ready().and_then(|all| all.iter().find(|saved| saved.id == id)).cloned() else {
            return;
        };
        if let Some(shown) = self.shown.as_mut().filter(|shown| shown.saved == Some(id)) {
            (shown.saved, shown.icon) = (None, Icon::Place);
        }
        let session = Account::session(cx);
        let call = online(cx, async move {
            session.remove_place(id).await?;
            Ok(())
        });
        let words = format!("Removed {}", saved.place.name);
        let again = SavePlace { audience: saved.audience, place: saved.place };
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(()) => {
                    this.fetch_saved(cx);
                    gone(words, move |session: Session| async move { session.save_place(&again).await.map(drop) }, cx);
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

    // Directions

    pub(crate) fn begin_way(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.shown.as_ref().map(Shown::end);
        let is_there = |from: &End| to.as_ref().is_none_or(|to| from.spot.distance(to.spot) > 30.);
        let from = home(cx).filter(is_there);
        self.directions = Some(Directions::new(from, to));
        self.find_way(cx);
        if self.directions.as_ref().is_some_and(|directions| directions.picking.is_some()) {
            self.words.update(cx, |words, cx| words.focus(window, cx));
        }
    }

    pub(crate) fn pick_end(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(directions) = &mut self.directions {
            let both = directions.from.is_some() && directions.to.is_some();
            directions.picking = if directions.picking == Some(side) && both { None } else { Some(side) };
        }
        self.words.update(cx, |words, cx| words.focus(window, cx));
        cx.notify();
    }

    /// Puts the directions away, and shows the place again that they were about.
    pub(crate) fn end_way(&mut self, cx: &mut Context<Self>) {
        self.directions = None;
        self.map.update(cx, |map, cx| map.set_line([], cx));
        self.arrange(cx);
    }
}

impl Render for MapPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = Toolbar::new("").inner().places("Map").right(self.share.clone());
        let page = screen(bar, div().relative().size_full().overflow_hidden().child(self.map.clone()), cx);
        with_list(self.list(window, cx), page, AfterClick::Stays, window, cx)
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
