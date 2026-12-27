//! Calendars that other parts of the hub fill, such as the weather and photos. Each part is a [`Provider`]. It says what
//! people can choose, and what there is between two days for the one who looks. The calendar takes care of the rest:
//! showing, hiding, combining, colors, other programs and the AI.

use std::{pin::Pin, sync::Arc, time::Duration};

use hub_protocol::{
    calendar::{Look, ProviderAbout, ProviderOption, Repeat, When},
    sky::SkyScene,
};
use hub_words::Region;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{CalendarError, Result, Viewer, invalid};

/// Longer than this, nobody wants to wait for the rest of the calendar.
const PATIENCE: Duration = Duration::from_secs(5);

pub type Answer<'a, T> = Pin<Box<dyn Future<Output = std::result::Result<T, String>> + Send + 'a>>;

/// A part of the hub that fills calendars. When what it shows changes, it tells the topic `calendars` to those who can see
/// it, and all apps ask again. An error is a sentence for people, such as `The forecast is not here yet`.
pub trait Provider: Send + Sync + 'static {
    /// Never changes, because calendars remember it. Such as `weather`.
    fn id(&self) -> &'static str;

    /// What people see when they choose it. A part can offer several, with ids such as `screen:` and something after it.
    /// It is asked whenever somebody looks at their calendars, so it should have the answer ready.
    fn about(&self, viewer: Viewer) -> Answer<'_, Vec<ProviderAbout>>;

    /// More options of one of those, which take a moment to find, such as all albums of whoever asks. Only asked for when
    /// somebody is about to choose.
    fn options<'a>(&'a self, _: Viewer, _by: &'a str) -> Answer<'a, Vec<ProviderOption>> {
        Box::pin(async { Ok(vec![]) })
    }

    /// Everything between two days. It is asked again whenever somebody looks, so it should have the answer ready.
    fn days<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Provided>>;

    /// Somebody ticked something off, moved it or added something.
    fn touch<'a>(&'a self, _: &'a Touched) -> Answer<'a, ()> {
        Box::pin(async { Err("This can't be changed here".into()) })
    }
}

pub struct Touched {
    pub viewer: Viewer,
    /// Which one of those that this part offers, such as `screen:` and something after it.
    pub by: String,
    /// [`Provided::check`], [`Provided::to_move`] or [`ProviderAbout::to_add`]. It has been on a computer of theirs, so
    /// anything can be in it.
    pub with: Value,
    /// What something new is called.
    pub title: Option<String>,
    /// Where it was moved to, or where something new goes.
    pub when: Option<When>,
    /// How something new repeats.
    pub repeat: Option<Repeat>,
    pub zone: TimeZone,
}

pub struct Asked {
    /// The account of who looks. None for the family as a whole: then only what each of them may see counts.
    pub viewer: Option<Viewer>,
    /// Which one of those that this part offers, such as `screen:` and something after it.
    pub by: String,
    /// What was chosen in this calendar, by the ids in [`ProviderAbout::options`]. Something can be missing.
    pub options: Map<String, Value>,
    pub from: Date,
    /// Not included.
    pub to: Date,
    /// Where whoever looks is.
    pub zone: TimeZone,
    /// How they write times and amounts, for everything that says some.
    pub region: Region,
}

/// One thing on the calendar.
pub struct Provided {
    pub title: String,
    pub when: When,
    /// One emoji. Without it, it has the one of the calendar.
    pub icon: Option<String>,
    /// The place, or anything else that is worth a second line.
    pub location: String,
    /// The rest of what there is to say about it.
    pub notes: String,
    /// Where to look, for something in the sky.
    pub sky: Option<Box<SkyScene>>,
    pub look: Look,
    /// The exact time, for something that is only a moment.
    pub moment: Option<Timestamp>,
    /// What to open, if there is something behind it.
    pub opens: Option<Uuid>,
    /// Who it is for.
    pub people: Vec<Uuid>,
    /// So many minutes before it begins, they want to hear of it.
    pub reminders: Vec<i32>,
    /// Whatever the part needs to know when somebody ticks it off. None if nobody can.
    pub check: Option<Value>,
    /// The same for moving it to another day.
    pub to_move: Option<Value>,
}

impl Provided {
    pub fn new(title: impl Into<String>, when: When) -> Self {
        Self {
            title: title.into(),
            when,
            icon: None,
            location: String::new(),
            notes: String::new(),
            sky: None,
            look: Look::Event,
            moment: None,
            opens: None,
            people: vec![],
            reminders: vec![],
            check: None,
            to_move: None,
        }
    }
}

/// All parts of the hub that fill calendars. Cheap to clone.
#[derive(Clone, Default)]
pub struct Providers(Arc<[Arc<dyn Provider>]>);

impl Providers {
    pub fn new(providers: Vec<Arc<dyn Provider>>) -> Self {
        Self(providers.into())
    }

    fn get(&self, id: &str) -> Option<&Arc<dyn Provider>> {
        let part = id.split(':').next().unwrap_or(id);
        self.0.iter().find(|provider| provider.id() == part)
    }

    pub(crate) fn check(&self, id: &str, options: &Value) -> Result<()> {
        if self.get(id).is_none() {
            return invalid(format!("No calendar source has the ID {id}"));
        }
        if options.is_null() || options.is_object() { Ok(()) } else { invalid("The options have to be an object") }
    }

    /// What can be chosen, and the parts that have trouble saying so.
    pub(crate) async fn about(&self, viewer: Viewer) -> (Vec<ProviderAbout>, Vec<&'static str>) {
        let (mut all, mut silent) = (vec![], vec![]);
        for provider in self.0.iter() {
            match in_time(provider.about(viewer)).await {
                Ok(about) => all.extend(about),
                Err(error) => {
                    tracing::warn!("{} cannot say what it fills calendars with: {error}", provider.id());
                    silent.push(provider.id());
                }
            }
        }
        (all, silent)
    }

    /// The same with everything that can be set about each of them.
    pub(crate) async fn with_options(&self, viewer: Viewer) -> Vec<ProviderAbout> {
        let mut all = self.about(viewer).await.0;
        for about in &mut all {
            let Some(provider) = self.get(&about.id) else { continue };
            match in_time(provider.options(viewer, &about.id)).await {
                Ok(options) => about.options.extend(options),
                Err(error) => tracing::warn!("{} cannot say what can be chosen: {error}", about.id),
            }
        }
        all
    }

    pub(crate) async fn touch(&self, touched: &Touched) -> Result<()> {
        let Some(provider) = self.get(&touched.by) else { return Err(CalendarError::NotFound) };
        in_time(provider.touch(touched)).await.map_err(CalendarError::Invalid)
    }

    pub(crate) async fn days(&self, asked: &Asked) -> std::result::Result<Vec<Provided>, String> {
        match self.get(&asked.by) {
            Some(provider) => in_time(provider.days(asked)).await,
            None => Err("The source of this calendar no longer exists".into()),
        }
    }
}

async fn in_time<T>(answer: Answer<'_, T>) -> std::result::Result<T, String> {
    let late = |_| Err("This is taking too long right now".into());
    tokio::time::timeout(PATIENCE, answer).await.unwrap_or_else(late)
}
