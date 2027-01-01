//! Devices that only exist in memory, for tests and for trying things out without a house.
//!
//! They speak real Matter over a [`Network`] in memory, so a controller can't tell the difference. A device is a table of
//! values with what its commands do to them. So one can be made for every type, also from what a real device has said. It
//! can be broken as well, see [`Fault`], or be new and wait to be added, see [`Unboxed`].

mod foreign;
mod unboxed;
mod updates;

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    net::{Ipv4Addr, SocketAddr},
    num::NonZeroU8,
    pin::pin,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

pub use foreign::home_assistant;
<<<<<<< Updated upstream
use futures::FutureExt;
use hub_matter_standard::Standard;
=======
>>>>>>> Stashed changes
use rand_core::Rng;
use rs_matter::{
    Matter,
    crypto::Crypto,
    dm::{
        Access, AsyncHandler, AttrChangeNotifier, Attribute as Has, Cluster, Command as Can, DataModel, DeviceType,
        Endpoint, Event as Tells, HandlerContext, InvokeContext, InvokeReply, MatchContext, Metadata, Node, Quality,
        ReadContext, ReadReply, Reply, WriteContext,
    },
    error::{Error, ErrorCode},
    im::{EventPriority, InteractionModel, InteractionModelState},
    persist::DummyKvBlobStore,
    respond::DefaultResponder,
    tlv::TLVTag,
    transport::{MatterBuffers, network::NoNetwork},
};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, sleep},
};
pub use unboxed::{CODE, Unboxed};
pub use updates::{Updates, firmware};

use crate::{
    Attribute, Datagram, Keys, KeysError, Pace, Place, Random, Reaches, Value, Wire, value,
    wire::{In, Out},
};
use updates::{TAKES, Told};

/// What every cluster has.
const COMMANDS_IT_SENDS: u32 = 0xFFF8;
const COMMANDS_IT_TAKES: u32 = 0xFFF9;
const ATTRIBUTES: u32 = 0xFFFB;
const FEATURES: u32 = 0xFFFC;
const REVISION: u32 = 0xFFFD;

const CONTROLLER: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), 5540);

/// What is wrong with a device.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Fault {
    #[default]
    None,
    /// It has no power, or is out of reach.
    Silent,
    /// It is in the network and answers a ping, but nothing else.
    Stuck,
    /// It hears everything, but nobody hears it.
    Mute,
    /// Each of its messages takes this long, in each direction.
    Slow(Duration),
    /// So many of a hundred messages don't arrive.
    Loses(u8),
    /// Each long message arrives only when it is sent again.
    LosesEachOnce,
    /// A message with more bytes than this never gets to it.
    LosesLong(usize),
    /// After so many more of its long messages, as many as `lost` don't arrive. Then everything works.
    Swallows { after: u32, lost: u32 },
    /// After so many more messages in both directions, nothing arrives for this time. Then everything works.
    Pauses(u32, Duration),
}

struct Line {
    to: mpsc::UnboundedSender<Datagram>,
    way: Arc<Mutex<Way>>,
}

/// How well messages get to a device and back.
#[derive(Default)]
struct Way {
    fault: Fault,
    /// The beginnings of long messages that were sent already, which are the same when they are sent again.
    sent: HashSet<(bool, Vec<u8>)>,
    /// When everything works again.
    until: Option<Instant>,
}

impl Way {
    /// How long a message takes, if it arrives.
    fn takes(&mut self, message: &[u8], is_to_device: bool) -> Option<Duration> {
        match self.fault {
            Fault::Silent | Fault::Stuck => None,
            Fault::Mute if !is_to_device => None,
            Fault::LosesLong(most) if is_to_device && message.len() > most => None,
            Fault::Loses(share) if Random.next_u32() % 100 < share.into() => None,
            Fault::LosesEachOnce if message.len() > 100 && self.sent.insert((is_to_device, message[..8].into())) => {
                None
            }
            Fault::Swallows { after, lost } if !is_to_device && message.len() > 100 && after + lost > 0 => {
                self.fault = Fault::Swallows { after: after.saturating_sub(1), lost: lost - u32::from(after == 0) };
                (after > 0).then_some(Duration::ZERO)
            }
            Fault::Slow(time) => Some(time),
            Fault::Pauses(0, pause) => {
                let is_over = *self.until.get_or_insert_with(|| Instant::now() + pause) <= Instant::now();
                is_over.then_some(Duration::ZERO)
            }
            Fault::Pauses(after, pause) => {
                self.fault = Fault::Pauses(after - 1, pause);
                Some(Duration::ZERO)
            }
            Fault::None
            | Fault::Mute
            | Fault::Loses(_)
            | Fault::LosesEachOnce
            | Fault::LosesLong(_)
            | Fault::Swallows { .. } => Some(Duration::ZERO),
        }
    }
}

