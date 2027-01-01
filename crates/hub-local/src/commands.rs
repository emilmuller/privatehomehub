//! Running commands, also beside each other and for longer than the AI wants to wait.

use std::{
    fmt::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use hub_client::protocol::ai::{
    computer::{CommandState, ComputerNews, LookAtCommand, Program, RunningCommand},
    computers::{AllowedFolder, Step},
};
use hub_shell::{Input, Order, Process, Runner};
use jiff::Timestamp;
use parking_lot::Mutex;
use regex::Regex;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    sync::{Notify, mpsc::UnboundedSender, watch},
    time::{sleep, timeout},
};
use uuid::Uuid;

use crate::{
    about::Strength,
    calls::{Calls, Going, printed_by, write_down},
    place,
    printed::{Copy, Printed},
};

pub const USUAL: u64 = 120;
pub const LONGEST: u64 = 1800;
/// How long to look at something that begins in the background, and how long it has to be quiet to be done with that.
const BEGINNING: Duration = Duration::from_secs(6);
const QUIET: Duration = Duration::from_millis(1500);
/// Commands that are over sooner are never shown while they run, because that would only flicker.
const BRIEF: Duration = Duration::from_millis(900);
const BEAT: Duration = Duration::from_millis(200);
/// So many of each conversation stay to be looked at.
const KEPT: usize = 20;
/// How long the end of a command is told again when the hub didn't get it.
const PATIENCE: Duration = Duration::from_secs(60);
/// How often a command that waits for its turn looks whether it can begin.
const LOOKS_AGAIN: Duration = Duration::from_secs(2);
/// What has printed nothing for this long isn't building anything. Others don't wait for it any more.
const SILENCE: Duration = Duration::from_secs(10 * 60);
/// How long to wait for the rest when a line comes that the AI listens for, and how long before it hears about it again.
/// Each time costs an answer.
const REST: Duration = Duration::from_secs(1);
const PAUSE: Duration = Duration::from_secs(20);
/// So often it hears about a command, and about so many lines at once.
const MOST_HEARD: usize = 30;
const MOST_LINES: usize = 20;
/// What people see of a running command, in characters.
const SHOWN: usize = 4000;

/// What programs say when a sandbox keeps something from them.
const DENIED: [&str; 7] = [
    "access is denied",
    "permission denied",
    "operation not permitted",
    "0xc0000022",
    "eacces",
    "eperm",
    "unauthorizedaccessexception",
];

/// What happens by itself, for the hub.
pub enum Happened {
    /// How a command is getting on, and whom to wake if the hub didn't get that.
    Now(RunningCommand, Arc<Notify>),
    News(Uuid, ComputerNews),
    /// A command is over.
    Over,
}

pub struct Commands {
    /// In the order in which they came.
    all: Arc<Mutex<Vec<Arc<Job>>>>,
    pub turns: Arc<Turns>,
    tell: UnboundedSender<Happened>,
    /// Remembers what still runs and keeps what it prints, for when this app is closed in the middle of it.
    book: Option<Arc<Calls>>,
}

/// The turns of the heavy commands on a computer. Whoever builds several things at once is not sooner done with any of them,
/// and may run out of memory.
pub struct Turns {
    /// How many of them run at the same time.
    at_once: usize,
    /// In the order in which they came.
    heavy: Mutex<Vec<Arc<Job>>>,
}

struct Job {
    step: Step,
    number: u32,
    command: String,
    purpose: String,
    started_at: Timestamp,
    /// The AI goes on once it is over. Otherwise it is something like a server.
    is_awaited: bool,
    /// What in it keeps all of the computer busy, such as `cargo test`.
    heavy: Option<String>,
    /// When it last printed something, or began.
    last: Mutex<Instant>,
    printed: Mutex<(Printed, Option<Copy>)>,
    /// Counts what came, so that somebody can wait for more.
    more: watch::Sender<usize>,
    state: watch::Sender<CommandState>,
    /// Whether it really runs, and nothing has to be prepared for it any more.
    has_begun: watch::Sender<bool>,
    /// Why it could not begin.
    trouble: Mutex<Option<String>>,
    in_background: watch::Sender<bool>,
    /// What the AI wants to hear about by itself.
    listens: Mutex<Option<Listens>>,
    /// How much of the output the AI has got.
    seen: AtomicUsize,
    /// Whether the AI knows that it is over.
    end_is_known: AtomicBool,
    stdin: tokio::sync::Mutex<Option<Input>>,
    stop: Notify,
    /// Wakes whoever tells the hub how it is getting on, because the hub doesn't know that.
    again: Arc<Notify>,
}

