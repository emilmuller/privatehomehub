//! Keeps in touch with the devices of a home.
//!
//! Each device has its own pace, its own time limits and its own tries. So one that is silent, slow or broken never holds
//! up another one. Everything runs on one thread, because the messages of a whole home are few.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    num::NonZeroU8,
    pin::pin,
    rc::Rc,
    sync::Arc,
    time::{Duration, SystemTime},
};

use futures::{FutureExt, StreamExt, future::LocalBoxFuture, stream::FuturesUnordered};
use rand_core::Rng;
use rs_matter::{
    Matter,
    bdx::PROTO_ID_BDX,
    crypto::Crypto,
    error::{Error, ErrorCode},
    im::{
        AttrPath, EventFilter, EventPath, IMStatusCode, ImClient, OpCode, PROTO_ID_INTERACTION_MODEL, ReportDataResp,
        StatusResp, SubscribeOutcome,
    },
    sc::{PROTO_ID_SECURE_CHANNEL, SecureChannel, case::CaseInitiator},
    tlv::{FromTLV, TLVElement, TlvError},
    transport::{
        exchange::Exchange,
        network::{Address, NoNetwork},
        session::{KeptSession, PeerMrpParams},
    },
};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Mutex, Notify, Semaphore, mpsc, oneshot, watch},
    time::{Instant, sleep, sleep_until, timeout},
};
use zeroize::Zeroizing;

use crate::{
    AddError, Attribute, Firmware, Happened, Invitation, Keys, KeysError, Memory, New, Pace, Place, Random, Reaches,
    Said, Step, UpdateError, UpdateStep, Value, Where, Wire,
    firmware::Offers,
    memory,
    radio::Radio,
    report::Report,
    talk::{self, Command},
    versions::Versions,
    wire::{In, Out},
};

/// So many incoming conversations are answered at the same time.
const LISTENERS: usize = 16;
/// How many things are read from a device at the same time. Small devices don't take more.
const READS: usize = 2;
/// The shortest and the longest time between two tries to reach a device.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(5 * 60);
/// How often a device says at least that it is still there, in seconds. Those that sleep would lose their battery.
const SIGN_OF_LIFE: u16 = 60;
const SIGN_OF_LIFE_ASLEEP: u16 = 600;

/// So many connections begin at the same time. More only get in each other's way: a radio network is slow, and the
/// devices that pass messages on have little room for them.
const BEGIN_TOGETHER: usize = 3;

/// The next one doesn't wait longer than this for a device that takes its time.
const BEGIN_ANYWAY: Duration = Duration::from_secs(8);

/// So much later a device that sleeps gets in line for that. Then all others are before it.
const SLEEPERS_LATER: Duration = Duration::from_millis(500);

/// After a restart, a connection goes on as soon as the home is in the network again, which takes at most this long.
const UNTIL_IN_NETWORK: Duration = Duration::from_secs(30);

/// A device that has said something in this time has its power.
const JUST_NOW: Duration = Duration::from_secs(2);

/// A device that is in the middle of saying everything says the next piece within this time, also one that sleeps
/// otherwise. After a few seconds without an answer it gives up and never goes on, so waiting longer is for nothing.
const NEXT_PIECE: Duration = Duration::from_secs(15);

/// A device that has begun to prove who it is waits this long for the end of it at most, and is busy until then.
const ONCE_BEGUN: Duration = Duration::from_secs(60);
/// When to ask a busy device again, and for how long.
const WHILE_BUSY: Duration = Duration::from_secs(5);
const BUSY_AT_MOST: Duration = Duration::from_secs(90);

/// Why something didn't work.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatterError {
    #[error("The device isn't in the network")]
    NotFound,
    #[error("The device doesn't answer")]
    Silent,
    #[error("The device doesn't belong to this home")]
    NotOurs,
    #[error("The device is busy")]
    Busy,
    #[error("The device refused: {0}")]
    Refused(Status),
    #[error("The device answered something that can't be understood: {0}")]
    Strange(String),
    #[error("The connection to the devices is closed")]
    Closed,
}

/// The answer of a device to something it didn't do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub code: u8,
    /// What it means depends on the part of the device.
    pub detail: Option<u8>,
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let known = match self.code {
            0x7e | 0x9d => "it doesn't allow that to this controller",
            0x7f | 0x81 | 0x86 | 0xc3 | 0xc7 => "it can't do that",
            0x80 | 0x85 | 0x8d => "it doesn't understand the request",
            0x87 | 0xcf => "the value isn't allowed",
            0x88 => "the value can't be changed",
            0x89 | 0xc8 => "it has no memory left",
            0x94 => "it took too long",
            0x9c => "it is busy",
            0xc6 => "it needs a confirmed request",
            0xcb => "not possible right now",
            0xce => "it needs maintenance",
            _ => "an error",
        };
        write!(f, "{known} (0x{:02x}", self.code)?;
        if let Some(detail) = self.detail {
            write!(f, ", 0x{detail:02x}")?;
        }
        f.write_str(")")
    }
}

impl From<&Error> for MatterError {
    fn from(error: &Error) -> Self {
        let refused = |code: IMStatusCode| Self::Refused(Status { code: code as u8, detail: None });
        match error.code() {
            ErrorCode::TxTimeout | ErrorCode::RxTimeout | ErrorCode::NoSession | ErrorCode::NoExchange => Self::Silent,
            ErrorCode::NoSharedTrustRoots => Self::NotOurs,
            ErrorCode::Busy => Self::Busy,
            ErrorCode::UnsupportedAccess => refused(IMStatusCode::UnsupportedAccess),
            ErrorCode::InvalidAction => refused(IMStatusCode::InvalidAction),
            ErrorCode::ResourceExhausted => refused(IMStatusCode::ResourceExhausted),
            ErrorCode::NeedsTimedInteraction => refused(IMStatusCode::NeedsTimedInteraction),
            code => Self::Strange(format!("{code:?}")),
        }
    }
}

