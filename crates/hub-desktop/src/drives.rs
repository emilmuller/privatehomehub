//! The folders in which people find their files next to everything else on this computer, one for each person who wants
//! it. They are there whether or not somebody has the app open.
//!
//! Whoever uses this computer can look into them. So they are only for people who get into the app without their
//! password here, and go when that changes.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::Duration,
};

use gpui_kit::{App, Global, Task};
use hub_app::{About, Account, Nudge, Or, Says, go_to, nudge, online, runtime, take_back};
use hub_client::{SavedSession, Session};
use hub_sync::{
    drive::{Drive, Going, Left, Now, Place},
    engine::Gone,
};

use crate::{
    pages::FILES_HERE,
    remember::{self, Folder, FolderIs, Known, Person, WayIn},
    start_by_itself,
};

/// The folders that are there now.
#[derive(Default)]
pub struct Drives(Vec<One>);

impl Global for Drives {}

struct One {
    person: Person,
    /// The sign-in with which it works.
    saved: SavedSession,
    /// Missing until the hub was found.
    drive: Option<Drive>,
    now: Now,
    /// Finds the hub, and then listens to how the folder does.
    _follow: Task<()>,
}

/// Brings back the folders of everybody who gets in without a password.
pub fn init(cx: &mut App) {
    cx.set_global(Drives::default());
    if !Drive::IS_POSSIBLE {
        return;
    }
    let everybody = remember::everybody(cx);
    cx.spawn(async move |cx| {
        let everybody = everybody.await;
        cx.update(|cx| {
            for Known { person, saved } in everybody {
                match (&person.folder, saved.filter(SavedSession::is_open)) {
                    (Some(folder), _) if folder.is != FolderIs::Wanted => {
                        let gone = put_away(&person, cx);
                        follow_out(person, gone, cx).detach();
                    }
                    // Somebody else may have signed in meanwhile, and started theirs.
                    (Some(_), Some(saved)) if person.way_in == WayIn::Open && place_of(&person, cx).is_none() => {
                        start(person, None, saved, None, cx);
                    }
                    _ => {}
                }
            }
        });
    })
    .detach();
}

fn at(person: &Person, cx: &App) -> Option<usize> {
    cx.global::<Drives>().0.iter().position(|one| one.person.is_same(person))
}

fn place_of(person: &Person, cx: &App) -> Option<PathBuf> {
    let one = &cx.global::<Drives>().0[at(person, cx)?];
    Some(one.person.folder.as_ref()?.path.clone())
}

/// The folder of whoever is signed in, and how it does.
pub fn mine(cx: &App) -> Option<(PathBuf, Now)> {
    let person = remember::known(&Account::session(cx))?;
    let place = place_of(&person, cx)?;
    Some((place, cx.global::<Drives>().0[at(&person, cx)?].now.clone()))
}

/// Does something with the folder of whoever is signed in.
pub fn with_mine(cx: &App, act: impl FnOnce(&Drive)) {
    let at = remember::known(&Account::session(cx)).and_then(|person| at(&person, cx));
    if let Some(drive) = at.and_then(|at| cx.global::<Drives>().0[at].drive.as_ref()) {
        act(drive);
    }
}

/// Shows the files of whoever is signed in as a folder. From now on they get in without their password here.
pub fn turn_on(cx: &mut App) {
    let session = Account::session(cx);
    let Some(person) = remember::known(&session) else { return };
    // One that is just being taken away comes back at the same place.
    let old = person.folder.as_ref().map(|folder| folder.path.clone());
    let Some(path) = old.or_else(|| free_path(&person)) else { return };
    remember::set_folder(&person, Some(Folder { path, is: FolderIs::Wanted }));
    remember::set_way_in(&session, WayIn::Open, cx).detach();
    // Files can only be opened while the app runs.
    if start_by_itself::is_possible()
        && !start_by_itself::is_on()
        && let Err(error) = start_by_itself::set(true)
    {
        tracing::warn!(%error, "the app does not start with the computer");
    }
    settle(&session, cx);
}

/// Takes the folder of whoever is signed in away for good.
pub fn turn_off(cx: &mut App) {
    if let Some(person) = remember::known(&Account::session(cx)) {
        end(person, FolderIs::Leaving, cx).detach();
    }
}

