//! Running commands, also beside each other and for longer than the AI wants to wait.

use std::{
    fmt::Write,
    path::Path,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use hub_client::protocol::ai::{
    computer::{CommandState, ComputerNews, LookAtCommand, Program, RunningCommand},
    computers::Step,
};
use jiff::Timestamp;
#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
#[cfg(windows)]
use process_wrap::tokio::{CreationFlags, JobObject};
use regex::Regex;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::ChildStdin,
    sync::{Notify, mpsc::UnboundedSender, watch},
    time::{sleep, timeout},
};
use uuid::Uuid;

use crate::{lock, printed::Printed, shell::Shell};

const USUAL: u64 = 120;
const LONGEST: u64 = 1800;
/// How long to look at something that begins in the background, and how long it has to be quiet to be done with that.
const BEGINNING: Duration = Duration::from_secs(6);
const QUIET: Duration = Duration::from_millis(1500);
/// Commands that are over sooner are never shown while they run, because that would only flicker.
const BRIEF: Duration = Duration::from_millis(900);
const BEAT: Duration = Duration::from_millis(200);
/// So many of each conversation stay to be looked at.
const KEPT: usize = 20;
/// What people see of a running command, in characters.
const SHOWN: usize = 4000;

/// For Windows, so that no window flashes up.
#[cfg(windows)]
pub const NO_WINDOW: u32 = 0x0800_0000;

/// What happens by itself, for the hub.
pub enum Happened {
    Now(RunningCommand),
    News(Uuid, ComputerNews),
}

pub struct Commands {
    all: Mutex<Vec<Arc<Job>>>,
    tell: UnboundedSender<Happened>,
}

struct Job {
    step: Step,
    number: u32,
    command: String,
    purpose: String,
    started_at: Timestamp,
    printed: Mutex<Printed>,
    /// Counts what came, so that somebody can wait for more.
    more: watch::Sender<usize>,
    state: watch::Sender<CommandState>,
    in_background: watch::Sender<bool>,
    /// How much of the output the AI has got.
    seen: AtomicUsize,
    /// Whether the AI knows that it is over.
    end_is_known: AtomicBool,
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
    stop: Notify,
}

impl Commands {
    pub fn new(tell: UnboundedSender<Happened>) -> Self {
        Self { all: Mutex::default(), tell }
    }

    /// Runs it, and waits as long as the AI wants. Whoever stops waiting for this stops the command.
    pub async fn run(&self, folder: &Path, step: &Step, input: &Program) -> Result<String, String> {
        let job = self.start(folder, step, input)?;
        let mut waiting = StopOnDrop(Some(job.clone()));
        if input.background {
            job.settle(BEGINNING, QUIET).await;
        } else {
            let seconds = input.seconds.unwrap_or(USUAL).clamp(1, LONGEST);
            let mut in_background = job.in_background.subscribe();
            let patience = timeout(Duration::from_secs(seconds), job.end());
            tokio::select! {
                _ = patience => {}
                _ = in_background.wait_for(|is_there| *is_there) => {}
            }
        }
        waiting.0 = None;
        let state = *job.state.borrow();
        match state {
            CommandState::Running => drop(job.in_background.send_replace(true)),
            _ => job.end_is_known.store(true, Relaxed),
        }
        let out = job.new_output();
        let text = |note: String| if out.trim().is_empty() { note } else { format!("{}\n{note}", out.trim_end()) };
        match state {
            CommandState::Running => Ok(text(format!(
                "[Still running in the background as command {}. You will be told when it ends]",
                job.number
            ))),
            CommandState::Ended { code: Some(0) } if out.trim().is_empty() => Ok("Done, no output".into()),
            CommandState::Ended { code: Some(0) } => Ok(out),
            CommandState::Ended { code: Some(code) } => Err(text(format!("[Exit code {code}]"))),
            CommandState::Ended { code: None } | CommandState::Stopped => Err(text("[Stopped]".into())),
        }
    }

