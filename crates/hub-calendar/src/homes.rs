//! Calendars that homes share with each other.
//!
//! A calendar stays in the home it belongs to. The other hub reads it, and with [`Access::Edit`] changes it, over CalDAV
//! like any other calendar program, only that it comes through the connection between the homes and sees that one
//! calendar. So [`dav`](super::dav) answers here too, with a [`Shelf`] that leaves out what is nobody else's business.
//!
//! What another home shares with this one becomes a calendar of the family here, [`CalendarContent::Shared`]. It is kept
//! in line by the same work as calendars in accounts, see [`outside`](super::outside). The list of what homes share says
//! which one there it belongs to. The row in the database only says what to show.

use std::collections::HashMap;

use axum::{
    Router,
    body::Bytes,
    extract::{FromRef, State},
    http::{HeaderMap, Method, Uri},
    response::Response,
    routing::any,
};
use futures::future::BoxFuture;
use hub_homes::{FromHome, Gave, HomeNews, Homes, HomesError, Outsider, Shareable, Sharer, Thing};
use hub_protocol::{
    Audience,
    calendar::{Calendar, CalendarContent, CalendarDetails, EventStatus},
    colors,
    homes::{Access, CALENDARS},
};
use hub_web::ApiError;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{
    CalendarError, Calendars, Result, Viewer, agenda, check_calendar, check_icon, dav,
    items::{Item, Shelf},
    store::{Row, Store},
};

/// What an event is called for those who may only see that there is something.
const BUSY: &str = "Busy";

impl From<Sharer> for Viewer {
    fn from(sharer: Sharer) -> Self {
        Self { user: sharer.account, person: sharer.person }
    }
}

/// What another home can be allowed to do with a calendar.
fn ways(content: &CalendarContent) -> Vec<Access> {
    match content {
        // It belongs to yet another home.
        CalendarContent::Shared { .. } => vec![],
        content if content.can_change() => vec![Access::Busy, Access::Read, Access::Edit],
        content if content.has_events() => vec![Access::Busy, Access::Read],
        CalendarContent::Combined { .. } => vec![Access::Busy, Access::Read],
        // Holidays and the moon keep nobody busy.
        _ => vec![Access::Read],
    }
}

impl Shareable for Calendars {
    fn area(&self) -> &'static str {
        CALENDARS
    }

    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<Thing>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let shelf = self.lent(sharer.into(), id, Access::Read).await?;
            let calendar = match shelf.calendar(id).await {
                Err(CalendarError::NotFound) => return Ok(None),
                calendar => calendar?,
            };
            let state = match calendar.details.content.has_events() {
                true => format!("{:?}", shelf.store(&calendar)?.state_of(id).await?),
                false => hub_dav::tag(shelf.items(&calendar).await?.iter().map(Item::tag)),
            };
            let shows = shelf.shown_by(id).await?;
            Ok(Some(Thing {
                ways: ways(&calendar.details.content),
                audience: calendar.audience,
                can_move: Calendars::why_stays(self, sharer.account, &calendar)?.is_none(),
                name: calendar.details.name,
                icon: calendar.details.icon,
                state,
                shows,
            }))
        })
    }

    fn why_stays<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let calendar = self.stores(sharer.into()).await?.calendar(id).await?;
            Ok(Calendars::why_stays(self, sharer.account, &calendar)?)
        })
    }

    fn show_to<'a>(
        &'a self,
        sharer: Sharer,
        item: &'a str,
        audience: Audience,
    ) -> BoxFuture<'a, hub_homes::Result<()>> {
        Box::pin(async move {
            let id = item.parse().map_err(|_| HomesError::NotFound)?;
            self.share(sharer.into(), id, audience).await.map(drop).map_err(|error| match error {
                CalendarError::NotFound => HomesError::NotFound,
                CalendarError::Invalid(why) => HomesError::Refused(why),
                CalendarError::Homes(error) => error,
                other => HomesError::Thing(other.into()),
            })
        })
    }

    /// The calendar of an event, and those that show what is in it.
    fn around(&self, sharer: Sharer, id: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<(String, Uuid)>>> {
        Box::pin(async move {
            let stores = self.stores(sharer.into()).await?;
            let calendar = match stores.event(id).await {
                Err(CalendarError::NotFound) => return Ok(vec![]),
                found => found?.1.calendar_id,
            };
            let all: HashMap<_, _> = stores.calendars().await?.into_iter().map(|one| (one.id, one)).collect();
            let shows_it = |id: &Uuid| {
                *id != calendar && agenda::real_calendars(&all, vec![*id]).iter().any(|part| part.id == calendar)
            };
            let shown_in = std::iter::once(calendar).chain(all.keys().copied().filter(shows_it));
            Ok(shown_in.map(|id| (CALENDARS.to_owned(), id)).collect())
        })
    }
}

