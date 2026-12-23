//! Keeps the folder of one person up to date for as long as it is there: listens to the hub and to the disk, and lets the
//! engine do its rounds when either has something new.

use std::{collections::HashSet, io, path::PathBuf, pin::pin, sync::Arc, time::Duration};

use futures::StreamExt;
use hub_client::Session;
use tokio::{
    runtime::Handle,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        oneshot, watch,
    },
    task::JoinHandle,
    time::{Instant, sleep, sleep_until},
};
use uuid::Uuid;

use crate::{
    books::Books,
    disk::Disk,
    engine::{Engine, Halt, State},
};

/// Programs often save in several steps. The folder is looked at when nothing happened for this long.
const QUIET: Duration = Duration::from_millis(700);

/// But no later than this, if things go on happening.
const PATIENCE: Duration = Duration::from_secs(5);

/// Whoever signs out does not wait longer than this for the last files.
const GOODBYE: Duration = Duration::from_secs(20);

/// The folder of one person on this computer.
#[derive(Debug, Clone)]
pub struct Place {
    pub person: Uuid,
    pub path: PathBuf,
    /// What the system calls it.
    pub name: String,
    /// For the side of Explorer: an `.ico` file, or a program and the number of its icon like `C:\homehub.exe,0`.
    pub icon: String,
    /// Where it is remembered what the hub and the folder had the last time.
    pub books: PathBuf,
    /// Whose changes these are, for the names of copies when two people changed the same file.
    pub who: String,
}

/// How things are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Now {
    pub going: Going,
    pub state: State,
    /// Everything here is on the hub as well.
    pub is_settled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Going {
    /// The folder is being made or looked through.
    #[default]
    Starting,
    Well,
    /// The hub is out of reach. Everything that is on this computer still works.
    Away,
    /// The hub does not know this device any more.
    SignedOut,
    /// The folder does not work, for this reason. It is tried again.
    Broken(String),
}

enum Order {
    DeleteThem,
    BringThemBack,
    ForgetNotices,
    /// Sends what is not on the hub yet and takes the folder away. Says whether nothing was left in it.
    Leave(oneshot::Sender<bool>),
}

/// The folder is kept up to date for as long as this lives.
pub struct Drive {
    pub place: Place,
    orders: UnboundedSender<Order>,
    now: watch::Receiver<Now>,
}

impl Drive {
    /// Whether this system can show the files as a folder.
    pub const IS_POSSIBLE: bool = cfg!(windows);

    /// Shows the folder in Windows Explorer.
    #[cfg(windows)]
    pub fn start(session: Session, place: Place, runtime: &Handle) -> Self {
        Self::start_with(crate::windows::Explorer { runtime: runtime.clone() }, session, place, runtime)
    }

    /// Takes a folder away that is left from an earlier time, without a word to the hub.
    #[cfg(windows)]
    pub fn put_away(place: Place, runtime: &Handle) -> impl Future<Output = bool> + Send + 'static {
        let explorer = crate::windows::Explorer { runtime: runtime.clone() };
        let work = runtime.spawn_blocking(move || put_away(&explorer, &place));
        async move { work.await.unwrap_or(false) }
    }

    pub fn start_with(show: impl Show, session: Session, place: Place, runtime: &Handle) -> Self {
        let (orders, wanted) = unbounded_channel();
        let (say, now) = watch::channel(Now::default());
        // Reading a disk takes a moment every time, and nobody else should have to wait for it.
        let work = {
            let (place, runtime) = (place.clone(), runtime.clone());
            move || runtime.block_on(run(show, session, place, wanted, say))
        };
        if let Err(error) = std::thread::Builder::new().name("drive".into()).spawn(work) {
            tracing::warn!(%error, "the folder cannot be kept up to date");
        }
        Self { place, orders, now }
    }

    pub fn now(&self) -> watch::Receiver<Now> {
        self.now.clone()
    }

    /// Everything that was deleted here may be deleted for everybody.
    pub fn delete_them(&self) {
        let _ = self.orders.send(Order::DeleteThem);
    }

    pub fn bring_them_back(&self) {
        let _ = self.orders.send(Order::BringThemBack);
    }

    pub fn forget_notices(&self) {
        let _ = self.orders.send(Order::ForgetNotices);
    }

    /// Lets go of the folder, which stays as it is. Done when somebody else can take over.
    pub fn stop(self) -> impl Future<Output = ()> + Send + 'static {
        let Self { orders, mut now, .. } = self;
        drop(orders);
        async move { while now.changed().await.is_ok() {} }
    }

    /// Sends the last files and takes the folder away. What could not be sent stays on this computer as ordinary files,
    /// and then this is `false`.
    pub fn leave(self) -> impl Future<Output = bool> + Send + 'static {
        let (done, left) = oneshot::channel();
        let asked = self.orders.send(Order::Leave(done)).is_ok();
        async move {
            // It ends when the last one who could give orders goes, so that has to be later.
            let _orders = self.orders;
            asked && left.await.unwrap_or(false)
        }
    }
}

