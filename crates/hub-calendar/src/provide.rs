//! Calendars that other parts of the hub fill, such as the weather and photos. Each part is a [`Provider`]. It says what
//! people can choose, and what there is between two days for the one who looks. The calendar takes care of the rest:
//! showing, hiding, combining, colors, other programs and the AI.

use std::{pin::Pin, sync::Arc, time::Duration};

use hub_protocol::calendar::{Look, ProviderAbout, When};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{Result, invalid};

/// Longer than this, nobody wants to wait for the rest of the calendar.
const PATIENCE: Duration = Duration::from_secs(5);

pub type Answer<'a, T> = Pin<Box<dyn Future<Output = std::result::Result<T, String>> + Send + 'a>>;

/// A part of the hub that fills calendars. When what it shows changes, it tells the topic `calendars` to those who can see
/// it, and all apps ask again. An error is a sentence for people, such as `The forecast is not here yet`.
pub trait Provider: Send + Sync + 'static {
    /// Never changes, because calendars remember it. Such as `weather`.
    fn id(&self) -> &'static str;

    /// What people see when they choose it. Some of the choices depend on who asks, such as their albums.
    fn about(&self, user: Uuid) -> Answer<'_, ProviderAbout>;

    /// Everything between two days. It is asked again whenever somebody looks, so it should have the answer ready.
    fn days<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Provided>>;
}

pub struct Asked {
    /// The account of who looks. None for the family as a whole: then only what each of them may see counts.
    pub user: Option<Uuid>,
    /// What was chosen in this calendar, by the ids in [`ProviderAbout::options`]. Something can be missing.
    pub options: Map<String, Value>,
    pub from: Date,
    /// Not included.
    pub to: Date,
    /// Where whoever looks is.
    pub zone: TimeZone,
}

/// One thing on the calendar.
pub struct Provided {
    pub title: String,
    pub when: When,
    /// One emoji. Without it, it has the one of the calendar.
    pub icon: Option<String>,
    /// The place, or anything else that is worth a second line.
    pub location: String,
    pub look: Look,
    /// The exact time, for something that is only a moment.
    pub moment: Option<Timestamp>,
    /// What to open, if there is something behind it.
    pub opens: Option<Uuid>,
}

/// All parts of the hub that fill calendars. Cheap to clone.
#[derive(Clone, Default)]
pub struct Providers(Arc<[Arc<dyn Provider>]>);

impl Providers {
    pub fn new(providers: Vec<Arc<dyn Provider>>) -> Self {
        Self(providers.into())
    }

    fn get(&self, id: &str) -> Option<&Arc<dyn Provider>> {
        self.0.iter().find(|provider| provider.id() == id)
    }

    pub(crate) fn check(&self, id: &str, options: &Value) -> Result<()> {
        if self.get(id).is_none() {
            return invalid(format!("Nothing here fills a calendar with {id}"));
        }
        if options.is_null() || options.is_object() { Ok(()) } else { invalid("The options have to be an object") }
    }

    /// What can be chosen. A part that has trouble is left out.
    pub(crate) async fn about(&self, user: Uuid) -> Vec<ProviderAbout> {
        let mut all = vec![];
        for provider in self.0.iter() {
            match in_time(provider.about(user)).await {
                Ok(about) => all.push(about),
                Err(error) => tracing::warn!("{} cannot say what it fills calendars with: {error}", provider.id()),
            }
        }
        all
    }

    pub(crate) async fn days(&self, id: &str, asked: &Asked) -> std::result::Result<Vec<Provided>, String> {
        match self.get(id) {
            Some(provider) => in_time(provider.days(asked)).await,
            None => Err("What fills this calendar is not there any more".into()),
        }
    }
}

async fn in_time<T>(answer: Answer<'_, T>) -> std::result::Result<T, String> {
    let late = |_| Err("This takes too long at the moment".into());
    tokio::time::timeout(PATIENCE, answer).await.unwrap_or_else(late)
}