/// Carries messages between a controller and pretend devices.
#[derive(Clone)]
pub struct Network {
    lines: Arc<Mutex<HashMap<SocketAddr, Line>>>,
    to_controller: Arc<Mutex<mpsc::UnboundedSender<Datagram>>>,
}

/// Something is wrong with whoever made the device, so there is no use in going on.
fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Brings a message to its goal.
async fn carry(time: Duration, to: impl FnOnce(Datagram), message: Datagram) {
    if !time.is_zero() {
        sleep(time).await;
    }
    to(message);
}

impl Network {
    /// The other end is for the controller. Has to be called inside of Tokio.
    pub fn new() -> (Self, Wire) {
        let nobody = mpsc::unbounded_channel().0;
        let network = Self { lines: Arc::default(), to_controller: Arc::new(Mutex::new(nobody)) };
        let wire = network.connect();
        (network, wire)
    }

    /// For another controller, or for the same one after a restart. The last one hears nothing any more.
    pub fn connect(&self) -> Wire {
        let (to_devices, mut sent) = mpsc::unbounded_channel::<Datagram>();
        let (to_controller, from_devices) = mpsc::unbounded_channel();
        *locked(&self.to_controller) = to_controller;
        let lines = self.lines.clone();
        tokio::spawn(async move {
            while let Some(message) = sent.recv().await {
                let line = locked(&lines).get(&message.address).map(|line| (line.way.clone(), line.to.clone()));
                let Some((way, to)) = line else { continue };
                if let Some(time) = locked(&way).takes(&message.bytes, true) {
                    let bring = move |message| drop(to.send(message));
                    tokio::spawn(carry(time, bring, Datagram { address: CONTROLLER, ..message }));
                }
            }
        });
        let lines = self.lines.clone();
        let reaches: Reaches = Arc::new(move |address, _| {
            let is_there = locked(&lines).get(&address).is_some_and(|line| locked(&line.way).fault != Fault::Silent);
            async move { Some(is_there) }.boxed()
        });
        Wire { to_devices, from_devices, reaches: Some(reaches) }
    }
}

/// The values of a device.
#[derive(Debug, Clone, Default)]
pub struct Values {
    all: BTreeMap<Attribute, Value>,
    changed: Vec<Attribute>,
}

impl Values {
    pub fn get(&self, endpoint: u16, cluster: u32, attribute: u32) -> &Value {
        self.all.get(&Attribute { endpoint, cluster, attribute }).unwrap_or(&Value::Null)
    }

    pub fn set(&mut self, endpoint: u16, cluster: u32, attribute: u32, value: Value) {
        let attribute = Attribute { endpoint, cluster, attribute };
        if self.all.get(&attribute) != Some(&value) {
            self.all.insert(attribute, value);
            self.changed.push(attribute);
        }
    }
}

/// A command that the device has got.
#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub endpoint: u16,
    pub cluster: u32,
    pub command: u32,
    pub fields: Value,
}

/// Does what the command says. It answers with a command of its own or only with “done”, or fails if it can't.
pub type Does = Box<dyn FnMut(&Order, &mut Values) -> Option<Option<(u32, Value)>> + Send>;

/// What a device is made of.
#[derive(Default)]
pub struct Model {
    pub values: Values,
    /// The commands that it takes: endpoint, cluster and command.
    pub commands: Vec<(u16, u32, u32)>,
    pub does: Option<Does>,
    pub pace: Pace,
    /// How long it thinks before it says who made it. A real device takes some time for everything.
    pub thinks: Duration,
    updates: Option<Updates>,
}

