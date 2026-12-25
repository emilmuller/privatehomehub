//! Calendars in accounts that people have at other services, such as iCloud.
//!
//! - [`caldav`] speaks with the service.
//! - [`book`] remembers each event as it was when both sides were last in line, and [`merge`] works out from that what
//!   changed on which side.
//! - [`sync`] keeps one calendar in line, and [`work`] decides when.
//!
//! Which calendar here belongs to which one there is part of the account in the safe, see [`Uses`]. A row in a database
//! cannot say so, or the AI of somebody else at home could point it at a calendar that is none of its business.
//!
//! What other homes share works the same way, see [`homes`](super::homes). There the hub remembers what belongs to what.

mod book;
mod caldav;
mod merge;
mod sync;
mod work;

use std::collections::BTreeMap;

use hub_accounts::{Account, Part, typed_name, typed_passwords};
use hub_protocol::{
    Audience,
    accounts::{BeginSignIn, FinishSignIn, NewAccount, Registration, SignIn, SignInPage},
    calendar::{
        AccountCalendars, AgendaRequest, Calendar, CalendarContent, CalendarDetails, ConnectCalendars, FoundCalendar,
        Occurrence, OutsideCalendar,
    },
    colors,
};
use jiff::{Timestamp, ToSpan, tz::TimeZone};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(crate) use work::Worker;

use crate::{
    CalendarError, Calendars, Result, Viewer, agenda, follow, invalid,
    store::{Change, Store},
};
use caldav::{Client, Found, Trouble};

/// The part of the hub this is, for [`Account::used_for`].
const PART: &str = "calendar";

/// Which calendars here belong to an account, by their ids.
type Uses = BTreeMap<Uuid, Use>;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Use {
    /// Where it is at the service.
    address: String,
    /// In whose database it is.
    audience: Audience,
}

/// A link, or an address on the way to one.
fn is_link(text: &str) -> bool {
    text.contains("://") || (text.contains('.') && text.contains('/')) || text.ends_with(".ics")
}

impl Calendars {
    /// Finds out what somebody typed or pasted to add a calendar.
    pub async fn find(&self, text: &str, zone: &TimeZone) -> Result<FoundCalendar> {
        let text = text.trim();
        if let Some(service) = self.accounts.service_of(text, Part::Calendars) {
            return Ok(FoundCalendar::Account { service, username: text.into() });
        }
        if !is_link(text) {
            return invalid("Paste a link to a calendar, or enter the email address of an account that has one");
        }
        let address = follow::tidy(text);
        let Some(found) = self.look(&address, &Default::default()).await? else {
            return invalid("There is no calendar at this address");
        };
        let name = found.file.name.clone().unwrap_or_default();
        let events = found.file.rows.iter().filter(|row| row.series_id.is_none()).count();
        Ok(FoundCalendar::Link { address, name, events, next: next_ones(found.file.rows, zone) })
    }

    /// The services that people can choose from.
    pub fn services(&self) -> Vec<hub_protocol::accounts::Service> {
        self.accounts.services(Part::Calendars)
    }

    /// Lets everybody sign in on the page of a service, now that the service knows this hub.
    pub fn register(&self, service: &str, registration: Option<&Registration>) -> Result<()> {
        let is_empty = |text: &str| text.trim().is_empty() || text.contains(char::is_whitespace);
        if registration.is_some_and(|new| is_empty(&new.id) || new.secret.as_deref().is_some_and(is_empty)) {
            return invalid("These aren't valid. A client ID and secret have no spaces");
        }
        Ok(self.accounts.register(service, registration)?)
    }

    pub fn begin_sign_in(&self, viewer: Viewer, wanted: &BeginSignIn) -> Result<SignInPage> {
        Ok(self.accounts.begin(viewer.user, Part::Calendars, wanted)?)
    }

