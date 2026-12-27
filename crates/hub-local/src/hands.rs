//! Works for as long as somebody lets it. The hub says what to do on a line of its own, and hears what came of it.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use futures::{StreamExt, future::Either, poll};
use hub_client::{
    Error, Worker,
    protocol::{
        ProblemCode,
        ai::computers::{
            AboutComputer, Ask, COPIES_STAY, ComputerCall, ComputerEvent, ComputerReady, ComputerResult, Step, Told,
        },
    },
};
use hub_python::Python;
use hub_shell::Runner;
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::{
    sync::{Notify, mpsc, oneshot, watch},
    task::AbortHandle,
    time::sleep,
};
use uuid::Uuid;

use crate::{
    about::{Strength, machine, programs, strength, system},
    calls::{self, Calls, Earlier, Letter, only_looks},
    commands::{Commands, Happened, Turns},
    copies,
    folders::Folders,
    history::{History, Trouble},
    line::Line,
    others::{Others, Shared},
    pages::Pages,
    parcels,
    tools::Tools,
};

/// The AI thinks between two calls, so the computer does not go to sleep right after one.
const RESTS_AFTER: Duration = Duration::from_secs(10 * 60);
/// How often to look whether commands in the background still do something.
const LOOKS_AGAIN: Duration = Duration::from_secs(30);
/// Between two looks for copies that nobody uses.
const TIDIES_UP: Duration = Duration::from_secs(60 * 60);
/// Between two attempts to say how a command is getting on.
const BEFORE_AGAIN: Duration = Duration::from_secs(2);
/// Between two attempts to give the hub a result, once it has been away for a while.
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// So often the hub may fail with something before it gets something simpler instead.
const MOST_FAILURES: usize = 5;

/// The calls that this computer has taken on, and what the hub does not know yet.
#[derive(Default)]
struct Taken {
    working: HashMap<Uuid, AbortHandle>,
    /// Results and news that the hub still has to hear.
    done: HashMap<Uuid, AbortHandle>,
    /// All since this program began. The hub may say a call twice when a connection comes back.
    ever: HashSet<Uuid>,
}

/// Does what the AI asks this computer for.
pub struct Hands {
    worker: Box<dyn Line>,
    tools: Tools,
    happened: Mutex<Option<mpsc::UnboundedReceiver<Happened>>>,
    /// None if nothing can be written down here. Then a call can begin a second time after a restart.
    book: Option<Arc<Calls>>,
    taken: Arc<Mutex<Taken>>,
    /// Whether the hub knows by now what this computer is.
    was_ready: watch::Sender<bool>,
    /// Wakes whoever wants to give the hub a result, because it is there again.
    is_there: Notify,
    /// Counts what began and ended.
    changes: watch::Sender<u64>,
    is_busy: watch::Sender<bool>,
    /// Another computer than this one, see [`Self::stand_for`].
    stands_for: OnceLock<String>,
    /// Those who borrow this computer, see [`Self::take_others`].
    others: OnceLock<Others>,
}

impl Hands {
    /// Without a history nothing can be undone, but everything else works.
    pub fn new(
        worker: impl Line,
        folders: Arc<Folders>,
        history: Option<Arc<History>>,
        book: Option<Calls>,
        pages: Pages,
        python: impl Into<Arc<Python>>,
        runner: Runner,
    ) -> Arc<Self> {
        let turns = Arc::new(Turns::for_all(strength()));
        let shared = Shared { python: python.into(), runner: Arc::new(runner), turns };
        Self::with(worker, folders, history, book.map(Arc::new), pages, shared)
    }

    pub(crate) fn with(
        worker: impl Line,
        folders: Arc<Folders>,
        history: Option<Arc<History>>,
        book: Option<Arc<Calls>>,
        pages: Pages,
        shared: Shared,
    ) -> Arc<Self> {
        let (tell, happened) = mpsc::unbounded_channel();
        let Shared { python, runner, turns } = shared;
        let commands = Commands::new(tell, book.clone(), turns);
        let tools = Tools { folders, history, commands, pages, python, runner, desks: Mutex::default() };
        Arc::new(Self {
            worker: Box::new(worker),
            tools,
            happened: Mutex::new(Some(happened)),
            book,
            taken: Arc::default(),
            was_ready: watch::Sender::new(false),
            is_there: Notify::new(),
            changes: watch::Sender::default(),
            is_busy: watch::Sender::default(),
            stands_for: OnceLock::new(),
            others: OnceLock::new(),
        })
    }