struct Listens {
    /// Which of the wishes this is. Whoever hears for an earlier one ends.
    turn: Uuid,
    fits: Regex,
    /// How much of the output it has gone through.
    until: usize,
}

impl Listens {
    /// `None` if the AI does not want to hear about anything.
    fn read(wish: Option<&str>) -> Result<Option<Regex>, String> {
        let wish = wish.filter(|wish| !wish.is_empty());
        wish.map(Regex::new).transpose().map_err(|error| format!("`listen_for` can't be read: {error}"))
    }
}

impl Commands {
    pub fn new(tell: UnboundedSender<Happened>, book: Option<Arc<Calls>>, turns: Arc<Turns>) -> Self {
        Self { all: Arc::default(), turns, tell, book }
    }

    /// Runs a command in the shell, see [`run`](Self::run). In a sandbox if it only gets these `others`.
    pub async fn run_in_shell(
        &self,
        runner: Arc<Runner>,
        folder: &Path,
        step: &Step,
        input: &Program,
        others: Option<Elsewhere>,
        heavy: Option<String>,
    ) -> Result<String, String> {
        let in_sandbox = others.is_some();
        let Elsewhere { reads, writes } = others.unwrap_or_default();
        let order = Order {
            folder: folder.to_owned(),
            text: input.command.clone(),
            in_sandbox,
            hosts: input.reaches(),
            reads,
            writes,
            // What waits for an answer that never comes would wait forever, so only what runs in the background gets one.
            has_stdin: input.background,
            goes_with_app: input.background,
        };
        let begin = async move |tell: Tell| runner.start(order, Arc::new(move |line: &str| tell.tell(line))).await;
        self.run_in_turn(step, input, heavy, begin).await.map_err(|printed| {
            let lower = printed.to_lowercase();
            let is_denied = in_sandbox && DENIED.iter().any(|words| lower.contains(words));
            if !is_denied {
                return printed;
            }
            printed
                + "\n[It ran in the sandbox. To change files in another folder, name that in `folders`. If it can't work \
                   there at all, run it again with `outside`]"
        })
    }

    /// Runs something that doesn't need all of the computer, see [`run_in_turn`](Self::run_in_turn).
    pub async fn run<F>(&self, step: &Step, input: &Program, begin: impl FnOnce(Tell) -> F) -> Result<String, String>
    where
        F: Future<Output = Result<Process, String>> + Send + 'static,
    {
        self.run_in_turn(step, input, None, begin).await
    }

