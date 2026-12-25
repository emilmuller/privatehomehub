//! Lets the AI work in folders on the computer this app runs on.
//!
//! The AI thinks on the hub and asks the app to do what has to happen here. [`Hands`] waits for that, `files`, `edit`
//! and `commands` do it, and [`History`] can undo it. Which folders the AI may work in is written down on this computer
//! in [`Folders`], when somebody chooses one here. So whatever the hub asks for, nothing else can be reached with the
//! tools for files, and commands are only run once the person has allowed it. That question is asked by the hub.

mod commands;
mod desk;
mod diff;
mod edit;
mod editors;
mod files;
mod folder;
mod history;
mod pages;
mod pictures;
mod place;
mod printed;
mod shell;
mod site;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use futures::{StreamExt, future::Either, poll};
use hub_client::{
    Ai, Error,
    protocol::{
        ai::{
            AiEvent, Computer, ComputerCall, ComputerResult, Freedom,
            computer::{self, ComputerNews, FileChange},
        },
        projects::ProjectChange,
    },
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{sync::mpsc, task::AbortHandle};
use uuid::Uuid;

pub use hub_browser::{Held, Press, Sight, Size, View};

use self::{
    commands::{Commands, Told},
    desk::Desk,
    files::Place,
};
pub use self::{
    editors::{CodeEditor, code_editor},
    history::{History, Step, Undone},
    pages::{Pages, size},
    place::{bring_in, names},
};

/// What went wrong, in words for the AI.
type Outcome = Result<ComputerResult, String>;

fn said(output: impl Into<String>) -> Outcome {
    Ok(ComputerResult { output: output.into(), ..Default::default() })
}

/// In characters. The hub does not give the AI more than 30,000 at once, see `LONGEST_RESULT` in `hub-agent`.
const LONGEST_OUTPUT: usize = 26_000;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The folders on this computer that somebody has chosen for the AI, for each account on its own.
pub struct Folders {
    file: PathBuf,
    account: Uuid,
    chosen: Mutex<HashMap<Uuid, Vec<Chosen>>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    pub folder: PathBuf,
    /// What the AI may do there without a question.
    pub freedom: Freedom,
}

/// Every change to a file can be undone here, so nobody has to say yes to each of them unless they want to.
const AT_FIRST: Freedom = Freedom::Files;

impl Folders {
    pub fn open(file: PathBuf, account: Uuid) -> Self {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        Self { file, account, chosen: Mutex::new(serde_json::from_str(&text).unwrap_or_default()) }
    }

    /// Only for a folder that the person has picked on this computer just now.
    pub fn choose(&self, folder: &Path) -> std::io::Result<Chosen> {
        self.change(folder, |known| known.map_or(AT_FIRST, |known| known.freedom))
    }

    pub fn set_freedom(&self, folder: &Path, freedom: Freedom) -> std::io::Result<Chosen> {
        self.change(folder, |_| freedom)
    }

    /// The AI may not work there any more. Nothing happens to the folder itself.
    pub fn forget(&self, folder: &Path) -> std::io::Result<()> {
        let mut chosen = lock(&self.chosen);
        chosen.entry(self.account).or_default().retain(|other| other.folder != folder);
        self.write(&chosen)
    }

    fn change(&self, folder: &Path, freedom: impl FnOnce(Option<&Chosen>) -> Freedom) -> std::io::Result<Chosen> {
        let mut chosen = lock(&self.chosen);
        let mine = chosen.entry(self.account).or_default();
        let known = mine.iter().position(|other| other.folder == folder).map(|at| mine.remove(at));
        let one = Chosen { folder: folder.to_owned(), freedom: freedom(known.as_ref()) };
        mine.insert(0, one.clone());
        self.write(&chosen)?;
        Ok(one)
    }

    fn write(&self, chosen: &HashMap<Uuid, Vec<Chosen>>) -> std::io::Result<()> {
        if let Some(parent) = self.file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.file, serde_json::to_vec_pretty(chosen)?)
    }

    /// The last one that was chosen comes first.
    pub fn mine(&self) -> Vec<Chosen> {
        lock(&self.chosen).get(&self.account).cloned().unwrap_or_default()
    }

    /// Nothing if the person has not chosen this folder.
    fn freedom(&self, folder: &Path) -> Option<Freedom> {
        let chosen = lock(&self.chosen);
        chosen.get(&self.account)?.iter().find(|other| other.folder == folder).map(|one| one.freedom)
    }
}

/// This computer with a folder, the way the hub knows it.
pub fn this_computer(device_id: Uuid, Chosen { folder, freedom }: &Chosen) -> Computer {
    let name = gethostname::gethostname().into_string().unwrap_or_default();
    Computer {
        device_id,
        name: if name.is_empty() { "this computer".into() } else { name },
        folder: folder.to_string_lossy().into_owned(),
        platform: std::env::consts::OS.into(),
        freedom: *freedom,
    }
}

type Running = Arc<Mutex<HashMap<Uuid, AbortHandle>>>;

