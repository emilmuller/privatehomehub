//! What every part of the app may want to know about the home and its user, kept up to date.

use std::{collections::HashMap, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, ElementId, Entity, Global, Pixels, SharedString};
use hub_client::protocol::{
    Circle, Location, Me, Outside, Person, PersonSummary,
    background::{BACKGROUND, Background},
    homes::{HOMES, HomeState, Homes, OtherHome},
    weather::{Conditions, Sky},
};
use hub_ui::{AssistantIcon, Icon, Place, Weather, set_place, set_weather};
use uuid::Uuid;

use crate::{Account, Circles, HomeBackground, Loaded};

/// Where the family lives.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum HomeLocation {
    /// The hub has not answered yet.
    #[default]
    Unknown,
    /// The owner has not said it yet.
    Nowhere,
    At(Location),
}

impl Global for HomeLocation {}

impl HomeLocation {
    pub fn get(cx: &App) -> Option<&Location> {
        match cx.global::<Self>() {
            Self::At(location) => Some(location),
            _ => None,
        }
    }
}

pub(crate) struct Facts {
    me: Loaded<Me>,
    location: Loaded<Option<Location>>,
    outside: Loaded<Outside>,
    people: Loaded<Vec<PersonSummary>>,
    assistant: Loaded<Person>,
    background: Loaded<Background>,
    homes: Loaded<Homes>,
    circles: Loaded<Vec<Circle>>,
}

/// The hub asks the weather service less often than this, and answers from memory in between.
const LOOK_OUTSIDE: Duration = Duration::from_secs(5 * 60);

/// What the hub says about the weather, and whether it may ask.
#[derive(Default)]
pub struct HomeWeather(Outside);

impl Global for HomeWeather {}

impl HomeWeather {
    pub fn get(&self) -> &Outside {
        &self.0
    }
}

/// The picture of a sky, wherever the app shows the weather.
pub fn weather_icon(sky: Conditions, night: bool) -> Icon {
    Icon::Named(match sky.kind {
        Sky::Rain | Sky::Sleet | Sky::Snow if sky.thunder => "storm",
        Sky::Clear if night => "moon",
        Sky::Clear => "sun",
        Sky::Fair | Sky::PartlyCloudy if night => "weather-night",
        Sky::Fair | Sky::PartlyCloudy => "weather",
        Sky::Cloudy => "cloud",
        Sky::Fog => "fog",
        Sky::Rain if sky.showers && !night => "showers",
        Sky::Rain => "rain",
        Sky::Sleet => "sleet",
        Sky::Snow => "snowfall",
    })
}

fn as_said(weather: hub_client::protocol::Weather) -> Weather {
    let hub_client::protocol::Weather { temperature, clouds, rain, snow, fog, thunder, .. } = weather;
    Weather { temperature, clouds, rain, snow, fog, thunder }
}

/// Everybody the hub knows at home.
#[derive(Default, PartialEq)]
pub struct HomePeople {
    all: Vec<Person>,
    /// Those with an account, who can sign in and see something.
    with_account: Vec<(Uuid, String)>,
}

impl Global for HomePeople {}

impl HomePeople {
    pub fn name(person: Uuid, cx: &App) -> Option<&str> {
        Self::all(cx).iter().find(|other| other.id == person).map(|person| person.name.as_str())
    }

    pub fn all(cx: &App) -> &[Person] {
        &cx.global::<Self>().all
    }

    pub fn with_account(cx: &App) -> &[(Uuid, String)] {
        &cx.global::<Self>().with_account
    }

    /// Whoever goes by this name at home, for what the AI writes about the family. Nobody when it can be several.
    ///
    /// Everything else knows people by their id, because somebody in another home may have the same name.
    pub fn called(name: &str, cx: &App) -> Option<Uuid> {
        Self::by_name(cx)(name)
    }

    /// The same for many names, one after the other.
    pub fn by_name(cx: &App) -> impl Fn(&str) -> Option<Uuid> + use<> {
        by_name(Self::all(cx))
    }
}

fn by_name(people: &[Person]) -> impl Fn(&str) -> Option<Uuid> + use<> {
    // Nobody in particular has a name that is here without an id.
    let mut whole: HashMap<String, Option<Uuid>> = HashMap::new();
    let mut first: HashMap<String, Option<Uuid>> = HashMap::new();
    for person in people {
        let name = person.name.to_lowercase();
        if let Some(name) = name.split_whitespace().next() {
            first.entry(name.to_owned()).and_modify(|known| *known = None).or_insert(Some(person.id));
        }
        whole.entry(name).and_modify(|known| *known = None).or_insert(Some(person.id));
    }
    move |name| {
        let name = name.trim().to_lowercase();
        whole.get(&name).copied().flatten().or_else(|| first.get(&name).copied().flatten())
    }
}