    /// Runs what `begin` starts, and waits for it as long as the AI wants. Whoever stops waiting for this stops the
    /// command. Before `begin` starts it, it may prepare something and tell people what that is.
    async fn run_in_turn<F>(
        &self,
        step: &Step,
        input: &Program,
        heavy: Option<String>,
        begin: impl FnOnce(Tell) -> F,
    ) -> Result<String, String>
    where
        F: Future<Output = Result<Process, String>> + Send + 'static,
    {
        let listens = Listens::read(input.listen_for.as_deref())?;
        let job = self.add(step, input, heavy);
        tokio::spawn(show(job.clone(), self.tell.clone()));
        let book = self.book.as_ref().map(Arc::downgrade);
        let begin = begin(Tell(job.clone()));
        let in_turn = {
            let (job, turns, all) = (job.clone(), self.turns.clone(), self.all.clone());
            async move {
                turns.wait(&job, |other| all.lock().iter().any(|own| Arc::ptr_eq(own, other))).await;
                begin.await
            }
        };
        tokio::spawn(keep(job.clone(), in_turn, self.tell.clone(), book));
        let mut waiting = StopOnDrop(Some(job.clone()));
        if input.background {
            job.settle(BEGINNING, QUIET).await;
        } else {
            let seconds = input.seconds.unwrap_or(USUAL).clamp(1, LONGEST);
            let mut in_background = job.in_background.subscribe();
            let patience = async {
                let _ = job.has_begun.subscribe().wait_for(|has_begun| *has_begun).await;
                timeout(Duration::from_secs(seconds), job.end()).await
            };
            tokio::select! {
                _ = patience => {}
                _ = in_background.wait_for(|is_there| *is_there) => {}
            }
        }
        waiting.0 = None;
        let state = *job.state.borrow();
        match state {
            CommandState::Running => {
                job.in_background.send_replace(true);
                // Before anybody hears that it goes on.
                let going = job.going();
                write_down(self.book.clone(), move |book| book.goes_on(&going)).await;
                if !job.is_running() {
                    let step = step.clone();
                    write_down(self.book.clone(), move |book| book.is_over(&step)).await;
                }
            }
            _ => job.end_is_known.store(true, Relaxed),
        }
        if let Some(trouble) = job.trouble.lock().clone() {
            return Err(trouble);
        }
        let out = job.new_output();
        let text = |note: String| if out.trim().is_empty() { note } else { format!("{}\n{note}", out.trim_end()) };
        match state {
            CommandState::Running => {
                let also = if listens.is_some() { ", and about new lines that fit `listen_for`" } else { "" };
                self.listen(&job, listens);
                let number = job.number;
                Ok(text(format!(
                    "[Still running in the background as command {number}. You will be told when it ends{also}]"
                )))
            }
            CommandState::Ended { code: Some(0) } if out.trim().is_empty() => Ok("Done, no output".into()),
            CommandState::Ended { code: Some(0) } => Ok(out),
            CommandState::Ended { code: Some(code) } => Err(text(format!("[Exit code {code}]"))),
            CommandState::Ended { code: None } | CommandState::Stopped => Err(text("[Stopped]".into())),
        }
    }

    fn add(&self, step: &Step, input: &Program, heavy: Option<String>) -> Arc<Job> {
        let mut all = self.all.lock();
        let mine = |job: &&Arc<Job>| job.step.conversation == step.conversation;
        let number = all.iter().filter(mine).map(|job| job.number).max().unwrap_or(0) + 1;
        let over = all.iter().filter(mine).filter(|job| *job.state.borrow() != CommandState::Running);
        if let Some(oldest) = over.clone().map(|job| job.number).min().filter(|_| over.count() >= KEPT) {
            all.retain(|job| job.step.conversation != step.conversation || job.number != oldest);
        }
        let copy = self.book.as_ref().map(|book| Copy::new(printed_by(book.printed(), step)));
        let job = Arc::new(Job {
            step: step.clone(),
            number,
            command: input.command.clone(),
            purpose: input.purpose.clone(),
            started_at: Timestamp::now(),
            is_awaited: !input.background,
            heavy,
            last: Mutex::new(Instant::now()),
            printed: Mutex::new((Printed::default(), copy)),
            more: watch::Sender::new(0),
            state: watch::Sender::new(CommandState::Running),
            has_begun: watch::Sender::new(false),
            trouble: Mutex::default(),
            in_background: watch::Sender::new(input.background),
            listens: Mutex::default(),
            seen: AtomicUsize::new(0),
            end_is_known: AtomicBool::new(false),
            stdin: tokio::sync::Mutex::default(),
            stop: Notify::new(),
            again: Arc::default(),
        });
        all.push(job.clone());
        if job.heavy.is_some() {
            self.turns.add(&job);
        }
        job
    }

