//! Keeps a calendar here and the one at the service in line. What somebody changes here is there a moment later, and
//! what changes there is fetched whenever somebody looks at the calendar, and every few minutes.

use std::collections::{HashMap, HashSet};

use hub_accounts::Account;
use hub_homes::Got;
use hub_protocol::calendar::CalendarContent;
use jiff::tz::TimeZone;
use uuid::Uuid;

use super::{
    book::{Group, Known, grouped, mark},
    caldav::{Client, Entry, Trouble, Written, address_there, new_address},
    merge::{Merged, Ways, merge},
};
use crate::{
    CalendarError, Calendars, Linked, ics,
    store::{Change, Row, Store},
};

/// Nobody deletes this many events on purpose at once and wants them gone everywhere.
const TOO_MANY: usize = 50;

/// How many events are saved at once, so that the first ones show up soon.
const TOGETHER: usize = 100;

/// How often both sides can surprise each other while one event is saved.
const TRIES: usize = 4;

#[derive(Debug, thiserror::Error)]
pub enum Failed {
    #[error(transparent)]
    There(#[from] Trouble),
    #[error(transparent)]
    Here(#[from] CalendarError),
}

type Result<T> = std::result::Result<T, Failed>;

/// One calendar on both sides.
struct Pair<'a> {
    client: Client<'a>,
    store: Store,
    linked: Linked,
    calendar: Uuid,
    /// Where it is at the service.
    address: &'a str,
    can_write: bool,
    zone: TimeZone,
    zone_name: String,
    known: HashMap<String, Known>,
    /// Whether everything has to be compared the next time.
    again: bool,
    /// Whether an event came that was not here before.
    has_new: bool,
}

impl Calendars {
    /// Brings changes from here to the service, and the other way around too with `look`.
    pub(super) async fn bring_together(
        &self,
        account: &Account,
        store: Store,
        calendar: Uuid,
        address: &str,
        look: bool,
    ) -> Result<()> {
        let Some(found) = store.calendar(calendar).await? else { return Ok(()) };
        if !matches!(found.details.content, CalendarContent::Connected { .. }) {
            return Ok(());
        }
        let can_write = found.details.content.can_change();
        let mut is_again = false;
        let (pair, went) = loop {
            // Another calendar of this account may just have got the next key.
            let account = self.accounts.get(account.user, account.id).map_err(CalendarError::from)?;
            let key = match self.accounts.key(&account).await {
                Ok(key) => key,
                Err(error) => {
                    let trouble = Trouble::from(error);
                    store.went(calendar, None, Some(&trouble)).await?;
                    return Err(trouble.into());
                }
            };
            let client = Client::Internet { internet: &self.internet, key };
            let mut pair =
                Pair::new(client, (store.clone(), self.linked.clone()), calendar, address, can_write).await?;
            let went = pair.run(look).await;
            // A key can end before its time. The next one may still work.
            let is_refused = matches!(went, Err(Failed::There(Trouble::SignIn(_))));
            if is_refused && !is_again && self.accounts.was_refused(&account).map_err(CalendarError::from)? {
                is_again = true;
                continue;
            }
            break (pair, went);
        };
        match &went {
            Ok(token) if look => pair.store.went(calendar, token.as_deref(), None).await?,
            Err(Failed::There(trouble)) => pair.store.went(calendar, None, Some(trouble)).await?,
            // Without a look, nobody knows whether the other side is there.
            Ok(_) | Err(Failed::Here(_)) => {}
        }
        // What somebody here changed is on the way at once, and that is no surprise to anybody.
        if look {
            let problem = match &went {
                Err(Failed::There(trouble)) => Some(trouble.to_string()),
                Ok(_) | Err(Failed::Here(_)) => None,
            };
            let reason = "The hub checks every few minutes, and when someone opens the calendar";
            self.say_synced(&pair.store, calendar, address, problem, reason).await?;
        }
        if pair.has_new {
            self.drop_copies(account.user, &pair.store, calendar).await?;
        }
        went.map(drop)
    }