/// How a system shows a folder whose files come from somewhere else.
pub trait Show: Send + 'static {
    type Shown: Shown;

    /// Everything that happens in the folder is told to `news` with the folder it happened in, or without one if it can
    /// be anywhere.
    fn show(&self, place: &Place, session: &Session, news: UnboundedSender<Option<String>>) -> io::Result<Self::Shown>;

    /// Takes the folder away, with everything in it that the hub has as well. Something else that is still in it stays
    /// there. `true` if nothing is left. Without `shown` it is a folder from an earlier time.
    fn take_away(&self, place: &Place, shown: Option<Self::Shown>) -> io::Result<bool>;
}

/// A folder that is there. Files can be opened for as long as this lives.
pub trait Shown: Send {
    type Disk: Disk;

    fn disk(&self) -> Arc<Self::Disk>;

    /// So that the system can show how things are, too.
    fn say(&self, _now: &Now) {}
}

/// Why it came to an end.
enum End {
    /// Nobody needs it any more.
    LetGo,
    SignedOut,
    /// And whether everything is on the hub, and nothing left here.
    Leave(oneshot::Sender<bool>, bool),
}

struct Runner<'a, S: Shown> {
    engine: Engine<Session, S::Disk>,
    shown: S,
    disk: Arc<S::Disk>,
    now: &'a watch::Sender<Now>,
    is_away: bool,
    /// Folders in which something happened, and since when.
    folders: HashSet<Option<String>>,
    since: Option<(Instant, Instant)>,
    tending: Option<JoinHandle<()>>,
}

impl<S: Shown> Runner<'_, S> {
    fn say(&self) {
        let now = Now {
            going: if self.is_away { Going::Away } else { Going::Well },
            state: self.engine.state(),
            is_settled: self.engine.is_settled(),
        };
        if *self.now.borrow() != now {
            self.shown.say(&now);
            self.now.send_replace(now);
        }
    }

    fn away(&mut self, is_away: bool) {
        if self.is_away && !is_away {
            // What somebody wished for in the meantime could not be fetched.
            self.engine.hub_has_news();
            self.engine.disk_has_news(None);
            self.engine.try_again();
        }
        self.is_away = is_away;
    }

    fn heard(&mut self, folder: Option<String>) {
        let now = Instant::now();
        let first = self.since.map_or(now, |(first, _)| first);
        self.since = Some((first, now));
        self.folders.insert(folder);
    }

    fn time_to_look(&self) -> Option<Instant> {
        self.since.map(|(first, last)| (last + QUIET).min(first + PATIENCE))
    }

    fn take_news(&mut self) {
        if self.time_to_look().is_some_and(|time| time <= Instant::now()) {
            self.since = None;
            for folder in std::mem::take(&mut self.folders) {
                self.engine.disk_has_news(folder.as_deref());
            }
        }
    }

    async fn rounds(&mut self) -> Result<(), Halt> {
        loop {
            match self.engine.round().await {
                Ok(true) => self.say(),
                Ok(false) => break,
                Err(Halt::Hub(error)) => {
                    tracing::debug!(%error, "the folder waits for the hub");
                    self.is_away = true;
                    break;
                }
                Err(error) => return Err(error),
            }
            // What happens in the meantime matters for the next one.
            self.take_news();
        }
        self.say();
        if !self.is_away && self.tending.as_ref().is_none_or(JoinHandle::is_finished) {
            let disk = self.disk.clone();
            self.tending = Some(tokio::task::spawn_blocking(move || while disk.tend() {}));
        }
        Ok(())
    }

    async fn run(
        &mut self,
        session: &Session,
        news: &mut UnboundedReceiver<Option<String>>,
        orders: &mut UnboundedReceiver<Order>,
    ) -> Result<End, Halt> {
        let mut changes = pin!(session.changes_and_silences());
        loop {
            self.rounds().await?;
            let look = self.time_to_look();
            let again = self.engine.next_try().filter(|_| !self.is_away);
            let wake = [look, again].into_iter().flatten().min();
            tokio::select! {
                change = changes.next() => match change {
                    Some(Ok(change)) => {
                        self.away(false);
                        if change.concerns(&["files"]) {
                            self.engine.hub_has_news();
                        }
                    }
                    Some(Err(_)) => self.away(true),
                    None => return Ok(End::SignedOut),
                },
                Some(folder) = news.recv() => {
                    self.heard(folder);
                    while let Ok(folder) = news.try_recv() {
                        self.heard(folder);
                    }
                }
                true = self.engine.next_done() => {}
                () = async { sleep_until(wake.unwrap_or_else(Instant::now)).await }, if wake.is_some() => {}
                order = orders.recv() => match order {
                    None => return Ok(End::LetGo),
                    Some(Order::DeleteThem) => self.engine.delete_them(),
                    Some(Order::BringThemBack) => self.engine.bring_them_back()?,
                    Some(Order::ForgetNotices) => self.engine.forget_notices(),
                    Some(Order::Leave(done)) => {
                        self.last_files().await?;
                        return Ok(End::Leave(done, false));
                    }
                },
            }
            self.take_news();
        }
    }

    /// Sends what is not on the hub yet, as far as that can be done now.
    async fn last_files(&mut self) -> Result<(), Halt> {
        let end = Instant::now() + GOODBYE;
        self.engine.disk_has_news(None);
        self.engine.try_again();
        loop {
            self.rounds().await?;
            if self.is_away || self.engine.is_settled() {
                return Ok(());
            }
            let again = self.engine.next_try().unwrap_or_else(|| Instant::now() + QUIET);
            tokio::select! {
                true = self.engine.next_done() => {}
                () = sleep_until(again) => {}
                () = sleep_until(end) => return Ok(()),
            }
        }
    }
}

