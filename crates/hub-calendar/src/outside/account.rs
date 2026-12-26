//! Getting into the calendars of an account, and letting go of them.

use hub_accounts::{Account, Answer, Kept, Knows, OTHER, PartOfHub, Refused, Who};
use hub_protocol::{
    accounts::{Part, PartInUse, PartState, Places as Said},
    calendar::{Calendar, CalendarContent},
};
use jiff::{SignedDuration, Timestamp};

use super::{PART, Uses, caldav::Trouble, host_of};
use crate::{CalendarError, Calendars};

/// Where to look for the calendars of an account, also kept with it.
pub type Places = Vec<String>;
pub const PLACES: &str = "calendar places";

type Result<T, E = hub_accounts::Error> = std::result::Result<T, E>;

fn here(error: CalendarError) -> hub_accounts::Error {
    match error {
        CalendarError::Account(error) => error,
        error => hub_accounts::Error::Here(error.to_string()),
    }
}

/// Whether an account is there for its calendars, and not only for something else, such as mail.
pub fn is_in(account: &Account) -> bool {
    !account.used_for::<Places>(PLACES).is_empty()
}

impl PartOfHub for Calendars {
    fn part(&self) -> Part {
        Part::Calendars
    }

    fn is_in(&self, account: &Account) -> bool {
        is_in(account)
    }

    fn finds<'a>(&'a self, username: &'a str) -> Answer<'a, Knows> {
        // An email address says where to look, and somebody has to be let in before anybody can know more.
        let knows = if username.contains('@') { Knows::Place } else { Knows::Nothing };
        Box::pin(async { knows })
    }

    fn try_in<'a>(&'a self, account: &'a Account, said: &'a Said) -> Answer<'a, Result<Kept, Refused>> {
        Box::pin(async move {
            let before = Some(account.used_for::<Places>(PLACES));
            let before = before.filter(|places| account.service == OTHER && !places.is_empty());
            // Somebody has to say something else if there is nothing at a place where nobody has been yet.
            let is_new = account.service == OTHER && (said.calendars.is_some() || before.is_none());
            let places = match (&said.calendars, before) {
                (None, Some(before)) => before,
                (said, _) => self.accounts.places_for_calendars(account, said.as_deref()),
            };
            if places.is_empty() {
                return Err(Refused::Place(
                    "Enter the CalDAV address of the calendar. You can find it on the provider's help pages".into(),
                ));
            }
            let name = self.accounts.service_with(account).name;
            match self.look_into(account, &places).await {
                Ok(_) => Ok(Kept::new(PLACES, &places)),
                Err(Trouble::SignIn(_)) if account.has_password() => Err(Refused::SignIn(match &*account.service {
                    OTHER => "The provider didn't accept this username and password. If you use two-factor \
                              authentication there, you need an app password"
                        .into(),
                    _ => format!("{name} didn't accept this app password for your calendars"),
                })),
                Err(Trouble::SignIn(why)) => Err(Refused::SignIn(why)),
                Err(trouble) if is_new => Err(Refused::Place(match said.calendars {
                    Some(_) => format!("{trouble}. Check the CalDAV address on the provider's help pages"),
                    None => {
                        "The hub found no calendar server for this account. Enter its CalDAV address, which you can \
                             find on the provider's help pages"
                            .into()
                    }
                })),
                Err(Trouble::Later(why)) => Err(Refused::Later(format!("Couldn't open your calendars. {why}"))),
                Err(_) => Err(Refused::Later(format!("{name} didn't give the hub access to your calendars"))),
            }
        })
    }

    fn begin<'a>(&'a self, _: Who, account: &'a Account) -> Answer<'a, Result<()>> {
        self.worker.start_over(account.used_for::<Uses>(PART).into_keys());
        Box::pin(async { Ok(()) })
    }

    fn leave(&self, account: &mut Account) {
        account.use_no_more_for(PLACES);
        account.use_no_more_for(PART);
    }

    fn end<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<()>> {
        Box::pin(async move {
            for (calendar, used) in account.used_for::<Uses>(PART) {
                let _turn = self.worker.turn(calendar).await;
                // Also in a circle that they are not in any more.
                let store = self.store_of(who.user, used.audience).await.map_err(here)?;
                let is_connected =
                    |calendar: &Calendar| matches!(calendar.details.content, CalendarContent::Connected { .. });
                if store.calendar(calendar).await.map_err(here)?.as_ref().is_some_and(is_connected) {
                    store.delete_calendar(calendar).await.map_err(here)?;
                }
            }
            Ok(())
        })
    }

    fn goes<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<PartInUse>> {
        Box::pin(async move {
            let uses = account.used_for::<Uses>(PART);
            let mut servers: Vec<_> = match uses.is_empty() {
                true => account.used_for::<Places>(PLACES).first().map(|place| host_of(place)).into_iter().collect(),
                false => uses.values().map(|used| host_of(&used.address)).collect(),
            };
            servers.sort();
            servers.dedup();
            let (mut names, mut state) = (vec![], PartState::Current { synced: None });
            for (id, used) in uses {
                let store = self.store_of(who.user, used.audience).await.map_err(here)?;
                let Some(calendar) = store.calendar(id).await.map_err(here)? else { continue };
                names.push(calendar.details.name);
                let now = match self.worker.last_look(id) {
                    Some(Ok(looked)) => {
                        let ago = SignedDuration::try_from(looked.elapsed()).unwrap_or_default();
                        PartState::Current { synced: Some(Timestamp::now() - ago) }
                    }
                    Some(Err(Trouble::SignIn(reason))) => PartState::SignIn { reason },
                    Some(Err(trouble)) => PartState::Trouble { reason: trouble.to_string() },
                    None => PartState::Syncing { done: 0, all: 0 },
                };
                state = worse(state, now);
            }
            names.sort();
            Ok(PartInUse { part: Part::Calendars, servers, names, state })
        })
    }
}

/// What somebody should hear of first, and of two looks the one that is longer ago.
fn worse(one: PartState, other: PartState) -> PartState {
    let weight = |state: &PartState| match state {
        PartState::SignIn { .. } => 3,
        PartState::Trouble { .. } => 2,
        PartState::Syncing { .. } => 1,
        PartState::Current { .. } => 0,
    };
    match (&one, &other) {
        (PartState::Current { synced: Some(first) }, PartState::Current { synced: Some(second) }) => {
            PartState::Current { synced: Some(*first.min(second)) }
        }
        (PartState::Current { synced: None }, PartState::Current { .. }) => other,
        _ if weight(&other) > weight(&one) => other,
        _ => one,
    }
}
