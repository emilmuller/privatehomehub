//! The folder as a place of its own at the side of Explorer.

use std::{fs, io, path::Path, sync::Arc};

use cloud_filter::{
    ext::ProviderStatus,
    root::{
        Connection, HydrationPolicy, HydrationType, PopulationType, SecurityId, Session as Listening, SyncRootId,
        SyncRootIdBuilder, SyncRootInfo,
    },
};
use hub_client::Session;
use tokio::{runtime::Handle, sync::mpsc::UnboundedSender};
use uuid::Uuid;

use super::{WindowsDisk, answers::Answers, plain};
use crate::{
    disk::clear,
    drive::{Going, Now, Place, Show, Shown},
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
}

fn id(person: Uuid) -> io::Result<SyncRootId> {
    let user = SecurityId::current_user().map_err(plain)?;
    let id = SyncRootIdBuilder::new(PROVIDER).user_security_id(user).account_name(person.simple().to_string());
    Ok(id.build())
}

impl Show for Explorer {
    type Shown = Mounted;

    fn show(&self, place: &Place, session: &Session, news: UnboundedSender<Option<String>>) -> io::Result<Mounted> {
        let Place { person, path, name, icon, .. } = place;
        fs::create_dir_all(path)?;
        let id = id(*person)?;
        let old = id.info().ok();
        let is_same = old.as_ref().is_some_and(|old| {
            (old.path(), old.display_name(), old.icon(), old.version())
                == (path.clone(), name.into(), icon.into(), VERSION.into())
        });
        // Windows goes through the whole folder again when it hears of it once more.
        if !is_same {
            if old.is_some_and(|old| old.path() != *path) {
                id.unregister().map_err(plain)?;
            }
            let info = SyncRootInfo::default()
                .with_display_name(name)
                .with_icon(icon)
                .with_version(VERSION)
                .with_allow_pinning(true)
                .with_population_type(PopulationType::AlwaysFull)
                // A film begins to play before all of it is here.
                .with_hydration_type(HydrationType::Progressive)
                // Windows may let go of what nobody opened for long when the disk is nearly full.
                .with_hydration_policy(HydrationPolicy::AutoDehydrationAllowed)
                .with_path(path)
                .map_err(plain)?;
            id.register(info).map_err(plain)?;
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
        Ok(Mounted { connection, disk })
    }

    fn take_away(&self, place: &Place, mounted: Mounted) -> io::Result<bool> {
        let is_empty = clear(&*mounted.disk, "")?;
        drop(mounted);
        id(place.person)?.unregister().map_err(plain)?;
        Ok(is_empty && gone(&place.path))
    }
}

/// Only what the system put there itself goes with the folder.
fn gone(path: &Path) -> bool {
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(is_litter) {
            let _ = fs::remove_file(entry.path());
        }
    }
    fs::remove_dir(path).is_ok()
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
