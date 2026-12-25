//! The page with the weather, for home and for every other place somebody wants to know about.

use std::{rc::Rc, time::Duration};

use futures::future::join_all;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, Entity, Focusable, KeyDownEvent, MouseButton, SharedString, Stateful,
    StyleRefinement, Task, Window, div, px,
};
use hub_app::{
    Account, HomeLocation, HomeWeather, Loaded, PlacePicked, PlaceSearch, can_undo, could_not_load, failure, for_whom,
    go_to, gone, keep_in, on_change, online,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Location,
        calendar::{Calendar, CalendarContent, CalendarDetails, NewCalendar},
        weather::Forecast,
    },
};
use hub_ui::{
    ActiveStyle, AfterClick, Button, Edge, Icon, Kind, ListKey, ListKeys, Notice, Picked, Rows, Scrolls, Segmented,
    Side, StyledText, Tone, Toolbar, close_list, list_folds, list_room, menu, open_menu, over_photo, progress_ring,
    region, screen, side, side_heading, side_title, with_list,
};
use jiff::Timestamp;
use serde_json::json;

use crate::{
    TOPICS, every_minute,
    stage::{Stage, Switched},
    words,
};

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The list with the places, for [`hub_ui::side_width`].
const LIST: &str = "weather-places-list";
const LIST_WIDTH: f32 = 220.;

/// How long the last place stays while the forecast for a new one is on its way. After that, a ring says that it takes
/// a while.
const PATIENCE: Duration = Duration::from_millis(700);

/// Somewhere with weather.
#[derive(Clone)]
struct Spot {
    name: SharedString,
    /// None for home, which can move.
    place: Option<Location>,
    /// Those with the weather there.
    calendars: Vec<Calendar>,
    forecast: Option<Forecast>,
}

