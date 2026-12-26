//! What the rest of the hub knows about a day, for the albums that photos get by themselves.

use futures::future::BoxFuture;
use hub_agent::{Agents, Occasion};
use hub_calendar::{Own, Providers, Ties, Viewer};
use hub_files::{Diary, DiaryDay};
use hub_home::{Home, PrivateHomes};
use hub_protocol::{
    Audience,
    calendar::{AgendaRequest, Calendar, CalendarContent, Occurrence, When},
};
use hub_vault::Vault;
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use uuid::Uuid;

const NAMING: &str = "You name a family's photo albums. You get what is known about one album. Reply with only its \
                      name: two to five words, in the language of the calendar entries, or else of the current name. \
                      Name the event, not the date, but keep the year if the current name has one. Only use what you \
                      are told. If the current name is good, reply with it.";

/// The weight of a birthday.
const BIRTHDAY: u8 = 0;

pub struct HomeDiary {
    pub home: Home,
    pub private_homes: PrivateHomes,
    pub vault: Vault,
    pub providers: Providers,
    pub ties: Ties,
    pub agents: Agents,
}

impl HomeDiary {
    async fn days(&self, user: Option<Uuid>, first: Date, last: Date) -> anyhow::Result<Vec<DiaryDay>> {
        let owners = self.vault.owners().await?;
        let own = match user {
            // What everybody sees.
            None => Own::default(),
            // The albums of a circle, which nobody in it has more to say about than the others may know.
            Some(circle) if self.private_homes.circles().is_there(circle) => {
                let own = self.private_homes.open(circle).await?;
                Own { homes: vec![(Audience::Circle(circle), own.home)], viewer: None }
            }
            Some(user) => {
                let Some((_, person)) = owners.into_iter().find(|(id, _)| *id == user) else { return Ok(Vec::new()) };
                let homes = self.private_homes.reach(user, person).await?.into_iter();
                Own {
                    homes: homes.map(|(audience, own)| (audience, own.home)).collect(),
                    viewer: Some(Viewer { user, person }),
                }
            }
        };
        let zone = TimeZone::system();
        let request = AgendaRequest {
            from: first,
            to: last.checked_add(1.day())?,
            time_zone: zone.iana_name().unwrap_or("UTC").into(),
            calendars: Vec::new(),
        };
        let found = {
            let filled_by = (self.providers.clone(), self.ties.clone());
            hub_calendar::overview(self.home.clone(), own, filled_by, request, matters).await?
        };
        let mut days: Vec<(u8, DiaryDay)> = Vec::new();
        for occurrence in found.agenda.occurrences {
            let calendar = found.calendars.iter().find(|calendar| calendar.id == occurrence.calendar);
            let Some(rank) = calendar.and_then(|calendar| weight(calendar, &occurrence)) else { continue };
            let (first, last, time) = match occurrence.when {
                When::Days { first, last } => (first, last, None),
                _ => {
                    let day = |at: jiff::Timestamp| at.to_zoned_datetime(zone.clone()).date();
                    let (from, to) = (occurrence.starts_at, occurrence.ends_at);
                    (day(from), day(to), Some((from, to)))
                }
            };
            // "Emma turns 8" is what the day says, but not what the photos show.
            let person = found.people.iter().find(|person| rank == BIRTHDAY && Some(person.id) == occurrence.event);
            let name = match person.and_then(|person| person.name.split_whitespace().next()) {
                Some(name) => format!("{name}’s birthday"),
                None => occurrence.title,
            };
            days.push((rank, DiaryDay { name, first, last, time }));
        }
        days.sort_by_key(|(rank, _)| *rank);
        Ok(days.into_iter().map(|(_, day)| day).collect())
    }
}

/// Whether [`weight`] can be about anything in it. The weather of a whole year would take a while.
fn matters(calendar: &Calendar) -> bool {
    match &calendar.details.content {
        CalendarContent::Live { view } => view == "calendar_birthdays",
        CalendarContent::SpecialDays { .. } | CalendarContent::Holidays { .. } => true,
        content => content.has_events(),
    }
}

/// How much an entry says about the photos of its day, the lowest number the most. `None` for what is there every week,
/// and for the moon and the weather.
fn weight(calendar: &Calendar, occurrence: &Occurrence) -> Option<u8> {
    let is_whole_day = matches!(occurrence.when, When::Days { .. });
    let own = u8::from(calendar.audience != Audience::Private);
    match &calendar.details.content {
        CalendarContent::Live { view } if view == "calendar_birthdays" => Some(BIRTHDAY),
        content if content.has_events() => (occurrence.original.is_none() || is_whole_day).then_some(1 + own),
        CalendarContent::SpecialDays { .. } if occurrence.moment.is_none() => Some(3),
        CalendarContent::Holidays { .. } => Some(4),
        _ => None,
    }
}

impl Diary for HomeDiary {
    fn between(&self, user: Option<Uuid>, first: Date, last: Date) -> BoxFuture<'_, Vec<DiaryDay>> {
        Box::pin(async move {
            let days = self.days(user, first, last).await;
            days.inspect_err(|error| tracing::warn!("Albums get no names from the calendar: {error:#}"))
                .unwrap_or_default()
        })
    }

    fn name(&self, user: Option<Uuid>, facts: String) -> BoxFuture<'_, Option<String>> {
        Box::pin(async move {
            let occasion =
                Occasion::new(user, "albums", "Named a photo album").because("The album was created automatically");
            self.agents.ask_briefly(&occasion, NAMING, facts).await
        })
    }
}
