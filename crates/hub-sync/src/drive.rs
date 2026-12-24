//! Keeps the folder of one person up to date for as long as it is there: listens to the hub and to the disk, and lets the
//! engine do its rounds when either has something new.

use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    pin::pin,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures::StreamExt;
use hub_client::Session;
use tokio::{
    runtime::Handle,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        oneshot, watch,
    },
    task::JoinHandle,
    time::{Instant, sleep, sleep_until, timeout},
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

/// Something in the folder may be out of reach for a moment, such as a file that is just being deleted. After this it is
/// worth a word.
const HICCUP: Duration = Duration::from_secs(15);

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

/// What became of a folder that was taken away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    Nothing,
    /// What the hub does not have is still there, as ordinary files.
    Files,
    /// It could not be taken away without losing something, so it is still there. It should be tried again later.
    Everything,
}

enum Order {
    DeleteThem,
    BringThemBack,
    ForgetNotices,
    /// Sends what is not on the hub yet and takes the folder away.
    Leave(oneshot::Sender<Left>),
}

/// Two that look after the same folder would take what the other one does for what a person does. So each one waits
/// until the one before is done.
struct Turn {
    before: Option<oneshot::Receiver<()>>,
    /// Whoever comes next hears when this is gone.
    _done: oneshot::Sender<()>,
}

impl Turn {
    /// Gets in line right away, so that the order is the one in which people asked.
    fn new(books: &Path) -> Self {
        static LAST: Mutex<Option<HashMap<PathBuf, oneshot::Receiver<()>>>> = Mutex::new(None);
        let (done, later) = oneshot::channel();
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        Self { before: last.get_or_insert_default().insert(books.into(), later), _done: done }
    }

    async fn comes(&mut self) {
        if let Some(before) = self.before.take() {
            // There is never a word, only the end.
            let _ = before.await;
        }
    }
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
    pub fn put_away(place: Place, runtime: &Handle) -> impl Future<Output = Left> + Send + use<> {
        Self::put_away_with(crate::windows::Explorer { runtime: runtime.clone() }, place, runtime)
    }

    pub fn put_away_with<S: Show>(
        show: S,
        place: Place,
        runtime: &Handle,
    ) -> impl Future<Output = Left> + Send + use<S> {
        let mut turn = Turn::new(&place.books);
        let work = runtime.spawn(async move {
            turn.comes().await;
            // The turn ends when the work does, and not when nobody waits for it any more.
            let work = tokio::task::spawn_blocking(move || {
                let left = put_away(&show, &place, None);
                drop(turn);
                left
            });
            work.await.unwrap_or(Left::Everything)
        });
        async move { work.await.unwrap_or(Left::Everything) }
    }

    pub fn start_with(show: impl Show, session: Session, place: Place, runtime: &Handle) -> Self {
        let (orders, wanted) = unbounded_channel();
        let (say, now) = watch::channel(Now::default());
        // Reading a disk takes a moment every time, and nobody else should have to wait for it.
        let mut turn = Turn::new(&place.books);
        let work = {
            let (place, runtime) = (place.clone(), runtime.clone());
            move || {
                runtime.block_on(async {
                    turn.comes().await;
                    run(show, session, place, wanted, say).await;
                });
            }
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

    /// Sends the last files and takes the folder away. What could not be sent stays on this computer.
    pub fn leave(self) -> impl Future<Output = Left> + Send + 'static {
        let (done, left) = oneshot::channel();
        let asked = self.orders.send(Order::Leave(done)).is_ok();
        async move {
            // It ends when the last one who could give orders goes, so that has to be later.
            let _orders = self.orders;
            if asked { left.await.unwrap_or(Left::Everything) } else { Left::Everything }
        }
    }
}

/// What a system says about a folder that it shows.
#[derive(Debug)]
pub enum News {
    /// Something happened in this folder in it.
    In(String),
    /// Something happened, and it can be anywhere.
    Somewhere,
    /// The system will not say any more what happens, so it has to be asked anew.
    Silence,
}

/// How a system shows a folder whose files come from somewhere else.
pub trait Show: Send + 'static {
    type Shown: Shown;

    /// Everything that happens in the folder is told to `news`.
    fn show(&self, place: &Place, session: &Session, news: UnboundedSender<News>) -> io::Result<Self::Shown>;

    /// Takes the folder away, with everything in it that the hub has as well. Something else that is still in it stays
    /// there. If that is not possible without losing something, this fails, and the folder stays. Without `shown` it is
    /// a folder from an earlier time.
    fn take_away(&self, place: &Place, shown: Option<Self::Shown>) -> io::Result<Left>;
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
    Leave(oneshot::Sender<Left>),
}

/// Since when the folder cannot be read, how often that was tried, and what is wrong.
struct Hiccup {
    since: Instant,
    tries: u32,
    again: Instant,
    why: String,
}

/// Does what people wished for, next to everything else.
struct Tending {
    work: JoinHandle<()>,
    is_over: Arc<AtomicBool>,
}

impl Tending {
    fn new(disk: Arc<impl Disk>) -> Self {
        let is_over = Arc::<AtomicBool>::default();
        let over = is_over.clone();
        let work = tokio::task::spawn_blocking(move || while !over.load(Ordering::Relaxed) && disk.tend() {});
        Self { work, is_over }
    }

    /// A film may take hours, and nobody waits for that. Without the folder Windows gives up on it.
    async fn stop(mut self) {
        self.is_over.store(true, Ordering::Relaxed);
        let _ = timeout(Duration::from_secs(1), &mut self.work).await;
    }
}

impl Drop for Tending {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::Relaxed);
    }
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
    tending: Option<Tending>,
    hiccup: Option<Hiccup>,
}

