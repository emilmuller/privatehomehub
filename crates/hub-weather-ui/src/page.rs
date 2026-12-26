//! The page with the weather, for home and for every other place somebody wants to know about.

use std::{rc::Rc, time::Duration};

use futures::future::join_all;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, Entity, Focusable, FontWeight, KeyDownEvent, MouseButton, Pixels, Role,
    SharedString, Stateful, StyleRefinement, Task, Window, div, px,
};
use hub_app::{
    Account, HomeLocation, HomeWeather, Loaded, PlacePicked, PlaceSearch, can_undo, could_not_load, failure, for_whom,
    go_to, gone, keep_in, on_change, online, places_in, show_in, undo_show_in,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Location, SavedPlace, ShownIn,
        calendar::{Calendar, CalendarContent, CalendarDetails, NewCalendar},
        weather::Forecast,
    },
};
use hub_ui::{
    ActiveStyle, AfterClick, AppIcon, Button, Edge, Icon, Kind, ListKey, ListKeys, Nearby, Notice, Picked, Rows,
    Scrolls, Segmented, Side, StyledText, Tone, Toolbar, close_list, high, menu, open_menu, over_photo, progress_ring,
    region, screen, side, side_heading, with_list,
};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::json;

use crate::{
    TOPICS, every_minute, notes,
    stage::{Page, Stage, Switched},
    words,
};

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// With less than this from side to side, the button for the calendar is only an icon, so that the name of the place has
/// room.
const ROOM_FOR_WORDS: Pixels = px(660.);
const LIST_WIDTH: f32 = 320.;

/// How long the last place stays while the forecast for a new one is on its way. After that, a ring says that it takes
/// a while.
const PATIENCE: Duration = Duration::from_millis(700);

/// Somewhere with weather.
#[derive(Clone)]
struct Spot {
    name: SharedString,
    /// None for home, which can move.
    place: Option<Location>,
    /// If somebody added it to their list.
    saved: Option<SavedPlace>,
    /// Those with the weather there.
    calendars: Vec<Calendar>,
    forecast: Option<Forecast>,
}

pub struct WeatherPage {
    /// Home, the saved places that somebody follows, and all others with a weather calendar.
    spots: Loaded<Vec<Spot>>,
    /// Somewhere somebody only wanted to have a look at.
    visited: Option<Location>,
    visit: Loaded<Option<Forecast>>,
    /// What was shown before that. It stays until the forecast is there, unless that takes long.
    before: Option<Spot>,
    patience: Task<()>,
    /// None for home.
    showing: Option<Location>,
    finder: Entity<PlaceSearch>,
    trouble: Option<SharedString>,
    is_busy: bool,
    /// The sky over the place that is shown, with everything in front of it.
    stage: Entity<Stage>,
    keys: ListKeys,
    _clock: Task<()>,
}

async fn spots(session: Session) -> Result<Vec<Spot>, Error> {
    let (saved, calendars) =
        futures::future::try_join(places_in(session.clone(), ShownIn::WEATHER), session.calendars()).await?;
    let home = Spot { name: "Home".into(), place: None, saved: None, calendars: Vec::new(), forecast: None };
    let mut spots = vec![home];
    spots.extend(saved.into_iter().map(|saved| Spot {
        name: saved.place.name.clone().into(),
        place: Some(saved.place.location()),
        saved: Some(saved),
        calendars: Vec::new(),
        forecast: None,
    }));
    for calendar in calendars {
        let CalendarContent::Provided { by, options } = &calendar.details.content else { continue };
        if by != "weather" {
            continue;
        }
        let place = options.get("place").and_then(|place| serde_json::from_value::<Location>(place.clone()).ok());
        // Two calendars can be about the same place, such as one for the family and one with the sun.
        match spots.iter_mut().find(|spot| is_same(spot.place.as_ref(), place.as_ref())) {
            Some(spot) => spot.calendars.push(calendar),
            None => spots.push(Spot {
                name: place.as_ref().map(short).unwrap_or_default(),
                place,
                saved: None,
                calendars: vec![calendar],
                forecast: None,
            }),
        }
    }
    let ask = |spot: &Spot| {
        let place = spot.place.as_ref().map(|place| (place.latitude, place.longitude));
        let session = session.clone();
        async move { session.forecast(place).await }
    };
    let forecasts = join_all(spots.iter().map(ask)).await;
    for (spot, forecast) in spots.iter_mut().zip(forecasts) {
        spot.forecast = forecast?;
    }
    Ok(spots)
}