impl Model {
    /// With what every device has: who made it, and which parts it has. `types` are its endpoints from 1 with their
    /// device types.
    pub fn new(name: &str, types: &[(u16, u16)]) -> Self {
        let mut model = Self::default();
        let numbers = |numbers: &mut dyn Iterator<Item = u64>| Value::List(numbers.map(Value::Uint).collect());
        let kind =
            |kind: u16| Value::List(vec![Value::Struct(vec![(0, Value::Uint(kind.into())), (1, Value::Uint(1))])]);
        let values = &mut model.values;
        for (endpoint, kind) in [(0, kind(0x16))].into_iter().chain(types.iter().map(|(at, what)| (*at, kind(*what)))) {
            values.set(endpoint, 0x1d, 0, kind);
            let parts = if endpoint == 0 { types } else { &[] };
            values.set(endpoint, 0x1d, 3, numbers(&mut parts.iter().map(|(endpoint, _)| u64::from(*endpoint))));
        }
        for (attribute, text) in [(1, "Pretend"), (3, name), (5, name), (10, "1.0")] {
            values.set(0, 0x28, attribute, text.into());
        }
        for (attribute, number) in [(2, 0xFFF1), (4, 0x8000), (9, 1)] {
            values.set(0, 0x28, attribute, Value::Uint(number));
        }
        model
    }

    /// A plug or lamp that can be switched, as endpoint 1.
    pub fn switched(name: &str, kind: u16) -> Self {
        let mut model = Self::new(name, &[(1, kind)]);
        model.values.set(1, 6, 0, false.into());
        model.commands = vec![(1, 6, 0), (1, 6, 1), (1, 6, 2)];
        model.does = Some(Box::new(|order, values| {
            let is_on = match order.command {
                0 => false,
                1 => true,
                _ => values.get(1, 6, 0) != &Value::Bool(true),
            };
            values.set(order.endpoint, 6, 0, is_on.into());
            Some(None)
        }));
        model
    }

    /// It can turn itself off after some time, and only remembers after how long.
    pub fn counts_down(mut self) -> Self {
        self.values.set(1, 6, 0xFFFC, Value::Uint(1));
        self.values.set(1, 6, 0x4001, Value::Uint(0));
        self.commands.push((1, 6, 0x42));
        let mut before = self.does.take();
        self.does = Some(Box::new(move |order, values| {
            if (order.cluster, order.command) != (6, 0x42) {
                return before.as_mut()?(order, values);
            }
            let only_when_on = order.fields.field(0) == Some(&Value::Uint(1));
            if values.get(1, 6, 0) == &Value::Bool(true) || !only_when_on {
                values.set(1, 6, 0, true.into());
                values.set(1, 6, 0x4001, order.fields.field(1).cloned()?);
            }
            Some(None)
        }));
        self
    }

    /// A lamp that can be dimmed and be warmer or cooler, as endpoint 1. It is on.
    pub fn lamp(name: &str) -> Self {
        let mut model = Self::switched(name, 0x010C);
        for (cluster, attribute, value) in [
            (8, 0, 160),
            (8, 2, 1),
            (8, 3, 254),
            (0x300, 7, 370),
            (0x300, 0x400B, 153),
            (0x300, 0x400C, 500),
            (0x300, 8, 2),
        ] {
            model.values.set(1, cluster, attribute, Value::Uint(value));
        }
        model.values.set(1, 6, 0, true.into());
        model.values.set(1, 0x300, 0xFFFC, Value::Uint(0x10));
        model.commands.extend([(1, 8, 0), (1, 8, 4), (1, 0x300, 10)]);
        let mut switch = model.does.take();
        model.does = Some(Box::new(move |order, values| {
            let field = |number: u8| order.fields.field(number).cloned();
            let is_on = values.get(1, 6, 0) == &Value::Bool(true);
            // These say whether it also counts while the lamp is off.
            let counts = is_on || [2, 3].iter().all(|number| field(*number) == Some(Value::Uint(1)));
            match (order.cluster, order.command) {
                (8, 4) => {
                    values.set(1, 8, 0, field(0)?);
                    values.set(1, 6, 0, true.into());
                }
                (8, _) if counts => values.set(1, 8, 0, field(0)?),
                (0x300, _) if counts => values.set(1, 0x300, 7, field(0)?),
                (6, _) => return switch.as_mut()?(order, values),
                _ => {}
            }
            Some(None)
        }));
        model
    }

