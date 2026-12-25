//! Works for as long as somebody lets it. The hub says what to do on a line of its own, and hears what came of it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::{StreamExt, future::Either, poll};
use hub_client::{
    Error, Worker,
    protocol::ai::computers::{AboutComputer, Ask, ComputerCall, ComputerEvent, ComputerReady, ComputerResult, Told},
};
use hub_python::Python;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::{
    sync::{mpsc, watch},
    task::AbortHandle,
    time::sleep,
};
use uuid::Uuid;

use crate::{
    about::{programs, system},
    commands::{Commands, Happened},
    folders::Folders,
    history::History,
    lock,
    pages::Pages,
    parcels,
    shell::Shell,
    tools::Tools,
};

/// The AI thinks between two calls, so the computer does not go to sleep right after one.
const RESTS_AFTER: Duration = Duration::from_secs(10 * 60);
/// Between two attempts to say how a command is getting on.
const BEFORE_AGAIN: Duration = Duration::from_secs(2);

type Running = Arc<Mutex<HashMap<Uuid, AbortHandle>>>;

/// Does what the AI asks this computer for.
pub struct Hands {
    worker: Worker,
    tools: Tools,
    happened: Mutex<Option<mpsc::UnboundedReceiver<Happened>>>,
    running: Running,
    /// Counts the calls that began and ended.
    calls: watch::Sender<u64>,
    is_busy: watch::Sender<bool>,
}

impl Hands {
    /// Without a history nothing can be undone, but everything else works.
    pub fn new(
        worker: Worker,
        folders: Arc<Folders>,
        history: Option<Arc<History>>,
        pages: Pages,
        python: Python,
    ) -> Arc<Self> {
        let (tell, happened) = mpsc::unbounded_channel();
        let commands = Commands::new(tell);
        let python = Arc::new(python);
        let tools = Tools { folders, history, commands, pages, python, desks: Mutex::default() };
        Arc::new(Self {
            worker,
            tools,
            happened: Mutex::new(Some(happened)),
            running: Running::default(),
            calls: watch::Sender::default(),
            is_busy: watch::Sender::default(),
        })
    }

    /// Works for as long as it is polled, and returns when this computer is signed out. Whoever drops it stops everything
    /// it does.
    pub async fn work(self: Arc<Self>) {
        let _stop = StopOnDrop(self.running.clone());
        let Some(happened) = lock(&self.happened).take() else { return };
        tokio::select! {
            () = self.listen() => {}
            () = self.tell(happened) => {}
            () = self.rest() => {}
        }
    }

    /// Whether the AI works here right now, so that the computer should stay awake.
    pub fn is_busy(&self) -> watch::Receiver<bool> {
        self.is_busy.subscribe()
    }

    async fn rest(&self) {
        let mut calls = self.calls.subscribe();
        loop {
            let is_busy = *self.is_busy.borrow();
            if is_busy && lock(&self.running).is_empty() {
                if tokio::time::timeout(RESTS_AFTER, calls.changed()).await.is_err() {
                    self.is_busy.send_replace(false);
                }
                continue;
            }
            let _ = calls.changed().await;
            if !is_busy {
                self.is_busy.send_replace(true);
            }
        }
    }

    async fn listen(self: &Arc<Self>) {
        let mut events = std::pin::pin!(self.worker.events());
        loop {
            let event = tokio::select! {
                event = events.next() => event,
                () = self.tools.folders.changed() => Some(ComputerEvent::Connected),
            };
            match event {
                // Calls may have come while there was no connection.
                Some(ComputerEvent::Connected) => self.is_ready().await,
                Some(ComputerEvent::Call { call }) => self.begin(call).await,
                Some(ComputerEvent::Cancel { id }) => {
                    if let Some(task) = lock(&self.running).remove(&id) {
                        task.abort();
                        self.calls.send_modify(|calls| *calls += 1);
                    }
                }
                Some(ComputerEvent::Hurry { conversation }) => self.tools.commands.hurry(conversation),
                Some(ComputerEvent::Ask { id, ask }) => {
                    let hands = self.clone();
                    tokio::spawn(async move {
                        let told = match hands.answer_from_afar(ask).await {
                            Ok(answer) => Told::Well { answer },
                            Err(why) => Told::Wrong { why },
                        };
                        // Whoever has asked does not wait for long, so there is no use in trying it again.
                        if let Err(error) = hands.worker.tell(id, &told).await {
                            tracing::info!("Nobody hears what they asked this computer for: {error}");
                        }
                    });
                }
                Some(ComputerEvent::ConversationDeleted { conversation }) => {
                    lock(&self.tools.desks).remove(&conversation);
                    self.tools.commands.forget(conversation);
                    self.tools.pages.close(conversation).await;
                    self.tools.folders.forget_own(conversation);
                }
                Some(ComputerEvent::Unknown) => {}
                None => return,
            }
        }
    }

