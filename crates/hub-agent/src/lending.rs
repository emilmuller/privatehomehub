//! Computers that others at home may use too.
//!
//! Whoever has a computer says for whom else the AI may work there: for nobody, a group, or everyone at home. The app on it
//! opens a line for each of them, which leads to the [`Account`] of whoever uses it, and does what comes in a space that
//! belongs to them. So their AI finds that computer among their own, and never gets to anything of its owner.
//!
//! Whether they may is asked again whenever something comes on such a line. When it changes, the lines of those who may
//! not any more end at once, and with them everything that runs there for them.
//!
//! The answers are in a file of their own and not in a database that an AI can change.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
    sync::Arc,
};

use hub_home::{Circles, Entry};
use hub_live::Changed;
use hub_protocol::{
    Audience, Device,
    accounts::ACCOUNTS,
    ai::{
        AiEvent, Conversation, ConversationState,
        computers::{ComputerEvent, KnownComputer, UsedNow},
    },
};
use hub_safe::write_file;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::{
    Agents,
    account::{Account, WorksFor},
    books::word,
    computers::NotDone,
};

pub struct Lending {
    /// Next to the settings.
    file: PathBuf,
    all: Mutex<Vec<Open>>,
    /// Kept in memory, because every call asks.
    circles: Circles,
    /// In which conversations something goes on, and on which computers.
    working: Mutex<BTreeSet<(Uuid, Uuid)>>,
    used: broadcast::Sender<Used>,
}

/// Something begins or ends on a computer for somebody who doesn't own it.
#[derive(Debug, Clone, Copy)]
struct Used {
    lent: Lent,
    by: Uuid,
    begins: bool,
}

/// A computer that is open to more people than its owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Open {
    /// The account of the owner, and the person they are.
    user: Uuid,
    person: Uuid,
    /// Stays the same when the owner signs in again there, and counts for the app and the helper. See [`machine`].
    machine: String,
    /// All of the owner's devices on it.
    devices: BTreeSet<Uuid>,
    to: Audience,
}

/// A computer of somebody else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lent {
    pub device: Uuid,
    /// The account of the owner, and the person they are.
    pub user: Uuid,
    pub person: Uuid,
    pub to: Audience,
}

/// Which computer a device is on. One that doesn't say is a computer of its own.
pub fn machine(device: Uuid, said: &str) -> String {
    if said.is_empty() { device.to_string() } else { said.into() }
}

impl Lending {
    pub fn open(file: PathBuf, circles: Circles) -> Self {
        let all = match std::fs::read(&file) {
            Ok(json) => serde_json::from_slice(&json).unwrap_or_else(|error| {
                tracing::error!("{} is damaged, so every computer is only for its owner: {error}", file.display());
                Vec::new()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                tracing::error!("Cannot read who may use which computer: {error}");
                Vec::new()
            }
        };
        Self { file, all: Mutex::new(all), circles, working: Mutex::default(), used: broadcast::channel(64).0 }
    }

    /// From now on, these people may use a computer and nobody else besides its owner. `devices` are the owner's devices on
    /// it.
    pub fn lend(
        &self,
        (user, person): (Uuid, Uuid),
        machine: String,
        devices: BTreeSet<Uuid>,
        to: Audience,
    ) -> io::Result<()> {
        self.change(|all| {
            all.retain(|open| (open.user, &open.machine) != (user, &machine));
            if to != Audience::Private {
                all.push(Open { user, person, machine, devices, to });
            }
        })
    }

    /// A device of this account is on this computer. It may be open to others already.
    pub fn is_on(&self, user: Uuid, device: Uuid, machine: &str) -> io::Result<()> {
        self.change(|all| {
            for open in all.iter_mut().filter(|open| open.user == user) {
                match open.machine == machine {
                    true => open.devices.insert(device),
                    false => open.devices.remove(&device),
                };
            }
        })
    }

    /// This account is gone for good.
    pub fn forget(&self, user: Uuid) -> io::Result<()> {
        self.change(|all| all.retain(|open| open.user != user))
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Open>)) -> io::Result<()> {
        let mut all = self.all.lock();
        let mut new = all.clone();
        change(&mut new);
        if new != *all {
            write_file(&self.file, &serde_json::to_vec_pretty(&new)?)?;
            *all = new;
        }
        Ok(())
    }