    /// It can get new software over Matter.
    pub fn takes_updates(mut self, updates: Updates) -> Self {
        for (attribute, value) in
            [(0, Value::List(Vec::new())), (1, true.into()), (2, Value::Uint(1)), (3, Value::Null)]
        {
            self.values.set(0, TAKES, attribute, value);
        }
        self.commands.push((0, TAKES, 0));
        self.updates = Some(updates);
        self
    }

    /// Adds what every cluster has to say about itself.
    fn complete(&mut self) {
        let mut clusters: BTreeMap<(u16, u32), Vec<u64>> = BTreeMap::new();
        for attribute in self.values.all.keys() {
            clusters.entry((attribute.endpoint, attribute.cluster)).or_default().push(attribute.attribute.into());
        }
        let mut servers: BTreeMap<u16, Vec<Value>> = BTreeMap::new();
        for ((endpoint, cluster), attributes) in clusters {
            servers.entry(endpoint).or_default().push(Value::Uint(cluster.into()));
            let mut add = |attribute, value| {
                self.values.all.entry(Attribute { endpoint, cluster, attribute }).or_insert(value);
            };
            let takes = self.commands.iter().filter(|(at, what, _)| (*at, *what) == (endpoint, cluster));
            add(COMMANDS_IT_TAKES, Value::List(takes.map(|(_, _, command)| Value::Uint((*command).into())).collect()));
            add(COMMANDS_IT_SENDS, Value::List(Vec::new()));
            let global = [COMMANDS_IT_SENDS, COMMANDS_IT_TAKES, ATTRIBUTES, FEATURES, REVISION].map(u64::from);
            let all = attributes.into_iter().filter(|one| !global.contains(one)).chain(global);
            add(ATTRIBUTES, Value::List(all.map(Value::Uint).collect()));
            add(FEATURES, Value::Uint(0));
            add(REVISION, Value::Uint(1));
        }
        for (endpoint, servers) in servers {
            let attribute = Attribute { endpoint, cluster: 0x1d, attribute: 1 };
            self.values.all.entry(attribute).or_insert(Value::List(servers));
        }
        self.values.changed.clear();
    }
}

enum Change {
    Set(Attribute, Value),
    Happen { endpoint: u16, cluster: u32, event: u32, fields: Value },
}

/// A device that only exists in memory. It is gone when this is dropped.
#[must_use]
pub struct Pretend {
    pub node: u64,
    pub place: Place,
    way: Arc<Mutex<Way>>,
    changes: mpsc::UnboundedSender<Change>,
}

impl Pretend {
    /// Puts a device into the network that belongs to this home already.
    pub fn start(network: &Network, keys: &Keys, node: u64, model: Model) -> Result<Self, KeysError> {
        let number = u32::try_from(node).unwrap_or(node as u32);
        let keys = keys.clone();
        let live = move |model: Model, out: Out, from, changes| async move {
            let matter = crate::matter();
            keys.enter_as(&matter, node).map_err(|_| ErrorCode::InvalidData)?;
            let parts = parts(&model);
            let clusters = clusters(&parts);
            let endpoints = endpoints(&clusters);
            let device = Device::new(&matter, &endpoints, model, changes);
            serve(&matter, &device, out, In::new(from, Rc::default())).await
        };
        Self::begin(network, node, number, model, live)
    }

