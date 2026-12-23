//! The page with the weather, for home and for every other place somebody wants to know about.

use std::time::Duration;

use futures::future::join_all;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, Entity, ScrollHandle, SharedString, Stateful, Task, Window, div, point, px,
};
use hub_app::{
    Account, HomeLocation, HomeWeather, Loaded, as_painted, can_undo, failure, go_to, keep_in, on_change, online,
};
use hub_client::{
    Error, Session,
    protocol::{
        Location, Role,
        calendar::{Audience, CalendarContent, CalendarDetails, NewCalendar},
        weather::Forecast,
    },
};
use hub_ui::{
    ActiveStyle, Button, Edge, Field, Icon, Link, Notice, PAGE_WIDTH, Picked, Place, StyledText, Tone, Toolbar, Vista,
    menu, motion::Rise, page_width, progress_ring, region, screen, side, side_heading, side_item, side_item_with,
    side_title,
};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::json;

use crate::{TOPICS, days, hours, now, sun, words};

/// Somebody who stops typing for this long wants to see what there is.
const PAUSE: Duration = Duration::from_millis(600);
/// Under this there is no room for the list beside the page.
const WITH_LIST: f32 = 720.;
const YR: &str = "https://www.yr.no";

/// Somewhere with weather.
#[derive(Clone)]
struct Spot {
    name: SharedString,
    /// None for home, which can move.
    place: Option<Location>,
    /// Whether there is a calendar with the weather there.
    has_calendar: bool,
    forecast: Option<Forecast>,
}

pub struct WeatherPage {
    /// Home, and all places with a weather calendar.
    spots: Loaded<Vec<Spot>>,
    /// Somewhere somebody only wanted to have a look at.
    visited: Option<Location>,
    visit: Loaded<Option<Forecast>>,
    /// None for home.
    showing: Option<Location>,
    words: Entity<InputState>,
    found: Option<Vec<Location>>,
    searching: Option<Task<()>>,
    trouble: Option<SharedString>,
    is_busy: bool,
    /// The sky over the place that is shown.
    vista: Entity<Vista>,
    scroll: ScrollHandle,
    hours: ScrollHandle,
    _clock: Task<()>,
}