    fn start(&self, folder: &Path, step: &Step, input: &Program) -> Result<Arc<Job>, String> {
        let mut command = Shell::here().command(&input.command);
        // What waits for an answer that never comes would wait forever, so only what runs in the background gets one.
        let stdin = if input.background { Stdio::piped() } else { Stdio::null() };
        command.current_dir(folder).stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut command = CommandWrap::from(command);
        #[cfg(windows)]
        command.wrap(CreationFlags(NO_WINDOW));
        if input.background {
            command.wrap(KillOnDrop); // Together with this app, even when that ends without a goodbye.
        }
        #[cfg(windows)]
        command.wrap(JobObject);
        #[cfg(unix)]
        command.wrap(ProcessGroup::leader());
        let mut child = command.spawn().map_err(|error| format!("The command couldn't be started: {error}"))?;

        let mut all = lock(&self.all);
        let mine = |job: &&Arc<Job>| job.step.conversation == step.conversation;
        let number = all.iter().filter(mine).map(|job| job.number).max().unwrap_or(0) + 1;
        let over = all.iter().filter(mine).filter(|job| *job.state.borrow() != CommandState::Running);
        if let Some(oldest) = over.clone().map(|job| job.number).min().filter(|_| over.count() >= KEPT) {
            all.retain(|job| job.step.conversation != step.conversation || job.number != oldest);
        }
        let job = Arc::new(Job {
            step: step.clone(),
            number,
            command: input.command.clone(),
            purpose: input.purpose.clone(),
            started_at: Timestamp::now(),
            printed: Mutex::default(),
            more: watch::Sender::new(0),
            state: watch::Sender::new(CommandState::Running),
            in_background: watch::Sender::new(input.background),
            seen: AtomicUsize::new(0),
            end_is_known: AtomicBool::new(false),
            stdin: tokio::sync::Mutex::new(child.stdin().take()),
            stop: Notify::new(),
        });
        all.push(job.clone());
        tokio::spawn(show(job.clone(), self.tell.clone()));
        tokio::spawn(keep(job.clone(), child, self.tell.clone()));
        Ok(job)
    }

    fn find(&self, conversation: Uuid, number: u32) -> Result<Arc<Job>, String> {
        let all = lock(&self.all);
        let mine = || all.iter().filter(|job| job.step.conversation == conversation);
        if let Some(job) = mine().find(|job| job.number == number) {
            return Ok(job.clone());
        }
        let there: Vec<String> = mine().map(|job| format!("{} (`{}`)", job.number, job.command)).collect();
        Err(match there[..] {
            [] => "No command has run here since the app was opened on that computer".into(),
            _ => format!("There is no command {number}, only {}", there.join(", ")),
        })
    }

    pub async fn look(&self, conversation: Uuid, input: &LookAtCommand) -> Result<String, String> {
        let job = self.find(conversation, input.number)?;
        let most = Duration::from_secs(input.seconds.unwrap_or(0).min(LONGEST));
        if let Some(text) = &input.type_in {
            let mut stdin = job.stdin.lock().await;
            let stdin = stdin.as_mut().ok_or("Only commands started with `background` accept input")?;
            let typed = async {
                stdin.write_all(text.as_bytes()).await?;
                stdin.flush().await
            };
            typed.await.map_err(|error| format!("It no longer accepts input: {error}"))?;
            job.settle(most.max(QUIET), QUIET / 2).await;
        } else if !most.is_zero() {
            let _ = timeout(most, job.end()).await;
        }
        let out = match (&input.find, input.from_line) {
            (None, None) => job.new_output(),
            (find, from) => {
                let find = find.as_deref().map(Regex::new).transpose().map_err(|error| error.to_string())?;
                lock(&job.printed).lines(from.unwrap_or(1), find.as_ref())
            }
        };
        let mut text = if out.trim().is_empty() { "No new output".to_owned() } else { out.trim_end().to_owned() };
        let state = *job.state.borrow();
        if state != CommandState::Running {
            job.end_is_known.store(true, Relaxed);
        }
        let _ = write!(text, "\n[{}]", in_words(state, &job));
        Ok(text)
    }

    pub async fn stop(&self, conversation: Uuid, number: u32) -> Result<String, String> {
        let job = self.find(conversation, number)?;
        if *job.state.borrow() != CommandState::Running {
            return Ok(format!("It had already ended. {}", in_words(*job.state.borrow(), &job)));
        }
        job.end_is_known.store(true, Relaxed);
        job.stop.notify_one();
        let _ = timeout(Duration::from_secs(10), job.end()).await;
        Ok("Stopped, together with everything it had started".into())
    }

    /// The person does not want it any more. The AI hears about it when it goes on.
    pub fn stop_for_the_person(&self, conversation: Uuid, number: u32) {
        let Ok(job) = self.find(conversation, number) else { return };
        if *job.state.borrow() != CommandState::Running {
            return;
        }
        job.stop.notify_one();
        if *job.in_background.borrow() && !job.end_is_known.swap(true, Relaxed) {
            let text = format!("The person has stopped command {number} (`{}`).", job.command);
            let _ = self.tell.send(Happened::News(conversation, ComputerNews { text, now: false }));
        }
    }

    /// Whoever waits for a command goes on without it, because there is something else to do.
    pub fn hurry(&self, conversation: Uuid) {
        let all = lock(&self.all);
        let running = |job: &&Arc<Job>| *job.state.borrow() == CommandState::Running;
        for job in all.iter().filter(|job| job.step.conversation == conversation).filter(running) {
            job.in_background.send_replace(true);
        }
    }

    /// For what else the hub should hear.
    pub fn happened(&self, what: Happened) {
        let _ = self.tell.send(what);
    }