    /// Lets this computer work for others at home too, as soon as its owner says so on the hub. Each of them has a folder
    /// in `place` for everything that is theirs. Has to be called before the work begins, with the line of its owner.
    pub fn take_others(&self, worker: Worker, place: PathBuf) {
        let (machine, changes) = (self.stands_for.get().cloned(), self.changes.clone());
        let _ = self.others.set(Others::new(worker, place, &self.tools, machine, changes));
    }

    /// Lets these hands stand for another computer than the one they are on, so that a test can have several.
    pub fn stand_for(&self, machine: &str) {
        let _ = self.stands_for.set(machine.into());
    }

    /// Works for as long as it is polled, and returns when this computer is signed out. Whoever drops it stops everything
    /// it does.
    pub async fn work(self: Arc<Self>) {
        let _stop = StopOnDrop(self.taken.clone());
        let _others = OthersEndToo(&self);
        let Some(happened) = self.happened.lock().take() else { return };
        self.take_up_earlier().await;
        tokio::select! {
            () = self.listen() => {}
            () = self.tell(happened) => {}
            () = self.rest() => {}
            () = self.tidy_up() => {}
        }
    }

    /// On the hub itself, copies of what it has would take up its disk.
    async fn tidy_up(&self) {
        let folders = &self.tools.folders;
        if !folders.is_the_hub() {
            return std::future::pending().await;
        }
        loop {
            let folders = folders.clone();
            let unused_since = Timestamp::now() - SignedDuration::from_hours(24 * COPIES_STAY);
            let _ = tokio::task::spawn_blocking(move || folders.delete_copies(unused_since)).await;
            sleep(TIDIES_UP).await;
        }
    }

    /// Whether the AI works here right now, so that the computer should stay awake.
    pub fn is_busy(&self) -> watch::Receiver<bool> {
        self.is_busy.subscribe()
    }

    async fn rest(&self) {
        let mut changes = self.changes.subscribe();
        let mut last = None::<Instant>;
        loop {
            let is_borrowed = self.others.get().is_some_and(Others::are_busy);
            if is_borrowed || !self.taken.lock().working.is_empty() || self.tools.commands.are_at_work(RESTS_AFTER) {
                last = Some(Instant::now());
            }
            let is_busy = last.is_some_and(|last| last.elapsed() < RESTS_AFTER);
            self.is_busy.send_if_modified(|was_busy| std::mem::replace(was_busy, is_busy) != is_busy);
            if is_busy {
                let _ = tokio::time::timeout(LOOKS_AGAIN, changes.changed()).await;
            } else {
                let _ = changes.changed().await;
            }
        }
    }

    /// What was still open when this program ended the last time. Nothing of it begins again.
    async fn take_up_earlier(self: &Arc<Self>) {
        let Earlier { results, news } = self.write_down(|book| book.earlier()).await.unwrap_or_default();
        for (id, result) in results {
            self.taken.lock().ever.insert(id);
            self.hand_in(id, result);
        }
        for (id, letter) in news {
            self.post(id, letter);
        }
    }