    /// Runs a device on a thread of its own, at an address that goes with the number.
    fn begin<F: Future<Output = Result<(), Error>>>(
        network: &Network,
        node: u64,
        number: u32,
        mut model: Model,
        live: impl FnOnce(Model, Out, mpsc::UnboundedReceiver<Datagram>, mpsc::UnboundedReceiver<Change>) -> F
        + Send
        + 'static,
    ) -> Result<Self, KeysError> {
        model.complete();
        let address = SocketAddr::from((Ipv4Addr::from((10 << 24) + 1000 + number), 5540));
        let place = Place { address, pace: model.pace };
        let way = Arc::new(Mutex::new(Way::default()));
        let (to, from) = mpsc::unbounded_channel();
        locked(&network.lines).insert(address, Line { to, way: way.clone() });
        let (changes, changed) = mpsc::unbounded_channel();
        let (to_controller, back) = (network.to_controller.clone(), way.clone());
        std::thread::Builder::new()
            .name(format!("pretend {number}"))
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build();
                let Ok(runtime) = runtime else { return };
                let (to_devices, mut sent) = mpsc::unbounded_channel::<Datagram>();
                let local = tokio::task::LocalSet::new();
                local.spawn_local(async move {
                    while let Some(message) = sent.recv().await {
                        if let Some(time) = locked(&back).takes(&message.bytes, false) {
                            let (message, to) = (Datagram { address, ..message }, to_controller.clone());
                            let bring = move |message| drop(locked(&to).send(message));
                            tokio::task::spawn_local(carry(time, bring, message));
                        }
                    }
                });
                // Nobody listens over Bluetooth unless the device is new, and then it has a radio of its own.
                let out = Out { to_devices, to_radio: mpsc::unbounded_channel().0 };
                if let Err(error) = local.block_on(&runtime, live(model, out, from, changed)) {
                    tracing::warn!(%error, number, "A pretend device has ended");
                }
            })
            .map_err(|error| KeysError::Refused(error.to_string()))?;
        Ok(Self { node, place, way, changes })
    }

    /// Breaks the device, or repairs it.
    pub fn fault(&self, fault: Fault) {
        locked(&self.way).fault = fault;
    }

    /// Changes a value, as if somebody had pressed a button on the device.
    pub fn set(&self, endpoint: u16, cluster: u32, attribute: u32, value: Value) {
        let _ = self.changes.send(Change::Set(Attribute { endpoint, cluster, attribute }, value));
    }

    pub fn happen(&self, endpoint: u16, cluster: u32, event: u32, fields: Value) {
        let _ = self.changes.send(Change::Happen { endpoint, cluster, event, fields });
    }
}

/// What a cluster has, can do and tells.
type Parts = (Vec<Has>, Vec<Can>, Vec<Tells>);

/// What each part of a device can do. Its description borrows from this.
fn parts(model: &Model) -> BTreeMap<u16, BTreeMap<u32, Parts>> {
    let mut parts: BTreeMap<u16, BTreeMap<u32, Parts>> = BTreeMap::new();
    for (attribute, value) in &model.values.all {
        let cluster = parts.entry(attribute.endpoint).or_default().entry(attribute.cluster).or_default();
        let quality = if matches!(value, Value::List(_)) { Quality::A } else { Quality::NONE };
        cluster.0.push(Has::new(attribute.attribute, Access::RWVM, quality));
        if cluster.2.is_empty() {
            cluster.2.extend((0..16).map(|event| Tells::new(event, Access::RV)));
        }
    }
    for (endpoint, cluster, command) in &model.commands {
        let cluster = parts.entry(*endpoint).or_default().entry(*cluster).or_default();
        cluster.1.push(Can::new(*command, None, Access::WO));
    }
    parts
}

fn clusters(parts: &BTreeMap<u16, BTreeMap<u32, Parts>>) -> Vec<(u16, Vec<Cluster<'_>>)> {
    parts.iter().map(|(endpoint, clusters)| (*endpoint, clusters_of(clusters))).collect()
}

fn clusters_of(clusters: &BTreeMap<u32, Parts>) -> Vec<Cluster<'_>> {
    let clusters = clusters.iter().map(|(id, (has, can, tells))| {
        Cluster::new(*id, 1, 0, has, can, tells, |_, _, _| true, |_, _, _| true, |_, _, _| true)
    });
    clusters.collect()
}