    pub fn forget(&self, conversation: Uuid) {
        lock(&self.all).retain(|job| {
            let is_other = job.step.conversation != conversation;
            if !is_other {
                job.end_is_known.store(true, Relaxed);
                job.stop.notify_one();
            }
            is_other
        });
    }
}

impl Drop for Commands {
    fn drop(&mut self) {
        lock(&self.all).iter().for_each(|job| job.stop.notify_one());
    }
}

struct StopOnDrop(Option<Arc<Job>>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(job) = &self.0 {
            job.stop.notify_one();
        }
    }
}

impl Job {
    async fn end(&self) {
        let _ = self.state.subscribe().wait_for(|state| *state != CommandState::Running).await;
    }

    /// Waits until it has printed something and is quiet again.
    async fn settle(&self, most: Duration, quiet: Duration) {
        let mut more = self.more.subscribe();
        more.mark_unchanged();
        let settle = async {
            if *more.borrow() == self.seen.load(Relaxed) {
                let _ = more.changed().await;
            }
            while let Ok(Ok(())) = timeout(quiet, more.changed()).await {}
        };
        tokio::select! {
            _ = timeout(most, settle) => {}
            () = self.end() => {}
        }
    }

    fn new_output(&self) -> String {
        let printed = lock(&self.printed);
        let seen = self.seen.swap(printed.count(), Relaxed);
        printed.since(seen, self.number)
    }

    fn now(&self) -> RunningCommand {
        RunningCommand {
            conversation: self.step.conversation,
            call: self.step.call.clone(),
            number: self.number,
            command: self.command.clone(),
            purpose: self.purpose.clone(),
            printed: lock(&self.printed).end(SHOWN),
            state: *self.state.borrow(),
            in_background: *self.in_background.borrow(),
            started_at: self.started_at,
        }
    }
}

fn in_words(state: CommandState, job: &Job) -> String {
    let seconds = Timestamp::now().duration_since(job.started_at).as_secs();
    match state {
        CommandState::Running => format!("Running for {seconds} seconds"),
        CommandState::Ended { code: Some(code) } => format!("Exit code {code}"),
        CommandState::Ended { code: None } | CommandState::Stopped => "Stopped".into(),
    }
}

/// Waits for the end of a command, or for somebody who ends it.
async fn keep(job: Arc<Job>, mut child: Box<dyn ChildWrapper>, tell: UnboundedSender<Happened>) {
    let reading =
        futures::future::join(collect(child.stdout().take(), job.clone()), collect(child.stderr().take(), job.clone()));
    // On its own, because something that the command leaves running can go on printing.
    let mut reading = tokio::spawn(reading);
    let state = tokio::select! {
        // The command itself. The wrapper around it would wait for everything it has started.
        status = child.inner_mut().wait() => {
            let _ = timeout(Duration::from_millis(500), &mut reading).await;
            CommandState::Ended { code: status.ok().and_then(|status| status.code()) }
        }
        () = job.stop.notified() => {
            let _ = child.start_kill();
            let _ = timeout(Duration::from_secs(3), &mut reading).await;
            CommandState::Stopped
        }
    };
    job.stdin.lock().await.take();
    job.state.send_replace(state);
    // The AI may just be waiting for this.
    sleep(Duration::from_millis(500)).await;
    if *job.in_background.borrow() && !job.end_is_known.swap(true, Relaxed) {
        let printed = job.new_output();
        let mut text = format!("Command {} (`{}`) ended. {}.", job.number, job.command, in_words(state, &job));
        if !printed.trim().is_empty() {
            let _ = write!(text, " Output since you last looked:\n{}", printed.trim_end());
        }
        let _ = tell.send(Happened::News(job.step.conversation, ComputerNews { text, now: true }));
    }
}

async fn collect(from: Option<impl AsyncRead + Unpin>, job: Arc<Job>) {
    let Some(mut from) = from else { return };
    let mut buffer = vec![0; 16 * 1024];
    while let Ok(count @ 1..) = from.read(&mut buffer).await {
        let all = {
            let mut printed = lock(&job.printed);
            printed.add(&buffer[..count]);
            printed.count()
        };
        job.more.send_replace(all);
    }
}

/// Lets people watch, but not more often than they can see.
async fn show(job: Arc<Job>, tell: UnboundedSender<Happened>) {
    let (mut state, mut more) = (job.state.subscribe(), job.more.subscribe());
    if timeout(BRIEF, state.wait_for(|state| *state != CommandState::Running)).await.is_ok() {
        return;
    }
    let mut in_background = job.in_background.subscribe();
    loop {
        let now = job.now();
        let is_over = now.state != CommandState::Running;
        if tell.send(Happened::Now(now)).is_err() || is_over {
            return;
        }
        sleep(BEAT).await;
        tokio::select! {
            _ = more.changed() => {}
            _ = state.changed() => {}
            _ = in_background.changed() => {}
        }
    }
}