/// Takes a folder away that nobody keeps up to date any more. What the hub does not know stays, and then this is
/// `false`.
fn put_away(show: &impl Show, place: &Place) -> bool {
    let result = show.take_away(place, None).and_then(|is_empty| match std::fs::remove_file(&place.books) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(is_empty),
    });
    result.unwrap_or_else(|error| {
        tracing::warn!(%error, "the folder of the hub could not be taken away");
        false
    })
}

async fn run(
    show: impl Show,
    session: Session,
    place: Place,
    mut orders: UnboundedReceiver<Order>,
    now: watch::Sender<Now>,
) {
    let mut failures = 0u32;
    loop {
        match once(&show, &session, &place, &mut orders, &now).await {
            Ok(End::LetGo) => return,
            Ok(End::SignedOut) => {
                now.send_modify(|now| now.going = Going::SignedOut);
                // Files cannot be fetched now, but everything stays where it is until somebody decides.
                while let Some(order) = orders.recv().await {
                    if let Order::Leave(done) = order {
                        let _ = done.send(put_away(&show, &place));
                        return;
                    }
                }
                return;
            }
            Ok(End::Leave(done, is_all)) => {
                let _ = done.send(is_all);
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "the folder of the hub does not work");
                now.send_modify(|now| now.going = Going::Broken(error.to_string()));
            }
        }
        failures += 1;
        tokio::select! {
            () = sleep(Duration::from_secs(1 << failures.min(6))) => {}
            order = orders.recv() => match order {
                None => return,
                Some(Order::Leave(done)) => {
                    let _ = done.send(put_away(&show, &place));
                    return;
                }
                Some(_) => {}
            }
        }
    }
}

/// Shows the folder until it breaks or is not needed any more.
async fn once(
    show: &impl Show,
    session: &Session,
    place: &Place,
    orders: &mut UnboundedReceiver<Order>,
    now: &watch::Sender<Now>,
) -> io::Result<End> {
    if let Some(folder) = place.books.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let books = Books::open(&place.books).map_err(io::Error::other)?;
    let (say, mut news) = unbounded_channel();
    let shown = show.show(place, session, say)?;
    let disk = shown.disk();
    let mut runner = Runner {
        engine: Engine::new(session.clone(), disk.clone(), books, place.who.clone()),
        shown,
        disk,
        now,
        is_away: false,
        folders: HashSet::new(),
        since: None,
        tending: None,
    };
    let end = runner.run(session, &mut news, orders).await.map_err(io::Error::other)?;
    let Runner { engine, shown, disk, tending, .. } = runner;
    if let Some(tending) = tending {
        let _ = tending.await;
    }
    let is_settled = engine.is_settled();
    // The books have to be closed before they can go.
    drop((engine, disk));
    let End::Leave(done, _) = end else { return Ok(end) };
    let is_empty = show.take_away(place, Some(shown))?;
    std::fs::remove_file(&place.books)?;
    Ok(End::Leave(done, is_settled && is_empty))
}