/// The homes that are connected with this one.
#[derive(Default)]
pub struct OtherHomes(Vec<OtherHome>);

impl Global for OtherHomes {}

impl OtherHomes {
    pub fn all(cx: &App) -> &[OtherHome] {
        &cx.global::<Self>().0
    }

    /// What it is called. Something of it can be here a moment longer than the connection.
    pub fn name(home: Uuid, cx: &App) -> SharedString {
        let found = Self::all(cx).iter().find(|other| other.id == home);
        found.map_or("Another home".into(), |home| home.name.clone().into())
    }

    /// Whether the hub of the home with this name doesn't respond at the moment.
    pub fn is_offline(name: &str, cx: &App) -> bool {
        Self::all(cx).iter().any(|home| home.name == name && matches!(home.state, HomeState::Away { .. }))
    }

    /// The names of those that see something of this home, as far as whoever is signed in may know.
    pub fn who_see(area: &str, item: Uuid, cx: &App) -> Vec<SharedString> {
        let item = item.to_string();
        let sees = |home: &&OtherHome| home.shares.iter().any(|share| share.area == area && share.item == item);
        Self::all(cx).iter().filter(sees).map(|home| home.name.clone().into()).collect()
    }
}

/// The AI of the home, as the family calls it.
#[derive(Default)]
pub struct HomeAssistant(Option<Person>);

impl Global for HomeAssistant {}

/// What it is called until the family gives it a name.
const ASSISTANT: &str = "Assistant";

impl HomeAssistant {
    /// For a title.
    pub fn name(cx: &App) -> SharedString {
        cx.global::<Self>().0.as_ref().map_or(ASSISTANT.into(), |assistant| assistant.name.clone().into())
    }

    /// `None` until the hub has said who it is.
    pub fn person(cx: &App) -> Option<&Person> {
        cx.global::<Self>().0.as_ref()
    }

    /// Its icon, or the picture that the family chose for it. Takes as much room as an avatar.
    pub fn face(id: impl Into<ElementId>, size: Pixels, cx: &App) -> AssistantIcon {
        AssistantIcon::in_place_of(id, Self::person(cx).map_or(Uuid::nil(), |assistant| assistant.id), size)
    }

    /// For the middle of a sentence: “the assistant”, or its name.
    pub fn called(cx: &App) -> SharedString {
        let name = Self::name(cx);
        if name == ASSISTANT { "the assistant".into() } else { name }
    }

    /// For the beginning of one.
    pub fn begins(cx: &App) -> SharedString {
        let name = Self::name(cx);
        if name == ASSISTANT { "The assistant".into() } else { name }
    }
}

/// Lasts as long as somebody is signed in.
#[derive(Default)]
pub(crate) struct TheFacts {
    _facts: Option<Entity<Facts>>,
}

impl Global for TheFacts {}