pub struct WeatherPage {
    /// Home, and all places with a weather calendar.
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
    let home = Spot { name: "Home".into(), place: None, calendars: Vec::new(), forecast: None };
    let mut spots = vec![home];
    for calendar in session.calendars().await? {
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
            ListKey::Open(_) => self.take_keys(window, cx),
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
                self.keys.focus(window, cx);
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

    /// Everything in the list. The place somebody looked up comes last, until it has a calendar.
    fn all(&self) -> Vec<Spot> {
        let mut all = self.spots.ready().cloned().unwrap_or_default();
        if let Some(place) = &self.visited
            && !all.iter().any(|spot| is_same(spot.place.as_ref(), Some(place)))
        {
            all.push(Spot {
                name: short(place),
                place: Some(place.clone()),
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
                        let back = move |session: Session| async move { session.delete_calendar(made.id).await };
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

    /// Takes a place out of the list, and its calendars along with it. Somebody can have it back right away.
    fn remove(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        let (session, place) = (Account::session(cx), spot.place.clone());
        let calendars: Vec<_> = spot.calendars.iter().map(|calendar| calendar.id).collect();
        if calendars.is_empty() {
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

    fn item(&self, at: usize, spot: &Spot, cx: &mut Context<Self>) -> Stateful<Div> {
        let is_here = is_same(self.showing.as_ref(), spot.place.as_ref());
        let weather = spot.forecast.as_ref().and_then(|forecast| forecast.at(Timestamp::now()));
        let degrees = weather.map(|hour| region().temperature(hour.temperature).into());
        let id = ("spot", at);
        let item = match weather {
            Some(hour) => {
                let icon = words::icon(hour.sky, hour.night).size(px(18.));
                self.keys.item_with(id, icon, spot.name.clone(), degrees, is_here, cx)
            }
            None => {
                let icon = if spot.place.is_none() { Icon::Home } else { Icon::Place };
                self.keys.item(id, icon, spot.name.clone(), is_here, cx)
            }
        };
        let place = spot.place.clone();
        let item = item.on_click(cx.listener(move |this, _, _, cx| this.go(place.clone(), cx)));
        let (options, on_pick) = Self::deeds(spot, cx);
        if options.is_empty() {
            return item;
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
        // It covers the degrees, in front of the sky as well.
        let ground = if cx.style().on_photo { gpui_kit::rgb(0x2b3038).into() } else { cx.style().colors.flyout };
        item.group(group.clone())
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                open(event.position, window, cx);
            })
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .opacity(0.)
                    .group_hover(group, |this| this.opacity(1.))
                    .child(div().rounded(px(6.)).bg(ground).child(more)),
            )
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

    /// The list of places. A clear one lies in front of the sky.
    fn list(&self, all: &[Spot], is_clear: bool, window: &Window, cx: &mut Context<Self>) -> Side {
        let content = match is_clear {
            true => over_photo(cx, |cx| self.places(all, window, cx)).into_any_element(),
            false => self.places(all, window, cx).into_any_element(),
        };
        side(LIST, Edge::Left, LIST_WIDTH, content, cx).clear(is_clear)
    }

    fn places(&self, all: &[Spot], window: &Window, cx: &mut Context<Self>) -> Div {
        let items: Vec<_> = all.iter().enumerate().map(|(at, spot)| self.item(at, spot, cx)).collect();
        let at = all.iter().position(|spot| is_same(spot.place.as_ref(), self.showing.as_ref()));
        let names: Vec<_> = all.iter().map(|spot| spot.name.clone()).collect();
        let rows = Rows::new(all.len(), at).named(move |row, _| names[row].clone());
        let on_key = cx.listener(Self::on_key);
        div().size_full().flex().flex_col().child(side_title("Weather", div(), window, cx)).child(
            self.keys
                .around(div(), rows, move |key, window, cx| on_key(&key, window, cx))
                .id("weather-places")
                .track_scroll(self.keys.scroll())
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .scrolls()
                .gap(px(1.))
                .px(px(8.))
                .pb(px(12.))
                // Somebody who types is not done with the list yet.
                .child(div().pb(px(8.)).child(self.finder.clone()).occlude())
                .children(items)
                .when(all.len() == 1, |this| {
                    this.child(side_heading("Add places you want to follow, such as a holiday destination.", cx))
                }),
        )
    }

    fn toolbar(&self, spot: &Spot, cx: &mut Context<Self>) -> Toolbar {
        let detail = spot.place.as_ref().or(HomeLocation::get(cx)).map(|place| place.address.clone());
        let detail = detail.filter(|detail| *detail != spot.name.as_ref()).unwrap_or_default();
        let mut bar = Toolbar::new(spot.name.clone()).detail(detail).inner();
        if spot.forecast.is_some() {
            let (stage, is_table) = (self.stage.downgrade(), self.stage.read(cx).is_table());
            bar =
                bar.right(Segmented::new("weather-view", &["Sky", "Table"], is_table.into(), move |at, window, cx| {
                    let _ = stage.update(cx, |stage, cx| {
                        stage.take_keys(window, cx);
                        stage.show_table(at == 1, cx);
                    });
                }));
        }
        if !spot.calendars.is_empty() {
            let button = Button::new("in-calendar", "Added to calendar")
                .kind(Kind::Subtle)
                .icon(Icon::Calendar)
                .folds()
                .opens_menu();
            let (options, on_pick) = Self::deeds(spot, cx);
            let pick = move |index, window: &mut Window, cx: &mut App| on_pick(index, window, cx);
            return bar.right(menu("in-calendar-menu", button, Anchor::TopRight, options, pick));
        }
        if spot.forecast.is_none() {
            return bar;
        }
        let (this, spot) = (cx.entity().downgrade(), spot.clone());
        let button =
            Button::new("keep-button", "Add to calendar").icon(Icon::Calendar).busy(self.is_busy).folds().opens_menu();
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
        .child(Icon::Named("weather").size(px(72.)))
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
            Some(spot) => self.toolbar(spot, cx).bare(),
            None => Toolbar::new("").inner().places("Weather").bare(),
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
            let (forecast, list) =
                (here.as_ref().and_then(|spot| spot.forecast.as_ref()), list_room(LIST, LIST_WIDTH, window, cx));
            self.stage.update(cx, |stage, cx| {
                stage.show(at, forecast, px(list), cx);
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
                screen(Toolbar::new("").inner().places("Weather"), middle(content), cx).into_any_element()
            }
        };
        let page = div().relative().size_full().child(page).children(trouble);
        // The sky goes on behind the list, unless that opens like a menu.
        let list = self.list(&all, sky.is_some() && !list_folds(window, cx), window, cx);
        let whole = with_list(list, page, AfterClick::Goes, window, cx);
        div()
            .relative()
            .size_full()
            .on_key_down(cx.listener(Self::on_other_key))
            .bg(cx.style().colors.pane)
            .children(sky.map(|sky| div().absolute().inset_0().child(sky)))
            .child(whole)
    }
}