impl From<Error> for MatterError {
    fn from(error: Error) -> Self {
        Self::from(&error)
    }
}

impl From<TlvError> for MatterError {
    fn from(error: TlvError) -> Self {
        Self::from(&Error::from(error))
    }
}

/// What comes from the devices.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// Values that a device has confirmed: all of them when it connects, and then those that change. When it connects again,
    /// it leaves out clusters that it still [has](Versions::has) as they were. Whoever keeps the values keeps `versions` with
    /// them, for [`Controller::follow_on`].
    Said { node: u64, said: Vec<Said>, is_all: bool, versions: Arc<Versions> },
    /// Something happened, in the order in which it did.
    Happened { node: u64, happened: Vec<Happened> },
    /// The connection to a device has changed.
    Contact { node: u64, contact: Contact },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Nobody knows where it is.
    #[default]
    NotFound,
    Connecting,
    /// It says by itself what changes.
    Connected,
    /// It is known where it is, but it doesn't answer.
    Silent,
}

/// How it stands with a device, so that people can see what is wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub state: State,
    pub since: SystemTime,
    /// When anything last came from it.
    pub heard: Option<SystemTime>,
    pub place: Option<Place>,
    /// It promised to say something at least every so many seconds.
    pub every: Option<u16>,
    /// How many tries have failed since it was last connected, with why the last one did.
    pub failed: u32,
    pub problem: Option<MatterError>,
    /// Whether anything answers where it is, although the device doesn't. Only known while it is silent, and only where
    /// somebody can look.
    #[serde(default)]
    pub is_there: Option<bool>,
}

impl Default for Contact {
    fn default() -> Self {
        let (since, state) = (SystemTime::now(), State::default());
        Self { state, since, heard: None, place: None, every: None, failed: 0, problem: None, is_there: None }
    }
}

type Answer<T> = oneshot::Sender<Result<T, MatterError>>;
type Updated = oneshot::Sender<Result<(), UpdateError>>;
type Rested = oneshot::Sender<Zeroizing<Vec<u8>>>;

enum Job {
    Follow { node: u64, after: Option<u64>, known: Versions },
    Place { node: u64, ways: Vec<Place> },
    Forget { node: u64 },
    Read { node: u64, what: Vec<Where>, answer: Answer<Vec<Said>> },
    Write { node: u64, what: Vec<(Attribute, Value)>, answer: Answer<()> },
    Command { node: u64, command: Command, answer: Answer<Value> },
    Invite { node: u64, made: (u16, u16), answer: Answer<Invitation> },
    Add { new: Box<New>, steps: mpsc::UnboundedSender<Step>, answer: oneshot::Sender<Result<(), AddError>> },
    Update { node: u64, firmware: Firmware, steps: mpsc::UnboundedSender<UpdateStep>, answer: Updated },
    Rest { answer: Rested },
}

/// The controller of a home. The connections end when the last copy of it is dropped.
#[derive(Debug, Clone)]
pub struct Controller {
    jobs: mpsc::UnboundedSender<Job>,
}

impl Controller {
    /// Starts on a thread of its own. What devices say goes to `heard`.
    pub fn start(keys: &Keys, wire: Wire, heard: mpsc::UnboundedSender<Heard>) -> Result<Self, KeysError> {
        Self::start_with(keys, wire, heard, Memory::default())
    }

    /// The same, with what was remembered of the devices before.
    pub fn start_with(
        keys: &Keys,
        wire: Wire,
        heard: mpsc::UnboundedSender<Heard>,
        memory: Memory,
    ) -> Result<Self, KeysError> {
        let (jobs, asked) = mpsc::unbounded_channel();
        let keys = keys.clone();
        let (began, begins) = std::sync::mpsc::channel();
        let run = move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build();
            let runtime = match runtime {
                Ok(runtime) => runtime,
                Err(error) => return drop(began.send(Err(KeysError::Refused(error.to_string())))),
            };
            let matter = crate::matter();
            let index = match keys.enter(&matter) {
                Ok(index) => index,
                Err(error) => return drop(began.send(Err(error))),
            };
            let _ = began.send(Ok(()));
            let mut devices = HashMap::new();
            matter.with_state(|state| {
                memory::read(&memory.known).into_iter().for_each(|one| state.resumption.insert_or_update(one));
                for one in memory::read_connections(&memory.connections) {
                    if one.fab_idx == index && state.sessions.go_on(&one).is_ok() {
                        let device = Device::new(one.peer_nodeid);
                        device.goes_on.set(true);
                        devices.insert(one.peer_nodeid, Rc::new(device));
                    }
                }
            });
            if !devices.is_empty() {
                tracing::info!(count = devices.len(), "Going on with the connections from before the restart");
            }
            let (devices, begins) = (RefCell::new(devices), Semaphore::new(BEGIN_TOGETHER));
            let (radio, to_radio) = Radio::new();
            let out = Out { to_devices: wire.to_devices, to_radio };
            let from = In::new(wire.from_devices, radio.pieces.clone());
            let (crypto, offers) = (crate::crypto(), Offers::default());
            let keep = memory.keep;
            let reaches = wire.reaches;
            let home =
                Home { matter: &matter, crypto, keys, index, heard, devices, begins, radio, offers, keep, reaches };
            runtime.block_on(home.run(out, from, asked));
        };
        // Matter keeps all its connections in one piece, which is big while it is made.
        std::thread::Builder::new()
            .name("matter".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(run)
            .map_err(|error| KeysError::Refused(error.to_string()))?;
        begins.recv().map_err(|_| KeysError::Refused("no answer".into()))??;
        Ok(Self { jobs })
    }

    /// Keeps in touch with a device from now on.
    pub fn follow(&self, node: u64) {
        self.follow_on(node, None, Versions::default());
    }

    /// The same with one that was followed before. The events up to `after` and the values in `known` don't come again.
    pub fn follow_on(&self, node: u64, after: Option<u64>, known: Versions) {
        let _ = self.jobs.send(Job::Follow { node, after, known });
    }