impl TheFacts {
    pub fn follow(cx: &mut App) {
        let facts = cx.new(|cx: &mut Context<Facts>| {
            const ME: &[&str] = &["accounts", "entities", "people"];
            Loaded::follow(cx, ME, |this: &mut Facts| &mut this.me, |session| async move { session.me().await });
            Loaded::follow(
                cx,
                ME,
                |this: &mut Facts| &mut this.people,
                |session| async move { session.people().await },
            );
            Loaded::follow(
                cx,
                &["entities"],
                |this: &mut Facts| &mut this.assistant,
                |session| async move { session.assistant().await },
            );
            Loaded::follow(
                cx,
                &["places"],
                |this: &mut Facts| &mut this.location,
                |session| async move { session.location().await },
            );
            Loaded::follow(
                cx,
                &[BACKGROUND],
                |this: &mut Facts| &mut this.background,
                |session| async move { session.background().await },
            );
            Loaded::follow(
                cx,
                &[HOMES],
                |this: &mut Facts| &mut this.homes,
                |session| async move { session.homes().await },
            );
            // Whoever is concerned hears that everything has changed.
            Loaded::follow(
                cx,
                &[],
                |this: &mut Facts| &mut this.circles,
                |session| async move { session.circles().await },
            );
            const OUTSIDE: &[&str] = &["weather", "places"];
            Loaded::follow(
                cx,
                OUTSIDE,
                |this: &mut Facts| &mut this.outside,
                |session| async move { session.outside().await },
            );
            // Nobody tells the hub when the weather changes.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LOOK_OUTSIDE).await;
                    let look = |this: &mut Facts, cx: &mut Context<Facts>| {
                        if this.outside.ready().is_some_and(|outside| outside.allowed) {
                            let session = Account::session(cx);
                            let call = async move { session.outside().await };
                            Loaded::fetch(cx, |this: &mut Facts| &mut this.outside, call);
                        }
                    };
                    if this.update(cx, look).is_err() {
                        break;
                    }
                }
            })
            .detach();
            Facts {
                me: Loaded::Loading,
                location: Loaded::Loading,
                outside: Loaded::Loading,
                people: Loaded::Loading,
                assistant: Loaded::Loading,
                background: Loaded::Loading,
                homes: Loaded::Loading,
                circles: Loaded::Loading,
            }
        });
        let mut said: Vec<Circle> = Vec::new();
        cx.observe(&facts, move |facts, cx| {
            if let Some(people) = facts.read(cx).people.ready() {
                let with_account = people.iter().filter(|person| person.account.is_some());
                let with_account = with_account.map(|person| (person.person.id, person.person.name.clone())).collect();
                let all: Vec<Person> = people.iter().map(|person| person.person.clone()).collect();
                let people = HomePeople { all, with_account };
                if people != *cx.global::<HomePeople>() {
                    cx.set_global(people);
                    cx.refresh_windows();
                }
            }
            // This is called for every other answer of the hub as well. Until there is a new one about groups, what somebody
            // has just made here is missing in the last one, see [`Circles::learn`].
            if let Some(circles) = facts.read(cx).circles.ready().filter(|circles| **circles != said) {
                said.clone_from(circles);
                if said != Circles::all(cx) {
                    cx.set_global(Circles(said.clone()));
                    cx.refresh_windows();
                }
            }
            if let Some(assistant) = facts.read(cx).assistant.ready() {
                let assistant = Some(assistant.clone());
                if assistant != cx.global::<HomeAssistant>().0 {
                    cx.set_global(HomeAssistant(assistant));
                    cx.refresh_windows();
                }
            }
            if let Some(homes) = facts.read(cx).homes.ready() {
                let homes: Vec<_> =
                    homes.homes.iter().filter(|home| !matches!(home.state, HomeState::Ended { .. })).cloned().collect();
                if homes != cx.global::<OtherHomes>().0 {
                    cx.set_global(OtherHomes(homes));
                    cx.refresh_windows();
                }
            }
            if let Some(background) = facts.read(cx).background.ready().copied() {
                HomeBackground::learn(background, cx);
            }
            let Facts { me, location, outside, .. } = facts.read(cx);
            let (me, location, outside) = (me.ready().cloned(), location.ready().cloned(), outside.ready().cloned());
            if let Some(outside) = outside.filter(|outside| outside != cx.global::<HomeWeather>().get()) {
                set_weather(outside.weather.map(as_said), cx);
                cx.set_global(HomeWeather(outside));
            }
            if let Some(me) = me.filter(|me| *me != cx.global::<Account>().me) {
                cx.global_mut::<Account>().me = me;
            }
            let Some(location) = location.map(|location| location.map_or(HomeLocation::Nowhere, HomeLocation::At))
            else {
                return;
            };
            if location != *cx.global::<HomeLocation>() {
                let place = match &location {
                    HomeLocation::At(Location { latitude, longitude, .. }) => {
                        Some(Place { latitude: *latitude, longitude: *longitude })
                    }
                    _ => None,
                };
                cx.set_global(location);
                set_place(place, cx);
            }
        })
        .detach();
        cx.set_global(Self { _facts: Some(facts) });
    }

    /// The sky stays where it is, because the next one to come in most likely lives in the same home.
    pub fn forget(cx: &mut App) {
        cx.set_global(Self::default());
        cx.set_global(HomeLocation::Unknown);
        cx.set_global(HomeWeather::default());
        cx.set_global(HomePeople::default());
        cx.set_global(OtherHomes::default());
        cx.set_global(Circles::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_only_count_when_they_can_be_one_person() {
        let person = |id, name: &str| Person { id: Uuid::from_u128(id), name: name.into() };
        let home = [person(1, "Bob Berg"), person(2, "Alice Berg"), person(3, "Alice Dahl"), person(4, "Leo")];
        let known = by_name(&home);
        let called = |name| known(name).map(|id| id.as_u128());
        assert_eq!([called("bob"), called("Alice Dahl"), called("Leo")], [Some(1), Some(3), Some(4)]);
        assert_eq!([called("Alice"), called("Berg"), called("")], [None, None, None]);
    }
}
