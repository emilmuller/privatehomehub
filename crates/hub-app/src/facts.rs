//! What every part of the app may want to know about the home and its user, kept up to date.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global};
use hub_client::protocol::{Location, Me};
use hub_ui::{Place, set_place};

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
                &["places"],
                |this: &mut Facts| &mut this.location,
                |session| async move { session.location().await },
            );
            Facts { me: Loaded::Loading, location: Loaded::Loading }
        });
        cx.observe(&facts, |facts, cx| {
            let Facts { me, location } = facts.read(cx);
            let (me, location) = (me.ready().cloned(), location.ready().cloned());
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
    }
}