    /// Where a device can be reached, the best way first, or nothing if it isn't in any network. If one doesn't work, the
    /// next one is tried. Say the same again when the device has just said that it is there.
    pub fn place(&self, node: u64, ways: impl IntoIterator<Item = Place>) {
        let _ = self.jobs.send(Job::Place { node, ways: ways.into_iter().collect() });
    }

    /// Doesn't talk with a device any longer.
    pub fn forget(&self, node: u64) {
        let _ = self.jobs.send(Job::Forget { node });
    }

    /// Adds a new device to the home, and says how far it is. Whoever drops this cancels it, and the device forgets all of
    /// it. Somebody has to say where the device is ([`Controller::place`]) as soon as it shows up in the network.
    pub async fn add(&self, new: New, steps: mpsc::UnboundedSender<Step>) -> Result<(), AddError> {
        let (answer, answered) = oneshot::channel();
        let job = Job::Add { new: Box::new(new), steps, answer };
        self.jobs.send(job).map_err(|_| MatterError::Closed)?;
        answered.await.map_err(|_| MatterError::Closed)?
    }

    /// Lets another home add this device as well, for a few minutes. `made` are the numbers of its maker and of the product.
    pub async fn invite(&self, node: u64, made: (u16, u16)) -> Result<Invitation, MatterError> {
        self.ask(|answer| Job::Invite { node, made, answer }).await
    }

    /// Gives a device new software, says how far it is, and is done when the device runs with it. Whoever drops this cancels
    /// it, unless the device has all of it already.
    pub async fn update(
        &self,
        node: u64,
        firmware: Firmware,
        steps: mpsc::UnboundedSender<UpdateStep>,
    ) -> Result<(), UpdateError> {
        let (answer, answered) = oneshot::channel();
        let job = Job::Update { node, firmware, steps, answer };
        self.jobs.send(job).map_err(|_| MatterError::Closed)?;
        answered.await.map_err(|_| MatterError::Closed)?
    }

    /// Has a device forget this home, so that it can be added again. Nobody follows it any longer. When it doesn't answer, it
    /// still thinks that it belongs here, and somebody has to reset it before it can be added anywhere.
    pub async fn remove(&self, node: u64) -> Result<(), MatterError> {
        const CREDENTIALS: u32 = 0x3E;
        // Its number for this home is another one than for the others that it belongs to.
        let own = Attribute { endpoint: 0, cluster: CREDENTIALS, attribute: 5 };
        let said = self.read(node, vec![own.into()]).await?;
        let index = said.into_iter().next().map(|said| said.value);
        let index = index.ok_or_else(|| MatterError::Strange("it doesn't say which home this is".into()))?;
        let done = self.command((node, 0, CREDENTIALS, 0x0A), Value::Struct(vec![(0, index)]), false).await;
        self.forget(node);
        match done {
            // Many forget the home so fast that they can't say so any more.
            Ok(_) | Err(MatterError::Silent) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Asks a device for values. What it doesn't have is left out.
    pub async fn read(&self, node: u64, what: Vec<Where>) -> Result<Vec<Said>, MatterError> {
        self.ask(|answer| Job::Read { node, what, answer }).await
    }

    /// Changes settings of a device, in this order.
    pub async fn write(&self, node: u64, what: Vec<(Attribute, Value)>) -> Result<(), MatterError> {
        self.ask(|answer| Job::Write { node, what, answer }).await
    }

    /// Has a device do something, and returns what it says about it. The commands for one device happen in order.
    ///
    /// Locks and others that have to be safe want `is_timed`, so that nobody can keep the message and send it later.
    pub async fn command(
        &self,
        (node, endpoint, cluster, command): (u64, u16, u32, u32),
        fields: Value,
        is_timed: bool,
    ) -> Result<Value, MatterError> {
        let command = Command { endpoint, cluster, command, fields, is_timed };
        self.ask(|answer| Job::Command { node, command, answer }).await
    }

    /// Ends, without the devices noticing. What this returns is for [`Memory::connections`] the next time, so that
    /// everything goes on if that is soon. Nobody can do anything with this controller any more.
    pub async fn rest(&self) -> Zeroizing<Vec<u8>> {
        let (answer, answered) = oneshot::channel();
        let _ = self.jobs.send(Job::Rest { answer });
        answered.await.unwrap_or_default()
    }

    async fn ask<T>(&self, job: impl FnOnce(Answer<T>) -> Job) -> Result<T, MatterError> {
        let (answer, answered) = oneshot::channel();
        self.jobs.send(job(answer)).map_err(|_| MatterError::Closed)?;
        answered.await.map_err(|_| MatterError::Closed)?
    }
}

/// How long to wait for a device until it counts as silent. One that sleeps hears a message only when it wakes up, and
/// all tries together take some time.
fn patience(pace: Pace) -> Duration {
    Duration::from_secs(10) + Duration::from_millis(pace.idle.unwrap_or(500).into()) * 12
}

/// How long a device may take to answer once it has confirmed that it has heard. Then it's awake, also one with a battery,
/// and it gives up on its answer after a few seconds if nobody confirms that.
const ANSWERS_WITHIN: Duration = Duration::from_secs(20);

/// How long to wait for what a device says to a request. One that sleeps may miss the first one, and hears the next when it
/// wakes up again.
fn answer(pace: Pace) -> Duration {
    let sleeps = if pace.sleeps() { pace.idle.unwrap_or_default() } else { 0 };
    ANSWERS_WITHIN + Duration::from_millis(sleeps.into()) * 2
}

/// When another try to connect begins while the last one still waits for an answer. One that doesn't sleep hears the
/// messages of the first try soon enough.
fn another_try(pace: Pace) -> Duration {
    match pace.idle {
        Some(idle) if pace.sleeps() => Duration::from_secs(5) + Duration::from_millis(idle.into()) * 2,
        _ => patience(pace),
    }
}

pub(crate) struct Device {
    node: u64,
    /// All ways to it, the best one first.
    ways: RefCell<Vec<Place>>,
    /// The one that is used now.
    pub place: watch::Sender<Option<Place>>,
    contact: RefCell<Contact>,
    /// Held while a connection is made, so that there is only one.
    connecting: Mutex<()>,
    /// Commands and settings go one after the other, so that “on” and “off” arrive in this order.
    order: Mutex<()>,
    reads: Semaphore,
    is_followed: Cell<bool>,
    /// Its connection is from before a restart, and nothing else has happened with it yet.
    goes_on: Cell<bool>,
    subscription: Cell<Option<u32>>,
    is_subscribing: Cell<bool>,
    last_heard: Cell<Instant>,
    last_event: Cell<Option<u64>>,
    versions: RefCell<Arc<Versions>>,
    /// It has confirmed the last request of [`Home::subscribe`], but its answer didn't arrive.
    has_confirmed: Cell<bool>,
    /// It hasn't answered the last one at all.
    has_ignored: Cell<bool>,
    /// It said that it is there, or isn't followed any longer. Only [`Home::follow`] waits for this, and it is
    /// kept until then, so that nothing gets lost while a connection is tried.
    news: Notify,
}

impl Device {
    fn new(node: u64) -> Self {
        Self {
            node,
            ways: RefCell::default(),
            place: watch::Sender::new(None),
            contact: RefCell::default(),
            connecting: Mutex::new(()),
            order: Mutex::new(()),
            reads: Semaphore::new(READS),
            is_followed: Cell::new(false),
            goes_on: Cell::new(false),
            subscription: Cell::new(None),
            is_subscribing: Cell::new(false),
            last_heard: Cell::new(Instant::now()),
            last_event: Cell::new(None),
            versions: RefCell::default(),
            has_confirmed: Cell::new(false),
            has_ignored: Cell::new(false),
            news: Notify::new(),
        }
    }

    pub fn node(&self) -> u64 {
        self.node
    }
}

pub(crate) struct Home<'a, C> {
    pub matter: &'a Matter<'a>,
    pub crypto: C,
    pub keys: Keys,
    index: NonZeroU8,
    heard: mpsc::UnboundedSender<Heard>,
    devices: RefCell<HashMap<u64, Rc<Device>>>,
    begins: Semaphore,
    pub radio: Radio,
    pub offers: Offers,
    keep: Box<dyn Fn(Zeroizing<Vec<u8>>) + Send>,
    reaches: Option<Reaches>,
}

impl<C: Crypto> Home<'_, C> {
    async fn run(self, out: Out, from: In, jobs: mpsc::UnboundedReceiver<Job>) {
        if let Some((answer, connections)) = self.work(out, from, jobs).await {
            // Nothing is sent any more, which would count as another message.
            let _ = answer.send(memory::write_connections(connections));
        }
    }

