//! What the rest of the hub knows about a day, and the AI that looks at the photos, for the albums that photos get by
//! themselves.

use anyhow::Context;
use base64::{Engine, prelude::BASE64_STANDARD};
use futures::future::BoxFuture;
use hub_agent::{Agents, AskError, Occasion};
use hub_ai::{Content, Message, Stop, ToolDefinition};
use hub_calendar::{Own, Providers, Ties, Viewer};
use hub_files::{Diary, DiaryDay, Form, Judge, Judging, Look, Shown, Verdict};
use hub_home::{Home, PrivateHomes};
use hub_protocol::{
    Audience,
    calendar::{AgendaRequest, Calendar, CalendarContent, Occurrence, When},
};
use hub_vault::Vault;
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use uuid::Uuid;

/// The weight of a birthday.
const BIRTHDAY: u8 = 0;

pub struct HomeDiary {
    pub home: Home,
    pub private_homes: PrivateHomes,
    pub vault: Vault,
    pub providers: Providers,
    pub ties: Ties,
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
}

/// The AI that people chose, for what the hub cannot tell about photos by itself.
pub struct PhotoJudge {
    pub agents: Agents,
    pub vault: Vault,
    pub private_homes: PrivateHomes,
}

/// Small models sometimes answer in words the first time.
const TRIES: usize = 2;

impl PhotoJudge {
    /// Whose AI it is: that of a person for what only they see, and that of the home for everybody and for groups. An error
    /// if nobody can say, because then no other one may see the photos.
    async fn whose(&self, owner: Option<Uuid>) -> anyhow::Result<Option<(Uuid, Uuid)>> {
        let Some(owner) = owner.filter(|owner| !self.private_homes.circles().is_there(*owner)) else { return Ok(None) };
        let known = self.vault.owners().await?.into_iter().find(|(user, _)| *user == owner);
        Ok(Some(known.context("there is no such account")?))
    }

    async fn ask(&self, whose: Option<(Uuid, Uuid)>, owner: Option<Uuid>, look: Look) -> Result<Verdict, AskError> {
        let occasion = Occasion::new(owner, "photos", look.title).because(look.reason);
        let content = look.shown.into_iter().map(|shown| match shown {
            Shown::Words(text) => Content::Text { text },
            Shown::Photo(jpeg) => {
                Content::Image { media_type: "image/jpeg".into(), data: BASE64_STANDARD.encode(jpeg) }
            }
        });
        let mut messages = vec![Message::User { content: content.collect() }];
        let Form { name, about, fields } = look.form;
        let tool = ToolDefinition { name: name.into(), description: about.into(), input: fields, on_request: false };
        let mut dollars = 0.;
        for _ in 0..TRIES {
            let ask = self.agents.ask_about_photos(
                (owner, whose),
                &occasion,
                look.instructions,
                std::slice::from_ref(&tool),
                &messages,
            );
            let answered = ask.await?;
            dollars += answered.dollars;
            let call = answered.reply.calls().find(|call| call.name == name && call.input.is_object());
            if let Some(call) = call {
                return Ok(Verdict::Is(call.input.clone(), dollars));
            }
            if answered.reply.stop != Stop::Done {
                break;
            }
            messages.push(Message::Assistant(answered.reply));
            messages.push(Message::user(format!("Nothing was written down. Call {name}.")));
        }
        Ok(Verdict::Never(dollars))
    }
}

impl Judge for PhotoJudge {
    fn who(&self, owner: Option<Uuid>) -> BoxFuture<'_, Option<Judging>> {
        Box::pin(async move {
            let whose = self.whose(owner).await;
            let whose = whose.inspect_err(|error| tracing::warn!("Cannot say whose photos these are: {error}")).ok()?;
            let (choice, price) = self.agents.looks_at_photos((owner, whose)).await?;
            let dollars = |million: Option<f64>| million.unwrap_or_default() / 1e6;
            let (reading, writing) = (dollars(price.map(|it| it.input)), dollars(price.map(|it| it.output)));
            Some(Judging { name: choice.name, reading, writing, is_shared: whose.is_none() })
        })
    }

    fn look(&self, owner: Option<Uuid>, look: Look) -> BoxFuture<'_, Verdict> {
        Box::pin(async move {
            let Ok(whose) = self.whose(owner).await else { return Verdict::Later };
            match self.ask(whose, owner, look).await {
                Ok(verdict) => verdict,
                Err(AskError::Ai(hub_ai::Error::Rejected(_))) => Verdict::Rejected,
                Err(AskError::Ai(hub_ai::Error::TooLong) | AskError::CutOff) => Verdict::Never(0.),
                // Everything else is over at some point: no credit, a limit, or a service that is not there.
                Err(error) => {
                    tracing::info!("The AI does not look at photos at the moment: {error}");
                    Verdict::Later
                }
            }
        })
    }
}