    /// The same for a calendar that another home shares with this one.
    pub(super) async fn bring_home(&self, got: &Got, store: Store, look: bool) -> Result<()> {
        let Some(found) = store.calendar(got.id).await? else { return Ok(()) };
        if !matches!(found.details.content, CalendarContent::Shared { .. }) {
            return Ok(());
        }
        let client = Client::Home { homes: &self.homes, home: got.home, item: &got.item };
        let address = address_there(got.home, &got.item);
        let can_write = found.details.content.can_change();
        let mut pair = Pair::new(client, (store, self.linked.clone()), got.id, &address, can_write).await?;
        match pair.run(look).await {
            Ok(token) if look => pair.store.went(got.id, token.as_deref(), None).await?,
            Ok(_) => {}
            // They do not share it any more. The list of what they do is on its way.
            Err(Failed::There(Trouble::Gone)) => {}
            Err(why) => {
                if let Failed::There(trouble) = &why {
                    pair.store.went(got.id, None, Some(trouble)).await?;
                }
                return Err(why);
            }
        }
        Ok(())
    }
}

impl<'a> Pair<'a> {
    async fn new(
        client: Client<'a>,
        (store, linked): (Store, Linked),
        calendar: Uuid,
        address: &'a str,
        can_write: bool,
    ) -> Result<Self> {
        let zone = TimeZone::system();
        let known = store.known(calendar).await?.into_iter().map(|known| (known.address.clone(), known)).collect();
        Ok(Self {
            client,
            store,
            linked,
            calendar,
            address,
            can_write,
            zone_name: zone.iana_name().unwrap_or("UTC").to_owned(),
            zone,
            known,
            again: false,
            has_new: false,
        })
    }

    /// Everybody has reminders of their own for what another home shares, so nobody hears of those of the others.
    fn keeps_reminders(&self) -> bool {
        matches!(self.client, Client::Home { .. })
    }

    fn ways(&self, can_write: bool) -> Ways {
        Ways { can_write, keeps_reminders: self.keeps_reminders() }
    }

    /// Rows as the other side may see them.
    fn told(&self, rows: &[Row]) -> Vec<Row> {
        let mut rows = rows.to_vec();
        if self.keeps_reminders() {
            rows.iter_mut().for_each(|row| row.reminders.clear());
        }
        rows
    }

    async fn run(&mut self, look: bool) -> Result<Option<String>> {
        if self.can_write {
            self.tell().await?;
        }
        if !look {
            return Ok(None);
        }
        self.catch_up().await?;
        self.hear().await
    }

    /// Attaches what the files of events have that were here before the hub read that.
    async fn catch_up(&mut self) -> Result<()> {
        let old = self.known.values().filter(|known| !known.attached && !known.file.is_empty());
        let entry =
            |known: &Known| Entry { address: known.address.clone(), tag: known.tag.clone(), text: known.file.clone() };
        for some in chunks(old.map(entry).collect()) {
            self.take_in(some).await?;
        }
        Ok(())
    }

    async fn groups(&self) -> Result<HashMap<Uuid, Group>> {
        Ok(grouped(self.store.events_of(self.calendar).await?))
    }

    /// Tells the service what changed here.
    async fn tell(&mut self) -> Result<()> {
        let mut groups = self.groups().await?;
        let is_gone =
            |known: &&Known| !known.events.is_empty() && !known.events.iter().any(|event| groups.contains_key(event));
        let gone: Vec<Known> = self.known.values().filter(is_gone).cloned().collect();
        if gone.len() > TOO_MANY && gone.len() * 2 > self.known.len() {
            tracing::warn!("Most events of a connected calendar are gone here. They come back from the service");
            let addresses: Vec<String> = gone.into_iter().map(|known| known.address).collect();
            self.store.forget(self.calendar, &addresses).await?;
            self.known.retain(|address, _| !addresses.contains(address));
            self.again = true;
        } else {
            for known in gone {
                self.delete(known).await?;
            }
        }
        let changed: Vec<Known> = self
            .known
            .values()
            .filter(|known| !known.events.is_empty() && mark(rows_of(known, &groups)) != known.mark)
            .cloned()
            .collect();
        for known in changed {
            let rows: Vec<Row> = rows_of(&known, &groups).cloned().collect();
            if let Err(error) = self.change(known, rows).await {
                self.bear(error)?;
            }
        }
        // Some may have been in a list with others until now.
        let known: HashSet<Uuid> = self.known.values().flat_map(|known| known.events.iter().copied()).collect();
        groups = self.groups().await?;
        for (id, group) in groups {
            if !known.contains(&id) {
                if let Err(error) = self.add(group).await {
                    self.bear(error)?;
                }
            }
        }
        Ok(())
    }