    /// Those that work, and whose device says by itself what changes.
    fn connections(&self) -> Vec<KeptSession> {
        let devices = self.devices.borrow();
        let works = |device: &&Rc<Device>| device.subscription.get().is_some() || device.goes_on.get();
        let all = devices.values().filter(works).filter_map(|device| {
            self.matter.with_state(|state| {
                let session = state.sessions.get_for_node(self.index, device.node)?.id();
                state.sessions.keep(session)
            })
        });
        all.collect()
    }

    /// Until nobody needs it any longer. Returns where to say that, if somebody wants to know, and the connections.
    async fn work(
        &self,
        out: Out,
        from: In,
        mut jobs: mpsc::UnboundedReceiver<Job>,
    ) -> Option<(Rested, Vec<KeptSession>)> {
        let home = self;
        let mut transport = pin!(home.matter.run(&home.crypto, out, from, NoNetwork));
        let mut working: FuturesUnordered<LocalBoxFuture<'_, ()>> = FuturesUnordered::new();
        for _ in 0..LISTENERS {
            working.push(home.listen().boxed_local());
        }
        working.push(home.remember().boxed_local());
        loop {
            tokio::select! {
                ended = &mut transport => {
                    if let Err(error) = ended {
                        tracing::warn!(%error, "The connection to the Matter devices has ended");
                    }
                    return None;
                }
                Some(()) = working.next() => {}
                job = jobs.recv() => {
                    if let Some(answer) = home.begin(job?, &mut |work| working.push(work)) {
                        // Whatever still waits for an answer closes its connection when it ends, so this comes first.
                        return Some((answer, home.connections()));
                    }
                }
            }
        }
    }

    /// Returns who waits for the end, if that was the job.
    fn begin<'h>(&'h self, job: Job, work: &mut dyn FnMut(LocalBoxFuture<'h, ()>)) -> Option<Rested> {
        match job {
            Job::Follow { node, after, known } => {
                let device = self.device(node);
                device.last_event.set(device.last_event.get().max(after));
                if !device.is_followed.replace(true) {
                    device.versions.replace(known.into());
                    // Before anything else is said about it, or it would look for a moment as if it was gone.
                    if device.goes_on.get() {
                        // The values are right, because it would have said a change until somebody hears it.
                        device.is_subscribing.set(true);
                        self.contact(&device, |contact| contact.state = State::Connected);
                    }
                    work(self.follow(device).boxed_local());
                }
            }
            Job::Place { node, ways } => {
                let device = self.device(node);
                let now = *device.place.borrow();
                // It stays with the way that works, as long as there is one.
                let is_connected = device.contact.borrow().state == State::Connected;
                let same = |way: &&Place| is_connected && now.is_some_and(|now| now.address == way.address);
                self.go(&device, ways.iter().find(same).or(ways.first()).copied());
                device.ways.replace(ways);
                device.news.notify_one();
            }
            Job::Forget { node } => self.leave(node),
            Job::Read { node, what, answer } => {
                let device = self.device(node);
                work(async move { drop(answer.send(self.read(&device, &what).await)) }.boxed_local());
            }
            Job::Write { node, what, answer } => {
                let device = self.device(node);
                work(async move { drop(answer.send(self.write(&device, &what).await)) }.boxed_local());
            }
            Job::Command { node, command, answer } => {
                let device = self.device(node);
                work(async move { drop(answer.send(self.command(&device, &command).await)) }.boxed_local());
            }
            Job::Invite { node, made, answer } => {
                let device = self.device(node);
                work(async move { drop(answer.send(self.invite(&device, made).await)) }.boxed_local());
            }
            Job::Add { new, steps, answer } => work(self.add(*new, steps, answer).boxed_local()),
            Job::Update { node, firmware, steps, mut answer } => {
                let device = self.device(node);
                let update = async move {
                    let updated = tokio::select! {
                        updated = self.update(&device, firmware, steps) => updated,
                        () = answer.closed() => return,
                    };
                    let _ = answer.send(updated);
                };
                work(update.boxed_local());
            }
            Job::Rest { answer } => return Some(answer),
        }
        None
    }