    /// Somebody signed in on the page of a service.
    pub async fn finish_sign_in(&self, viewer: Viewer, finish: &FinishSignIn) -> Result<AccountCalendars> {
        let account = self.accounts.finish(viewer.user, finish).await?;
        let places = self.accounts.place_for_calendars(&account).into_iter().collect();
        let found = self.look_into(&account, &places).await.map_err(told)?;
        self.keep_account(viewer, account, places, found).await
    }

    /// Signs in to an account, or again to one that is here already.
    pub async fn add_account(&self, viewer: Viewer, new: NewAccount) -> Result<AccountCalendars> {
        let username = &typed_name(&new.username);
        let passwords = typed_passwords(&new.password);
        if username.is_empty() || passwords.is_empty() {
            return invalid("Enter a username and a password");
        }
        match self.accounts.service(&new.service, Part::Calendars).map(|service| service.sign_in) {
            Some(SignIn::Password { .. }) => {}
            Some(_) => return invalid("This provider doesn't allow signing in with a password"),
            None => return invalid("The hub doesn't support this provider"),
        }
        let places = hub_accounts::places_for_calendars(&new.service, new.address.as_deref(), username);
        if places.is_empty() {
            return invalid("Enter the CalDAV address of the calendar. You can find it on the provider's help pages");
        }
        let mut refused = None;
        for password in passwords {
            let account = Account::new(viewer.user, &new.service, username, &password);
            match self.look_into(&account, &places).await {
                Ok(found) => return self.keep_account(viewer, account, places, found).await,
                Err(trouble @ Trouble::SignIn(_)) => refused = Some(trouble),
                Err(other) => return Err(told(other)),
            }
        }
        Err(refused.map_or(CalendarError::NotFound, told))
    }

    async fn look_into(&self, account: &Account, places: &Places) -> std::result::Result<Vec<Found>, Trouble> {
        Client::Internet { internet: &self.internet, key: self.accounts.key(account).await? }.calendars(places).await
    }

    /// Keeps an account if there are calendars in it. If it is here already, this is a new way into it.
    async fn keep_account(
        &self,
        viewer: Viewer,
        mut account: Account,
        places: Places,
        found: Vec<Found>,
    ) -> Result<AccountCalendars> {
        let known = self.accounts.of(viewer.user)?.into_iter().find(|known| {
            (&known.service, &known.username) == (&account.service, &account.username)
                && known.used_for::<Places>(PLACES) == places
        });
        match known {
            Some(known) => {
                account = self.accounts.change(viewer.user, known.id, |known| {
                    known.sign_in_like(&account);
                    known.clone()
                })?;
                self.worker.start_over(account.used_for::<Uses>(PART).into_keys());
            }
            None => {
                account.use_for(PLACES, &places);
                self.accounts.add(&account)?;
            }
        }
        self.described(viewer, &account, Ok(found)).await
    }

    /// The accounts of a person, with what is in them right now.
    pub async fn accounts(&self, viewer: Viewer) -> Result<Vec<AccountCalendars>> {
        let mut accounts = self.accounts.of(viewer.user)?;
        // The others are for something else, such as mail.
        accounts.retain(|account| !account.used_for::<Places>(PLACES).is_empty());
        let looks = accounts.iter().map(async |account| {
            let found = self.calendars_in(account).await;
            self.described(viewer, account, found).await
        });
        futures::future::try_join_all(looks).await
    }

    /// What is in an account that is here already.
    async fn calendars_in(&self, account: &Account) -> std::result::Result<Vec<Found>, Trouble> {
        let places = account.used_for::<Places>(PLACES);
        match self.look_into(account, &places).await {
            // The next key may still work.
            Err(Trouble::SignIn(_)) if self.accounts.was_refused(account)? => {
                self.look_into(&self.accounts.get(account.user, account.id)?, &places).await
            }
            found => found,
        }
    }