    /// Somebody changed the same event in this very moment. The next round is about to begin anyway.
    fn bear(&self, error: Failed) -> Result<()> {
        match error {
            Failed::Here(CalendarError::Conflict) => Ok(()),
            other => Err(other),
        }
    }

    async fn delete(&mut self, known: Known) -> Result<()> {
        // It may never have got there.
        if !known.file.is_empty() {
            match self.client.delete(&known.address, known.tag.as_deref()).await {
                Ok(Written::Done(_)) => {}
                Ok(Written::TooLate) => {
                    // What is new there counts more than that it is gone here, see `merge`.
                    let entries = self.client.fetch(self.address, std::slice::from_ref(&known.address)).await?;
                    let Some(entry) = entries.first() else { return self.forget(&known.address).await };
                    let news = merge(
                        self.calendar,
                        Some(&known),
                        &[],
                        (&entry.address, entry.tag.as_deref(), &entry.text),
                        &self.zone_name,
                        self.ways(true),
                    )?;
                    if news.changes.is_empty() {
                        self.client.delete(&known.address, entry.tag.as_deref()).await?;
                    } else {
                        return self.follow(vec![news]).await;
                    }
                }
                Err(Trouble::Refused(why)) => {
                    tracing::warn!("An event cannot be deleted at the service, so it comes back: {why}");
                    let entries = self.client.fetch(self.address, std::slice::from_ref(&known.address)).await?;
                    self.forget(&known.address).await?;
                    return self.take_in(entries).await;
                }
                Err(trouble) => return Err(trouble.into()),
            }
        }
        self.forget(&known.address).await
    }

