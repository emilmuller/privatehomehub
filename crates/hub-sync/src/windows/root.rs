//! The folder as a place of its own at the side of Explorer.

use std::{
    fs::{self, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::Arc,
    thread,
    time::Duration,
};

use cloud_filter::{
    ext::{FileExt, ProviderStatus},
    root::{
        Connection, HydrationPolicy, HydrationType, PopulationType, SecurityId, Session as Listening, SyncRootId,
        SyncRootIdBuilder, SyncRootInfo,
    },
};
use hub_client::Session;
use parking_lot::Mutex;
use tokio::{runtime::Handle, sync::mpsc::UnboundedSender};
use uuid::Uuid;
use windows::Win32::{
    Foundation::ERROR_NOT_FOUND,
    Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES},
};

use super::{
    WindowsDisk,
    answers::Answers,
    plain,
    previews::Previews,
    tell::{Told, tell},
};
use crate::{
    disk::clear,
    drive::{Going, Left, News, Now, Place, Show, Shown},
    place::is_litter,
};

const PROVIDER: &str = "PrivateHomeHub";

/// Another number makes Windows take over how the folder should behave.
const VERSION: &str = "1";

/// Shows folders at the side of Windows Explorer. Several people may have one with the same user of Windows.
pub struct Explorer {
    pub runtime: Handle,
}

/// Files can be opened for as long as this lives.
pub struct Mounted {
    connection: Connection<Answers>,
    disk: Arc<WindowsDisk>,
    _previews: Option<Previews>,
}

fn id(person: Uuid) -> io::Result<SyncRootId> {
    let user = SecurityId::current_user().map_err(plain)?;
    let id = SyncRootIdBuilder::new(PROVIDER).user_security_id(user).account_name(person.simple().to_string());
    Ok(id.build())
}

/// Windows gets confused when several folders come at the same moment, also from other programs. Then it leaves half of
/// one behind, and the next try works. One that `is_there` already stays as it is, because Windows deletes what is not
/// here as a whole when it lets go of a folder.
fn register(id: &SyncRootId, info: &SyncRootInfo, is_there: bool) -> io::Result<()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock();
    let mut tries = 0;
    loop {
        let Err(error) = id.register(info.clone()) else { return Ok(()) };
        tries += 1;
        tracing::debug!(%error, tries, "Windows did not take the folder");
        if !is_there {
            forget(id)?;
        }
        if tries == 5 {
            return Err(plain(error));
        }
        thread::sleep(Duration::from_millis(100 * tries));
    }
}

/// Fine if Windows does not know it, or only half of it.
fn forget(id: &SyncRootId) -> io::Result<()> {
    match id.unregister().map_err(plain) {
        Err(error) if error.raw_os_error() != Some(ERROR_NOT_FOUND.0 as i32) => Err(error),
        _ => Ok(()),
    }
}

/// Whether Windows takes this folder itself for one of ours, and not only remembers that there was one with its path.
fn is_root(path: &Path) -> io::Result<bool> {
    let folder = match OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
    {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        folder => folder?,
    };
    folder.in_sync_root().map_err(plain)
}

/// Nothing is left of the folder but what Windows remembers.
fn forget_ghost(id: &SyncRootId) {
    if let Err(error) = forget(id) {
        tracing::debug!(%error, "Windows still remembers a folder that is gone");
    }
}

impl Show for Explorer {
    type Shown = Mounted;

    fn show(&self, place: &Place, session: &Session, news: UnboundedSender<News>) -> io::Result<Mounted> {
        let Place { person, path, name, icon, .. } = place;
        let id = id(*person)?;
        let old = id.info().ok();
        if let Some(old) = old.as_ref().map(SyncRootInfo::path).filter(|old| old != path)
            && is_root(&old)?
        {
            WindowsDisk::new(&old)?.make_whole("")?;
            forget(&id)?;
        }
        let is_there = is_root(path)?;
        if !is_there && old.is_some() {
            forget_ghost(&id);
        }
        fs::create_dir_all(path)?;
        let is_same = is_there
            && old.is_some_and(|old| {
                (old.path(), old.display_name(), old.icon(), old.version())
                    == (path.clone(), name.into(), icon.into(), VERSION.into())
            });
        // Windows goes through the whole folder again when it hears of it once more.
        if !is_same {
            let info = SyncRootInfo::default()
                .with_display_name(name)
                .with_icon(icon)
                .with_version(VERSION)
                .with_allow_pinning(true)
                .with_population_type(PopulationType::AlwaysFull)
                // Programs could read the beginning before all of it is here. In practice Windows asks for the whole
                // file when somebody opens it, probably to look for viruses.
                .with_hydration_type(HydrationType::Progressive)
                // Windows may let go of what nobody opened for long when the disk is nearly full.
                .with_hydration_policy(HydrationPolicy::AutoDehydrationAllowed)
                .with_path(path)
                .map_err(plain)?;
            register(&id, &info, is_there)?;
        }
        let disk = Arc::new(WindowsDisk::new(path)?);
        let answers = Answers {
            session: session.clone(),
            runtime: self.runtime.clone(),
            root: path.clone(),
            news,
            fetching: Arc::default(),
        };
        let connection = Listening::new().connect(path, answers).map_err(plain)?;
        if !is_there {
            tell(Told::NewFolder, path);
        }
        let previews =
            Previews::new(&id.to_os_string().to_string_lossy(), *person, session.clone(), self.runtime.clone());
        // Without them it shows the same sign for all photos, and everything else works.
        let previews = previews.inspect_err(|error| tracing::warn!(%error, "Explorer cannot ask for previews"));
        Ok(Mounted { connection, disk, _previews: previews.ok() })
    }

    fn take_away(&self, place: &Place, mounted: Option<Mounted>) -> io::Result<Left> {
        let id = id(place.person)?;
        if is_root(&place.path)? {
            let disk = match &mounted {
                Some(mounted) => mounted.disk.clone(),
                None => Arc::new(WindowsDisk::new(&place.path)?),
            };
            clear(&*disk, "")?;
            // While somebody can still answer when Windows asks for the rest.
            disk.make_whole("")?;
            drop((mounted, disk));
            forget(&id)?;
        } else {
            drop(mounted);
            forget_ghost(&id);
        }
        let left = if gone(&place.path) { Left::Nothing } else { Left::Files };
        tell(if left == Left::Nothing { Told::NoFolder } else { Told::ChangedInside }, &place.path);
        Ok(left)
    }
}

/// Only what the system put there itself goes with the folder.
fn gone(path: &Path) -> bool {
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(is_litter) {
            let _ = fs::remove_file(entry.path());
        }
    }
    match fs::remove_dir(path) {
        Err(error) => error.kind() == io::ErrorKind::NotFound,
        Ok(()) => true,
    }
}

impl Shown for Mounted {
    type Disk = WindowsDisk;

    fn disk(&self) -> Arc<WindowsDisk> {
        self.disk.clone()
    }

    fn say(&self, now: &Now) {
        let status = match now.going {
            Going::Starting => ProviderStatus::PopulateNamespace,
            Going::Well if now.state.busy > 0 => ProviderStatus::SyncIncremental,
            Going::Well => ProviderStatus::Idle,
            Going::Away => ProviderStatus::ConnectivityLost,
            Going::SignedOut | Going::Broken(_) => ProviderStatus::Error,
        };
        if let Err(error) = self.connection.set_status(status) {
            tracing::debug!(%error, "Windows does not take the state of the folder");
        }
    }
}