    /// Has nothing to do with a device any longer.
    pub fn leave(&self, node: u64) {
        if let Some(device) = self.devices.borrow_mut().remove(&node) {
            device.is_followed.set(false);
            device.subscription.set(None);
            device.news.notify_one();
        }
        self.matter.with_state(|state| {
            state.sessions.remove_case_for_peer(self.index, node);
            state.resumption.remove_by_peer(self.index, node);
        });
        self.matter.transport().notify_resumption_dirty();
    }

    /// Passes on what both sides need to go on after a restart, whenever it changes.
    async fn remember(&self) {
        loop {
            self.matter.transport().wait_resumption_dirty().await;
            (self.keep)(self.matter.with_state(|state| memory::write(state.resumption.iter())));
        }
    }

    pub fn device(&self, node: u64) -> Rc<Device> {
        self.devices.borrow_mut().entry(node).or_insert_with(|| Rc::new(Device::new(node))).clone()
    }

    /// Uses this way to a device from now on.
    fn go(&self, device: &Device, place: Option<Place>) {
        device.place.send_replace(place);
        if device.contact.borrow().place != place {
            self.contact(device, |contact| contact.place = place);
        }
    }

    /// The way that comes after this one that didn't work.
    fn next_way(device: &Device, failed: Place) -> Option<Place> {
        let ways = device.ways.borrow();
        let place = ways.iter().position(|way| way.address == failed.address)?;
        ways.get((place + 1) % ways.len()).copied()
    }

    fn say(&self, heard: Heard) {
        let _ = self.heard.send(heard);
    }

    fn contact(&self, device: &Device, change: impl FnOnce(&mut Contact)) {
        let mut contact = device.contact.borrow_mut();
        let before = contact.clone();
        change(&mut contact);
        if *contact == before {
            return;
        }
        if contact.state != before.state {
            contact.since = SystemTime::now();
        }
        self.say(Heard::Contact { node: device.node, contact: contact.clone() });
    }

    // Conversations.

    fn session(&self, device: &Device) -> Option<u32> {
        self.matter.with_state(|state| state.sessions.get_for_node(self.index, device.node).map(|session| session.id()))
    }

    fn forget_session(&self, device: &Device) {
        self.matter.with_state(|state| state.sessions.remove_case_for_peer(self.index, device.node));
    }