fn endpoints<'a>(clusters: &'a [(u16, Vec<Cluster<'a>>)]) -> Vec<Endpoint<'a>> {
    const TYPES: &[DeviceType] = &[DeviceType { dtype: 0x16, drev: 1 }];
    clusters.iter().map(|(endpoint, clusters)| Endpoint::new(*endpoint, TYPES, clusters)).collect()
}

/// Lives until nobody needs the device any more.
async fn serve(matter: &Matter<'_>, model: impl DataModel, out: Out, from: In) -> Result<(), Error> {
    let crypto = crate::crypto();
    let buffers = Box::new(MatterBuffers::<10>::new());
    let state = Box::new(InteractionModelState::<16>::new());
    let store = matter.kv(DummyKvBlobStore);
    let talks = InteractionModel::new(matter, &crypto, &*buffers, model, &store, &state);
    let responder = DefaultResponder::new(&talks);
    let mut transport = pin!(matter.run(&crypto, out, from, NoNetwork));
    let mut answers = pin!(responder.run::<4, 4>());
    let mut background = pin!(talks.run());
    tokio::select! {
        ended = &mut transport => ended,
        ended = &mut answers => ended,
        ended = &mut background => ended,
    }
}

struct Device<'a, 'm> {
    matter: &'a Matter<'m>,
    endpoints: &'a [Endpoint<'a>],
    model: RefCell<Model>,
    /// One for each cluster, which changes whenever a value in it does.
    versions: RefCell<HashMap<(u16, u32), u32>>,
    changes: tokio::sync::Mutex<mpsc::UnboundedReceiver<Change>>,
    told: watch::Sender<Option<Told>>,
}

impl<'a, 'm> Device<'a, 'm> {
    fn new(
        matter: &'a Matter<'m>,
        endpoints: &'a [Endpoint<'a>],
        model: Model,
        changes: mpsc::UnboundedReceiver<Change>,
    ) -> Self {
        let (changes, told) = (tokio::sync::Mutex::new(changes), watch::Sender::new(None));
        Self { matter, endpoints, model: RefCell::new(model), versions: RefCell::default(), changes, told }
    }

    /// Takes new software whenever somebody has some.
    async fn update(&self, crypto: &impl Crypto, to: &impl AttrChangeNotifier) {
        let mut heard = self.told.subscribe();
        while heard.changed().await.is_ok() {
            let told = *heard.borrow_and_update();
            let (updates, now) = {
                let model = self.model.borrow();
                (model.updates, model.values.clone())
            };
            let Some(told) = told.filter(|_| updates != Some(Updates::Ignores)) else { continue };
            match updates::fetch(self.matter, crypto, told, &now).await {
                Ok(Some((version, name))) => {
                    // It starts again, and has forgotten whom it talked with.
                    self.matter.with_state(|state| state.sessions.remove_case_for_peer(told.home, told.node));
                    if updates == Some(Updates::Installs) {
                        let values = &mut self.model.borrow_mut().values;
                        values.set(0, 0x28, 9, Value::Uint(version.into()));
                        values.set(0, 0x28, 10, Value::Text(name));
                    }
                    self.tell(to);
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "A pretend device couldn't get its new software"),
            }
        }
    }

    fn version(&self, endpoint: u16, cluster: u32) -> u32 {
        *self.versions.borrow_mut().entry((endpoint, cluster)).or_insert_with(|| Random.next_u32())
    }

    fn is_changed(&self, endpoint: u16, cluster: u32) {
        let next = self.version(endpoint, cluster).wrapping_add(1);
        self.versions.borrow_mut().insert((endpoint, cluster), next);
    }

    /// Tells everybody who has subscribed what has changed.
    fn tell(&self, to: &impl AttrChangeNotifier) {
        let mut changed = std::mem::take(&mut self.model.borrow_mut().values.changed);
        changed.retain(|at| {
            let known = Standard::get().cluster(at.cluster).and_then(|cluster| cluster.attribute(at.attribute));
            !known.is_some_and(|known| known.is_silent)
        });
        for Attribute { endpoint, cluster, .. } in &changed {
            self.is_changed(*endpoint, *cluster);
        }
        for Attribute { endpoint, cluster, attribute } in changed {
            to.notify_attr_changed(endpoint, cluster, attribute);
        }
    }
}

