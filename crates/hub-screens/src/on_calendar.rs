//! Screens in the calendar. A screen that defines `calendar(from, to)`, such as the chores, gets a calendar of its own.
//! Ticking, moving and adding there runs the actions of the screen, so it stays one and the same thing in both places.

use std::collections::HashMap;

use hub_calendar::{Answer, Asked, Provided, Provider, Touched, Viewer};
use hub_emoji::Languages;
use hub_protocol::{
    calendar::{Look, ProviderAbout, When},
    screens::{Act, Dated, Doing, Screen},
};
use jiff::{ToSpan, tz::TimeZone};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{ScreenError, Screens};

const PART: &str = "screen";
/// For something at a time that does not say how long it takes.
const MINUTES: u32 = 30;

impl Provider for Screens {
    fn id(&self) -> &'static str {
        PART
    }

    fn about(&self, viewer: Viewer) -> Answer<'_, Vec<ProviderAbout>> {
        Box::pin(async move {
            let screens = self.with_calendar(viewer.user, viewer.person).await.map_err(in_words)?;
            Ok(screens.into_iter().map(|(screen, brings)| about(screen, brings.plans)).collect())
        })
    }

    fn days<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Provided>> {
        Box::pin(async move {
            // What a screen shows depends on who looks.
            let Some(viewer) = asked.viewer else { return Ok(vec![]) };
            let days = (asked.from, asked.to.saturating_sub(1.day()));
            let zone = asked.zone.iana_name();
            let found = match self.calendar((viewer.user, viewer.person), screen(&asked.by)?, days, zone).await {
                Ok(found) => found,
                // It was deleted, and its calendar is on its way out too.
                Err(ScreenError::NotFound) => return Ok(vec![]),
                Err(error) => return Err(in_words(error)),
            };
            let people = self.family.people().await.map_err(|error| in_words(error.into()))?;
            let people = people.into_iter().map(|person| (person.name, person.id)).collect();
            Ok(found.into_iter().map(|dated| provided(dated, &asked.zone, &people)).collect())
        })
    }

    fn touch<'a>(&'a self, touched: &'a Touched) -> Answer<'a, ()> {
        Box::pin(async move {
            let mut doing: Doing =
                serde_json::from_value(touched.with.clone()).map_err(|_| "This can't be changed here".to_owned())?;
            if let Some(title) = &touched.title {
                doing.values.insert("title".into(), title.trim().into());
            }
            if let Some(repeat) = &touched.repeat {
                doing.values.insert("repeat".into(), json!(repeat));
            }
            match &touched.when {
                Some(When::Days { first, .. }) => {
                    doing.values.insert("day".into(), first.to_string().into());
                }
                Some(When::Times { start, .. }) => {
                    doing.values.insert("day".into(), start.date().to_string().into());
                    doing.values.insert("time".into(), start.strftime("%H:%M").to_string().into());
                }
                None => {}
            }
            let viewer = (touched.viewer.user, touched.viewer.person);
            self.act(viewer, screen(&touched.by)?, doing, touched.zone.iana_name()).await.map_err(in_words)?;
            Ok(())
        })
    }
}

fn screen(by: &str) -> Result<Uuid, String> {
    let id = by.split_once(':').and_then(|(_, id)| id.parse().ok());
    id.ok_or_else(|| "The source of this calendar no longer exists".into())
}

fn in_words(error: ScreenError) -> String {
    match error {
        ScreenError::Broken(words)
        | ScreenError::Unshown(words)
        | ScreenError::Slow(words)
        | ScreenError::Refused(words)
        | ScreenError::Forbidden(words) => words,
        ScreenError::NotFound => "The source of this calendar no longer exists".into(),
        error => {
            tracing::warn!(%error, "a screen cannot fill its calendar");
            "This can't be read right now".into()
        }
    }
}

fn about(screen: Screen, plans: bool) -> ProviderAbout {
    // Screens have the painted icons of the app, and calendars have emoji.
    let icon = hub_emoji::suggest(&screen.name, &[], &Languages::of("en", None)).first().copied();
    let icon = icon.or_else(|| emoji(&screen.icon)).map(|emoji| emoji.as_str().to_owned());
    ProviderAbout {
        id: format!("{PART}:{}", screen.id),
        name: screen.name,
        about: screen.about,
        icon: icon.unwrap_or_default(),
        options: vec![],
        offer: Some(screen.audience),
        to_add: plans.then(|| json!(Doing { action: "plan".into(), with: Map::new(), values: Map::new() })),
    }
}

/// The icon of a part of a screen: an emoji already, or the name of a painted one.
pub(crate) fn emoji(icon: &str) -> Option<&'static hub_emoji::Emoji> {
    let by_name = || hub_emoji::suggest(&icon.replace('-', " "), &[], &Languages::of("en", None)).first().copied();
    hub_emoji::find(icon).or_else(by_name)
}

fn provided(dated: Dated, zone: &TimeZone, people: &HashMap<String, Uuid>) -> Provided {
    let item = dated.item;
    let when = match dated.time {
        None => When::Days { first: dated.day, last: dated.day },
        Some(time) => {
            let start = dated.day.to_datetime(time);
            When::Times {
                start,
                end: start.saturating_add(i64::from(dated.minutes.unwrap_or(MINUTES)).minutes()),
                time_zone: zone.iana_name().unwrap_or("UTC").into(),
                end_time_zone: None,
            }
        }
    };
    Provided {
        icon: item.icon.as_deref().and_then(emoji).map(|emoji| emoji.as_str().to_owned()),
        location: item.text.unwrap_or_default(),
        look: item.checked.map_or(Look::Event, |done| Look::Task { done }),
        people: item.person.iter().chain(&item.people).filter_map(|name| people.get(name).copied()).collect(),
        check: handle(item.check),
        to_move: handle(dated.to_move),
        ..Provided::new(item.title, when)
    }
}

/// Only what runs by itself can be done from outside of the screen.
fn handle(act: Option<Act>) -> Option<Value> {
    match act? {
        Act::Run { action, with, confirm: None } => {
            serde_json::to_value(Doing { action, with, values: Default::default() }).ok()
        }
        _ => None,
    }
}