impl<S: Shown> Runner<'_, S> {
    fn say(&self) {
        let lasting = self.hiccup.as_ref().filter(|hiccup| hiccup.since.elapsed() > HICCUP);
        let now = Now {
            going: match lasting {
                Some(hiccup) => Going::Broken(hiccup.why.clone()),
                None if self.is_away => Going::Away,
                None => Going::Well,
            },
            state: self.engine.state(),
            is_settled: self.is_settled(),
        };
        if *self.now.borrow() != now {
            self.shown.say(&now);
            self.now.send_replace(now);
        }
    }

    fn is_settled(&self) -> bool {
        self.hiccup.is_none() && self.engine.is_settled()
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

    fn heard(&mut self, news: News) -> Result<(), Halt> {
        let folder = match news {
            News::In(folder) => Some(folder),
            News::Somewhere => None,
            // Without this, nobody would notice what people do from here on. So the folder is shown anew.
            News::Silence => return Err(Halt::Disk(io::Error::other("the system does not say what happens in it"))),
        };
        let now = Instant::now();
        let first = self.since.map_or(now, |(first, _)| first);
        self.since = Some((first, now));
        self.folders.insert(folder);
        Ok(())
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
                Ok(true) => {
                    self.hiccup = None;
                    self.say();
                }
                Ok(false) => {
                    self.hiccup = None;
                    break;
                }
                Err(Halt::Hub(error)) => {
                    tracing::debug!(%error, "the folder waits for the hub");
                    self.is_away = true;
                    break;
                }
                // If all of it is gone, it has to be made anew.
                Err(Halt::Disk(error)) if self.disk.key().is_ok() => {
                    tracing::debug!(%error, "the folder cannot be read right now");
                    let now = Instant::now();
                    let (since, tries) = self.hiccup.as_ref().map_or((now, 0), |it| (it.since, it.tries + 1));
                    let again = now + Duration::from_millis(250 << tries.min(8));
                    self.hiccup = Some(Hiccup { since, tries, again, why: error.to_string() });
                    break;
                }
                Err(error) => return Err(error),
            }
            // What happens in the meantime matters for the next one.
            self.take_news();
        }
        self.say();
        if !self.is_away && self.tending.as_ref().is_none_or(|tending| tending.work.is_finished()) {
            self.tending = Some(Tending::new(self.disk.clone()));
        }
        Ok(())
    }

    async fn run(
        &mut self,
        session: &Session,
        news: &mut UnboundedReceiver<News>,
        orders: &mut UnboundedReceiver<Order>,
    ) -> Result<End, Halt> {
        let mut changes = pin!(session.changes_and_silences());
        loop {
            self.rounds().await?;
            let look = self.time_to_look();
            let again = self.engine.next_try().filter(|_| !self.is_away);
            let hiccup = self.hiccup.as_ref().map(|hiccup| hiccup.again);
            let wake = [look, again, hiccup].into_iter().flatten().min();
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
                Some(first) = news.recv() => {
                    self.heard(first)?;
                    while let Ok(next) = news.try_recv() {
                        self.heard(next)?;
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
                        if let Err(error) = self.last_files().await {
                            tracing::warn!(%error, "the last files were not sent");
                        }
                        return Ok(End::Leave(done));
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
            if self.is_away || self.is_settled() {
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

/// Takes a folder away that nobody keeps up to date any more.
///
/// What was remembered about it goes first. If the computer loses its power halfway, the rest of the folder must not look
/// as if somebody had deleted what is missing.
fn put_away<S: Show>(show: &S, place: &Place, shown: Option<S::Shown>) -> Left {
    let left = Books::burn(&place.books).and_then(|()| show.take_away(place, shown));
    left.unwrap_or_else(|error| {
        tracing::warn!(%error, "the folder of the hub could not be taken away");
        Left::Everything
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
        let begin = Instant::now();
        match once(&show, &session, &place, &mut orders, &now).await {
            Ok(End::LetGo | End::Leave(_)) => return,
            Ok(End::SignedOut) => {
                now.send_modify(|now| now.going = Going::SignedOut);
                // Files cannot be fetched now, but everything stays where it is until somebody decides.
                while let Some(order) = orders.recv().await {
                    if let Order::Leave(done) = order {
                        let _ = done.send(put_away(&show, &place, None));
                        return;
                    }
                }
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "the folder of the hub does not work");
                now.send_modify(|now| now.going = Going::Broken(error.to_string()));
            }
        }
        // One that worked for a while begins again right away, such as after somebody deleted all of it.
        failures = if begin.elapsed() > Duration::from_secs(60) { 0 } else { failures + 1 };
        tokio::select! {
            () = sleep(Duration::from_secs(1 << failures.min(6))) => {}
            order = orders.recv() => match order {
                None => return,
                Some(Order::Leave(done)) => {
                    let _ = done.send(put_away(&show, &place, None));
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
    let (say, mut news) = unbounded_channel();
    let shown = show.show(place, session, say)?;
    let disk = shown.disk();
    let books = Books::open(&place.books, disk.key()?).map_err(io::Error::other)?;
    let mut runner = Runner {
        engine: Engine::new(session.clone(), disk.clone(), books, place.who.clone()),
        shown,
        disk,
        now,
        is_away: false,
        folders: HashSet::new(),
        since: None,
        tending: None,
        hiccup: None,
    };
    let end = runner.run(session, &mut news, orders).await.map_err(io::Error::other)?;
    let Runner { engine, shown, disk, tending, .. } = runner;
    if let Some(tending) = tending {
        tending.stop().await;
    }
    // The books have to be closed before they can go.
    drop((engine, disk));
    Ok(match end {
        End::Leave(done) => {
            let _ = done.send(put_away(show, place, Some(shown)));
            End::LetGo
        }
        end => end,
    })
}