impl Metadata for Device<'_, '_> {
    fn access<F, R>(&self, look: F) -> R
    where
        F: FnOnce(&Node<'_>) -> R,
    {
        look(&Node::new(self.endpoints))
    }
}

impl AsyncHandler for Device<'_, '_> {
    async fn read(&self, ctx: impl ReadContext, reply: impl ReadReply) -> Result<(), Error> {
        let attribute = ctx.attr();
        if (attribute.cluster_id, attribute.attr_id) == (0x28, 1) {
            let thinks = self.model.borrow().thinks;
            sleep(thinks).await;
        }
        let version = self.version(attribute.endpoint_id, attribute.cluster_id);
        let Some(mut reply) = reply.with_dataver(version)? else { return Ok(()) };
        let model = self.model.borrow();
        let whole = model.values.get(attribute.endpoint_id, attribute.cluster_id, attribute.attr_id);
        let empty = Value::List(Vec::new());
        // A list that is too long for one message is asked for item by item, after an empty one.
        let value = match (attribute.list_index.clone().map(|index| index.into_option()), whole) {
            (None, whole) => whole,
            (Some(None), _) => &empty,
            (Some(Some(index)), Value::List(items)) => {
                items.get(usize::from(index)).ok_or(ErrorCode::ConstraintError)?
            }
            _ => return Err(ErrorCode::ConstraintError.into()),
        };
        let tag = reply.tag().clone();
        value::write(value, &tag, &mut reply.writer())?;
        reply.complete()
    }

    async fn write(&self, ctx: impl WriteContext) -> Result<(), Error> {
        let attribute = ctx.attr();
        let value = value::read(ctx.data())?;
        let (endpoint, cluster, attribute) = (attribute.endpoint_id, attribute.cluster_id, attribute.attr_id);
        self.model.borrow_mut().values.set(endpoint, cluster, attribute, value);
        self.tell(&ctx);
        Ok(())
    }

    async fn invoke(&self, ctx: impl InvokeContext, reply: impl InvokeReply) -> Result<(), Error> {
        let command = ctx.cmd();
        let fields = value::read(ctx.data())?;
        if (command.cluster_id, command.cmd_id) == (TAKES, 0) {
            let number = |field| match fields.field(field) {
                Some(Value::Uint(number)) => Some(*number),
                _ => None,
            };
            let home = NonZeroU8::new(command.fab_idx).ok_or(ErrorCode::Invalid)?;
            let (node, endpoint) = (number(0).zip(number(4))).ok_or(ErrorCode::InvalidData)?;
            self.told.send_replace(Some(Told { home, node, endpoint: endpoint as u16 }));
            return Ok(());
        }
        let order =
            Order { endpoint: command.endpoint_id, cluster: command.cluster_id, command: command.cmd_id, fields };
        let answer = {
            let model = &mut *self.model.borrow_mut();
            model.does.as_mut().and_then(|does| does(&order, &mut model.values)).ok_or(ErrorCode::ConstraintError)?
        };
        if let Some((command, fields)) = answer {
            let mut reply = reply.with_command(command)?;
            let tag = reply.tag().clone();
            value::write(&fields, &tag, &mut reply.writer())?;
            reply.complete()?;
        }
        self.tell(&ctx);
        Ok(())
    }

    fn bump_dataver(&self, ctx: impl MatchContext) {
        if let (Some(endpoint), Some(cluster)) = (ctx.endpt(), ctx.cluster()) {
            self.is_changed(endpoint, cluster);
        }
    }

    async fn run(&self, ctx: impl HandlerContext) -> Result<(), Error> {
        let mut changes = self.changes.lock().await;
        let crypto = ctx.crypto();
        let mut update = pin!(self.update(&crypto, &ctx));
        loop {
            let change = tokio::select! {
                change = changes.recv() => change,
                () = &mut update => None,
            };
            // Whoever made this device doesn't need it any more.
            let Some(change) = change else { return Ok(()) };
            match change {
                Change::Set(Attribute { endpoint, cluster, attribute }, value) => {
                    self.model.borrow_mut().values.set(endpoint, cluster, attribute, value);
                    self.tell(&ctx);
                }
                Change::Happen { endpoint, cluster, event, fields } => {
                    ctx.emit_event(endpoint, cluster, event, EventPriority::Info, |mut to| {
                        value::write(&fields, &TLVTag::Context(7), &mut to)
                    })?;
                }
            }
        }
    }
}
