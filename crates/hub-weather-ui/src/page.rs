//! The page with the weather, for home and for every other place somebody wants to know about.

use std::{rc::Rc, time::Duration};

use futures::future::join_all;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, Entity, MouseButton, ScrollHandle, SharedString, Stateful, Task, Window,
    div, point, px,
};
use hub_app::{
    Account, HomeLocation, HomeWeather, Loaded, PlacePicked, PlaceSearch, can_undo, failure, go_to, gone, keep_in,
    on_change, online,
};
use hub_client::{
    Error, Session,
    protocol::{
        Location, Role,
        calendar::{Audience, Calendar, CalendarContent, CalendarDetails, NewCalendar},
        weather::Forecast,
    },
};
use hub_ui::{
    ActiveStyle, Button, Edge, Icon, Kind, Link, Notice, PAGE_WIDTH, Picked, Place, StyledText, Tone, Toolbar, menu,
    motion::Rise, open_menu, page_width, progress_ring, region, screen, side, side_heading, side_item, side_item_with,
    side_title,
};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::json;

use crate::{TOPICS, days, hours, now, sun, vista::Vista, words};

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Under this there is no room for the list beside the page.
const WITH_LIST: f32 = 720.;
const YR: &str = "https://www.yr.no";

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
    /// The sky over the place that is shown.
    vista: Entity<Vista>,
    scroll: ScrollHandle,
    hours: ScrollHandle,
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
        let finder = cx.new(|cx| PlaceSearch::new("Find a place", "Find a place", None, window, cx).bare());
        cx.subscribe(&finder, |this, _, PlacePicked(place), cx| {
            if let Some(place) = place {
                this.visit(place.clone(), cx);
            }
        })
        .detach();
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
            vista: cx.new(|cx| Vista::new(Place { latitude: 0., longitude: 0. }, cx)),
            scroll: ScrollHandle::new(),
            hours: ScrollHandle::new(),
            _clock: every_minute(cx),
        }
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
        for scroll in [&self.hours, &self.scroll] {
            scroll.set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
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
            Some(_) => format!("The weather in {} is gone", spot.name),
            None => "The weather at home is out of the calendar".into(),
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
                side_item_with(id, icon, spot.name.clone(), degrees, is_here, cx)
            }
            None => {
                let icon = if spot.place.is_none() { Icon::Home } else { Icon::Place };
                side_item(id, icon, spot.name.clone(), None, is_here, cx)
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
                    .child(div().rounded(px(6.)).bg(cx.style().colors.flyout).child(more)),
            )
    }

    /// What can be done with a place in the list.
    fn deeds(spot: &Spot, cx: &Context<Self>) -> (Vec<Picked>, OnPick) {
        let mut options = Vec::new();
        let has_calendar = !spot.calendars.is_empty();
        if has_calendar {
            options.push(Picked::from("Open the calendar").icon(Icon::Calendar));
        }
        if has_calendar || spot.place.is_some() {
            let words = if spot.place.is_some() { "Remove" } else { "Take out of the calendar" };
            let is_shared = spot.calendars.iter().any(|calendar| calendar.audience == Audience::Family);
            let remove = Picked::from(words).icon(Icon::Delete);
            options.push(match (is_shared, spot.place.is_some() && has_calendar) {
                (true, _) => remove.note("From everyone's calendar too"),
                (false, true) => remove.note("From your calendar too"),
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
                .child(div().pb(px(8.)).child(self.finder.clone()))
                .children(items)
                .when(all.len() == 1, |this| {
                    this.child(side_heading("Find where you go on holiday, or where somebody you love is.", cx))
                }),
        );
        side("weather-places-list", Edge::Left, 220., content, cx).into_any_element()
    }

    fn toolbar(&self, spot: &Spot, all: &[Spot], has_list: bool, cx: &mut Context<Self>) -> Toolbar {
        let detail = spot.place.as_ref().or(HomeLocation::get(cx)).map(|place| place.address.clone());
        let detail = detail.filter(|detail| has_list && *detail != spot.name.as_ref()).unwrap_or_default();
        let mut bar = Toolbar::new(spot.name.clone()).detail(detail);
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
        if !spot.calendars.is_empty() {
            let button = match has_list {
                true => Button::new("in-calendar", "In the calendar").kind(Kind::Subtle).icon(Icon::Calendar),
                false => Button::icon_only("in-calendar", Icon::Calendar, "In the calendar"),
            };
            let (options, on_pick) = Self::deeds(spot, cx);
            let pick = move |index, window: &mut Window, cx: &mut App| on_pick(index, window, cx);
            return bar.right(menu("in-calendar-menu", button, Anchor::TopRight, options, pick));
        }
        if spot.forecast.is_none() {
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
        let clock = region().time(zone.to_datetime(moment).time());
        // There is always such a line, so that everything below stays where it is from one place to the next.
        let clock = if is_elsewhere {
            format!("It is {clock} there, and all times here are theirs")
        } else {
            format!("Now, at {clock}")
        };
        let weather = forecast.at(moment).map(|hour| hour.outside());
        self.vista.update(cx, |vista, cx| {
            vista.look(Place { latitude: at.0, longitude: at.1 }, weather, cx);
        });
        let is_narrow = width < 620.;
        let days = days::draw(forecast, today, &zone, at, is_narrow, cx);
        let sun = sun::draw(moment, &zone, at, cx);
        let is_wide = width >= 800.;
        // The parts move in when the page opens. Another place takes over where they stand, so that nothing blinks.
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
                now::draw(forecast, moment, &zone, clock, &self.vista, cx).map(|now| div().child(now).rise("now", 0)),
            )
            .children(
                hours::draw(forecast, moment, &zone, at, &self.hours, cx)
                    .map(|hours| div().child(hours).rise("hours", 1)),
            )
            .child(below.rise("below", 2))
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
        let here = self.waits_with().or_else(|| self.here(&all));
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
                    .max_w(PAGE_WIDTH + px(420.))
                    .mx_auto()
                    .when(!has_list, |this| this.child(self.finder.clone()))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words)))
                    .child(body),
            );
        let page = div().flex_1().min_w_0().h_full().child(screen(toolbar, content, cx));
        let list = has_list.then(|| self.list(&all, window, cx));
        div().size_full().flex().children(list).child(page)
    }
}