async fn spots(session: Session) -> Result<Vec<Spot>, Error> {
    let home = Spot { name: "Home".into(), place: None, has_calendar: false, forecast: None };
    let mut spots = vec![home];
    for calendar in session.calendars().await? {
        let CalendarContent::Provided { by, options } = calendar.details.content else { continue };
        if by != "weather" {
            continue;
        }
        let place = options.get("place").and_then(|place| serde_json::from_value::<Location>(place.clone()).ok());
        // Two calendars can be about the same place, such as one for the family and one with the sun.
        match spots.iter_mut().find(|spot| is_same(spot.place.as_ref(), place.as_ref())) {
            Some(spot) => spot.has_calendar = true,
            None => spots.push(Spot {
                name: place.as_ref().map(short).unwrap_or_default(),
                place,
                has_calendar: true,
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

/// Draws a view again every minute, because time goes on.
fn every_minute<V: 'static>(cx: &mut Context<V>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        }
    })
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
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Find a place"));
        cx.subscribe_in(&words, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => match this.found.as_deref() {
                Some([first, ..]) if this.searching.is_none() => this.visit(first.clone(), window, cx),
                _ => this.search(Duration::ZERO, cx),
            },
            InputEvent::Change => this.search(PAUSE, cx),
            _ => {}
        })
        .detach();
        Self {
            spots: Loaded::Loading,
            visited: None,
            visit: Loaded::Loading,
            showing: None,
            words,
            found: None,
            searching: None,
            trouble: None,
            is_busy: false,
            vista: cx.new(|cx| Vista::new(Place { latitude: 0., longitude: 0. }, cx)),
            scroll: ScrollHandle::new(),
            hours: ScrollHandle::new(),
            _clock: every_minute(cx),
        }
    }

    fn search(&mut self, pause: Duration, cx: &mut Context<Self>) {
        self.trouble = None;
        let words = self.words.read(cx).value().trim().to_owned();
        if words.chars().count() < 2 {
            (self.found, self.searching) = (None, None);
            return cx.notify();
        }
        // Another search takes the place of this one.
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            let Ok(call) = this.update(cx, |_, cx| {
                let session = Account::session(cx);
                online(cx, async move { session.find_locations(&words).await })
            }) else {
                return;
            };
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                this.searching = None;
                this.found = match answer {
                    Ok(found) => Some(found),
                    Err(error) => {
                        failure(&error, cx);
                        this.trouble = Some("The map doesn't answer right now.".into());
                        None
                    }
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn visit(&mut self, place: Location, window: &mut Window, cx: &mut Context<Self>) {
        (self.found, self.searching) = (None, None);
        self.words.update(cx, |words, cx| words.set_value("", window, cx));
        let is_known = self.spots.ready().is_some_and(|spots| {
            spots.iter().any(|spot| spot.place.is_some() && is_same(spot.place.as_ref(), Some(&place)))
        });
        if !is_known {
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
        for scroll in [&self.hours, &self.scroll] {
            scroll.set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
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
                has_calendar: false,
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
            name: name.clone(),
            description: String::new(),
            color: "#2F7FE0".into(),
            icon: Some("🌤".into()),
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
                        can_undo(format!("“{name}” is in the calendar now"), back, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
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

    /// The field to look for a place, and what was found under it.
    fn finder(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let is_nothing = self.found.as_ref().is_some_and(Vec::is_empty);
        let found = self.found.iter().flatten().take(6).enumerate().map(|(at, place)| {
            let (name, choice) = (short(place), place.clone());
            let rest = place.address.strip_prefix(name.as_ref()).unwrap_or(&place.address);
            let rest = rest.trim_start_matches([',', ' ']).to_owned();
            div()
                .id(("found", at))
                .flex()
                .flex_col()
                .px(px(10.))
                .py(px(5.))
                .rounded(style.metrics.control_radius)
                .cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .on_click(cx.listener(move |this, _, window, cx| this.visit(choice.clone(), window, cx)))
                .child(div().text_strong(&style).truncate().child(name))
                .when(!rest.is_empty(), |this| this.child(div().text_caption(&style).truncate().child(rest)))
        });
        let found: Vec<_> = found.collect();
        let quiet = |words: SharedString| div().px(px(10.)).py(px(6.)).text_caption(&style).child(words);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .child(Field::new(&self.words, "Find a place").bare().icon(Icon::Search))
            .when(self.searching.is_some(), |this| {
                this.child(div().flex().justify_center().py(px(8.)).child(progress_ring("searching", px(18.), cx)))
            })
            .when(is_nothing, |this| this.child(quiet("Nothing found. Try the name of a town.".into())))
            .children(self.trouble.clone().map(quiet))
            .children(found)
    }

    fn item(&self, at: usize, spot: &Spot, cx: &mut Context<Self>) -> Stateful<Div> {
        let is_here = is_same(self.showing.as_ref(), spot.place.as_ref());
        let weather = spot.forecast.as_ref().and_then(|forecast| forecast.at(Timestamp::now()));
        let degrees = weather.map(|hour| region().temperature(hour.temperature).into());
        let id = ("spot", at);
        let item = match weather {
            Some(hour) => {
                let icon = words::icon(hour.sky, hour.night).size(px(18.));
                side_item_with(id, icon, spot.name.clone(), degrees, is_here, cx)
            }
            None => {
                let icon = if spot.place.is_none() { Icon::Home } else { Icon::Place };
                side_item(id, icon, spot.name.clone(), None, is_here, cx)
            }
        };
        let place = spot.place.clone();
        item.on_click(cx.listener(move |this, _, _, cx| this.go(place.clone(), cx)))
    }

    fn list(&self, all: &[Spot], window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let items: Vec<_> = all.iter().enumerate().map(|(at, spot)| self.item(at, spot, cx)).collect();
        let content = div().size_full().flex().flex_col().child(side_title("Weather", div(), window, cx)).child(
            div()
                .id("weather-places")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap(px(1.))
                .px(px(8.))
                .pb(px(12.))
                .child(self.finder(cx).pb(px(8.)))
                .children(items)
                .when(all.len() == 1, |this| {
                    this.child(side_heading("Find where you go on holiday, or where somebody you love is.", cx))
                }),
        );
        side("weather-places-list", Edge::Left, 220., content, cx).into_any_element()
    }

    fn toolbar(&self, spot: &Spot, all: &[Spot], has_list: bool, cx: &mut Context<Self>) -> Toolbar {
        let detail = spot.place.as_ref().or(HomeLocation::get(cx)).map(|place| place.address.clone());
        let mut bar = Toolbar::new(spot.name.clone()).detail(detail.unwrap_or_default());
        if has_list {
            bar = bar.inner();
        } else if all.len() > 1 {
            let places: Vec<_> = all.iter().map(|spot| spot.place.clone()).collect();
            let names = all.iter().map(|spot| Picked::from(spot.name.clone())).collect();
            let this = cx.entity().downgrade();
            let button = Button::new("places-button", "Places").icon(Icon::Place);
            bar = bar.right(menu("places", button, Anchor::TopRight, names, move |at, _, cx| {
                let _ = this.update(cx, |this, cx| this.go(places.get(at).cloned().flatten(), cx));
            }));
        }
        if spot.has_calendar || spot.forecast.is_none() {
            return bar;
        }
        let (this, spot) = (cx.entity().downgrade(), spot.clone());
        let button = Button::new("keep-button", "Add to calendar").icon(Icon::Calendar).busy(self.is_busy);
        let who = vec![
            Picked::from("For the family").icon(Icon::People).note("Everyone sees it"),
            Picked::from("Only for me").icon(Icon::Lock).note("Nobody else sees it"),
        ];
        bar.right(menu("keep", button, Anchor::TopRight, who, move |at, _, cx| {
            let audience = if at == 0 { Audience::Family } else { Audience::OnlyMe };
            let _ = this.update(cx, |this, cx| this.keep(&spot, audience, cx));
        }))
    }

    /// Why there is no forecast.
    fn nothing(&self, spot: &Spot, cx: &mut Context<Self>) -> AnyElement {
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        if spot.place.is_none() && HomeLocation::get(cx).is_none() {
            let (words, button) = match is_owner {
                true => (
                    "Then the weather, the sun and the calendar fit where you live.",
                    Some(
                        Button::new("say-where", "Say where home is")
                            .primary()
                            .on_click(|_, _, cx| go_to("your-home", cx)),
                    ),
                ),
                false => ("The owner of your home can do that in the settings, under Your home.", None),
            };
            return empty("Nobody has said yet where home is", words, button, cx);
        }
        if !cx.global::<HomeWeather>().get().allowed {
            let (words, button) = match is_owner {
                true => (
                    "Your hub asks Yr, the Norwegian weather service, for places within about a kilometre. \
                     It never says who is asking.",
                    Some(
                        Button::new("allow", "Get the forecast")
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.allow(cx))),
                    ),
                ),
                false => ("The owner of your home can turn it on in the settings, under Your home.", None),
            };
            return empty("The forecast is turned off", words, button, cx);
        }
        let is_visit = is_same(self.visited.as_ref(), spot.place.as_ref());
        if self.visited.is_some() && is_visit && matches!(self.visit, Loaded::Loading) {
            return waiting(cx);
        }
        let words = "Your hub keeps trying, and the forecast shows up here by itself.";
        empty("Yr doesn't answer right now", words, None, cx)
    }

    fn body(&self, spot: &Spot, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let at = spot.place.as_ref().or(HomeLocation::get(cx)).map(|place| (place.latitude, place.longitude));
        let moment = Timestamp::now();
        let (Some(forecast), Some(at)) = (&spot.forecast, at) else {
            let without = self.nothing(spot, cx);
            // The sun comes up without a weather service.
            let sun = at.filter(|_| spot.place.is_none()).map(|at| sun::draw(moment, &TimeZone::system(), at, cx));
            return div().flex().flex_col().gap(px(16.)).child(without).children(sun).into_any_element();
        };
        let zone = TimeZone::get(&forecast.time_zone).unwrap_or(TimeZone::system());
        let today = zone.to_datetime(moment).date();
        let is_elsewhere = zone.to_offset(moment) != TimeZone::system().to_offset(moment);
        let clock = is_elsewhere.then(|| {
            let clock = region().time(zone.to_datetime(moment).time());
            format!("It is {clock} there, and all times here are theirs")
        });
        let weather = forecast.at(moment).map(|hour| as_painted(hour.outside()));
        self.vista.update(cx, |vista, cx| {
            vista.look(Place { latitude: at.0, longitude: at.1 }, weather, cx);
        });
        let is_narrow = width < 620.;
        let days = days::draw(forecast, today, is_narrow, cx);
        let sun = sun::draw(moment, &zone, at, cx);
        let is_wide = width >= 800.;
        // A new place moves in from the top, one part after the other.
        let id = |part: &str| SharedString::from(format!("{part} {:?}", spot.place.as_ref().map(|_| at)));
        let below = div()
            .flex()
            .gap(px(16.))
            .map(|this| if is_wide { this.items_start() } else { this.flex_col() })
            .child(div().min_w_0().when(is_wide, |this| this.flex_1()).children(days))
            .child(div().flex_none().map(|this| if is_wide { this.w(px(256.)) } else { this.w_full() }).child(sun));
        let made = Link::new("yr", "Yr", |_, _, cx| cx.open_url(YR));
        let thanks = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_caption(&style)
            .child("Forecast from")
            .child(made)
            .child(format!(
                "by the Norwegian Meteorological Institute and NRK, made at {}",
                words::clock(forecast.made_at, &zone)
            ));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(
                now::draw(forecast, moment, &zone, clock, &self.vista, cx)
                    .map(|now| div().child(now).rise(id("now"), 0)),
            )
            .children(
                hours::draw(forecast, moment, &zone, at, &self.hours, cx)
                    .map(|hours| div().child(hours).rise(id("hours"), 1)),
            )
            .child(below.rise(id("below"), 2))
            .child(thanks)
            .into_any_element()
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

impl Render for WeatherPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.all();
        let here = all.iter().find(|spot| is_same(spot.place.as_ref(), self.showing.as_ref()));
        // A calendar that somebody deleted takes its place along, and then this is home again.
        let here = here.or(all.first()).cloned();
        let whole = page_width(window, cx).as_f32();
        let has_list = whole >= WITH_LIST;
        let width = if has_list { whole - hub_ui::side_width("weather-places-list", 220., cx) } else { whole };
        let body = match (&here, &self.spots) {
            (Some(spot), _) => self.body(spot, width - 56., cx),
            (None, Loaded::Failed(words)) => {
                Notice::new(Tone::Critical, "This could not be loaded").text(words.clone()).into_any_element()
            }
            _ => waiting(cx),
        };
        let toolbar = match &here {
            Some(spot) => self.toolbar(spot, &all, has_list, cx),
            None if has_list => Toolbar::new("").inner(),
            None => Toolbar::new("Weather"),
        };
        let content = div()
            .id("weather")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(px(28.))
            .pt(px(20.))
            .pb(px(28.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .max_w(PAGE_WIDTH + px(120.))
                    .when(!has_list, |this| this.child(self.finder(cx)))
                    .child(body),
            );
        let page = div().flex_1().min_w_0().h_full().child(screen(toolbar, content, cx));
        let list = has_list.then(|| self.list(&all, window, cx));
        div().size_full().flex().children(list).child(page)
    }
}