    /// Who may use this one besides its owner.
    pub fn open_to(&self, user: Uuid, device: Uuid) -> Audience {
        let all = self.all.lock();
        let open = all.iter().find(|open| open.user == user && open.devices.contains(&device));
        open.filter(|open| self.is_there(open)).map_or(Audience::Private, |open| open.to)
    }

    /// Those of these accounts who may use it besides its owner. Says which people they are.
    fn users(&self, user: Uuid, device: Uuid, everybody: &[(Uuid, Uuid)]) -> Vec<Uuid> {
        let all = self.all.lock();
        let Some(open) = all.iter().find(|open| open.user == user && open.devices.contains(&device)) else {
            return Vec::new();
        };
        // The computer of somebody who has no account any more works for nobody.
        if !everybody.contains(&(open.user, open.person)) {
            return Vec::new();
        }
        let mut users: Vec<_> = everybody.iter().map(|(_, person)| *person).collect();
        users.retain(|person| self.may_use(open, *person));
        users.sort();
        users
    }

    /// The computers of others that this person may use.
    pub fn lent_to(&self, person: Uuid) -> Vec<Lent> {
        let all = self.all.lock();
        let open = all.iter().filter(|open| self.may_use(open, person));
        let lent = |open: &Open| {
            let Open { user, person, to, .. } = *open;
            open.devices.iter().map(move |device| Lent { device: *device, user, person, to }).collect::<Vec<_>>()
        };
        open.flat_map(lent).collect()
    }

    /// Whose computer this is, if this person may use it and it is not theirs.
    pub fn lender(&self, person: Uuid, device: Uuid) -> Option<Lent> {
        self.lent_to(person).into_iter().find(|lent| lent.device == device)
    }

    fn may_use(&self, open: &Open, person: Uuid) -> bool {
        person != open.person
            && match open.to {
                Audience::Home => true,
                Audience::Private => false,
                // Whoever has left a group has nothing to do with it any more, and neither has their computer.
                Audience::Circle(id) => {
                    self.circles.for_person(id, open.person).is_some_and(|circle| circle.people.contains(&person))
                }
            }
    }

    /// Whether there still is a group that a computer is open to, and its owner is in it.
    fn is_there(&self, open: &Open) -> bool {
        !matches!(open.to, Audience::Circle(id) if self.circles.for_person(id, open.person).is_none())
    }
}

/// A computer that the AI of somebody can work on.
pub struct Reachable {
    pub device: Device,
    pub lent: Option<Lent>,
}

fn own(devices: impl IntoIterator<Item = Device>) -> impl Iterator<Item = Reachable> {
    devices.into_iter().map(|device| Reachable { device, lent: None })
}

impl Account {
    /// The hub itself, the computers of this person, and those of others that they may use. No two have the same name.
    pub async fn reachable(&self) -> anyhow::Result<Vec<Reachable>> {
        let WorksFor::Person { user, person } = self.works_for else { return Ok(own(self.the_hub()).collect()) };
        let mut all: Vec<_> = own((self.hub.devices)(user).await?).chain(own(self.the_hub())).collect();
        let mut lent = BTreeMap::<Uuid, Vec<Lent>>::new();
        for one in self.hub.lending.lent_to(person) {
            lent.entry(one.user).or_default().push(one);
        }
        for (owner, lent) in lent {
            for device in (self.hub.devices)(owner).await? {
                let lent = lent.iter().find(|lent| lent.device == device.id).copied();
                all.extend(lent.map(|lent| Reachable { device, lent: Some(lent) }));
            }
        }
        let names: Vec<_> = all.iter().map(|one| one.device.name.to_lowercase()).collect();
        for one in &mut all {
            let Some(lent) = one.lent else { continue };
            let name = one.device.name.to_lowercase();
            if names.iter().filter(|other| **other == name).count() > 1 {
                one.device.name = format!("{} ({})", one.device.name, self.name_of(lent.person).await?);
            }
        }
        Ok(all)
    }

    pub async fn name_of(&self, person: Uuid) -> anyhow::Result<String> {
        let person = self.hub.home.home.person(person).await?;
        Ok(person.map_or_else(|| "someone at home".into(), |person| person.name))
    }

    /// Whose computer this is, if it is somebody else's that this person may use.
    pub fn lender(&self, device: Uuid) -> Option<Lent> {
        let WorksFor::Person { person, .. } = self.works_for else { return None };
        self.hub.lending.lender(person, device)
    }

