//! The folder as a place of its own at the side of Explorer.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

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
use crate::disk::clear;

const PROVIDER: &str = "PrivateHomeHub";

/// Another number makes Windows take over how the folder should behave.
const VERSION: &str = "1";

/// The folder of one person. Several people may have one with the same user of Windows.
#[derive(Debug, Clone)]
pub struct Root {
    pub person: Uuid,
    pub path: PathBuf,
    /// What Explorer calls it.
    pub name: String,
    /// An `.ico` file, or a program and the number of its icon like `C:\homehub.exe,0`.
    pub icon: String,
}

/// Files can be opened for as long as this lives.
pub struct Mounted {
    connection: Connection<Answers>,
    pub disk: Arc<WindowsDisk>,
}

impl Root {
    fn id(person: Uuid) -> io::Result<SyncRootId> {
        let user = SecurityId::current_user().map_err(plain)?;
        let id = SyncRootIdBuilder::new(PROVIDER).user_security_id(user).account_name(person.simple().to_string());
        Ok(id.build())
    }

    /// Shows the folder in Explorer. Takes a moment, so not for a thread that somebody waits for.
    pub fn mount(
        &self,
        session: Session,
        runtime: Handle,
        news: UnboundedSender<Option<String>>,
    ) -> io::Result<Mounted> {
        fs::create_dir_all(&self.path)?;
        let id = Self::id(self.person)?;
        let old = id.info().ok();
        let is_same = old.as_ref().is_some_and(|old| {
            (old.path(), old.display_name(), old.icon(), old.version())
                == (self.path.clone(), (&self.name).into(), (&self.icon).into(), VERSION.into())
        });
        // Windows goes through the whole folder again when it hears of it once more.
        if !is_same {
            if old.is_some_and(|old| old.path() != self.path) {
                id.unregister().map_err(plain)?;
            }
            let info = SyncRootInfo::default()
                .with_display_name(&self.name)
                .with_icon(&self.icon)
                .with_version(VERSION)
                .with_allow_pinning(true)
                .with_population_type(PopulationType::AlwaysFull)
                // A film begins to play before all of it is here.
                .with_hydration_type(HydrationType::Progressive)
                // Windows may let go of what nobody opened for long when the disk is nearly full.
                .with_hydration_policy(HydrationPolicy::AutoDehydrationAllowed)
                .with_path(&self.path)
                .map_err(plain)?;
            id.register(info).map_err(plain)?;
        }
        let disk = Arc::new(WindowsDisk::new(&self.path)?);
        let answers = Answers { session, runtime, root: self.path.clone(), news, fetching: Arc::default() };
        let connection = Listening::new().connect(&self.path, answers).map_err(plain)?;
        Ok(Mounted { connection, disk })
    }

    /// Takes the folder out of Explorer, with everything in it that the hub has as well. Something else that is still in
    /// it stays there. `true` if nothing is left.
    pub fn remove(&self, mounted: Mounted) -> io::Result<bool> {
        let is_empty = clear(&*mounted.disk, "")?;
        drop(mounted);
        Self::id(self.person)?.unregister().map_err(plain)?;
        Ok(is_empty && gone(&self.path))
    }
}

fn gone(path: &Path) -> bool {
    let litter = fs::read_dir(path).into_iter().flatten().flatten();
    for entry in litter {
        let _ = fs::remove_file(entry.path());
    }
    fs::remove_dir(path).is_ok()
}

impl Mounted {
    /// Explorer shows that nothing can be fetched while the hub is away.
    pub fn say(&self, status: ProviderStatus) {
        if let Err(error) = self.connection.set_status(status) {
            tracing::debug!(%error, "Windows does not take the state of the folder");
        }
    }
}
