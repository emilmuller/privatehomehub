//! Who uses this computer, see [`hub_client::here`]. This is the part that asks the credential store of the system.

use futures::StreamExt;
use gpui_kit::{App, Task, Window};
use hub_app::{Account, folder, forget_account, forget_face, online};
pub use hub_client::here::{Folder, FolderIs, Known, LocksAfter, Person, WayIn};
use hub_client::{SavedSession, Session, here::People, protocol::Me};
use hub_ui::Segmented;

use crate::passkeys;

/// Those that this computer has, to pick from.
fn ways_in() -> &'static [WayIn] {
    if passkeys::are_possible() {
        &[WayIn::Code, WayIn::Passkey, WayIn::Password, WayIn::Open]
    } else {
        &[WayIn::Code, WayIn::Password, WayIn::Open]
    }
}

/// The choice between all of them.
pub fn choose_way_in(now: WayIn, pick: impl Fn(WayIn, &mut Window, &mut App) + 'static) -> Segmented {
    let names = ways_in().iter().map(|way_in| way_in.name().into()).collect();
    let now = ways_in().iter().position(|way_in| *way_in == now).unwrap_or_default();
    Segmented::of("way-in", names, now, move |index, window, cx| pick(ways_in()[index], window, cx))
        .notes(ways_in().iter().map(|way_in| about_way_in(*way_in)))
}

/// What it means for somebody who shares this computer.
pub fn about_way_in(way_in: WayIn) -> &'static str {
    match way_in {
        WayIn::Code => "A 4-digit PIN that only works on this computer.",
        WayIn::Passkey => "Windows Hello, a phone or a security key. On a shared Windows account, use your phone.",
        WayIn::Password => "Enter your password each time.",
        WayIn::Open => "Anyone who uses this computer can open your account.",
    }
}

/// `None` if this user of the computer has no folder for the files of apps.
fn here() -> Option<People> {
    let here = folder().map(|folder| People::of(&folder));
    if here.is_none() {
        tracing::warn!("this user has no folder for app data, so nobody is remembered");
    }
    here
}

/// Everybody who signed in on this computer before, the last one first.
pub fn people() -> Vec<Person> {
    here().map(|here| here.all()).unwrap_or_default()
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
    settle(here().map(|here| here.came_in(session, me, way_in)), session, cx)
}

/// How this person wants to come in on this computer. Nothing if they were never remembered.
pub fn way_in(session: &Session) -> Option<WayIn> {
    known(session).map(|person| person.way_in)
}

/// Changes how this person comes in on this computer. Whoever wants a code or a passkey has to have one first.
pub fn set_way_in(session: &Session, way_in: WayIn, cx: &App) -> Task<()> {
    let change = |person: &mut Person| {
        person.way_in = way_in;
        person.hub = session.hub().known();
    };
    settle(here().and_then(|here| here.change(session, change)), session, cx)
}

/// Keeps what it takes for this person to come in the way they want, and nothing else.
fn settle(person: Option<Person>, session: &Session, cx: &App) -> Task<()> {
    let Some(person) = person else { return Task::ready(()) };
    if person.way_in != WayIn::Code && session.has_code() {
        let session = session.clone();
        online(cx, async move { session.forget_code().await }).detach();
    }
    save(&person, person.way_in.keeps(session), cx)
}

pub fn set_locks_after(session: &Session, locks_after: LocksAfter) {
    here().and_then(|here| here.change(session, |person| person.locks_after = locks_after));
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
    here().and_then(|here| here.change_person(person, |person| person.folder = folder));
}

/// The one who is signed in, as this computer knows them.
pub fn known(session: &Session) -> Option<Person> {
    here()?.find(session)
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
    if let Some(here) = here() {
        here.forget(person);
    }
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