/// Makes it so that this person has a folder if they should have one. For when they come in, or change how they do.
pub fn settle(session: &Session, cx: &mut App) {
    let Some(person) = remember::known(session).filter(|_| Drive::IS_POSSIBLE) else { return };
    let Some(folder) = person.folder.clone().filter(|folder| folder.is != FolderIs::Leaving) else { return };
    let running = at(&person, cx);
    if person.way_in != WayIn::Open {
        if running.is_some() {
            end(person, FolderIs::Pausing, cx).detach();
        }
        return;
    }
    if folder.is == FolderIs::Pausing {
        remember::set_folder(&person, Some(Folder { is: FolderIs::Wanted, ..folder }));
    }
    let saved = session.save();
    let mut before = None;
    if let Some(at) = running {
        let one = &cx.global::<Drives>().0[at];
        if one.saved.is_same(&saved) && one.now.going != Going::SignedOut {
            return;
        }
        // The hub does not accept the sign-in before this one any more.
        before = cx.global_mut::<Drives>().0.remove(at).drive;
    }
    start(person, Some(session.without_copies()), saved, before, cx);
}

/// Whoever signs out leaves nothing in the open. Done when everything has been sent, or can't be for now.
pub fn leave(session: &Session, cx: &mut App) -> Task<()> {
    match remember::known(session).filter(|person| person.folder.is_some()) {
        Some(person) => end(person, FolderIs::Pausing, cx),
        None => Task::ready(()),
    }
}

/// Shows a folder in the file manager.
pub fn open_folder(path: &Path) {
    // The usual way asks for a program that opens folders of this kind, and there is none for ours. A name may have a
    // comma, which means something to Explorer outside of quotes.
    #[cfg(windows)]
    let started = {
        use std::os::windows::process::CommandExt;
        Command::new("explorer").raw_arg(format!("\"{}\"", path.display())).spawn()
    };
    #[cfg(not(windows))]
    let started = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(path).spawn();
    if let Err(error) = started {
        tracing::warn!(%error, "the folder does not open");
    }
}

/// Before somebody is taken off this computer.
pub fn take_away(person: &Person, cx: &mut App) -> Task<()> {
    if person.folder.is_some() { end(person.clone(), FolderIs::Leaving, cx) } else { Task::ready(()) }
}

/// Takes the folders of everybody away before the app itself goes, without a window and without the hub. What was not
/// sent yet stays where it is.
pub fn remove_all() {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => return tracing::warn!(%error, "the folders stay"),
    };
    for person in remember::people().into_iter().filter(|person| person.folder.is_some()) {
        #[cfg(windows)]
        if let Some(place) = place(&person) {
            runtime.block_on(Drive::put_away(place, runtime.handle()));
        }
        remember::set_folder(&person, None);
    }
    drop(runtime);
}

fn end(person: Person, how: FolderIs, cx: &mut App) -> Task<()> {
    let Some(folder) = person.folder.clone() else { return Task::ready(()) };
    remember::set_folder(&person, Some(Folder { is: how, ..folder }));
    let running = at(&person, cx).map(|at| cx.global_mut::<Drives>().0.remove(at));
    take_back(&too_many(&person), cx);
    let gone = match running.and_then(|one| one.drive) {
        Some(drive) => online(cx, drive.leave()),
        None => put_away(&person, cx),
    };
    follow_out(person, gone, cx)
}

/// Writes down that the folder is gone, and says so if something had to stay.
fn follow_out(person: Person, gone: Task<Left>, cx: &App) -> Task<()> {
    cx.spawn(async move |cx| {
        let left = gone.await;
        cx.update(|cx| {
            let now = remember::people().into_iter().find(|other| other.is_same(&person));
            // What is still there is tried again when the app starts the next time.
            if let Some(folder) = now.and_then(|person| person.folder).filter(|_| left != Left::Everything) {
                match folder.is {
                    FolderIs::Leaving => remember::set_folder(&person, None),
                    FolderIs::Pausing => {
                        remember::set_folder(&person, Some(Folder { is: FolderIs::Wanted, ..folder }));
                    }
                    FolderIs::Wanted => {}
                }
            }
            let Some(path) = person.folder.as_ref().map(|folder| folder.path.clone()) else { return };
            if left == Left::Nothing || !path.exists() {
                return;
            }
            nudge(
                Nudge {
                    id: format!("folder-left-{}", person.username).into(),
                    about: About::App,
                    says: Says::openly(
                        "Some files haven't been uploaded",
                        "These files are only on this computer. They're still in the folder.",
                    ),
                    open: Rc::new(move |_| open_folder(&path)),
                    or: None,
                    thing: None,
                },
                cx,
            );
        });
    })
}

fn put_away(person: &Person, cx: &App) -> Task<Left> {
    #[cfg(windows)]
    if let Some(place) = place(person) {
        return online(cx, Drive::put_away(place, &runtime(cx)));
    }
    let _ = (person, cx);
    Task::ready(Left::Nothing)
}

