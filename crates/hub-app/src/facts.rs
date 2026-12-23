//! What every part of the app may want to know about the home and its user, kept up to date.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global};
use hub_client::protocol::{Location, Me, Outside, Person, PersonSummary};
use hub_ui::{Place, Weather, set_place, set_weather};
use uuid::Uuid;

use crate::{Account, Loaded};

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

/// The weather as `hub-ui` paints it.
pub fn as_painted(weather: hub_client::protocol::Weather) -> Weather {
    let hub_client::protocol::Weather { temperature, clouds, rain, snow, fog, thunder, snow_on_ground } = weather;
    Weather { temperature, clouds, rain, snow, fog, thunder, snow_on_ground }
}

/// Everybody the hub knows at home.
#[derive(Default)]
pub struct HomePeople(Vec<Person>);

impl Global for HomePeople {}

impl HomePeople {
    pub fn name(person: Uuid, cx: &App) -> Option<&str> {
        cx.global::<Self>().0.iter().find(|other| other.id == person).map(|person| person.name.as_str())
    }

    pub fn all(cx: &App) -> &[Person] {
        &cx.global::<Self>().0
    }

    /// Whoever goes by this name at home, for what the AI writes about the family. Nobody when it can be several.
    ///
    /// Everything else knows people by their id, because somebody in another home may have the same name.
    pub fn called(name: &str, cx: &App) -> Option<Uuid> {
        only(&cx.global::<Self>().0, name)
    }
}

fn only(people: &[Person], name: &str) -> Option<Uuid> {
    let name = name.trim().to_lowercase();
    let one = |is_it: &dyn Fn(&str) -> bool| {
        let mut found = people.iter().filter(|person| is_it(&person.name.to_lowercase()));
        found.next().filter(|_| found.next().is_none()).map(|person| person.id)
    };
    one(&|known| known == name).or_else(|| one(&|known| known.split_whitespace().next() == Some(&name)))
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
                &["places"],
                |this: &mut Facts| &mut this.location,
                |session| async move { session.location().await },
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
            Facts { me: Loaded::Loading, location: Loaded::Loading, outside: Loaded::Loading, people: Loaded::Loading }
        });
        cx.observe(&facts, |facts, cx| {
            if let Some(people) = facts.read(cx).people.ready() {
                let people: Vec<Person> = people.iter().map(|person| person.person.clone()).collect();
                if people != cx.global::<HomePeople>().0 {
                    cx.set_global(HomePeople(people));
                    cx.refresh_windows();
                }
            }
            let Facts { me, location, outside, .. } = facts.read(cx);
            let (me, location, outside) = (me.ready().cloned(), location.ready().cloned(), outside.ready().cloned());
            if let Some(outside) = outside.filter(|outside| outside != cx.global::<HomeWeather>().get()) {
                set_weather(outside.weather.map(as_painted), cx);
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_only_count_when_they_can_be_one_person() {
        let person = |id, name: &str| Person { id: Uuid::from_u128(id), name: name.into() };
        let home = [person(1, "Bob Berg"), person(2, "Alice Berg"), person(3, "Alice Dahl"), person(4, "Leo")];
        let called = |name| only(&home, name).map(|id| id.as_u128());
        assert_eq!([called("bob"), called("Alice Dahl"), called("Leo")], [Some(1), Some(3), Some(4)]);
        assert_eq!([called("Alice"), called("Berg"), called("")], [None, None, None]);
    }
}