    /// Says to the computers of this person who may use them now, and hangs up those of others that this person may not use
    /// any more. `everybody` are all accounts with the people they belong to.
    pub(crate) fn lending_changed(self: &Arc<Self>, everybody: &[(Uuid, Uuid)]) {
        let WorksFor::Person { user, person } = self.works_for else { return };
        let lent: BTreeSet<Uuid> = match everybody.contains(&(user, person)) {
            true => self.hub.lending.lent_to(person).into_iter().map(|lent| lent.device).collect(),
            false => BTreeSet::new(),
        };
        self.hang_up(|device| !lent.contains(&device));
        self.tell_owned(|device| {
            let people = self.hub.lending.users(user, device, everybody);
            ComputerEvent::OpenTo { people }
        });
        let was = std::mem::replace(&mut *self.computers.lent.lock(), lent.clone());
        if was != lent {
            self.emit(AiEvent::ComputersChanged);
        }
    }

    /// Where something goes on for this person right now, and in which conversation.
    async fn at_work(&self) -> sqlx::Result<Vec<(Uuid, Conversation)>> {
        let working: Vec<Uuid> = sqlx::query_scalar("select id from conversations where state = $1 order by id")
            .bind(word(ConversationState::Working))
            .fetch_all(&self.books.pool)
            .await?;
        let mut all = Vec::new();
        for id in working {
            let Some(talk) = self.books.talk(id).await? else { continue };
            all.extend(talk.shown.places().map(|place| (place.device_id, talk.shown.clone())));
        }
        // What runs in the background goes on after the AI has answered.
        for (device, id) in self.where_commands_run() {
            if !all.iter().any(|(there, talk)| (*there, talk.id) == (device, id)) {
                all.extend(self.books.talk(id).await?.map(|talk| (device, talk.shown)));
            }
        }
        Ok(all)
    }

    /// Whether something goes on in this conversation. If one of its computers is somebody else's, they can see when that
    /// begins and ends.
    pub(crate) fn is_used(&self, talk: &Conversation) {
        let begins = talk.state == ConversationState::Working;
        for place in talk.places() {
            let (here, mut working) = ((talk.id, place.device_id), self.hub.lending.working.lock());
            let is_news = if begins { working.insert(here) } else { working.remove(&here) };
            drop(working);
            if is_news {
                self.uses(place.device_id, begins);
            }
        }
    }

    pub(crate) fn uses(&self, device: Uuid, begins: bool) {
        let WorksFor::Person { person, .. } = self.works_for else { return };
        if let Some(lent) = self.lender(device) {
            let _ = self.hub.lending.used.send(Used { lent, by: person, begins });
        }
    }
}