    /// Changes an event at the service. If somebody else was faster, both changes come together first.
    async fn change(&mut self, mut known: Known, mut rows: Vec<Row>) -> Result<()> {
        for _ in 0..TRIES {
            if known.file.is_empty() {
                // The service did not want it the way it was. Perhaps it does now.
                self.forget(&known.address).await?;
                let Some(group) = grouped(rows).into_values().next() else { return Ok(()) };
                return self.add(group).await;
            }
            let told = self.told(&rows);
            let revised = ics::revise(&known.file, &known.events, &told, &self.zone_name, &self.zone)?;
            let is_left = |row: &&Row| revised.events.contains(&row.series_id.unwrap_or(row.id));
            let next = Known {
                events: revised.events.clone(),
                mark: mark(rows.iter().filter(is_left)),
                problem: None,
                ..known.clone()
            };
            let Some(text) = revised.text else { return self.save(vec![], vec![next]).await };
            match self.client.put(&known.address, known.tag.as_deref(), &text).await {
                Ok(Written::Done(tag)) => {
                    // The others get files of their own, and cannot share the name of this one.
                    let alone = rows.iter().filter(|row| revised.alone.contains(&row.id));
                    let alone = alone.map(|row| Change::Update(Row { uid: None, ..row.clone() })).collect();
                    self.save(alone, vec![Known { tag, file: text, ..next }]).await?;
                    return self.see(&known.address).await;
                }
                Ok(Written::TooLate) => {}
                Err(Trouble::Gone) => {
                    // Somebody deleted it there while it was changed here. The change shows that it is still wanted.
                    self.forget(&known.address).await?;
                    known.file.clear();
                    continue;
                }
                Err(Trouble::Refused(why)) => {
                    let next = Known { mark: mark(&rows), problem: Some(why), ..known };
                    return self.save(vec![], vec![next]).await;
                }
                Err(trouble) => return Err(trouble.into()),
            }
            let entries = self.client.fetch(self.address, std::slice::from_ref(&known.address)).await?;
            let Some(entry) = entries.into_iter().next() else {
                self.forget(&known.address).await?;
                known.file.clear();
                continue;
            };
            let place = (entry.address.as_str(), entry.tag.as_deref(), entry.text.as_str());
            let merged = merge(self.calendar, Some(&known), &rows, place, &self.zone_name, self.ways(true))?;
            known = merged.known.clone();
            self.follow(vec![merged]).await?;
            let groups = self.groups().await?;
            rows = rows_of(&known, &groups).cloned().collect();
            if rows.is_empty() || mark(&rows) == known.mark {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Puts a new event into the calendar at the service.
    async fn add(&mut self, group: Group) -> Result<()> {
        let id = group.event.id;
        let name = ics::uid(&group.event);
        let is_plain = name.len() < 100 && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.@".contains(c));
        let address = new_address(self.address, if is_plain { name } else { id.to_string() }.as_str());
        let rows: Vec<Row> = group.rows().cloned().collect();
        let text = ics::write("", &self.told(&rows), &self.zone)?;
        let mut known = Known {
            address,
            tag: None,
            file: text,
            events: vec![id],
            mark: mark(&rows),
            problem: None,
            attached: true,
        };
        match self.client.put(&known.address, None, &known.file).await {
            Ok(Written::Done(tag)) => {
                known.tag = tag;
                let address = known.address.clone();
                self.save(vec![], vec![known]).await?;
                self.see(&address).await
            }
            // It got there before, but the hub never heard that it did.
            Ok(Written::TooLate) => {
                let entries = self.client.fetch(self.address, std::slice::from_ref(&known.address)).await?;
                let Some(entry) = entries.into_iter().next() else { return Ok(()) };
                known = Known { tag: entry.tag, file: entry.text, mark: String::new(), ..known };
                self.save(vec![], vec![known]).await
            }
            Err(Trouble::Refused(why)) => {
                known.file.clear();
                known.problem = Some(why);
                self.save(vec![], vec![known]).await
            }
            Err(trouble) => Err(trouble.into()),
        }
    }

    /// Looks at an event that was just saved, if the service did something of its own to it.
    async fn see(&mut self, address: &str) -> Result<()> {
        if self.known.get(address).is_none_or(|known| known.tag.is_some()) {
            return Ok(());
        }
        let entries = self.client.fetch(self.address, &[address.to_owned()]).await?;
        self.take_in(entries).await
    }

    /// Fetches what is new at the service. Returns what it wants to be asked next time.
    async fn hear(&mut self) -> Result<Option<String>> {
        let token = self.store.token(self.calendar).await?;
        let token = token.filter(|_| !std::mem::take(&mut self.again));
        let seen = self.known.values().filter(|known| !known.file.is_empty());
        let seen = seen.map(|known| (known.address.clone(), known.tag.clone())).collect();
        let news = self.client.news(self.address, token.as_deref(), &seen).await?;
        for some in chunks(news.found) {
            self.take_in(some).await?;
        }
        if !news.gone.is_empty() {
            let groups = self.groups().await?;
            for address in news.gone {
                let Some(known) = self.known.get(&address) else { continue };
                // If it was changed here meanwhile, it stays and goes back there.
                let rows: Vec<&Row> = rows_of(known, &groups).collect();
                let is_same = !self.can_write || mark(rows.iter().copied()) == known.mark;
                let gone = known.events.iter().filter(|id| is_same && groups.contains_key(id));
                let gone = gone.map(|id| Change::Delete(*id)).collect();
                self.save(gone, vec![]).await?;
                self.forget(&address).await?;
            }
        }
        // What had to wait shows up again as long as the last time is the one from before.
        Ok(news.token.filter(|_| !self.again))
    }

    async fn take_in(&mut self, entries: Vec<Entry>) -> Result<()> {
        let groups = self.groups().await?;
        // Some services move new events to an address of their own.
        let mut names: HashMap<String, String> = HashMap::new();
        for known in self.known.values() {
            for group in known.events.iter().filter_map(|id| groups.get(id)) {
                names.insert(ics::uid(&group.event), known.address.clone());
            }
        }
        let (mut all, mut moved) = (vec![], vec![]);
        for entry in entries {
            let mut known = self.known.get(&entry.address).cloned();
            if known.is_none() {
                let name = Some(&entry.text).filter(|_| !names.is_empty()).and_then(|text| ics::name_in(text));
                known = name.and_then(|name| self.known.get(names.get(&name)?)).cloned();
                moved.extend(known.iter().map(|known| known.address.clone()));
            }
            self.has_new |= known.is_none();
            let rows: Vec<Row> = known.iter().flat_map(|known| rows_of(known, &groups)).cloned().collect();
            let place = (entry.address.as_str(), entry.tag.as_deref(), entry.text.as_str());
            let ways = self.ways(self.can_write);
            match merge(self.calendar, known.as_ref(), &rows, place, &self.zone_name, ways) {
                Ok(merged) => all.push(merged),
                // One that nobody can read must not keep the others away. It is left alone until it changes.
                Err(error) => {
                    tracing::warn!("An event of a connected calendar cannot be read: {error}");
                    let known = Known {
                        address: entry.address,
                        tag: entry.tag,
                        file: entry.text,
                        events: known.map(|known| known.events).unwrap_or_default(),
                        mark: mark(&rows),
                        problem: None,
                        attached: true,
                    };
                    all.push(Merged { changes: vec![], attached: vec![], known });
                }
            }
        }
        for address in moved {
            self.forget(&address).await?;
        }
        match self.follow(all.clone()).await {
            Err(Failed::Here(_)) => {}
            other => return other,
        }
        // Something in between changed or does not fit. The others still do.
        for one in all {
            if let Err(error) = self.follow(vec![one]).await {
                tracing::debug!("An event of a connected calendar has to wait for the next time: {error}");
                self.again = true;
            }
        }
        Ok(())
    }

    /// Saves what came from the service.
    async fn follow(&mut self, all: Vec<Merged>) -> Result<()> {
        let (mut changes, mut attached, mut known) = (vec![], vec![], vec![]);
        for one in all {
            changes.extend(one.changes);
            attached.extend(one.attached);
            known.push(one.known);
        }
        // An occurrence that is different from now on has what all others have before it gets its own.
        self.linked.come_along(&changes).await?;
        self.linked.follow(&attached).await?;
        self.save(changes, known).await
    }

    async fn save(&mut self, changes: Vec<Change>, known: Vec<Known>) -> Result<()> {
        self.store.bring_in_line(self.calendar, &changes, &known.iter().collect::<Vec<_>>()).await?;
        self.known.extend(known.into_iter().map(|known| (known.address.clone(), known)));
        Ok(())
    }

    async fn forget(&mut self, address: &str) -> Result<()> {
        self.known.remove(address);
        Ok(self.store.forget(self.calendar, &[address.to_owned()]).await?)
    }
}

fn rows_of<'a>(known: &Known, groups: &'a HashMap<Uuid, Group>) -> impl Iterator<Item = &'a Row> {
    let events: Vec<&Group> = known.events.iter().filter_map(|id| groups.get(id)).collect();
    events.into_iter().flat_map(Group::rows)
}

fn chunks(mut entries: Vec<Entry>) -> Vec<Vec<Entry>> {
    let mut all = vec![];
    while !entries.is_empty() {
        let rest = entries.split_off(entries.len().min(TOGETHER));
        all.push(std::mem::replace(&mut entries, rest));
    }
    all
}