/// Does what the AI asks this computer for.
pub struct Hands {
    ai: Ai,
    /// What the hub calls the app on this computer. Whoever signs in again gets another one.
    device_id: Uuid,
    tools: Tools,
    tell: mpsc::UnboundedSender<Told>,
    told: Mutex<Option<mpsc::UnboundedReceiver<Told>>>,
    running: Running,
}

impl Hands {
    /// Without a history nothing can be undone, but everything else works.
    pub fn new(
        ai: Ai,
        device_id: Uuid,
        folders: Arc<Folders>,
        history: Option<Arc<History>>,
        pages: Pages,
    ) -> Arc<Self> {
        let (tell, told) = mpsc::unbounded_channel();
        let commands = Commands::new(tell.clone());
        let tools = Tools { folders, history, commands, pages, desks: Mutex::default() };
        Arc::new(Self { ai, device_id, tools, tell, told: Mutex::new(Some(told)), running: Running::default() })
    }

    /// Works for as long as it is polled. Whoever drops it stops everything it does.
    pub async fn work(self: Arc<Self>) {
        let _stop = StopOnDrop(self.running.clone());
        let Some(told) = lock(&self.told).take() else { return };
        tokio::select! {
            () = self.listen() => {}
            () = self.tell(told) => {}
        }
    }

    /// Whoever signs in again is somebody new to the hub, on a computer that it knows. The projects with a folder here come
    /// along.
    async fn come_back(&self) -> Result<(), Error> {
        let mine: Vec<_> =
            self.tools.folders.mine().iter().map(|chosen| this_computer(self.device_id, chosen)).collect();
        if mine.is_empty() {
            return Ok(());
        }
        for project in self.ai.projects().await? {
            let Some(was) = &project.computer else { continue };
            let is_here = mine.iter().any(|here| here.name == was.name && here.folder == was.folder);
            if is_here && was.device_id != self.device_id {
                let now = Computer { device_id: self.device_id, ..was.clone() };
                let change = ProjectChange { computer: Some(now), ..Default::default() };
                self.ai.change_project(project.id, &change).await?;
            }
        }
        Ok(())
    }

    async fn listen(self: &Arc<Self>) {
        let mut events = std::pin::pin!(self.ai.events());
        let mut is_back = false;
        while let Some(event) = events.next().await {
            match event {
                // Said at every new connection. Calls may have come while there was none.
                AiEvent::Reload => {
                    if !is_back {
                        match self.come_back().await {
                            Ok(()) => is_back = true,
                            Err(error) => tracing::warn!("Projects on this computer stay behind: {error}"),
                        }
                    }
                    let known = lock(&self.running).keys().copied().collect();
                    match self.ai.computer_ready(known).await {
                        Ok(calls) => {
                            for call in calls {
                                self.begin(call).await;
                            }
                        }
                        Err(error) => tracing::warn!("This computer cannot work for the AI: {error}"),
                    }
                }
                AiEvent::ComputerCall { call } => self.begin(call).await,
                AiEvent::ComputerCancel { id } => {
                    if let Some(task) = lock(&self.running).remove(&id) {
                        task.abort();
                    }
                }
                AiEvent::ComputerHurry { conversation } => self.tools.commands.hurry(conversation),
                AiEvent::ConversationDeleted { conversation } => {
                    lock(&self.tools.desks).remove(&conversation);
                    self.tools.commands.forget(conversation);
                    self.tools.pages.close(conversation).await;
                }
                _ => {}
            }
        }
    }

