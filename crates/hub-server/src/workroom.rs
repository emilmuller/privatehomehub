//! Lets the AI work on the hub itself, with the same code as on the computers of people. What that may do here is said in
//! [`hub_agent::Workroom`]'s crate, and `hub-local` keeps to it even if the AI asks for more.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use futures::{FutureExt, StreamExt, future::BoxFuture, stream::BoxStream};
use hub_agent::{HubLine, Workroom};
use hub_client::Error;
use hub_local::{Calls, Folders, Hands, History, Line, Pages, Python, Runner};
use hub_protocol::ai::{
    computer::{ComputerNews, RunningCommand},
    computers::{AboutComputer, ComputerCall, ComputerEvent, ComputerReady, ComputerResult, Told},
};
use hub_web::ApiError;
use tokio::{fs::File, io::AsyncWriteExt};
use uuid::Uuid;

/// Tells the hub from the app, when both run on one computer.
const MACHINE: &str = "hub";

pub struct OnTheHub {
    place: PathBuf,
    /// One for everybody, because nobody's data is in it.
    python: Arc<Python>,
}

impl OnTheHub {
    /// Nothing if this system can't shut in a script. There is no use in asking whether it may run without that.
    pub fn open(place: PathBuf) -> Option<Arc<dyn Workroom>> {
        if !hub_local::has_sandbox() {
            tracing::warn!("The assistant can't run Python on the hub, because this system has no sandbox for it");
            return None;
        }
        let python = Arc::new(Python::new(place.join("python")));
        Some(Arc::new(Self { place, python }))
    }

    fn room(&self, room: Uuid) -> PathBuf {
        self.place.join("rooms").join(room.to_string())
    }
}

impl Workroom for OnTheHub {
    fn about(&self) -> AboutComputer {
        AboutComputer {
            machine: MACHINE.into(),
            system: hub_local::system().into(),
            has_sandbox: true,
            is_for_every_chat: true,
            ..AboutComputer::default()
        }
    }

    fn work(&self, room: Uuid, line: HubLine) -> BoxFuture<'static, ()> {
        let (place, python) = (self.room(room), self.python.clone());
        async move {
            if let Err(error) = private(&place) {
                tracing::error!("The assistant can't work on the hub: {error}");
                return;
            }
            let folders = Folders::on_the_hub(&place, room);
            let history = History::open(&place.join("changes.redb"));
            let history = history.inspect_err(|error| tracing::warn!("Nothing can be undone: {error}")).ok();
            let calls = Calls::open(&place.join("calls.redb"));
            let calls = calls.inspect_err(|error| tracing::warn!("Calls cannot be written down: {error}")).ok();
            // Both are only needed on computers, and do nothing until then.
            let pages = Pages::new(place.join("browser"));
            let runner = Runner::new(place.clone(), place.join("commands"));
            let line = Inside(line);
            let hands = Hands::new(line, Arc::new(folders), history.map(Arc::new), calls, pages, python, runner);
            hands.stand_for(MACHINE);
            hands.work().await;
        }
        .boxed()
    }

    fn has(&self, room: Uuid) -> bool {
        self.room(room).exists()
    }

    fn forget(&self, room: Uuid) -> std::io::Result<()> {
        match std::fs::remove_dir_all(self.room(room)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Nobody else on this computer may look into it.
fn private(place: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(place)?;
    #[cfg(unix)]
    std::fs::set_permissions(place, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// The line that has no connection in between.
struct Inside(HubLine);

type Said<'a, T = ()> = BoxFuture<'a, Result<T, Error>>;

fn refused(error: ApiError) -> Error {
    Error::Refused(error.problem)
}

fn on_disk(error: std::io::Error) -> Error {
    Error::Disk(Arc::new(error))
}

impl Line for Inside {
    fn events(&self) -> BoxStream<'static, ComputerEvent> {
        self.0.events()
    }

    fn ready<'a>(&'a self, ready: &'a ComputerReady) -> Said<'a, Vec<ComputerCall>> {
        async { self.0.ready(ready).await.map_err(refused) }.boxed()
    }

    fn result<'a>(&'a self, call: Uuid, result: &'a ComputerResult) -> Said<'a> {
        async move { self.0.result(call, result).await.map_err(refused) }.boxed()
    }

    fn tell<'a>(&'a self, ask: Uuid, told: &'a Told) -> Said<'a> {
        async move { self.0.tell(ask, told).map_err(refused) }.boxed()
    }

    fn runs<'a>(&'a self, command: &'a RunningCommand) -> Said<'a> {
        async { self.0.runs(command).await.map_err(refused) }.boxed()
    }

    fn news<'a>(&'a self, conversation: Uuid, news: &'a ComputerNews) -> Said<'a> {
        async move { self.0.news(conversation, news).await.map_err(refused) }.boxed()
    }

    fn fetch<'a>(&'a self, parcel: Uuid, into: &'a mut File) -> Said<'a> {
        async move {
            let mut parts = self.0.open(parcel).await.map_err(refused)?;
            while let Some(part) = parts.next().await {
                let part = part.map_err(|error| on_disk(std::io::Error::other(error)))?;
                into.write_all(&part).await.map_err(on_disk)?;
            }
            into.flush().await.map_err(on_disk)
        }
        .boxed()
    }

    fn send<'a>(&'a self, parcel: Uuid, file: &'a Path) -> Said<'a> {
        async move { self.0.send(parcel, file).await.map_err(refused) }.boxed()
    }
}