fn is_same(one: Option<&Location>, other: Option<&Location>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => (one.latitude, one.longitude) == (other.latitude, other.longitude),
        (None, None) => true,
        _ => false,
    }
}

/// `Tromsø` of `Tromsø, Troms, Norway`, and `Storgata 12` of `Storgata 12, 0155 Oslo, Norway`.
fn short(place: &Location) -> SharedString {
    let is_words = |part: &&str| part.chars().any(char::is_alphabetic);
    place.address.split(", ").find(is_words).unwrap_or(&place.address).to_owned().into()
}

impl WeatherPage {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.spots, spots);
        on_change(cx, &["weather"], |this, cx| this.fetch_visited(cx));
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        cx.observe_global::<HomeWeather>(|_, cx| cx.notify()).detach();
        let finder = cx.new(|cx| {
            PlaceSearch::new("Search for a city", "Search for a city", None, window, cx).with_saved(window, cx).bare()
        });
        cx.subscribe_in(&finder, window, |this, _, PlacePicked(place), window, cx| {
            if let Some(place) = place {
                this.take_keys(window, cx);
                this.visit(place.clone(), cx);
                close_list(window, cx);
            }
        })
        .detach();
        let stage = cx.new(|cx| Stage::new((0., 0.), window, cx));
        cx.subscribe(&stage, |_, _, _: &Switched, cx| cx.notify()).detach();
        Self {
            spots: Loaded::Loading,
            visited: None,
            visit: Loaded::Loading,
            before: None,
            patience: Task::ready(()),
            showing: None,
            finder,
            trouble: None,
            is_busy: false,
            stage,
            keys: ListKeys::new(cx),
            _clock: every_minute(cx),
        }
    }

    pub fn take_keys(&self, window: &mut Window, cx: &mut App) {
        self.stage.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn visit(&mut self, place: Location, cx: &mut Context<Self>) {
        self.trouble = None;
        let is_known = self.spots.ready().is_some_and(|spots| {
            spots.iter().any(|spot| spot.place.is_some() && is_same(spot.place.as_ref(), Some(&place)))
        });
        if !is_known {
            // Whoever is quick can look up the next place while the last one is still on its way.
            let shown = self.waits_with().or_else(|| self.here(&self.all()));
            self.before = shown.filter(|spot| spot.forecast.is_some());
            self.patience = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PATIENCE).await;
                let _ = this.update(cx, |this, cx| {
                    this.before = None;
                    cx.notify();
                });
            });
            self.visited = Some(place.clone());
            self.visit = Loaded::Loading;
            self.fetch_visited(cx);
        }
        self.go(Some(place), cx);
    }

    fn fetch_visited(&mut self, cx: &mut Context<Self>) {
        let Some(place) = &self.visited else { return };
        let (session, place) = (Account::session(cx), (place.latitude, place.longitude));
        Loaded::fetch(cx, |this: &mut Self| &mut this.visit, async move { session.forecast(Some(place)).await });
    }

    fn go(&mut self, place: Option<Location>, cx: &mut Context<Self>) {
        self.showing = place;
        self.keys.reveal();
        cx.notify();
    }

    /// Up and down go from place to place, left and right through the hours.
    fn on_key(&mut self, key: &ListKey, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.all();
        match key {
            ListKey::Select(at) => self.go(all.get(*at).and_then(|spot| spot.place.clone()), cx),
            ListKey::Open(_) => {
                self.take_keys(window, cx);
                close_list(window, cx);
            }
            ListKey::Delete(at) => {
                if let Some(spot) = all.get(*at).filter(|spot| spot.place.is_some()) {
                    self.remove(spot, cx);
                }
            }
            ListKey::Fold(_) => self.stage.update(cx, |stage, cx| stage.step(-1, cx)),
            ListKey::Unfold(_) => self.stage.update(cx, |stage, cx| stage.step(1, cx)),
            ListKey::Close => self.stage.update(cx, |stage, cx| stage.go(None, cx)),
            ListKey::Rename(_) => {}
        }
    }

    /// What the list and the sky leave.
    fn on_other_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let is_in_list = self.keys.is_focused(window);
        match event.keystroke.key.as_str() {
            "space" if is_in_list => self.stage.update(cx, |stage, cx| stage.play(cx)),
            to @ ("up" | "down") if !is_in_list => {
                let all = self.all();
                let at = all.iter().position(|spot| is_same(spot.place.as_ref(), self.showing.as_ref())).unwrap_or(0);
                let to = if to == "up" { at.saturating_sub(1) } else { (at + 1).min(all.len() - 1) };
                self.go(all[to].place.clone(), cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn here(&self, all: &[Spot]) -> Option<Spot> {
        let here = all.iter().find(|spot| is_same(spot.place.as_ref(), self.showing.as_ref()));
        // A calendar that somebody deleted takes its place along, and then this is home again.
        here.or(all.first()).cloned()
    }

    /// What to show while the forecast for somewhere new is on its way.
    fn waits_with(&self) -> Option<Spot> {
        let is_waiting = matches!(self.visit, Loaded::Loading)
            && self.visited.is_some()
            && is_same(self.visited.as_ref(), self.showing.as_ref());
        self.before.clone().filter(|_| is_waiting)
    }

    /// Everything in the list. The place somebody looked up comes last, until they add it.
    fn all(&self) -> Vec<Spot> {
        let mut all = self.spots.ready().cloned().unwrap_or_default();
        if let Some(place) = &self.visited
            && !all.iter().any(|spot| is_same(spot.place.as_ref(), Some(place)))
        {
            all.push(Spot {
                name: short(place),
                place: Some(place.clone()),
                saved: None,
                calendars: Vec::new(),
                forecast: self.visit.ready().cloned().flatten(),
            });
        }
        all
    }

    fn keep(&mut self, spot: &Spot, audience: Audience, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        let name = if spot.place.is_some() { format!("Weather in {}", spot.name) } else { "Weather".into() };
        let options = spot.place.as_ref().map_or_else(|| json!({}), |place| json!({ "place": place }));
        let details = CalendarDetails {
            name,
            description: String::new(),
            color: "#2F7FE0".into(),
            icon: Some("🌤".into()),
            people: vec![],
            content: CalendarContent::Provided { by: "weather".into(), options },
        };
        let session = Account::session(cx);
        let call = online(cx, async move { session.add_calendar(&NewCalendar { audience, details }).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                this.is_busy = false;
                match answer {
                    Ok(made) => {
                        let back =
                            move |session: Session| async move { session.delete_calendar(made.id).await.map(drop) };
                        can_undo(back, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Follows a place that somebody had a look at.
    fn follow(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        let Some(place) = spot.place.clone().filter(|_| !self.is_busy) else { return };
        self.is_busy = true;
        self.trouble = None;
        let call = online(cx, show_in(Account::session(cx), place, ShownIn::WEATHER));
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                this.is_busy = false;
                match answer {
                    Ok(shown) => can_undo(move |session| undo_show_in(session, shown, ShownIn::WEATHER), cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Takes a place out of the list, and its calendars along with it. Somebody can have it back right away.
    fn remove(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        let (session, place) = (Account::session(cx), spot.place.clone());
        let calendars: Vec<_> = spot.calendars.iter().map(|calendar| calendar.id).collect();
        // On the map it stays.
        let saved = spot.saved.as_ref().map(|saved| (saved.id, saved.shown_in));
        if calendars.is_empty() && saved.is_none() {
            return self.forget(place.as_ref(), cx);
        }
        let again: Vec<_> = spot
            .calendars
            .iter()
            .map(|calendar| NewCalendar { audience: calendar.audience, details: calendar.details.clone() })
            .collect();
        let words = match &spot.place {
            Some(_) => format!("Removed {}", spot.name),
            None => "Removed the weather from the calendar".into(),
        };
        let call = online(cx, async move {
            if let Some((id, shown_in)) = saved {
                session.show_place(id, shown_in.without(ShownIn::WEATHER)).await?;
            }
            for id in calendars {
                session.delete_calendar(id).await?;
            }
            Ok(())
        });
        self.trouble = None;
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(()) => {
                    this.forget(place.as_ref(), cx);
                    let back = move |session: Session| async move {
                        if let Some((id, shown_in)) = saved {
                            session.show_place(id, shown_in).await?;
                        }
                        for calendar in again {
                            session.add_calendar(&calendar).await?;
                        }
                        Ok(())
                    };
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

    /// Does not show a place any longer that somebody only had a look at.
    fn forget(&mut self, place: Option<&Location>, cx: &mut Context<Self>) {
        if self.visited.is_some() && is_same(self.visited.as_ref(), place) {
            self.visited = None;
        }
        if self.showing.is_some() && is_same(self.showing.as_ref(), place) {
            self.go(None, cx);
        }
        cx.notify();
    }

    fn allow(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = online(cx, async move { session.allow_weather(true).await });
        cx.spawn(async move |this, cx| {
            if let Err(error) = call.await {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// A place in the list, with the weather there right now.
    fn item(&self, at: usize, spot: &Spot, cx: &mut Context<Self>) -> Stateful<Div> {
        let style = cx.style();
        let now = Timestamp::now();
        let is_here = is_same(self.showing.as_ref(), spot.place.as_ref());
        let forecast = spot.forecast.as_ref();
        let weather = forecast.and_then(|forecast| forecast.at(now));
        let icon = match weather {
            Some(hour) => words::icon(hour.sky, hour.night).size(px(26.)).painted().into_any_element(),
            None if spot.place.is_none() => Icon::Home.size(px(26.)).into_any_element(),
            None => Icon::Place.size(px(26.)).into_any_element(),
        };
        let about = weather.zip(forecast).map(|(hour, forecast)| {
            let zone = TimeZone::get(&forecast.time_zone).unwrap_or(TimeZone::UTC);
            let clock = words::clock(&zone).time(now);
            // The clocks may say something else there.
            let is_elsewhere = clock != words::clock(&TimeZone::system()).time(now);
            let sky = hour.sky.words();
            div().truncate().text_caption(&style).child(if is_elsewhere { format!("{sky} · {clock}") } else { sky })
        });
        // The worst comes first.
        let warning = forecast.and_then(|forecast| forecast.more.warnings_from(now).next());
        let warning = warning
            .map(|warning| Icon::Warning.size(px(16.)).flex_none().text_color(notes::colour(warning.level, &style)));
        let degrees = weather.map(|hour| region().temperature(hour.temperature));
        let degrees = degrees.map(|degrees| div().flex_none().text_subtitle(&style).child(degrees));
        let name = div().truncate().text_body(&style).font_weight(FontWeight::MEDIUM).child(spot.name.clone());
        let row = div().id(("spot", at)).role(Role::Tab).aria_label(spot.name.clone()).aria_selected(is_here);
        let row = row.flex().flex_none().items_center().gap(px(12.)).h(high(48.)).px(px(12.));
        let place = spot.place.clone();
        let item = self
            .keys
            .row(row, is_here, cx)
            .child(icon)
            .child(div().flex_1().min_w_0().child(name).children(about))
            .children(warning)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.take_keys(window, cx);
                this.go(place.clone(), cx);
            }));
        let (options, on_pick) = Self::deeds(spot, cx);
        if options.is_empty() {
            return item.children(degrees);
        }
        let open = Rc::new(move |at, window: &mut Window, cx: &mut App| {
            let on_pick = on_pick.clone();
            open_menu(at, options.clone(), move |index, window, cx| on_pick(index, window, cx), window, cx);
        });
        let (from_button, group) = (open.clone(), SharedString::from(format!("spot-{at}")));
        let more = Button::icon_only(("spot-more", at), Icon::More, "More").on_click(move |event, window, cx| {
            cx.stop_propagation();
            from_button(event.position(), window, cx);
        });
        item.group(group.clone())
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                open(event.position, window, cx);
            })
            .child(Nearby::new(("spot-tools", at), group).instead_of(degrees).child(more))
    }

    /// What can be done with a place in the list.
    fn deeds(spot: &Spot, cx: &Context<Self>) -> (Vec<Picked>, OnPick) {
        let mut options = Vec::new();
        let has_calendar = !spot.calendars.is_empty();
        if has_calendar {
            options.push(Picked::from("Open calendar").icon(Icon::Calendar));
        }
        if has_calendar || spot.place.is_some() {
            let words = if spot.place.is_some() { "Remove" } else { "Remove from calendar" };
            let is_shared = spot.calendars.iter().any(|calendar| calendar.audience != Audience::Private);
            let remove = Picked::from(words).icon(Icon::Delete);
            options.push(match (is_shared, spot.place.is_some() && has_calendar) {
                (true, true) => remove.note("Also from the shared calendar"),
                (true, false) => remove.note("For everyone with access to the calendar"),
                (false, true) => remove.note("Also from your calendar"),
                (false, false) => remove,
            });
        }
        let (this, spot) = (cx.entity().downgrade(), spot.clone());
        let on_pick = move |index: usize, _: &mut Window, cx: &mut App| {
            if has_calendar && index == 0 {
                return go_to("calendar", cx);
            }
            let _ = this.update(cx, |this, cx| this.remove(&spot, cx));
        };
        (options, Rc::new(on_pick))
    }

    /// All places, with a field to look for others.
    fn list(&self, all: &[Spot], cx: &mut Context<Self>) -> Side {
        let items: Vec<_> = all.iter().enumerate().map(|(at, spot)| self.item(at, spot, cx)).collect();
        let at = all.iter().position(|spot| is_same(spot.place.as_ref(), self.showing.as_ref()));
        let names: Vec<_> = all.iter().map(|spot| spot.name.clone()).collect();
        let rows = Rows::new(all.len(), at).named(move |row, _| names[row].clone());
        let on_key = cx.listener(Self::on_key);
        let places = self
            .keys
            .around(div(), rows, move |key, window, cx| on_key(&key, window, cx))
            .id("weather-places")
            .track_scroll(self.keys.scroll())
            .flex()
            .flex_col()
            .min_h_0()
            .scrolls()
            .gap(px(2.))
            .p(px(8.))
            // Somebody who types is not done with the list yet.
            .child(div().child(self.finder.clone()).occlude())
            .children(items)
            .when(all.len() == 1, |this| {
                this.child(side_heading("Add places you want to follow, such as a holiday destination.", cx))
            });
        side("weather-places-list", Edge::Left, LIST_WIDTH, places, cx).under_title()
    }

    fn toolbar(&self, spot: &Spot, cx: &mut Context<Self>) -> Toolbar {
        let detail = spot.place.as_ref().or(HomeLocation::get(cx)).map(|place| place.address.clone());
        let detail = detail.filter(|detail| *detail != spot.name.as_ref()).unwrap_or_default();
        let mut bar = Toolbar::new(spot.name.clone()).detail(detail).opens_list();
        if spot.forecast.is_some() {
            let (stage, shown) = (self.stage.downgrade(), self.stage.read(cx));
            const PAGES: [Page; 3] = [Page::Sky, Page::Table, Page::Weeks];
            let names: &[&str] = if shown.has_weeks() { &["Sky", "Table", "21 days"] } else { &["Sky", "Table"] };
            let at = PAGES.iter().position(|page| *page == shown.page()).unwrap_or(0);
            let views = Segmented::new("weather-view", names, at, move |at, window, cx| {
                let _ = stage.update(cx, |stage, cx| {
                    stage.take_keys(window, cx);
                    stage.turn_to(PAGES[at], cx);
                });
            });
            bar = bar.right(views.folds_below(620.));
        }
        let is_narrow = self.stage.read(cx).width().is_some_and(|width| width < ROOM_FOR_WORDS);
        let button = |id: &'static str, name: &'static str| match is_narrow {
            true => Button::icon_only(id, Icon::Calendar, name).opens_menu(),
            false => Button::new(id, name).icon(Icon::Calendar).folds().opens_menu(),
        };
        if !spot.calendars.is_empty() {
            let button = button("in-calendar", "Added to calendar").kind(Kind::Subtle);
            let (options, on_pick) = Self::deeds(spot, cx);
            let pick = move |index, window: &mut Window, cx: &mut App| on_pick(index, window, cx);
            return bar.right(menu("in-calendar-menu", button, Anchor::TopRight, options, pick));
        }
        if spot.forecast.is_none() {
            return bar;
        }
        if spot.place.is_some() && spot.saved.is_none() {
            let followed = spot.clone();
            let add = match is_narrow {
                true => Button::icon_only("follow", Icon::Add, "Add to list"),
                false => Button::new("follow", "Add to list").icon(Icon::Add).folds(),
            };
            let add = add.busy(self.is_busy).on_click(cx.listener(move |this, _, _, cx| this.follow(&followed, cx)));
            bar = bar.right(add);
        }
        let (this, spot) = (cx.entity().downgrade(), spot.clone());
        let button = button("keep-button", "Add to calendar").busy(self.is_busy);
        bar.right(for_whom("keep", button, cx, move |audience, _, cx| {
            let _ = this.update(cx, |this, cx| this.keep(&spot, audience, cx));
        }))
    }

    /// Why there is no forecast.
    fn nothing(&self, spot: &Spot, cx: &mut Context<Self>) -> AnyElement {
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        if spot.place.is_none() && HomeLocation::get(cx).is_none() {
            let (words, button) = match is_in_charge {
                true => (
                    "Used for weather, sunrise and sunset, and the calendar.",
                    Some(
                        Button::new("say-where", "Set location").primary().on_click(|_, _, cx| go_to("your-home", cx)),
                    ),
                ),
                false => ("Ask an administrator to set it under Settings, Your home.", None),
            };
            return empty("No home location set", words, button, cx);
        }
        if !cx.global::<HomeWeather>().get().allowed {
            let (words, button) = match is_in_charge {
                true => (
                    "Forecasts from Yr, the Norwegian weather service. Your hub sends an approximate location (about \
                     1 km) and nothing about you.",
                    Some(
                        Button::new("allow", "Turn on")
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.allow(cx))),
                    ),
                ),
                false => ("An administrator can turn it on under Settings, Your home.", None),
            };
            return empty("Weather is turned off", words, button, cx);
        }
        let is_visit = is_same(self.visited.as_ref(), spot.place.as_ref());
        if self.visited.is_some() && is_visit && matches!(self.visit, Loaded::Loading) {
            return waiting(cx);
        }
        let words = "Your hub will keep trying.";
        empty("Can't reach Yr right now", words, None, cx)
    }
}

fn waiting(cx: &App) -> AnyElement {
    div().flex().justify_center().py(px(64.)).child(progress_ring("weather-comes", px(28.), cx)).into_any_element()
}

fn empty(title: &'static str, words: &'static str, button: Option<Button>, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .py(px(48.))
        .child(AppIcon::new(Icon::Named("weather"), px(72.)))
        .child(div().text_title(&style).text_center().child(title))
        .child(
            div().max_w(px(440.)).text_body(&style).text_color(style.colors.text_secondary).text_center().child(words),
        )
        .children(button)
        .into_any_element()
}

impl WeatherPage {
    /// What lies in front of the sky: the weather at a place, or why there is none.
    fn outside(&self, spot: Option<&Spot>, cx: &mut Context<Self>) -> AnyElement {
        let nothing = match spot {
            Some(spot) if spot.forecast.is_some() => None,
            Some(spot) => Some(over_photo(cx, |cx| self.nothing(spot, cx))),
            None => Some(over_photo(cx, |cx| waiting(cx))),
        };
        let nothing =
            nothing.map(|nothing| div().absolute().inset_0().flex().items_center().justify_center().child(nothing));
        let toolbar = over_photo(cx, |cx| match spot {
            Some(spot) => self.toolbar(spot, cx),
            None => Toolbar::new("Weather"),
        });
        // Before anything is known, there are only the sky and the ring.
        let stage = spot.map(|_| self.stage.clone().cached(StyleRefinement::default().absolute().inset_0()));
        div()
            .relative()
            .size_full()
            .children(stage)
            .children(nothing)
            .child(div().absolute().top_0().left_0().right_0().child(toolbar))
            .into_any_element()
    }
}

impl Render for WeatherPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.all();
        let here = self.waits_with().or_else(|| self.here(&all));
        let at = here.as_ref().and_then(|spot| spot.place.as_ref()).or(HomeLocation::get(cx));
        let at = at.map(|place| (place.latitude, place.longitude));
        let trouble = self.trouble.clone().map(|words| {
            let notice = Notice::new(Tone::Caution, words);
            div().absolute().top(px(56.)).left(px(20.)).right(px(20.)).child(notice)
        });
        let middle = |content: AnyElement| div().size_full().flex().items_center().justify_center().child(content);
        let failed = match &self.spots {
            Loaded::Failed(words) if here.is_none() => Some(words.clone()),
            _ => None,
        };
        let sky = at.filter(|_| failed.is_none()).map(|at| {
            let forecast = here.as_ref().and_then(|spot| spot.forecast.as_ref());
            self.stage.update(cx, |stage, cx| {
                stage.show(at, forecast, cx);
                stage.sky()
            })
        });
        let page = match (&here, &sky, failed) {
            (here, Some(_), _) => self.outside(here.as_ref(), cx),
            (Some(spot), None, _) => {
                let nothing = self.nothing(spot, cx);
                screen(self.toolbar(spot, cx), middle(nothing), cx).into_any_element()
            }
            (None, None, failed) => {
                let content = match failed {
                    Some(words) => could_not_load("Couldn't load the forecast", words),
                    None => waiting(cx),
                };
                screen(Toolbar::new("Weather"), middle(content), cx).into_any_element()
            }
        };
        let page = div().relative().size_full().child(page).children(trouble);
        let whole = with_list(self.list(&all, cx), page, AfterClick::Goes, window, cx);
        div()
            .relative()
            .size_full()
            .on_key_down(cx.listener(Self::on_other_key))
            .children(sky.map(|sky| div().absolute().inset_0().child(sky)))
            .child(whole)
    }
}
