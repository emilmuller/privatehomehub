//! Who uses this computer. Several people may share it, and each has their own place in the app.
//!
//! Secrets go in the credential store of the system: Credential Manager on Windows, Keychain on macOS and the Secret
//! Service on Linux. The rest is a small file.

use std::{fs, io, path::PathBuf, time::Duration};

use futures::StreamExt;
use gpui_kit::{App, Task, Window};
use hub_app::{Account, forget_account, forget_face, online};
use hub_client::{Hub, KnownHub, SavedSession, Session, protocol::Me};
use hub_ui::Segmented;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::passkeys;

/// Somebody who signed in on this computer before.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Person {
    pub hub: KnownHub,
    pub username: String,
    /// Missing for those who came in before the app wrote it down.
    #[serde(default)]
    pub id: Option<Uuid>,
    /// Missing for them as well.
    #[serde(default)]
    pub account: Option<Uuid>,
    pub name: String,
    /// How they want to get in here the next time.
    #[serde(default)]
    pub way_in: WayIn,
    /// How long nobody has to use the app before it locks by itself. Only for those with a code or a passkey.
    #[serde(default)]
    pub locks_after: LocksAfter,
    /// Where their files are to be found in this computer's own folders, if they want that.
    #[serde(default)]
    pub folder: Option<Folder>,
}

/// What it takes to get in on this computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WayIn {
    /// A short code that only works here.
    Code,
    /// Windows Hello, a phone or a security key.
    Passkey,
    #[default]
    Password,
    /// Nothing at all.
    Open,
}