    async fn described(
        &self,
        viewer: Viewer,
        account: &Account,
        found: std::result::Result<Vec<Found>, Trouble>,
    ) -> Result<AccountCalendars> {
        let uses: Uses = account.used_for(PART);
        let there = self.calendars(viewer).await?;
        let here = |address: &str| {
            let is_it = |(id, used): &(&Uuid, &Use)| {
                used.address == address && there.iter().any(|calendar| calendar.id == **id)
            };
            uses.iter().find(is_it).map(|(id, _)| *id)
        };
        let (found, problem) = match found {
            Ok(found) => (found, None),
            Err(trouble) => (vec![], Some(trouble.to_string())),
        };
        // One without a color gets one that this person sees nowhere else yet.
        let mut taken: Vec<String> = there.iter().map(|calendar| calendar.details.color.clone()).collect();
        taken.extend(found.iter().filter_map(|found| found.color.clone()));
        let mut free = || {
            let color = colors::free(taken.iter().map(String::as_str)).to_owned();
            taken.push(color.clone());
            color
        };
        let calendars = found.into_iter().map(|found| OutsideCalendar {
            calendar: here(&found.address),
            address: found.address,
            name: found.name,
            color: found.color.unwrap_or_else(&mut free),
            can_write: found.can_write,
        });
        Ok(AccountCalendars {
            account: self.accounts.about(account, Part::Calendars),
            calendars: calendars.collect(),
            problem,
        })
    }

    /// Connects calendars of an account. Their events arrive a moment later.
    pub async fn connect(&self, viewer: Viewer, account: Uuid, wanted: ConnectCalendars) -> Result<Vec<Calendar>> {
        let account = self.accounts.get(viewer.user, account)?;
        let found = self.calendars_in(&account).await.map_err(told)?;
        let described = self.described(viewer, &account, Ok(found)).await?;
        let stores = self.stores(viewer).await?;
        let store = stores.of(wanted.audience)?;
        let service = self.accounts.about(&account, Part::Calendars).service;
        let mut added = vec![];
        for found in described.calendars {
            if found.calendar.is_some() || !wanted.addresses.contains(&found.address) {
                continue;
            }
            let service =
                if service.id == hub_accounts::OTHER { host_of(&found.address) } else { service.name.clone() };
            let details = CalendarDetails {
                name: found.name,
                description: String::new(),
                color: found.color,
                icon: None,
                people: vec![viewer.person],
                content: CalendarContent::Connected { service, can_write: found.can_write },
            };
            let calendar = store.add_calendar(crate::check_calendar(details)?).await?;
            let used = Use { address: found.address, audience: wanted.audience };
            self.accounts.change(viewer.user, account.id, |account| {
                let mut uses: Uses = account.used_for(PART);
                uses.retain(|_, other| other.address != used.address);
                uses.insert(calendar.id, used);
                account.use_for(PART, &uses);
            })?;
            added.push(calendar);
        }
        self.worker.wake();
        Ok(added)
    }

    /// Lets go of an account. Its calendars disappear here, and nothing changes there.
    pub async fn remove_account(&self, viewer: Viewer, id: Uuid) -> Result<()> {
        let account = self.accounts.get(viewer.user, id)?;
        // First, so that nothing can take the end of a calendar for the end of its events.
        self.accounts.remove(viewer.user, id)?;
        self.accounts.give_back(&account).await;
        for (calendar, used) in account.used_for::<Uses>(PART) {
            let _turn = self.worker.turn(calendar).await;
            // Also in a circle that they are not in any more.
            let store = self.store_of(viewer.user, used.audience).await?;
            let is_connected =
                |calendar: &Calendar| matches!(calendar.details.content, CalendarContent::Connected { .. });
            if store.calendar(calendar).await?.as_ref().is_some_and(is_connected) {
                store.delete_calendar(calendar).await?;
            }
        }
        Ok(())
    }