    /// Opens a conversation with a device, and proves to each other first who they are if they haven't yet.
    async fn talk(&self, device: &Device) -> Result<Exchange<'_>, MatterError> {
        let _only = device.connecting.lock().await;
        if let Some(session) = self.session(device)
            && let Ok(exchange) = Exchange::initiate_for_session(self.matter.transport(), &self.crypto, session)
        {
            return Ok(answers(exchange));
        }
        self.prove(device).await?;
        // Whoever is still waiting for an answer to something older then knows that this one isn't to be forgotten.
        self.is_there(device);
        let session = self.session(device).ok_or(MatterError::Silent)?;
        Ok(answers(Exchange::initiate_for_session(self.matter.transport(), &self.crypto, session)?))
    }

    /// Has both sides prove who they are, within the time that this device needs.
    ///
    /// A message without an answer is sent again after longer and longer breaks. So a device that sleeps, or that is only
    /// just back, would often be there for a minute until it hears the next one. That's why another try begins meanwhile,
    /// and right away when the device says that it is there. The first one that gets through counts.
    ///
    /// Once the device has begun to answer one of them, it's busy for everybody else until that has worked out or it has
    /// waited long enough. So that one gets all the time it needs, and no other begins.
    async fn prove(&self, device: &Device) -> Result<(), MatterError> {
        let mut place = device.place.subscribe();
        let now = (*place.borrow_and_update()).ok_or(MatterError::NotFound)?;
        let (first, again) = (Instant::now(), another_try(now.pace));
        let mut late = first + patience(now.pace);
        let has_begun = Cell::new(false);
        let (mut tries, mut count, mut next, mut last) = (FuturesUnordered::new(), 0_u32, first, MatterError::Silent);
        loop {
            tokio::select! {
                () = sleep_until(next) => {
                    next = Instant::now() + again;
                    if !has_begun.get() {
                        count += 1;
                        tracing::debug!(node = device.node, count, "Connecting to a device");
                        // The next one is on its way long before this one ends.
                        tries.push(self.prove_once(device, now, again * 2, &has_begun));
                    }
                }
                Some(done) = tries.next() => {
                    let (problem, had_begun) = match done {
                        Ok(()) => {
                            let took = first.elapsed().as_secs_f32();
                            tracing::debug!(node = device.node, count, took, "A device has proved who it is");
                            return Ok(());
                        }
                        Err(ended) => ended,
                    };
                    if problem == MatterError::Busy {
                        // It's busy with one of the others, or still waits for one that nobody here knows any more.
                        next = Instant::now() + WHILE_BUSY;
                        late = late.max(first + BUSY_AT_MOST);
                    } else if had_begun {
                        next = Instant::now();
                    } else if tries.is_empty() && last != MatterError::Busy {
                        return Err(problem);
                    }
                    last = problem;
                }
                changed = place.changed() => {
                    // Waiting for an answer from where it no longer is would take long.
                    if changed.is_err() || place.borrow_and_update().is_none_or(|place| place.address != now.address) {
                        return Err(MatterError::Silent);
                    }
                    next = next.min(Instant::now());
                }
                () = sleep_until(late) => match has_begun.get() {
                    true => late = Instant::now() + WHILE_BUSY,
                    false => return Err(last),
                },
            }
        }
    }

    /// One try, which ends after `longest` unless the device has begun to answer until then. If it fails, this says
    /// whether the device had.
    async fn prove_once(
        &self,
        device: &Device,
        place: Place,
        longest: Duration,
        has_begun: &Cell<bool>,
    ) -> Result<(), (MatterError, bool)> {
        let to = Address::Udp(place.address);
        let pace = PeerMrpParams::from(place.pace);
        let (answered, is_this) = (Notify::new(), Cell::new(false));
        let prove = async {
            let exchange = Exchange::initiate_plaintext(self.matter.transport(), &self.crypto, to).await?;
            let on_answer = || {
                has_begun.set(true);
                is_this.set(true);
                answered.notify_one();
            };
            let (crypto, node) = (&self.crypto, device.node);
            CaseInitiator::perform_telling(self.matter, exchange, crypto, self.index, node, Some(&pace), on_answer)
                .await
        };
        let mut prove = pin!(prove);
        let done = tokio::select! {
            done = &mut prove => done.map_err(MatterError::from),
            () = answered.notified() => match timeout(patience(place.pace).min(ONCE_BEGUN), prove).await {
                Ok(done) => done.map_err(MatterError::from),
                Err(_) => Err(MatterError::Silent),
            },
            () = sleep(longest) => Err(MatterError::Silent),
        };
        if is_this.get() {
            has_begun.set(false);
        }
        done.map_err(|problem| (problem, is_this.get()))
    }

    /// Does something with a device that takes one conversation, within its time.
    pub async fn within<T>(
        &self,
        device: &Device,
        work: impl AsyncFnOnce(Exchange<'_>) -> Result<T, MatterError>,
    ) -> Result<T, MatterError> {
        let exchange = self.talk(device).await?;
        let (pace, began) = (device.place.borrow().map(|place| place.pace).unwrap_or_default(), Instant::now());
        let result = timeout(answer(pace), work(exchange)).await.unwrap_or(Err(MatterError::Silent));
        match &result {
            // It has said something else meanwhile, so it only missed this, and still knows what they agreed on.
            Err(MatterError::Silent) if device.last_heard.get() >= began => {}
            // It may have been without power, and then it has forgotten what they agreed on. What it has promised to say
            // is gone as well, so whoever follows it doesn't wait for that and begins anew.
            Err(MatterError::Silent) => self.begin_anew(device),
            _ => self.is_there(device),
        }
        result
    }

    /// Has forgotten what was agreed on with a device, as the device has.
    pub fn begin_anew(&self, device: &Device) {
        self.forget_session(device);
        if device.subscription.take().is_some() {
            device.news.notify_one();
        }
    }

    fn is_there(&self, device: &Device) {
        device.last_heard.set(Instant::now());
        device.contact.borrow_mut().heard = Some(SystemTime::now());
    }

    pub async fn read(&self, device: &Device, what: &[Where]) -> Result<Vec<Said>, MatterError> {
        let _turn = device.reads.acquire().await;
        let report = self.within(device, async |exchange| talk::read(exchange, what).await).await?;
        let is_one = matches!(what, [Where { endpoint: Some(_), cluster: Some(_), attribute: Some(_) }]);
        match report.refused.first() {
            Some((_, code)) if is_one => Err(MatterError::Refused(Status { code: *code, detail: None })),
            _ => Ok(report.said),
        }
    }

    async fn write(&self, device: &Device, what: &[(Attribute, Value)]) -> Result<(), MatterError> {
        let _turn = device.order.lock().await;
        self.within(device, async |exchange| talk::write(exchange, what).await).await
    }

    pub async fn command(&self, device: &Device, command: &Command) -> Result<Value, MatterError> {
        let _turn = device.order.lock().await;
        self.within(device, async |exchange| talk::command(exchange, command).await).await
    }

    // What a device says by itself.

    /// Keeps in touch with a device for as long as somebody wants that.
    async fn follow(&self, device: Rc<Device>) {
        let (mut failed, mut has_missed_one) = (0_u32, false);
        while device.is_followed.get() {
            let Some(place) = *device.place.borrow() else {
                if device.goes_on.get() && timeout(UNTIL_IN_NETWORK, device.news.notified()).await.is_ok() {
                    continue;
                }
                device.goes_on.set(false);
                device.is_subscribing.set(false);
                self.contact(&device, |contact| contact.state = State::NotFound);
                device.news.notified().await;
                continue;
            };
            // It doesn't know that there was a restart. So it's connected, and is only asked again for what nobody heard.
            let goes_on = device.goes_on.get();
            self.contact(&device, |contact| {
                // It stays silent for whoever looks until it really answers.
                if contact.state != State::Silent && !goes_on {
                    contact.state = State::Connecting;
                }
            });
            device.is_subscribing.set(true);
            let subscribed = self.begin_in_turn(place.pace.sleeps() && !goes_on, self.subscribe(&device)).await;
            device.is_subscribing.set(false);
            device.goes_on.set(false);
            match subscribed {
                Ok(every) => {
                    failed = 0;
                    self.contact(&device, |contact| {
                        (contact.state, contact.every) = (State::Connected, Some(every));
                        (contact.failed, contact.problem, contact.is_there) = (0, None, None);
                    });
                    self.until_silent(&device, every).await;
                }
                // It has heard the question, so it's there, and only its answer got lost. Or this was the first question
                // after the restart, when all devices speak at once. It was there a moment ago, so it's asked once more, as
                // if it had forgotten everything, before anybody hears that it's gone.
                Err(MatterError::Silent) if goes_on && (device.has_confirmed.get() || !has_missed_one) => {
                    has_missed_one = true;
                    device.goes_on.set(true);
                    device.is_subscribing.set(true);
                    sleep(FIRST_WAIT).await;
                }
                // It turned out to be somewhere else meanwhile, which says nothing about the way there.
                Err(_) if device.place.borrow().is_none_or(|now| now.address != place.address) => failed = 0,
                Err(problem) => {
                    failed += 1;
                    let is_silent = problem == MatterError::Silent;
                    self.contact(&device, |contact| {
                        (contact.state, contact.every) = (State::Silent, None);
                        (contact.failed, contact.problem) = (failed, Some(problem));
                    });
                    if let Some(next) = Self::next_way(&device, place).filter(|next| *next != place) {
                        self.go(&device, Some(next));
                    }
                    let wait = (FIRST_WAIT * 2_u32.saturating_pow(failed - 1)).min(LONGEST_WAIT);
                    // After a power cut, all of them come back at once.
                    let wait = wait.mul_f64(0.8 + 0.4 * f64::from(Random.next_u32()) / f64::from(u32::MAX));
                    let looks = async {
                        // A single failure says little, and the next try is the quickest way to find out.
                        if failed > 1 && is_silent {
                            self.look_for(&device, place).await;
                        }
                    };
                    // One that has just registered again is there now.
                    tokio::select! {
                        _ = async { tokio::join!(sleep(wait), looks) } => {}
                        () = async { sleep(FIRST_WAIT).await; device.news.notified().await } => {}
                    }
                }
            }
        }
    }

    /// Finds out whether a silent device is there at all.
    async fn look_for(&self, device: &Device, place: Place) {
        let Some(reaches) = &self.reaches else { return };
        let sleeps = if place.pace.sleeps() { place.pace.idle.unwrap_or_default() } else { 0 };
        let is_there = reaches(place.address, Duration::from_millis(sleeps.into())).await;
        tracing::debug!(node = device.node, is_there, "A silent device was pinged");
        self.contact(device, |contact| contact.is_there = is_there);
    }

    /// Begins a connection when there are few others. What doesn't sleep comes first: that's quick, and somebody may stand
    /// at a switch and wait for the lamp.
    async fn begin_in_turn<T>(&self, sleeps: bool, connect: impl Future<Output = T>) -> T {
        if sleeps {
            sleep(SLEEPERS_LATER).await;
        }
        let turn = self.begins.acquire().await;
        let mut connect = pin!(connect);
        tokio::select! {
            connected = &mut connect => connected,
            () = sleep(BEGIN_ANYWAY) => {
                drop(turn);
                connect.await
            }
        }
    }

    /// Ends when a device hasn't said anything for longer than it has promised, or when somebody has found out that it has
    /// forgotten the promise. Others may already be connected to it again then, so this forgets nothing of theirs.
    async fn until_silent(&self, device: &Device, every: u16) {
        let pace = device.place.borrow().map(|place| place.pace).unwrap_or_default();
        let longest = Duration::from_secs(every.into()) + patience(pace);
        while device.is_followed.get() && device.subscription.get().is_some() {
            let until = device.last_heard.get() + longest;
            if until <= Instant::now() {
                device.subscription.set(None);
                self.forget_session(device);
                return;
            }
            tokio::select! {
                () = sleep_until(until) => {}
                () = device.news.notified() => if device.subscription.get().is_some() {
                    self.ask_again(device).await;
                },
            }
        }
    }

    /// A device says that it is there now and then, but also after it was without power, as a lamp with a switch on the
    /// wall. Then it has forgotten everything and doesn't answer, and it would take long until somebody notices.
    async fn ask_again(&self, device: &Device) {
        const REVISION: Attribute = Attribute { endpoint: 0, cluster: 0x28, attribute: 0 };
        if device.is_followed.get() && device.last_heard.get().elapsed() > JUST_NOW {
            let _ = self.read(device, &[REVISION.into()]).await;
        }
    }

    /// Asks a device to say everything now, and later what changes. Returns how often it speaks at least, in seconds.
    async fn subscribe(&self, device: &Device) -> Result<u16, MatterError> {
        let pace = device.place.borrow().map(|place| place.pace).unwrap_or_default();
        let every = if pace.sleeps() { SIGN_OF_LIFE_ASLEEP } else { SIGN_OF_LIFE };
        let everything = [AttrPath::default()];
        let all_events = [EventPath { is_urgent: Some(true), ..EventPath::default() }];
        let after = device.last_event.get().map(|number| EventFilter { node: None, event_min: Some(number + 1) });
        let known = device.versions.borrow().known();
        let exchange = self.talk(device).await?;
        let began = Instant::now();
        let subscribe = async {
            let mut report = Report::default();
            let request = exchange.subscribe_with(|request| {
                // One subscription has everything, so the device can forget those from before a restart. It has room for
                // few of them.
                let request = request.keep_subs(false)?.min_int_floor(0)?.max_int_ceil(every)?;
                let request = request.attr_requests_from(&everything)?.event_requests_from(&all_events)?;
                let request = request.event_filters_from(after.as_slice())?.fabric_filtered(false)?;
                if known.is_empty() { request.end() } else { request.dataver_filters_from(&known)?.end() }
            });
            let first = timeout(answer(pace), request).await.map_err(|_| MatterError::Silent)?;
            let mut piece = first.inspect_err(|error| {
                let has_confirmed = error.code() == ErrorCode::RxTimeout;
                tracing::debug!(node = device.node, has_confirmed, "A device hasn't said how it is");
                // When that happens twice, something is wrong with what both sides have agreed on.
                device.has_confirmed.set(has_confirmed && !device.has_confirmed.get());
            })?;
            loop {
                report.add(&piece.response()?)?;
                self.is_there(device);
                match timeout(NEXT_PIECE, piece.complete()).await.map_err(|_| MatterError::Silent)?? {
                    SubscribeOutcome::NextChunk(next) => piece = next,
                    SubscribeOutcome::Established(done) => return Ok((report, done)),
                }
            }
        };
        let done: Result<_, MatterError> = subscribe.await;
        let (report, done) = done.inspect_err(|problem| {
            let has_answered = device.last_heard.get() >= began;
            if !has_answered && (*problem != MatterError::Silent || device.has_ignored.replace(true)) {
                // Maybe it's the question that it can't handle, so the next one is for everything.
                device.versions.take();
            }
            // One that has just said something knows who we are. Proving it again would take long.
            let knows_us = has_answered || device.has_confirmed.get();
            if *problem == MatterError::Silent && !knows_us {
                self.forget_session(device);
            }
        })?;
        device.has_confirmed.set(false);
        device.has_ignored.set(false);
        tracing::debug!(
            node = device.node,
            known = known.len(),
            said = report.versions.len(),
            "A device said how it is"
        );
        device.subscription.set(Some(done.subscription_id));
        self.is_there(device);
        self.pass_on(device, report, true);
        Ok(done.max_int)
    }

    fn pass_on(&self, device: &Device, report: Report, is_all: bool) {
        let node = device.node;
        if is_all || !report.said.is_empty() {
            let versions = {
                let mut all = device.versions.borrow_mut();
                let versions = Arc::make_mut(&mut all);
                if is_all {
                    versions.all_told(&report.versions)
                } else {
                    versions.some_told(&report.versions)
                }
                all.clone()
            };
            self.say(Heard::Said { node, said: report.said, is_all, versions });
        }
        // Some devices repeat what they have said when somebody subscribes again.
        let known = device.last_event.get();
        let mut happened = report.happened;
        happened.retain(|event| known.is_none_or(|known| event.number > known));
        if let Some(last) = happened.iter().map(|event| event.number).max() {
            device.last_event.set(Some(last));
            self.say(Heard::Happened { node, happened });
        }
    }

    // Conversations that devices begin.

    async fn listen(&self) {
        loop {
            let Ok(mut exchange) = Exchange::accept(self.matter.transport()).await else { continue };
            let limit = Duration::from_secs(120);
            let is_fetching = async { Ok(exchange.recv_fetch().await?.meta().proto_id == PROTO_ID_BDX) };
            let answered = match timeout(limit, is_fetching).await {
                // A whole file takes minutes, and has a limit for each piece.
                Ok(Ok(true)) => Ok(self.fetches(exchange).await),
                Ok(Ok(false)) => timeout(limit, self.answer(exchange)).await,
                Ok(Err(error)) => Ok(Err(error)),
                Err(late) => Err(late),
            };
            match answered {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::debug!(%error, "A device said something that led nowhere"),
                Err(_) => tracing::debug!("A device began something and never ended it"),
            }
        }
    }

    async fn answer(&self, mut exchange: Exchange<'_>) -> Result<(), Error> {
        let meta = exchange.recv_fetch().await?.meta();
        match meta.proto_id {
            // A device may be the one that begins.
            PROTO_ID_SECURE_CHANNEL => SecureChannel::new(self.matter, &self.crypto, &()).handle(exchange).await,
            PROTO_ID_INTERACTION_MODEL if meta.proto_opcode == OpCode::ReportData as u8 => self.hear(exchange).await,
            PROTO_ID_INTERACTION_MODEL if meta.proto_opcode == OpCode::InvokeRequest as u8 => {
                self.asked(exchange).await
            }
            PROTO_ID_INTERACTION_MODEL => status(&mut exchange, IMStatusCode::UnsupportedAccess).await,
            _ => Err(ErrorCode::InvalidProto.into()),
        }
    }

    /// The device of this home that talks here, after it has proved who it is.
    pub fn from(&self, exchange: &Exchange<'_>) -> Option<u64> {
        self.matter.with_state(|state| {
            let session = state.sessions.get(exchange.id().session_id())?;
            (session.get_local_fabric_idx() == self.index.get()).then(|| session.get_peer_node_id())?
        })
    }

    /// A device says what has changed, or only that it is still there.
    async fn hear(&self, mut exchange: Exchange<'_>) -> Result<(), Error> {
        let device = self.from(&exchange).and_then(|node| self.devices.borrow().get(&node).cloned());
        let mut report = Report::default();
        loop {
            let (subscription, is_more, is_quiet) = {
                let message = exchange.rx()?;
                let piece = ReportDataResp::from_tlv(&TLVElement::new(message.payload()))?;
                report.add(&piece)?;
                (piece.subscription_id, piece.more_chunks == Some(true), piece.suppress_response == Some(true))
            };
            // The first report can come before the answer that the subscription has begun.
            let is_ours =
                |device: &Rc<Device>| device.is_subscribing.get() || device.subscription.get() == subscription;
            if !device.as_ref().is_some_and(is_ours) {
                return status(&mut exchange, IMStatusCode::InvalidSubscription).await;
            }
            if !is_quiet {
                status(&mut exchange, IMStatusCode::Success).await?;
            }
            if !is_more {
                break;
            }
            exchange.recv_fetch().await?;
        }
        if let Some(device) = device {
            self.is_there(&device);
            self.pass_on(&device, report, false);
        }
        exchange.acknowledge().await
    }
}

/// A conversation in which answers come soon or not at all.
fn answers(exchange: Exchange<'_>) -> Exchange<'_> {
    exchange.answers_within(rs_matter::utils::timers::Duration::from_secs(ANSWERS_WITHIN.as_secs()))
}

async fn status(exchange: &mut Exchange<'_>, code: IMStatusCode) -> Result<(), Error> {
    exchange
        .send_with(|_, to| {
            StatusResp::write(to, code)?;
            Ok(Some(OpCode::StatusResponse.into()))
        })
        .await
}