impl WayIn {
    /// Those that this computer has, to pick from.
    pub fn all() -> &'static [Self] {
        if passkeys::are_possible() {
            &[Self::Code, Self::Passkey, Self::Password, Self::Open]
        } else {
            &[Self::Code, Self::Password, Self::Open]
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Code => "PIN",
            Self::Passkey => "Passkey",
            Self::Password => "Password",
            Self::Open => "Stay signed in",
        }
    }

    /// The choice between all of them.
    pub fn choice(self, pick: impl Fn(Self, &mut Window, &mut App) + 'static) -> Segmented {
        let names = Self::all().iter().map(|way_in| way_in.name().into()).collect();
        let now = Self::all().iter().position(|way_in| *way_in == self).unwrap_or_default();
        Segmented::of("way-in", names, now, move |index, window, cx| pick(Self::all()[index], window, cx))
            .notes(Self::all().iter().map(|way_in| way_in.words()))
    }

    /// What it means for somebody who shares this computer.
    pub fn words(self) -> &'static str {
        match self {
            Self::Code => "A 4-digit PIN that only works on this computer.",
            Self::Passkey => "Windows Hello, a phone or a security key. On a shared Windows account, use your phone.",
            Self::Password => "Enter your password each time.",
            Self::Open => "Anyone who uses this computer can open your account.",
        }
    }

    /// Whether it is quick enough to ask for it again after every pause.
    pub fn locks(self) -> bool {
        matches!(self, Self::Code | Self::Passkey)
    }

    /// Whether there already is what it takes to get in like this the next time.
    pub fn is_ready(self, session: &Session) -> bool {
        match self {
            Self::Code => session.has_code(),
            Self::Passkey => session.passkey_here().is_some(),
            Self::Password | Self::Open => true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocksAfter {
    FiveMinutes,
    #[default]
    QuarterOfAnHour,
    Hour,
    Never,
}

impl LocksAfter {
    pub const ALL: [Self; 4] = [Self::FiveMinutes, Self::QuarterOfAnHour, Self::Hour, Self::Never];

    pub fn name(self) -> &'static str {
        match self {
            Self::FiveMinutes => "After 5 minutes",
            Self::QuarterOfAnHour => "After 15 minutes",
            Self::Hour => "After 1 hour",
            Self::Never => "Never",
        }
    }

    pub fn time(self) -> Option<Duration> {
        let minutes = match self {
            Self::FiveMinutes => 5,
            Self::QuarterOfAnHour => 15,
            Self::Hour => 60,
            Self::Never => return None,
        };
        Some(Duration::from_secs(minutes * 60))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
    #[serde(default)]
    pub is: FolderIs,
}

/// Taking a folder away takes a moment. If the app ends meanwhile, it goes the next time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderIs {
    #[default]
    Wanted,
    /// Goes until its owner comes back.
    Pausing,
    /// Goes for good.
    Leaving,
}

/// A person with what the credential store has for them.
#[derive(Clone)]
pub struct Known {
    pub person: Person,
    pub saved: Option<SavedSession>,
}

impl Person {
    pub fn first_name(&self) -> &str {
        self.name.split_whitespace().next().unwrap_or(&self.username)
    }

    pub fn is(&self, hub: &Hub, username: &str) -> bool {
        self.hub.key == hub.key() && self.username == username
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.hub.key == other.hub.key && self.username == other.username
    }

    /// Where the credential store keeps their secrets.
    fn credential(&self) -> String {
        format!("PrivateHomeHub/{}/{}", self.hub.key, self.username)
    }
}

impl Known {
    /// Whether they get in without anything.
    pub fn is_open(&self) -> bool {
        self.saved.as_ref().is_some_and(SavedSession::is_open)
    }

    /// Whether they get in with a code.
    pub fn has_code(&self) -> bool {
        self.saved.as_ref().is_some_and(SavedSession::has_code)
    }
}

/// Everybody who signed in on this computer before, the last one first.
pub fn people() -> Vec<Person> {
    let read = || serde_json::from_slice(&fs::read(file()?).ok()?).ok();
    read().unwrap_or_default()
}

/// Whether the app can let somebody in before they open it. Nobody can tell which one of several sits there.
pub fn comes_in_quietly() -> bool {
    matches!(&people()[..], [Person { way_in: WayIn::Open, .. }])
}

/// Everybody, with their secrets.
pub fn everybody(cx: &App) -> Task<Vec<Known>> {
    let reads: Vec<_> =
        people().into_iter().map(|person| (cx.read_credentials(&person.credential()), person)).collect();
    cx.background_executor().spawn(async move {
        let mut everybody = Vec::new();
        for (read, person) in reads {
            let saved = match read.await {
                Ok(secret) => secret.and_then(|(_, secret)| serde_json::from_slice(&secret).ok()),
                Err(error) => {
                    tracing::warn!("The credential store cannot be read: {error:#}");
                    None
                }
            };
            everybody.push(Known { person, saved });
        }
        everybody
    })
}

/// Remembers who came in, and how they want to do that the next time.
pub fn came_in(session: &Session, me: &Me, way_in: WayIn, cx: &App) -> Task<()> {
    let mut people = people();
    let known = people.iter().position(|other| other.is(session.hub(), &me.username)).map(|at| people.remove(at));
    let person = Person {
        hub: session.hub().known(),
        username: me.username.clone(),
        id: Some(me.person.id),
        account: Some(me.user_id),
        name: me.person.name.clone(),
        way_in,
        locks_after: known.as_ref().map(|known| known.locks_after).unwrap_or_default(),
        folder: known.and_then(|known| known.folder),
    };
    people.insert(0, person.clone());
    write(&people);
    settle(&person, session, cx)
}

/// How this person wants to come in on this computer. Nothing if they were never remembered.
pub fn way_in(session: &Session) -> Option<WayIn> {
    known(session).map(|person| person.way_in)
}

/// Changes how this person comes in on this computer. Whoever wants a code or a passkey has to have one first.
pub fn set_way_in(session: &Session, way_in: WayIn, cx: &App) -> Task<()> {
    let mut people = people();
    let Some(person) = people.iter_mut().find(|person| person.is(session.hub(), session.username())) else {
        return Task::ready(());
    };
    person.way_in = way_in;
    person.hub = session.hub().known();
    let person = person.clone();
    write(&people);
    settle(&person, session, cx)
}

/// Keeps what it takes for this person to come in the way they want, and nothing else.
fn settle(person: &Person, session: &Session, cx: &App) -> Task<()> {
    if person.way_in != WayIn::Code && session.has_code() {
        let session = session.clone();
        online(cx, async move { session.forget_code().await }).detach();
    }
    let saved = session.save();
    match person.way_in {
        WayIn::Open => save(person, saved.without_code(), cx),
        WayIn::Passkey | WayIn::Password => save(person, saved.without_code().locked(), cx),
        WayIn::Code => save(person, saved.locked(), cx),
    }
}

pub fn set_locks_after(session: &Session, locks_after: LocksAfter) {
    let mut people = people();
    if let Some(person) = people.iter_mut().find(|person| person.is(session.hub(), session.username())) {
        person.locks_after = locks_after;
        write(&people);
    }
}

/// Writes down what the app learns about where the hub is, for as long as the one who came in is there.
pub fn keep_up(cx: &App) {
    let session = Account::session(cx);
    let mut learned = Box::pin(session.worth_saving());
    cx.spawn(async move |cx| {
        while learned.next().await.is_some() {
            let written = cx.update(|cx| {
                let is_in = Account::is_in(cx) && Account::session(cx).save().is_same(&session.save());
                is_in.then(|| way_in(&session).map_or(Task::ready(()), |way_in| set_way_in(&session, way_in, cx)))
            });
            match written {
                Some(written) => written.await,
                None => return,
            }
        }
    })
    .detach();
}

/// Writes down where the folder of this person is.
pub fn set_folder(person: &Person, folder: Option<Folder>) {
    let mut people = people();
    if let Some(person) = people.iter_mut().find(|other| other.is_same(person)) {
        person.folder = folder;
        write(&people);
    }
}

/// The one who is signed in, as this computer knows them.
pub fn known(session: &Session) -> Option<Person> {
    people().into_iter().find(|person| person.is(session.hub(), session.username()))
}

/// From now on this person needs their code or their password here. The hub still knows the device then.
pub fn lock(session: &Session, cx: &App) -> Task<()> {
    match known(session) {
        Some(person) => save(&person, session.save().locked(), cx),
        None => Task::ready(()),
    }
}

/// Removes every trace of somebody from this computer.
pub fn forget(person: &Person, cx: &mut App) -> Task<()> {
    if let Some(id) = person.id {
        forget_face(person.hub.key, id, cx);
    }
    if let Some(account) = person.account {
        forget_account(account, cx);
    }
    let mut people = people();
    people.retain(|other| !other.is_same(person));
    write(&people);
    let delete = cx.delete_credentials(&person.credential());
    cx.background_executor().spawn(async move {
        if let Err(error) = delete.await {
            tracing::warn!("The credential store cannot be changed: {error:#}");
        }
    })
}

/// Without a credential store everybody has to sign in at the next start. Better that than secrets in a file.
fn save(person: &Person, saved: SavedSession, cx: &App) -> Task<()> {
    let secret = serde_json::to_vec(&saved).expect("a session can always be written as JSON");
    let write = cx.write_credentials(&person.credential(), &person.username, &secret);
    cx.background_executor().spawn(async move {
        if let Err(error) = write.await {
            tracing::warn!("The credential store cannot be used: {error:#}");
        }
    })
}

fn write(people: &[Person]) {
    let write = || {
        let file = file().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        // A computer that loses power halfway must not lose everybody.
        let new = file.with_extension("new");
        fs::write(&new, serde_json::to_vec_pretty(people)?)?;
        fs::rename(new, file)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "the people on this computer could not be saved");
    }
}

fn file() -> Option<PathBuf> {
    Some(hub_app::folder()?.join("people.json"))
}