/// What an event looks like for another home. Never who is part of it, what it is connected to and when somebody wants
/// to be reminded.
pub(crate) fn shown(item: Item, access: Access) -> Vec<Item> {
    let mut items = if access == Access::Busy { only_busy(item) } else { vec![item] };
    for item in &mut items {
        item.seen_with = Some(access);
        for row in std::iter::once(&mut item.event).chain(&mut item.changed) {
            row.reminders.clear();
            row.people.clear();
            row.meeting = None;
        }
    }
    items
}

/// When an event keeps somebody busy, and nothing else about it.
fn only_busy(item: Item) -> Vec<Item> {
    let bare = |row: Row| Row {
        title: BUSY.into(),
        location: String::new(),
        notes: String::new(),
        // They can say which program or company it comes from.
        uid: None,
        file: None,
        status: EventStatus::Confirmed,
        ..row
    };
    let item_of = |event: Row, changed: Vec<Row>| Item {
        name: format!("{}.ics", event.id),
        event: bare(event),
        changed: changed.into_iter().map(bare).collect(),
        seen_with: None,
    };
    let keeps_busy = |row: &Row| row.busy && row.status != EventStatus::Cancelled;
    let Item { mut event, changed, .. } = item;
    let (busy, free): (Vec<_>, Vec<_>) = changed.into_iter().partition(keeps_busy);
    if keeps_busy(&event) {
        event.skipped.extend(free.iter().filter_map(|row| row.original));
        return vec![item_of(event, busy)];
    }
    // Of a series that keeps nobody busy, only these do.
    busy.into_iter().map(|row| item_of(Row { series_id: None, original: None, ..row }, vec![])).collect()
}

/// What the routes for other homes work with.
#[derive(Clone, FromRef)]
struct BetweenHomesState {
    calendars: Calendars,
    homes: Homes,
}

/// For other homes.
pub fn between_homes(calendars: Calendars, homes: Homes) -> Router {
    Router::new().route("/calendars/{*path}", any(lent)).with_state(BetweenHomesState { calendars, homes })
}