    fn find(&self, conversation: Uuid, number: u32) -> Result<Arc<Job>, String> {
        let all = self.all.lock();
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

    /// Tells the AI about new lines that fit from now on. What it has got already is not new.
    fn listen(&self, job: &Arc<Job>, fits: Option<Regex>) {
        let (turn, until) = (Uuid::now_v7(), job.seen.load(Relaxed));
        let does_listen = fits.is_some();
        *job.listens.lock() = fits.map(|fits| Listens { turn, fits, until });
        if does_listen {
            tokio::spawn(hear(job.clone(), turn, self.tell.clone()));
        }
    }

    pub async fn look(&self, conversation: Uuid, input: &LookAtCommand) -> Result<String, String> {
        let job = self.find(conversation, input.number)?;
        let listens = Listens::read(input.listen_for.as_deref())?;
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
                job.printed.lock().0.lines(from.unwrap_or(1), find.as_ref())
            }
        };
        let mut text = if out.trim().is_empty() { "No new output".to_owned() } else { out.trim_end().to_owned() };
        let state = *job.state.borrow();
        if state != CommandState::Running {
            job.end_is_known.store(true, Relaxed);
        }
        let mut now = in_words(state, &job);
        if state == CommandState::Running && input.listen_for.is_some() {
            now += match listens {
                Some(_) => ". You will be told about new lines that fit",
                None => ". You won't be told about new lines",
            };
            self.listen(&job, listens);
        }
        let _ = write!(text, "\n[{now}]");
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
        let all = self.all.lock();
        let running = |job: &&Arc<Job>| *job.state.borrow() == CommandState::Running;
        for job in all.iter().filter(|job| job.step.conversation == conversation).filter(running) {
            job.in_background.send_replace(true);
        }
    }

    /// Whether a command of a conversation still runs.
    pub fn is_running(&self, conversation: Uuid) -> bool {
        self.all.lock().iter().any(|job| job.step.conversation == conversation && job.is_running())
    }

    /// The steps whose commands still run.
    pub fn running(&self) -> Vec<Step> {
        self.all.lock().iter().filter(|job| job.is_running()).map(|job| job.step.clone()).collect()
    }

    /// The hub was away, and may have forgotten all of them.
    pub fn tell_again(&self) {
        self.all.lock().iter().filter(|job| job.is_running()).for_each(|job| job.again.notify_one());
    }

    /// Whether the computer should stay awake for a command: somebody waits for its end, or it has printed something not so
    /// long ago. A server that nobody uses is no reason.
    pub fn are_at_work(&self, not_so_long: Duration) -> bool {
        let is_at_work = |job: &Arc<Job>| job.is_awaited || job.last.lock().elapsed() < not_so_long;
        self.all.lock().iter().any(|job| job.is_running() && is_at_work(job))
    }

    /// For what else the hub should hear.
    pub fn happened(&self, what: Happened) {
        let _ = self.tell.send(what);
    }

    /// Nobody hears of them any more.
    pub fn stop_all(&self) {
        for job in self.all.lock().drain(..) {
            job.end_is_known.store(true, Relaxed);
            job.stop.notify_one();
        }
    }

    pub fn forget(&self, conversation: Uuid) {
        self.all.lock().retain(|job| {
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
        self.all.lock().iter().for_each(|job| job.stop.notify_one());
    }
}

/// What a command reaches in a sandbox besides its folder.
#[derive(Debug, Default)]
pub struct Elsewhere {
    pub reads: Vec<PathBuf>,
    pub writes: Vec<PathBuf>,
}

impl Elsewhere {
    pub fn among(allowed: Vec<AllowedFolder>) -> Result<Self, String> {
        let mut others = Self::default();
        for AllowedFolder { folder, can_change } in allowed {
            let place = place::elsewhere(&folder, can_change);
            if can_change {
                others.writes.push(place?);
            } else {
                // One that isn't there any more only matters to whoever wants something from it.
                others.reads.extend(place.ok().filter(|place| place.is_dir() && *place == Path::new(&folder)));
            }
        }
        Ok(others)
    }
}

impl Turns {
    pub fn new(at_once: usize) -> Self {
        Self { at_once, heavy: Mutex::default() }
    }

    pub fn for_all(strength: &Strength) -> Self {
        const GB: u64 = 1024 * 1024 * 1024;
        let by_memory = usize::try_from(strength.memory / (16 * GB)).unwrap_or(1);
        Self::new((strength.cores / 8).min(by_memory).clamp(1, 4))
    }

    fn add(&self, job: &Arc<Job>) {
        let mut heavy = self.heavy.lock();
        heavy.retain(|other| other.is_running());
        heavy.push(job.clone());
    }

    /// Waits until few enough of those that came before this one still run. Nobody hears what somebody else runs.
    async fn wait(&self, job: &Arc<Job>, is_theirs: impl Fn(&Arc<Job>) -> bool) {
        let mut has_told = false;
        while let Some(first) = self.in_the_way(job) {
            if !has_told {
                let what = first.heavy.as_deref().unwrap_or(&first.command);
                let told = match is_theirs(&first) {
                    true if first.step.conversation == job.step.conversation => format!("Waiting for “{what}”"),
                    true => format!("Waiting for “{what}” in another chat"),
                    false => "Waiting for a command that someone else runs on this computer".into(),
                };
                Tell(job.clone()).tell(&told);
                has_told = true;
            }
            // Another one can end sooner, or turn out to be a server.
            let _ = timeout(LOOKS_AGAIN, first.end()).await;
        }
    }

    /// The first of those that this one has to wait for.
    fn in_the_way(&self, job: &Arc<Job>) -> Option<Arc<Job>> {
        let heavy = self.heavy.lock();
        let place = heavy.iter().position(|other| Arc::ptr_eq(other, job))?;
        let is_at_work = |other: &Job| !*other.has_begun.borrow() || other.last.lock().elapsed() < SILENCE;
        let mut ahead = heavy[..place].iter().filter(|other| other.is_running() && is_at_work(other));
        let first = ahead.next()?;
        (1 + ahead.count() >= self.at_once).then(|| first.clone())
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
    fn is_running(&self) -> bool {
        *self.state.borrow() == CommandState::Running
    }

    fn going(&self) -> Going {
        let Self { step, number, command, is_awaited, .. } = self;
        let (conversation, call) = (step.conversation, step.call.clone());
        Going { conversation, call, number: *number, command: command.clone(), is_awaited: *is_awaited }
    }

    fn print(&self, bytes: &[u8]) {
        *self.last.lock() = Instant::now();
        let all = {
            let (printed, copy) = &mut *self.printed.lock();
            printed.add(bytes);
            if let Some(copy) = copy {
                copy.add(bytes, printed);
            }
            printed.count()
        };
        self.more.send_replace(all);
    }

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
        let printed = &self.printed.lock().0;
        let seen = self.seen.swap(printed.count(), Relaxed);
        printed.since(seen, self.number)
    }

    fn now(&self) -> RunningCommand {
        RunningCommand {
            conversation: self.step.conversation,
            device_id: Uuid::nil(),
            call: self.step.call.clone(),
            number: self.number,
            command: self.command.clone(),
            purpose: self.purpose.clone(),
            printed: self.printed.lock().0.end(SHOWN),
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

/// What people hear before a command begins, such as that something is installed for it. The AI does not need to know.
pub struct Tell(Arc<Job>);

impl Tell {
    pub fn tell(&self, line: &str) {
        self.0.print(format!("{line}\n").as_bytes());
    }
}

pub fn cannot_start(error: std::io::Error) -> String {
    format!("The command couldn't be started: {error}")
}

/// Begins a command, and waits for its end or for somebody who ends it.
async fn keep(
    job: Arc<Job>,
    begin: impl Future<Output = Result<Process, String>> + Send,
    tell: UnboundedSender<Happened>,
    book: Option<Weak<Calls>>,
) {
    let begun = tokio::select! {
        begun = begin => Some(begun),
        () = job.stop.notified() => None,
    };
    job.seen.store(job.printed.lock().0.count(), Relaxed);
    let state = match begun {
        Some(Ok(process)) => watch_over(&job, process).await,
        Some(Err(trouble)) => {
            job.print(trouble.as_bytes());
            *job.trouble.lock() = Some(trouble);
            CommandState::Ended { code: Some(1) }
        }
        None => CommandState::Stopped,
    };
    job.stdin.lock().await.take();
    job.state.send_replace(state);
    job.has_begun.send_replace(true);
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
    job.printed.lock().1 = None;
    let step = job.step.clone();
    // Without the book, the app has ended the command by closing. The book still says that it goes on, so the AI hears
    // about it the next time.
    write_down(book.and_then(|book| book.upgrade()), move |book| book.is_over(&step)).await;
    let _ = tell.send(Happened::Over);
}

/// Tells the AI about the lines that it listens for, until the command ends or it doesn't want to hear about it any more.
/// The end comes with everything that is new until then.
async fn hear(job: Arc<Job>, own: Uuid, tell: UnboundedSender<Happened>) {
    let mut more = job.more.subscribe();
    let mut told = 0;
    while job.is_running() {
        let lines = {
            let printed = job.printed.lock();
            let mut listens = job.listens.lock();
            let Some(Listens { fits, until, .. }) = listens.as_mut().filter(|it| it.turn == own) else { return };
            // What the AI has seen when it looked by itself is not new either.
            let (lines, now) = printed.0.new_lines((*until).max(job.seen.load(Relaxed)), fits);
            *until = now;
            lines
        };
        if lines.is_empty() {
            tokio::select! {
                _ = more.changed() => sleep(REST).await,
                () = job.end() => return,
            }
            continue;
        }
        told += 1;
        let Job { number, command, .. } = &*job;
        let mut text = format!("New output of command {number} (`{command}`):");
        for line in lines.iter().take(MOST_LINES) {
            let _ = write!(text, "\n{line}");
        }
        if lines.len() > MOST_LINES {
            let _ =
                write!(text, "\n[{} more lines fit. look_at_command shows them with find]", lines.len() - MOST_LINES);
        }
        if told == MOST_HEARD {
            text += "\n[It was the last time, because there is so much of it. You can listen for something else]";
        }
        if tell.send(Happened::News(job.step.conversation, ComputerNews { text, now: true })).is_err() {
            return;
        }
        if told == MOST_HEARD {
            return;
        }
        let _ = timeout(PAUSE, job.end()).await;
    }
}

async fn watch_over(job: &Arc<Job>, mut process: Process) -> CommandState {
    *job.stdin.lock().await = process.stdin.take();
    let output = [process.stdout.take(), process.stderr.take()];
    // On its own, because something that the command leaves running can go on printing.
    let mut reading = tokio::spawn(futures::future::join_all(output.map(|from| collect(from, job.clone()))));
    job.has_begun.send_replace(true);
    tokio::select! {
        code = process.end() => {
            let _ = timeout(Duration::from_millis(500), &mut reading).await;
            CommandState::Ended { code }
        }
        () = job.stop.notified() => {
            process.stop();
            let _ = timeout(Duration::from_secs(3), &mut reading).await;
            CommandState::Stopped
        }
    }
}

async fn collect(from: Option<impl AsyncRead + Unpin>, job: Arc<Job>) {
    let Some(mut from) = from else { return };
    let mut buffer = vec![0; 16 * 1024];
    while let Ok(count @ 1..) = from.read(&mut buffer).await {
        job.print(&buffer[..count]);
    }
}

/// Lets people watch, but not more often than they can see.
async fn show(job: Arc<Job>, tell: UnboundedSender<Happened>) {
    let (mut state, mut more) = (job.state.subscribe(), job.more.subscribe());
    if timeout(BRIEF, state.wait_for(|state| *state != CommandState::Running)).await.is_ok() {
        return;
    }
    let mut in_background = job.in_background.subscribe();
    let again = &job.again;
    loop {
        let now = job.now();
        let is_over = now.state != CommandState::Running;
        if tell.send(Happened::Now(now, again.clone())).is_err() {
            return;
        }
        if is_over {
            // Nothing else will come that says it.
            if timeout(PATIENCE, again.notified()).await.is_err() {
                return;
            }
            continue;
        }
        sleep(BEAT).await;
        tokio::select! {
            _ = more.changed() => {}
            _ = state.changed() => {}
            _ = in_background.changed() => {}
            () = again.notified() => {}
        }
    }
}