impl Agents {
    /// Keeps up with who has an account and who is in which group, because that decides who may use a computer.
    pub(crate) fn follow_lending(&self) {
        let (mut news, mut used) = (self.0.shared.live.listen_for_all(), self.0.shared.lending.used.subscribe());
        let hub = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            loop {
                let used = tokio::select! {
                    changed = news.next() => match changed {
                        Some(Changed::Everything) => None,
                        Some(Changed::Topics(topics)) if topics.iter().any(|topic| **topic == *ACCOUNTS) => None,
                        Some(Changed::Topics(_)) => continue,
                        // The hub is about to stop.
                        None => return,
                    },
                    used = used.recv() => match used {
                        Ok(used) => Some(used),
                        Err(_) => continue,
                    },
                };
                let Some(hub) = hub.upgrade() else { return };
                let agents = Agents(hub);
                match used {
                    Some(used) => agents.is_used(used).await,
                    None => agents.lending_changed().await,
                }
            }
        });
    }

    /// Lets the owner of a computer know that somebody else uses it.
    async fn is_used(&self, Used { lent, by, begins }: Used) {
        let opened = self.0.accounts.lock().get(&lent.user).and_then(|cell| cell.get().cloned());
        if let Some(owner) = opened {
            owner.emit(AiEvent::ComputersChanged);
        }
        if begins && let Err(error) = self.write_down_use(lent, by).await {
            tracing::warn!("The owner of a computer cannot read who used it: {error:#}");
        }
    }

    async fn write_down_use(&self, lent: Lent, by: Uuid) -> anyhow::Result<()> {
        let shared = &self.0.shared;
        let who = shared.home.home.person(by).await?.map_or_else(|| "Someone at home".into(), |person| person.name);
        let known = (shared.devices)(lent.user).await?.into_iter().find(|known| known.id == lent.device);
        let Some(Device { name, .. }) = known else { return Ok(()) };
        let entry = Entry::hub(format!("computer:{}:{by}", lent.device), format!("{who} used “{name}”"));
        let why = format!("You share this computer. The assistant works there for {who}, in a separate space");
        shared.journal.add(Some(lent.user), entry.because(why).routine());
        Ok(())
    }

    /// Lets every computer that is on know for whom it works from now on.
    pub(crate) async fn lending_changed(&self) {
        match (self.0.shared.owners)().await {
            Ok(everybody) => self.opened().iter().for_each(|account| account.lending_changed(&everybody)),
            // Nothing goes on without knowing who may.
            Err(error) => {
                tracing::error!(
                    "Nobody knows who has an account, so everybody only uses their own computers: {error:#}"
                );
                self.opened().iter().for_each(|account| account.hang_up(|_| true));
            }
        }
    }

    /// The account of somebody who may use this computer of `owner`. `None` if they may not.
    pub(crate) async fn user_of_computer(
        &self,
        owner: Uuid,
        device: Uuid,
        person: Uuid,
    ) -> anyhow::Result<Option<Arc<Account>>> {
        let shared = &self.0.shared;
        if shared.lending.lender(person, device).is_none_or(|lent| lent.user != owner) {
            return Ok(None);
        }
        let everybody = (shared.owners)().await?;
        if !everybody.iter().any(|(user, _)| *user == owner) {
            return Ok(None);
        }
        match everybody.into_iter().find(|(_, one)| *one == person) {
            Some((user, person)) => Ok(Some(self.account(user, person).await?)),
            None => Ok(None),
        }
    }

    /// Lets others use a computer of this account, or stops that. Whoever wants that has to be `here`, on that computer, or
    /// it has to be one that can be used from the owner's other devices.
    pub(crate) async fn lend(&self, owner: &Account, device: Uuid, here: Uuid, to: Audience) -> Result<(), NotDone> {
        let WorksFor::Person { user, person } = owner.works_for else { return Err(NotDone::NoSuchComputer) };
        let known = owner.known_computers().await?;
        let is_theirs = |computer: &&KnownComputer| computer.lent_by.is_none();
        let theirs: Vec<_> = known.iter().filter(is_theirs).collect();
        let computer = theirs.iter().find(|computer| computer.id == device).ok_or(NotDone::NoSuchComputer)?;
        if to != Audience::Private && !computer.about.takes_others {
            return Err(NotDone::Wrong(format!(
                "“{}” can't be shared yet. Open the newest version of the app there, then try again",
                computer.name
            )));
        }
        if to != Audience::Private && device != here && !computer.about.is_shared {
            return Err(NotDone::Wrong(format!(
                "“{}” can't be used from your other devices. Turn that on there, in Settings > Computers",
                computer.name
            )));
        }
        let this = machine(device, &computer.about.machine);
        let on_it = theirs.iter().filter(|other| machine(other.id, &other.about.machine) == this);
        let devices = on_it.map(|other| other.id).collect();
        self.0.shared.lending.lend((user, person), this, devices, to).map_err(anyhow::Error::from)?;
        self.lending_changed().await;
        owner.emit(AiEvent::ComputersChanged);
        Ok(())
    }

    /// Who uses each of the computers of this account right now, by device.
    pub(crate) async fn who_uses(&self, owner: &Account) -> anyhow::Result<BTreeMap<Uuid, Vec<UsedNow>>> {
        let WorksFor::Person { user, .. } = owner.works_for else { return Ok(BTreeMap::new()) };
        let mut used = BTreeMap::<Uuid, Vec<UsedNow>>::new();
        for (device, talk) in owner.at_work().await? {
            let by = UsedNow { conversation: Some(talk.id), title: talk.title, ..UsedNow::default() };
            used.entry(device).or_default().push(by);
        }
        for other in self.opened() {
            let WorksFor::Person { person, .. } = other.works_for else { continue };
            let lent = self.0.shared.lending.lent_to(person).into_iter().filter(|lent| lent.user == user);
            let lent: Vec<_> = lent.filter(|lent| other.is_connected(lent.device)).collect();
            if lent.is_empty() {
                continue;
            }
            let at_work = other.at_work().await?;
            for lent in lent.iter().filter(|lent| at_work.iter().any(|(device, _)| *device == lent.device)) {
                used.entry(lent.device).or_default().push(UsedNow { person: Some(person), ..UsedNow::default() });
            }
        }
        Ok(used)
    }
}