    async fn write_down<T: Send + 'static>(
        &self,
        what: impl FnOnce(&Calls) -> Result<T, Trouble> + Send + 'static,
    ) -> Option<T> {
        calls::write_down(self.book.clone(), what).await
    }

    async fn listen(self: &Arc<Self>) {
        let mut events = self.worker.events();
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
                    let task = self.taken.lock().working.remove(&id);
                    if let Some(task) = task {
                        task.abort();
                        self.write_down(move |book| book.is_settled(id)).await;
                        self.changes.send_modify(|changes| *changes += 1);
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
                    self.tools.desks.lock().remove(&conversation);
                    self.tools.commands.forget(conversation);
                    self.tools.pages.close(conversation).await;
                    self.tools.folders.forget_own(conversation);
                }
                Some(ComputerEvent::OpenTo { people }) => {
                    if let Some(others) = self.others.get() {
                        others.open_to(&people);
                    }
                }
                Some(ComputerEvent::Unknown) => {}
                None => return,
            }
        }
    }

    /// What somebody asks for from another device, and what the hub needs for the AI.
    async fn answer_from_afar(&self, ask: Ask) -> Result<Value, String> {
        let (worker, folders) = (&*self.worker, &self.tools.folders);
        match ask {
            Ask::Fetch { folder, within, name, parcel } => {
                parcels::fetch(worker, folders, &folder, &within, &name, parcel).await.map(Value::String)
            }
            Ask::Send { folder, path, parcel } => {
                parcels::send(worker, folders, &folder, &path, parcel).await.map(|()| Value::Null)
            }
            Ask::SendFiles { folder, paths, parcel } => {
                copies::send_files(worker, folders, folder, paths, parcel).await.map(|()| Value::Null)
            }
            Ask::TakeFiles { folder, files, parcel, is_all_own, step } => {
                let wanted = copies::Wanted { folder, files, parcel, is_all_own, step };
                let taken = copies::take_files(worker, folders, self.tools.history.clone(), wanted).await?;
                serde_json::to_value(taken).map_err(|error| error.to_string())
            }
            ask => self.tools.answer(ask, false).await,
        }
    }

    /// Tells the hub what this computer is, and takes on what waits for it.
    async fn is_ready(self: &Arc<Self>) {
        let folders = &self.tools.folders;
        // The first time, this starts programs that tell it.
        let looked = tokio::task::spawn_blocking(|| (machine(), programs(), strength().clone()));
        let (machine, programs, Strength { processor, cores, memory, graphics }) = looked.await.unwrap_or_default();
        let running = {
            let taken = self.taken.lock();
            taken.working.keys().chain(taken.done.keys()).copied().collect()
        };
        let ready = ComputerReady {
            running,
            commands: self.tools.commands.running(),
            about: AboutComputer {
                machine: self.stands_for.get().cloned().unwrap_or(machine),
                system: system().into(),
                shell: hub_shell::shell_name().into(),
                programs,
                processor,
                cores,
                memory,
                graphics,
                has_sandbox: hub_sandbox::is_possible(),
                has_sandbox_for_commands: hub_shell::has_sandbox(),
                can_copy: true,
                is_for_every_chat: folders.is_for_every_chat(),
                is_shared: folders.is_shared(),
                takes_others: self.others.get().is_some(),
                // The hub knows.
                is_lent: false,
            },
            folders: folders.all().iter().map(|folder| folder.to_string_lossy().into_owned()).collect(),
        };
        match self.worker.ready(&ready).await {
            Ok(calls) => {
                self.was_ready.send_replace(true);
                self.is_there.notify_waiters();
                self.tools.commands.tell_again();
                for call in calls {
                    self.begin(call).await;
                }
            }
            Err(error) => tracing::warn!("This computer cannot work for the AI: {error}"),
        }
    }

    /// Tells the hub what happens here by itself.
    async fn tell(self: &Arc<Self>, mut happened: mpsc::UnboundedReceiver<Happened>) {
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
                Happened::Over => self.changes.send_modify(|changes| *changes += 1),
                Happened::News(conversation, news) => {
                    let (id, letter) = (Uuid::now_v7(), Letter { conversation, news });
                    let copy = letter.clone();
                    self.write_down(move |book| book.happened(id, &copy)).await;
                    self.post(id, letter);
                }
            }
        }
    }

    /// Calls take their turn in the order in which they come, so this has to be called one after another.
    async fn begin(self: &Arc<Self>, call: ComputerCall) {
        if !self.taken.lock().ever.insert(call.id) {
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
        let is_kept = !only_looks(&call.name);
        let step = Step { conversation: call.conversation, call: call.call.clone() };
        // Nobody can cancel it before it is among those that work.
        let (begin, begins) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _ = begins.await;
            let turn = match first {
                std::task::Poll::Ready(turn) => turn,
                std::task::Poll::Pending => turn.await,
            };
            if is_kept {
                hands.write_down(move |book| book.begins(id, step)).await;
            }
            let result = hands.tools.perform(call).await.unwrap_or_else(|problem| ComputerResult {
                output: problem,
                failed: true,
                ..Default::default()
            });
            if is_kept {
                let result = result.clone();
                hands.write_down(move |book| book.ended(id, result)).await;
            }
            drop(turn);
            hands.hand_in(id, result);
            hands.changes.send_modify(|changes| *changes += 1);
        });
        self.taken.lock().working.insert(id, task.abort_handle());
        let _ = begin.send(());
        self.changes.send_modify(|changes| *changes += 1);
    }

    /// Gives the hub a result, as soon as that works. It is only thrown away if the hub does not want it.
    fn hand_in(self: &Arc<Self>, id: Uuid, mut result: ComputerResult) {
        let hands = self.clone();
        let mut taken = self.taken.lock();
        let task = tokio::spawn(async move {
            let mut attempts = Attempts::begin(&hands).await;
            while let Err(error) = hands.worker.result(id, &result).await
                && attempts.is_there_another(&hands, error).await
            {
                // Something is wrong with it, and the AI must not wait for ever.
                if attempts.failures == MOST_FAILURES {
                    let output = "This finished, but the hub couldn't save the result. Check what it changed.".into();
                    result = ComputerResult { output, failed: true, ..Default::default() };
                }
            }
            hands.write_down(move |book| book.is_settled(id)).await;
            hands.taken.lock().done.remove(&id);
        });
        taken.working.remove(&id);
        taken.done.insert(id, task.abort_handle());
    }

    /// Tells the hub something for the AI, as soon as that works.
    fn post(self: &Arc<Self>, id: Uuid, letter: Letter) {
        let hands = self.clone();
        let mut taken = self.taken.lock();
        let task = tokio::spawn(async move {
            let mut attempts = Attempts::begin(&hands).await;
            while let Err(error) = hands.worker.news(letter.conversation, &letter.news).await
                && attempts.is_there_another(&hands, error).await
                && attempts.failures < MOST_FAILURES
            {}
            hands.write_down(move |book| book.is_heard(id)).await;
            hands.taken.lock().done.remove(&id);
        });
        taken.done.insert(id, task.abort_handle());
    }

    /// What the AI looks at while it makes something.
    pub fn pages(&self) -> &Pages {
        &self.tools.pages
    }

    /// Ends what would go on without this program: all commands and browsers, also those of others.
    pub async fn stop(&self) {
        self.tools.commands.stop_all();
        self.tools.pages.stop().await;
        if let Some(others) = self.others.get() {
            // They have none themselves.
            Box::pin(others.stop()).await;
        }
    }

    /// What somebody at this computer asks for in the app that runs here. Each [`Ask`] says what it is answered with.
    pub async fn answer<T: DeserializeOwned>(&self, ask: Ask) -> Result<T, String> {
        serde_json::from_value(self.tools.answer(ask, true).await?).map_err(|error| error.to_string())
    }
}