    /// What somebody asks for from another device, and what the hub needs for the AI.
    async fn answer_from_afar(&self, ask: Ask) -> Result<Value, String> {
        let (worker, folders) = (&self.worker, &self.tools.folders);
        match ask {
            Ask::Fetch { folder, name, parcel } => {
                parcels::fetch(worker, folders, &folder, &name, parcel).await.map(Value::String)
            }
            Ask::Send { folder, path, parcel } => {
                parcels::send(worker, folders, &folder, &path, parcel).await.map(|()| Value::Null)
            }
            ask => self.tools.answer(ask, false).await,
        }
    }

    /// Tells the hub what this computer is, and takes on what waits for it.
    async fn is_ready(self: &Arc<Self>) {
        let folders = &self.tools.folders;
        let programs = tokio::task::spawn_blocking(programs).await.unwrap_or_default();
        let ready = ComputerReady {
            running: lock(&self.running).keys().copied().collect(),
            about: AboutComputer {
                system: system().into(),
                shell: Shell::here().name().into(),
                programs,
                has_sandbox: hub_sandbox::is_possible(),
                is_for_every_chat: folders.is_for_every_chat(),
                is_shared: folders.is_shared(),
            },
            folders: folders.all().iter().map(|folder| folder.to_string_lossy().into_owned()).collect(),
        };
        match self.worker.ready(&ready).await {
            Ok(calls) => {
                for call in calls {
                    self.begin(call).await;
                }
            }
            Err(error) => tracing::warn!("This computer cannot work for the AI: {error}"),
        }
    }

    /// Tells the hub what happens here by itself.
    async fn tell(&self, mut happened: mpsc::UnboundedReceiver<Happened>) {
        while let Some(happened) = happened.recv().await {
            match happened {
                Happened::Now(command, again) => {
                    // The hub may have too much to do for a moment. Until then there is more to tell, so only the newest counts.
                    if self.worker.runs(&command).await.is_err() {
                        tokio::spawn(async move {
                            sleep(BEFORE_AGAIN).await;
                            again.notify_one();
                        });
                    }
                }
                Happened::News(conversation, news) => {
                    let worker = self.worker.clone();
                    tokio::spawn(until_it_works(move || {
                        let (worker, news) = (worker.clone(), news.clone());
                        async move { worker.news(conversation, &news).await }
                    }));
                }
            }
        }
    }

    /// Calls take their turn in the order in which they come, so this has to be called one after another.
    async fn begin(self: &Arc<Self>, call: ComputerCall) {
        if lock(&self.running).contains_key(&call.id) {
            return;
        }
        let (id, hands) = (call.id, self.clone());
        let lane = self.tools.desk(call.conversation).turn.clone();
        let mut turn = if changes(&call.name) {
            Either::Left(Box::pin(async move { drop_later(lane.write_owned().await) }))
        } else {
            Either::Right(Box::pin(async move { drop_later(lane.read_owned().await) }))
        };
        // From now on it stands in line.
        let first = poll!(&mut turn);
        let task = tokio::spawn(async move {
            let turn = match first {
                std::task::Poll::Ready(turn) => turn,
                std::task::Poll::Pending => turn.await,
            };
            let result = hands.tools.perform(call).await.unwrap_or_else(|problem| ComputerResult {
                output: problem,
                failed: true,
                ..Default::default()
            });
            drop(turn);
            // The hub may be away for a moment, and doing it a second time could do harm.
            until_it_works(|| hands.worker.result(id, &result)).await;
            lock(&hands.running).remove(&id);
            hands.calls.send_modify(|calls| *calls += 1);
        });
        lock(&self.running).insert(id, task.abort_handle());
        self.calls.send_modify(|calls| *calls += 1);
    }

    /// What the AI looks at while it makes something.
    pub fn pages(&self) -> &Pages {
        &self.tools.pages
    }

    /// What somebody at this computer asks for in the app that runs here. Each [`Ask`] says what it is answered with.
    pub async fn answer<T: DeserializeOwned>(&self, ask: Ask) -> Result<T, String> {
        serde_json::from_value(self.tools.answer(ask, true).await?).map_err(|error| error.to_string())
    }
}

struct StopOnDrop(Running);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        lock(&self.0).drain().for_each(|(_, task)| task.abort());
    }
}

/// Both kinds of turns are only there to be dropped.
fn drop_later(turn: impl Send + 'static) -> Box<dyn Send> {
    Box::new(turn)
}

fn changes(name: &str) -> bool {
    matches!(name, "write_file" | "edit_file" | "run_command" | "run_python")
}

/// The hub may be away for a moment.
async fn until_it_works<T: Future<Output = Result<(), Error>>>(send: impl Fn() -> T) {
    for wait in [1, 2, 5, 10, 30, 60, 120, 300] {
        match send().await {
            Ok(()) | Err(Error::Refused(_)) => break,
            Err(_) => tokio::time::sleep(Duration::from_secs(wait)).await,
        }
    }
}
