//! Others at home who borrow this computer, because its owner lets them. The hub says who they are.
//!
//! The AI works here for each of them with [`Hands`] of its own: with a line to the hub, folders, a history and a browser
//! that nobody else has. Everything of theirs is in one folder, and they never get out of it: tools for files stay in
//! there, see [`Folders`], and programs only run in a sandbox, see [`Runner::for_somebody_else`].
//!
//! When somebody may not use it any more, everything ends that runs for them. Their files stay.

use std::{collections::HashMap, fs, path::PathBuf, sync::Arc};

use hub_client::Worker;
use hub_python::Python;
use hub_shell::Runner;
use parking_lot::Mutex;
use tokio::{sync::watch, task::AbortHandle};
use uuid::Uuid;

use crate::{
    calls::Calls, commands::Turns, folders::Folders, hands::Hands, history::History, pages::Pages, tools::Tools,
};

pub struct Others {
    worker: Worker,
    /// Everybody has a folder in here.
    place: PathBuf,
    shared: Shared,
    machine: Option<String>,
    there: Mutex<HashMap<Uuid, Space>>,
    /// Counts up when somebody begins or ends to work.
    changes: watch::Sender<u64>,
}

/// What there is once on a computer, for everybody who uses it.
#[derive(Clone)]
pub struct Shared {
    /// What is installed is there for everybody.
    pub python: Arc<Python>,
    pub runner: Arc<Runner>,
    /// Two builds of two people are as slow as those of one.
    pub turns: Arc<Turns>,
}

/// What somebody has here. It stays open, because a second one could not open the same files.
struct Space {
    history: Option<Arc<History>>,
    book: Option<Arc<Calls>>,
    at_work: Option<AtWork>,
}

struct AtWork {
    hands: Arc<Hands>,
    tasks: [AbortHandle; 2],
}

impl Others {
    pub fn new(
        worker: Worker,
        place: PathBuf,
        tools: &Tools,
        machine: Option<String>,
        changes: watch::Sender<u64>,
    ) -> Self {
        let (python, runner, turns) = (tools.python.clone(), tools.runner.clone(), tools.commands.turns.clone());
        Self { worker, place, shared: Shared { python, runner, turns }, machine, there: Mutex::default(), changes }
    }

    /// From now on, it works for these people and nobody else.
    pub fn open_to(&self, people: &[Uuid]) {
        let mut there = self.there.lock();
        for (person, space) in &mut *there {
            if !people.contains(person)
                && let Some(gone) = space.at_work.take()
            {
                gone.end();
            }
        }
        for person in people {
            if there.get(person).is_some_and(|space| space.at_work.is_some()) {
                continue;
            }
            let place = self.place.join(folder_of(*person));
            if let Err(error) = fs::create_dir_all(place.join(FILES)) {
                tracing::warn!("Somebody else can't use this computer: {error}");
                continue;
            }
            let space = there.entry(*person).or_insert_with(|| Space::open(&place));
            space.at_work = Some(self.begin(*person, place, space));
        }
    }

    fn begin(&self, person: Uuid, place: PathBuf, space: &Space) -> AtWork {
        let files = place.join(FILES);
        let runner = self.shared.runner.for_somebody_else(place.join("commands"), files.clone());
        let hands = Hands::with(
            self.worker.on_behalf_of(person),
            Arc::new(Folders::of_somebody_else(place.join("folders.json"), person, files)),
            space.history.clone(),
            space.book.clone(),
            Pages::new(place.join("browser")),
            Shared { runner: Arc::new(runner), ..self.shared.clone() },
        );
        if let Some(machine) = &self.machine {
            hands.stand_for(machine);
        }
        let working = tokio::spawn(hands.clone().work());
        let (mut is_busy, changes) = (hands.is_busy(), self.changes.clone());
        let watching = tokio::spawn(async move {
            while is_busy.changed().await.is_ok() {
                changes.send_modify(|changes| *changes += 1);
            }
        });
        AtWork { hands, tasks: [working.abort_handle(), watching.abort_handle()] }
    }

    /// Whether the AI does something here for one of them right now.
    pub fn are_busy(&self) -> bool {
        self.there.lock().values().filter_map(|space| space.at_work.as_ref()).any(|one| *one.hands.is_busy().borrow())
    }

    /// Ends their browsers, which would go on without this program.
    pub async fn stop(&self) {
        let gone: Vec<_> = self.there.lock().values_mut().filter_map(|space| space.at_work.take()).collect();
        for one in &gone {
            one.tasks.iter().for_each(AbortHandle::abort);
        }
        futures::future::join_all(gone.iter().map(|one| one.hands.stop())).await;
    }
}

const FILES: &str = "files";

/// Windows does not get along with long paths, so it is only the part of the id that nobody else has.
fn folder_of(person: Uuid) -> String {
    person.simple().to_string()[20..].to_owned()
}

impl Space {
    fn open(place: &std::path::Path) -> Self {
        let history = History::open(&place.join("changes.redb"));
        let history = history.inspect_err(|error| tracing::warn!("Nothing of theirs can be undone: {error}")).ok();
        let book = Calls::open(&place.join("calls.redb"));
        let book = book.inspect_err(|error| tracing::warn!("Their calls cannot be written down: {error}")).ok();
        Self { history: history.map(Arc::new), book: book.map(Arc::new), at_work: None }
    }
}

impl AtWork {
    fn end(self) {
        self.tasks.iter().for_each(AbortHandle::abort);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { self.hands.stop().await });
        }
    }
}