    /// Tells the hub what happens here by itself.
    async fn tell(&self, mut told: mpsc::UnboundedReceiver<Told>) {
        while let Some(told) = told.recv().await {
            match told {
                // The next one says it all again.
                Told::Now(command) => drop(self.ai.computer_runs(&command).await),
                Told::News(conversation, news) => {
                    let ai = self.ai.clone();
                    tokio::spawn(until_it_works(move || {
                        let (ai, news) = (ai.clone(), news.clone());
                        async move { ai.computer_news(conversation, &news).await }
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
            until_it_works(|| hands.ai.computer_result(id, &result)).await;
            lock(&hands.running).remove(&id);
        });
        lock(&self.running).insert(id, task.abort_handle());
    }

    /// What the AI looks at while it makes something.
    pub fn pages(&self) -> &Pages {
        &self.tools.pages
    }

    /// Puts files back to how they were before some steps of the AI, or with `again` to how they were after them.
    pub fn undo(&self, folder: &Path, steps: &[Step], again: bool, anyway: bool) -> Result<Undone, String> {
        let history = self.tools.history.as_ref().ok_or("Nothing was remembered on this computer")?;
        if self.tools.folders.freedom(folder).is_none() {
            return Err("This folder wasn't selected on this computer".into());
        }
        let undone = history.undo(folder, steps, again, anyway).map_err(|error| error.to_string())?;
        if let (Undone::Done(files), Some(step)) = (&undone, steps.first())
            && !files.is_empty()
        {
            let what = if again { "redone your changes to" } else { "undone your changes to" };
            let text = format!("The person has {what} {}.", files.join(", "));
            let _ = self.tell.send(Told::News(step.conversation, ComputerNews { text, now: false }));
        }
        Ok(undone)
    }

    /// What some steps did together, as one change for each file.
    pub fn together(&self, steps: &[Step]) -> Vec<FileChange> {
        let found = self.tools.history.as_ref().map(|history| history.together(steps));
        found.transpose().ok().flatten().unwrap_or_default()
    }

    /// Whether a step can be undone, or has been already.
    pub fn is_undone(&self, step: &Step) -> Option<bool> {
        self.tools.history.as_ref()?.is_undone(step)
    }

    /// For the person. The AI has a tool of its own for this.
    pub fn stop_command(&self, conversation: Uuid, number: u32) {
        self.tools.commands.stop_for_the_person(conversation, number);
    }
}

/// Everything that needs no hub.
struct Tools {
    folders: Arc<Folders>,
    history: Option<Arc<History>>,
    commands: Commands,
    pages: Pages,
    desks: Mutex<HashMap<Uuid, Arc<Desk>>>,
}

impl Tools {
    fn desk(&self, conversation: Uuid) -> Arc<Desk> {
        lock(&self.desks).entry(conversation).or_default().clone()
    }

    async fn perform(&self, call: ComputerCall) -> Outcome {
        let folder = PathBuf::from(&call.folder);
        let Some(freedom) = self.folders.freedom(&folder) else {
            return Err("The person hasn't selected this folder on this computer. They can do that in the app".into());
        };
        let desk = self.desk(call.conversation);
        let (step, answer) = (Step { conversation: call.conversation, call: call.call }, call.answer);
        let input = call.input;
        let work: fn(&Place, serde_json::Value) -> Outcome = match call.name.as_str() {
            "list_files" => |here, input| files::list(here, &read(input)?),
            "read_file" => |here, input| files::read(here, &read(input)?),
            "search_files" => |here, input| files::search(here, &read(input)?),
            "write_file" => |here, input| files::write(here, &read(input)?),
            "edit_file" => |here, input| files::edit(here, &read(input)?),
            computer::LOOK_AROUND => {
                if let Some(history) = self.history.clone() {
                    // The first look at a large folder takes a moment. The first command does not have to wait for it.
                    let folder = folder.clone();
                    tokio::task::spawn_blocking(move || history.look(&folder));
                }
                |here, _| {
                    let known = folder::look_around(here.folder)?;
                    said(serde_json::to_string(&known).map_err(|error| error.to_string())?)
                }
            }
            "run_command" => {
                let result = self.run(&folder, step.clone(), read(input)?).await;
                if result.as_ref().is_ok_and(|result| !result.changes.is_empty()) {
                    self.pages.changed(step.conversation, &folder).await;
                }
                return result;
            }
            "use_page" => {
                return self.pages.use_page(step.conversation, &folder, freedom, &read(input)?).await;
            }
            "look_at_command" => {
                return self.commands.look(step.conversation, &read(input)?).await.and_then(said);
            }
            "stop_command" => {
                let computer::StopCommand { number } = read(input)?;
                return self.commands.stop(step.conversation, number).await.and_then(said);
            }
            name => return Err(format!("This app doesn't support {name}. It needs an update")),
        };
        // Files can take a while, so they are not for the threads that everything else runs on.
        let (history, conversation, here) = (self.history.clone(), step.conversation, folder.clone());
        let work =
            move || work(&Place { folder: &here, desk: &desk, history: history.as_deref(), step, answer }, input);
        let result = tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())??;
        if !result.changes.is_empty() {
            self.pages.changed(conversation, &folder).await;
        }
        Ok(result)
    }

    async fn run(&self, folder: &Path, step: Step, input: computer::Program) -> Outcome {
        let look = async |work: fn(&History, &Path, &Step) -> Vec<FileChange>| {
            let Some(history) = self.history.clone() else { return Vec::new() };
            let (folder, step) = (folder.to_owned(), step.clone());
            tokio::task::spawn_blocking(move || work(&history, &folder, &step)).await.unwrap_or_default()
        };
        look(|history, folder, _| {
            history.look(folder);
            Vec::new()
        })
        .await;
        let result = self.commands.run(folder, &step, &input).await;
        let changes = look(History::look_again).await;
        let (mut output, failed) = match result {
            Ok(output) => (output, false),
            Err(output) => (output, true),
        };
        if !changes.is_empty() {
            output = format!(
                "{}
[Changed: {}]",
                output.trim_end(),
                history::in_words(&changes)
            );
        }
        Ok(ComputerResult { output, failed, changes, ..Default::default() })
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
    matches!(name, "write_file" | "edit_file" | "run_command")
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

fn read<T: DeserializeOwned>(input: serde_json::Value) -> Result<T, String> {
    serde_json::from_value(input).map_err(|error| format!("The input is invalid: {error}"))
}

#[cfg(test)]
mod tests;
