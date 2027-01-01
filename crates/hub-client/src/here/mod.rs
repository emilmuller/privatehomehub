//! Who uses this device. Several people may share it, and each has their own place in the app.
//!
//! [`People`] is a small file without secrets. What gets somebody in again is a [`SavedSession`], which the app puts into
//! the credential store of the system, under the name from [`Person::credential`]: Credential Manager on Windows,
//! Keychain on Apple's systems, Keystore on Android and the Secret Service on Linux. [`try_again`] and [`come_back`] go
//! from there into the hub.

mod start;

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use hub_crypto::secret::new_secret;
use hub_protocol::{Me, prepared::is_secret};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use self::start::{
    Again, Start, come_back, find_out, may_be_here, new_here, sign_in, try_again, with_code, with_passkey,
};
use crate::{Hub, KnownHub, SavedSession, Session};

/// Somebody who signed in on this device before.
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

/// What it takes to get in on this device.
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocksAfter {
    FiveMinutes,
    #[default]
    QuarterOfAnHour,
    Hour,
    Never,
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

    /// The name under which the credential store keeps their secrets.
    pub fn credential(&self) -> String {
        format!("PrivateHomeHub/{}/{}", self.hub.key, self.username)
    }
}

impl WayIn {
    pub fn name(self) -> &'static str {
        match self {
            Self::Code => "PIN",
            Self::Passkey => "Passkey",
            Self::Password => "Password",
            Self::Open => "Stay signed in",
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

    /// What it takes for somebody to come in like this the next time, and nothing else. It belongs in the credential store.
    pub fn keeps(self, session: &Session) -> SavedSession {
        let saved = session.save();
        match self {
            Self::Open => saved.without_code(),
            Self::Passkey | Self::Password => saved.without_code().locked(),
            Self::Code => saved.locked(),
        }
    }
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

/// The secret of the hub that this device prepares, see [`hub_protocol::prepared`], as it stands in a file. Whoever closes
/// the app before that hub has started still finds it afterwards.
pub struct Prepared(PathBuf);

impl Prepared {
    /// `folder` is where the app keeps its own files.
    pub fn of(folder: &Path) -> Self {
        Self(folder.join("new-hub.txt"))
    }

    pub fn secret(&self) -> Option<String> {
        fs::read_to_string(&self.0).ok().filter(|secret| is_secret(secret))
    }

    /// The one that there is, or a new one.
    pub fn make(&self) -> io::Result<String> {
        if let Some(secret) = self.secret() {
            return Ok(secret);
        }
        let secret = new_secret();
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&self.0, &secret)?;
        Ok(secret)
    }

    /// The hub has an owner now.
    pub fn forget(&self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Everybody who signed in on this device before, as it stands in a file.
pub struct People(PathBuf);

impl People {
    /// `folder` is where the app keeps its own files.
    pub fn of(folder: &Path) -> Self {
        Self(folder.join("people.json"))
    }

    /// The one who came in last is the first.
    pub fn all(&self) -> Vec<Person> {
        let read = || serde_json::from_slice(&fs::read(&self.0).ok()?).ok();
        read().unwrap_or_default()
    }

    /// The one who is signed in, as this device knows them.
    pub fn find(&self, session: &Session) -> Option<Person> {
        self.all().into_iter().find(|person| person.is(session.hub(), session.username()))
    }

    /// Remembers who came in, and how they want to do that the next time.
    pub fn came_in(&self, session: &Session, me: &Me, way_in: WayIn) -> Person {
        let mut all = self.all();
        let known = all.iter().position(|other| other.is(session.hub(), &me.username)).map(|at| all.remove(at));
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
        all.insert(0, person.clone());
        self.write(&all);
        person
    }

    /// Changes something about the one who is signed in. `None` if they were never remembered.
    pub fn change(&self, session: &Session, change: impl FnOnce(&mut Person)) -> Option<Person> {
        self.change_one(|person| person.is(session.hub(), session.username()), change)
    }

    /// The same for anybody.
    pub fn change_person(&self, person: &Person, change: impl FnOnce(&mut Person)) -> Option<Person> {
        self.change_one(|other| other.is_same(person), change)
    }

    fn change_one(&self, is: impl Fn(&Person) -> bool, change: impl FnOnce(&mut Person)) -> Option<Person> {
        let mut all = self.all();
        let person = all.iter_mut().find(|person| is(person))?;
        change(person);
        let person = person.clone();
        self.write(&all);
        Some(person)
    }

    pub fn forget(&self, person: &Person) {
        let mut all = self.all();
        all.retain(|other| !other.is_same(person));
        self.write(&all);
    }

    fn write(&self, all: &[Person]) {
        let write = || {
            fs::create_dir_all(self.0.parent().unwrap_or(&self.0))?;
            // A device that loses power halfway must not lose everybody.
            let new = self.0.with_extension("new");
            fs::write(&new, serde_json::to_vec_pretty(all)?)?;
            fs::rename(new, &self.0)
        };
        if let Err::<(), io::Error>(error) = write() {
            tracing::warn!(%error, "the people on this device could not be saved");
        }
    }
}