struct StopOnDrop(Arc<Mutex<Taken>>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let mut taken = self.0.lock();
        let Taken { working, done, .. } = &mut *taken;
        working.drain().chain(done.drain()).for_each(|(_, task)| task.abort());
    }
}

/// Whoever signs out takes along everybody who works here because of them.
struct OthersEndToo<'a>(&'a Hands);

impl Drop for OthersEndToo<'_> {
    fn drop(&mut self) {
        if let Some(others) = self.0.others.get() {
            others.open_to(&[]);
        }
    }
}

/// Both kinds of turns are only there to be dropped.
fn drop_later(turn: impl Send + 'static) -> Box<dyn Send> {
    Box::new(turn)
}

fn changes(name: &str) -> bool {
    matches!(name, "write_file" | "edit_file" | "run_command" | "run_python")
}

/// Whether the hub does not want it, so that it is no use to try again.
fn is_final(error: &Error) -> bool {
    use ProblemCode::{Away, Internal, NewNonce, SlowDown};
    matches!(error, Error::Refused(problem) if !matches!(problem.code, Away | Internal | NewNonce | SlowDown))
}

/// The hub may be away, for a moment or for days.
struct Attempts {
    pause: Duration,
    /// How often the hub was there and it still did not work.
    failures: usize,
}

impl Attempts {
    async fn begin(hands: &Hands) -> Self {
        // The hub may know this computer under another name, until it hears which folders are here.
        let _ = hands.was_ready.subscribe().wait_for(|was_ready| *was_ready).await;
        Self { pause: Duration::from_secs(1), failures: 0 }
    }

    /// Waits until it is time for the next one. There is none if the hub does not want it.
    async fn is_there_another(&mut self, hands: &Hands, error: Error) -> bool {
        if is_final(&error) {
            return false;
        }
        if !matches!(error, Error::Unreachable) {
            self.failures += 1;
        }
        let _ = tokio::time::timeout(self.pause, hands.is_there.notified()).await;
        self.pause = (self.pause * 2).min(LONGEST_PAUSE);
        true
    }
}
