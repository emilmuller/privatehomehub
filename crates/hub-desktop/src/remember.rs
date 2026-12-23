//! Who uses this computer. Several people may share it, and each has their own place in the app.
//!
//! Secrets go in the credential store of the system: Credential Manager on Windows, Keychain on macOS and the Secret
//! Service on Linux. The rest is a small file.

use std::{fs, io, path::PathBuf};

use futures::StreamExt;
use gpui_kit::{App, Task};
use hub_app::{Account, forget_face};
use hub_client::{Hub, KnownHub, SavedSession, Session, protocol::Me};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Somebody who signed in on this computer before.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Person {
    pub hub: KnownHub,
    pub username: String,
    /// Missing for those who came in before the app wrote it down.
    #[serde(default)]
    pub id: Option<Uuid>,
    pub name: String,
    /// Whether they want to get in without their password here.
    pub stays: bool,
    /// Where their files are to be found in this computer's own folders, if they want that.
    #[serde(default)]
    pub folder: Option<Folder>,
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
    /// Whether they get in without their password.
    pub fn is_open(&self) -> bool {
        self.saved.as_ref().is_some_and(SavedSession::is_open)
    }
}

/// Everybody who signed in on this computer before, the last one first.
pub fn people() -> Vec<Person> {
    let read = || serde_json::from_slice(&fs::read(file()?).ok()?).ok();
    read().unwrap_or_default()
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

/// Remembers who came in. Next time they need their password, unless they stay.
pub fn came_in(session: &Session, me: &Me, stays: bool, cx: &App) -> Task<()> {
    let mut people = people();
    let known = people.iter().position(|other| other.is(session.hub(), &me.username)).map(|at| people.remove(at));
    let person = Person {
        hub: session.hub().known(),
        username: me.username.clone(),
        id: Some(me.person.id),
        name: me.person.name.clone(),
        stays,
        folder: known.and_then(|known| known.folder),
    };
    people.insert(0, person.clone());
    write(&people);
    save(&person, if stays { session.save() } else { session.save().locked() }, cx)
}

/// How this person wants to come in on this computer. Nothing if they were never remembered.
pub fn stays(session: &Session) -> Option<bool> {
    known(session).map(|person| person.stays)
}

/// Changes how this person comes in on this computer.
pub fn set_stays(session: &Session, stays: bool, cx: &App) -> Task<()> {
    let mut people = people();
    let Some(person) = people.iter_mut().find(|person| person.is(session.hub(), session.username())) else {
        return Task::ready(());
    };
    person.stays = stays;
    person.hub = session.hub().known();
    let person = person.clone();
    write(&people);
    save(&person, if stays { session.save() } else { session.save().locked() }, cx)
}

/// Writes down what the app learns about where the hub is, for as long as the one who came in is there.
pub fn keep_up(cx: &App) {
    let session = Account::session(cx);
    let mut learned = Box::pin(session.worth_saving());
    cx.spawn(async move |cx| {
        while learned.next().await.is_some() {
            let written = cx.update(|cx| {
                let is_in = Account::is_in(cx) && Account::session(cx).save().is_same(&session.save());
                is_in.then(|| stays(&session).map_or(Task::ready(()), |stays| set_stays(&session, stays, cx)))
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

/// From now on this person needs their password here. The hub still knows the device then.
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