async fn lent(
    State(calendars): State<Calendars>,
    home: FromHome,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Response, ApiError> {
    let (id, place) = dav::one_calendar(uri.path()).ok_or_else(ApiError::not_found)?;
    let given = calendars
        .homes
        .given(Outsider::Home(home.id), CALENDARS, &id.to_string())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let shelf = calendars.lent(given.by.into(), id, given.access).await?;
    calendars.homes.gave(Outsider::Home(home.id), CALENDARS, &id.to_string(), Gave::ItsState);
    dav::lent(shelf, given.access == Access::Edit, place, &method, &headers, &body).await
}

impl Calendars {
    /// Keeps the calendars that other homes share with this one here, for as long as the hub runs.
    pub async fn keep_in_touch(self) {
        let mut news = self.homes.news();
        let mut is_other = true;
        loop {
            if is_other && let Err(error) = self.learn_shared().await {
                tracing::warn!("Calendars that other homes share are not up to date: {error}");
            }
            let home = match news.recv().await {
                Ok(HomeNews::Shared(_) | HomeNews::Ended(_)) => {
                    is_other = true;
                    continue;
                }
                Ok(HomeNews::Changed(home, topic)) if topic == CALENDARS => Some(home),
                Ok(HomeNews::Came(home)) => Some(home),
                Ok(HomeNews::Changed(..) | HomeNews::Went(_)) => {
                    is_other = false;
                    continue;
                }
                Err(RecvError::Lagged(_)) => None,
                Err(RecvError::Closed) => return,
            };
            // Without a home, some news got lost.
            is_other = home.is_none();
            match self.homes.got(CALENDARS).await {
                Ok(got) => self
                    .worker
                    .start_over(got.iter().filter(|got| home.is_none_or(|home| home == got.home)).map(|got| got.id)),
                Err(error) => tracing::warn!("Calendars of another home are not looked at: {error}"),
            }
        }
    }

    /// Makes the calendars here the ones that other homes share.
    async fn learn_shared(&self) -> Result<()> {
        let store = Store::open(self.family.clone(), Audience::Home).await?;
        let mut got = self.homes.got(CALENDARS).await?;
        got.retain(|got| !got.hidden);
        let there = store.calendars().await?;
        let mut taken: Vec<String> = there.iter().map(|calendar| calendar.details.color.clone()).collect();
        let is_shared = |calendar: &&Calendar| matches!(calendar.details.content, CalendarContent::Shared { .. });
        let here: Vec<&Calendar> = there.iter().filter(is_shared).collect();
        for calendar in here.iter().filter(|calendar| !got.iter().any(|got| got.id == calendar.id)) {
            let _turn = self.worker.turn(calendar.id).await;
            store.delete_calendar(calendar.id).await?;
        }
        for got in got {
            let content = CalendarContent::Shared { home: got.home, name: got.name.clone(), access: got.access() };
            if !here.iter().any(|calendar| calendar.id == got.id) {
                let color = colors::free(taken.iter().map(String::as_str)).to_owned();
                taken.push(color.clone());
                let details = CalendarDetails {
                    name: got.name,
                    description: String::new(),
                    color,
                    // Theirs can be one that this hub does not know yet.
                    icon: check_icon(got.icon).unwrap_or_default(),
                    people: vec![],
                    content,
                };
                store.add_calendar_as(got.id, check_calendar(details)?).await?;
                // It can have been here before.
                self.worker.start_over([got.id]);
                continue;
            }
            let _turn = self.worker.turn(got.id).await;
            while let Some(calendar) = store.calendar(got.id).await? {
                let mut details = calendar.details;
                if details.content == content {
                    break;
                }
                // Unless somebody here calls it something else.
                if matches!(&details.content, CalendarContent::Shared { name, .. } if details.name == *name) {
                    details.name.clone_from(&got.name);
                }
                details.content = content.clone();
                match store.change_calendar(got.id, calendar.version, details).await {
                    // Somebody changed its color in the meantime.
                    Err(CalendarError::Conflict) => {}
                    done => {
                        done?;
                        self.worker.start_over([got.id]);
                    }
                }
            }
        }
        self.worker.wake();
        Ok(())
    }

    /// What another home sees of one calendar. `viewer` is who shares it.
    async fn lent(&self, viewer: Viewer, calendar: Uuid, access: Access) -> Result<Shelf<'_>> {
        let mut shelf = self.shelf(viewer, true).await?;
        shelf.lend(calendar, access).await?;
        Ok(shelf)
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::calendar::{EventDetails, Participant, Repeat, When};
    use jiff::civil::date;

    use super::*;

    fn row(title: &str) -> Row {
        let day = date(2027, 5, 4);
        let mut row = Row::new(
            EventDetails {
                calendar: Uuid::nil(),
                title: title.into(),
                when: When::Days { first: day, last: day },
                repeat: None,
                location: "Clinic".into(),
                notes: "Blood test".into(),
                color: None,
                icon: None,
                busy: true,
                status: EventStatus::Tentative,
                reminders: vec![10],
                people: vec![Participant { person: Uuid::max(), reply: Default::default() }],
                guests: None,
                meeting: Some(Uuid::max()),
            },
            None,
        );
        row.uid = Some("7@clinic.example".into());
        row.file = Some("clinic-7.ics".into());
        row
    }

    fn item(event: Row, changed: Vec<Row>) -> Item {
        Item { name: event.file.clone().unwrap(), event, changed, seen_with: None }
    }

    /// Everything that another home could read out of an event.
    fn text(items: &[Item]) -> String {
        let rows = items.iter().flat_map(|item| std::iter::once(&item.event).chain(&item.changed));
        items.iter().map(|item| item.name.clone()).chain(rows.map(|row| serde_json::to_string(row).unwrap())).collect()
    }

    #[test]
    fn nobody_elsewhere_sees_who_is_part_of_something() {
        for access in [Access::Busy, Access::Read, Access::Edit] {
            let found = shown(item(row("Doctor"), vec![]), access);
            assert!(!text(&found).contains(&Uuid::max().to_string()), "{access:?}");
            assert!(found[0].event.reminders.is_empty());
        }
    }

    #[test]
    fn busy_says_nothing_else() {
        let found = shown(item(row("Doctor"), vec![]), Access::Busy);
        for word in ["Doctor", "Clinic", "clinic", "Blood", "tentative"] {
            assert!(!text(&found).contains(word), "{word}");
        }
        assert!(shown(item(Row { busy: false, ..row("Birthday") }, vec![]), Access::Busy).is_empty());
        assert!(shown(item(Row { status: EventStatus::Cancelled, ..row("Off") }, vec![]), Access::Busy).is_empty());
    }

    #[test]
    fn single_occurrences_can_keep_somebody_busy_or_not() {
        let series = Row { repeat: Some(Repeat::Rule { rule: "FREQ=WEEKLY".into() }), ..row("Football") };
        let (first, second) = (date(2027, 5, 11).at(0, 0, 0, 0), date(2027, 5, 18).at(0, 0, 0, 0));
        let one = |original, busy| Row { series_id: Some(series.id), original: Some(original), busy, ..row("Final") };
        let found = shown(item(series.clone(), vec![one(first, true), one(second, false)]), Access::Busy);
        assert_eq!((found.len(), found[0].changed.len()), (1, 1));
        assert_eq!(found[0].event.skipped, [second], "one that keeps nobody busy is not there");

        let free = Row { busy: false, ..series.clone() };
        let found = shown(item(free, vec![one(first, true), one(second, false)]), Access::Busy);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].event.series_id, found[0].event.original), (None, None));
    }
}