    /// Forgets that a calendar here has another side, whoever connected it.
    pub(crate) async fn disconnect(&self, calendar: Uuid) -> Result<()> {
        let _turn = self.worker.turn(calendar).await;
        for account in self.accounts.all()? {
            if account.used_for::<Uses>(PART).contains_key(&calendar) {
                self.accounts.change(account.user, account.id, |account| {
                    let mut uses: Uses = account.used_for(PART);
                    uses.remove(&calendar);
                    account.use_for(PART, &uses);
                })?;
            }
        }
        Ok(())
    }

    /// Moves a calendar with everything in it to where these people can see it, and nobody else.
    pub async fn share(&self, viewer: Viewer, id: Uuid, audience: Audience) -> Result<Calendar> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.calendar(id).await?;
        if calendar.audience == audience {
            return Ok(calendar);
        }
        if let CalendarContent::Shared { .. } = calendar.details.content {
            return invalid("This calendar belongs to another home. They share it with everyone at home");
        }
        let _turn = self.worker.turn(id).await;
        let (from, to) = (stores.of(calendar.audience)?, stores.of(audience)?);
        let mut owner = None;
        if let CalendarContent::Connected { service, .. } = &calendar.details.content {
            let mine = self.accounts.of(viewer.user)?.into_iter();
            owner = mine
                .filter(|account| account.used_for::<Uses>(PART).contains_key(&id))
                .map(|account| account.id)
                .next();
            if owner.is_none() {
                return invalid(format!(
                    "Only the person who connected this calendar from {service} can choose who sees it"
                ));
            }
        }
        let rows = from.events_of(id).await?;
        let people: Vec<Uuid> = rows.iter().flat_map(|row| row.people.iter().map(|person| person.person)).collect();
        to.know_people(&self.family, &people).await?;
        let (events, changed): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.series_id.is_none());
        let rows = events.into_iter().chain(changed).map(Change::Add).collect();
        let mut details = calendar.details.clone();
        if calendar.audience == Audience::Private && details.people.is_empty() {
            // As long as only they could see it, nobody had to say so.
            details.people = vec![viewer.person];
        }
        let moved = to.add_calendar_as(id, details).await?;
        to.apply(rows).await?;
        to.remember_like(from, id).await?;
        if let Some(owner) = owner {
            self.accounts.change(viewer.user, owner, |account| {
                let mut uses: Uses = account.used_for(PART);
                if let Some(used) = uses.get_mut(&id) {
                    used.audience = audience;
                }
                account.use_for(PART, &uses);
            })?;
        }
        // Last: an interruption leaves it twice, but never loses it.
        from.delete_calendar(id).await?;
        Ok(moved)
    }

    async fn store_of(&self, user: Uuid, audience: Audience) -> Result<Store> {
        let home = match audience {
            Audience::Home => self.family.clone(),
            Audience::Private => self.private.open(user).await?.home,
            Audience::Circle(id) => self.private.open(id).await?.home,
        };
        Store::open(home, audience).await
    }
}

/// Where to look for the calendars of an account, also kept with it.
type Places = Vec<String>;
const PLACES: &str = "calendar places";

fn told(trouble: Trouble) -> CalendarError {
    CalendarError::Invalid(trouble.to_string())
}

pub(crate) fn host_of(address: &str) -> String {
    let host = address.split("://").nth(1).and_then(|rest| rest.split(['/', ':']).next()).unwrap_or(address);
    host.trim_start_matches("caldav.").trim_start_matches("dav.").to_owned()
}

/// A few of the events in a file that come next.
fn next_ones(rows: Vec<crate::store::Row>, zone: &TimeZone) -> Vec<Occurrence> {
    let today = zone.to_datetime(Timestamp::now()).date();
    let request = AgendaRequest {
        from: today,
        to: today.saturating_add(1.year()),
        time_zone: zone.iana_name().unwrap_or("UTC").into(),
        calendars: vec![],
    };
    // A look at it is nice to have. What is wrong with it shows soon enough.
    let mut next = agenda::of_rows(rows, &request).unwrap_or_default();
    next.truncate(4);
    next
}