/// Goes on where the one `before` stopped.
fn start(person: Person, session: Option<Session>, saved: SavedSession, before: Option<Drive>, cx: &mut App) {
    let (who, with) = (person.clone(), saved.clone());
    let follow = cx.spawn(async move |cx| {
        if let Some(before) = before {
            before.stop().await;
        }
        let session = match session {
            Some(session) => session,
            None => {
                let find = cx.update(|cx| online(cx, find(with)));
                match find.await {
                    Some(session) => session,
                    None => return,
                }
            }
        };
        let started = cx.update(|cx| {
            let drive = begin(session, &who, cx)?;
            let now = drive.now();
            let at = at(&who, cx)?;
            cx.global_mut::<Drives>().0[at].drive = Some(drive);
            Some(now)
        });
        let Some(mut now) = started else { return };
        loop {
            let is = now.borrow_and_update().clone();
            cx.update(|cx| show(&who, is, cx));
            if now.changed().await.is_err() {
                return;
            }
        }
    });
    cx.global_mut::<Drives>().0.push(One { person, saved, drive: None, now: Now::default(), _follow: follow });
}

/// The hub may be switched off when the computer starts, or somewhere else.
async fn find(saved: SavedSession) -> Option<Session> {
    let mut pause = Duration::from_secs(1);
    loop {
        match Session::restore(saved.clone()).await {
            Ok(session) => return Some(session),
            Err(error) => tracing::debug!(%error, "the folder waits for its hub"),
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_secs(60));
    }
}

#[cfg(windows)]
fn begin(session: Session, person: &Person, cx: &App) -> Option<Drive> {
    Some(Drive::start(session, place(person)?, &runtime(cx)))
}

#[cfg(not(windows))]
fn begin(_: Session, person: &Person, cx: &App) -> Option<Drive> {
    let _ = (place(person), runtime(cx));
    None
}

fn place(person: &Person) -> Option<Place> {
    let id = person.id?;
    let path = person.folder.as_ref()?.path.clone();
    let program = std::env::current_exe().ok()?;
    Some(Place {
        person: id,
        name: path.file_name()?.to_str()?.into(),
        path,
        icon: format!("{},0", program.display()),
        books: hub_app::folder()?.join("folders").join(id.simple().to_string()),
        who: person.first_name().into(),
    })
}

/// A folder of its own in the one with everything of this person, called like their home.
fn free_path(person: &Person) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let name = hub_app::open::safe_name(&person.hub.name);
    let taken: Vec<_> = remember::people()
        .into_iter()
        .filter(|other| !other.is_same(person))
        .filter_map(|other| Some(other.folder?.path))
        .collect();
    let first = hub_app::open::safe_name(person.first_name());
    let names = [name.clone(), format!("{name}, {first}")];
    let numbered = (2..).map(|number| format!("{name}, {first} {number}"));
    names.into_iter().chain(numbered).map(|name| home.join(name)).find(|path| {
        let is_free = match fs::read_dir(path) {
            Ok(mut inside) => inside.next().is_none(),
            Err(_) => !path.exists(),
        };
        is_free && !taken.contains(path)
    })
}

/// A lot of it, so there is never just one.
pub fn how_much(gone: Gone) -> String {
    match gone {
        Gone { files: 0, folders } => format!("{folders} folders"),
        Gone { files, .. } => format!("{files} files"),
    }
}

fn too_many(person: &Person) -> String {
    format!("folder-deletes-{}", person.username)
}

/// Keeps what the page shows up to date, and asks when somebody has to decide.
fn show(person: &Person, now: Now, cx: &mut App) {
    let Some(at) = at(person, cx) else { return };
    let before = std::mem::replace(&mut cx.global_mut::<Drives>().0[at].now, now.clone());
    match now.state.deletes {
        Some(gone) if before.state.deletes.is_none() => nudge(
            Nudge {
                id: too_many(person).into(),
                about: About::App,
                says: Says::openly(
                    format!("Delete {} everywhere?", how_much(gone)),
                    "You deleted them from the Files folder on this computer. They stay on the hub, for everyone who can see \
                     them, until you confirm.",
                ),
                open: Rc::new(|cx| go_to(FILES_HERE.id, cx)),
                or: Some(Or::Press("Restore".into(), {
                    let person = person.clone();
                    Rc::new(move |cx| {
                        if let Some(at) = self::at(&person, cx)
                            && let Some(drive) = &cx.global::<Drives>().0[at].drive
                        {
                            drive.bring_them_back();
                        }
                    })
                })),
                thing: None,
            },
            cx,
        ),
        None if before.state.deletes.is_some() => take_back(&too_many(person), cx),
        _ => {}
    }
}
