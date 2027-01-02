//! The hub as a device of its own, so that other apps can use what is in it. Matter calls that a bridge: each device that the
//! hub shows to them is a part of it.
//!
//! It is the other way around from the rest of this crate. Here an app adds the hub to its home, with a code that the hub
//! shows for a few minutes ([`Bridge::invite`]). What a device is like comes from the hub, see [`Bridged`]. What somebody wants
//! from one in an app goes to the hub as a [`Wish`], and how it went shows in what the device is like afterwards.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    num::NonZeroU8,
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use rand_core::TryRng;
use rs_matter::{
    Matter,
    dm::{
        AsyncHandler, AttrChangeNotifier, Endpoint, HandlerContext, InvokeContext, InvokeReply, MatchContext, Metadata,
        Node, ReadContext, ReadReply, WriteContext,
        clusters::basic_info::BasicInfoConfig,
        devices::test::{TEST_DEV_ATT, TEST_DEV_DET},
        endpoints::EthSysHandlerBuilder,
    },
    error::{Error, ErrorCode},
    pairing::{
        BasicCommData, DiscoveryCapabilities,
        qr::{CommFlowType, QrPayload, no_optional_data},
    },
    persist::KvBlobStore,
    root_endpoint,
    transport::network::{
        MatterLocalService, MatterRemoteService,
        mdns::{DottedName, MdnsRemoteService},
    },
};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use zeroize::Zeroize;

use crate::{
    Attribute, Invitation, KeysError, Random, Value, Wire,
    invite::{OPEN_FOR, new_code},
    keys::VENDOR,
    name_of,
    radio::Radio,
    table::{Revisions, Values, clusters, endpoints, parts, serve},
    value,
    wire::{In, Out},
};

/// The number of the product, as long as the hub has none of its own. Apps say that they don't know who made it.
const PRODUCT: u16 = 0x8000;
/// What Matter calls a device that stands for others.
const AGGREGATOR: (u16, u16) = (0x0E, 2);
/// What it calls each of those.
const BEHIND: (u16, u16) = (0x13, 3);
/// The part of the hub that the devices belong to. Theirs begin behind it.
const ALL: u16 = 1;
pub const FIRST: u16 = 2;

const DESCRIPTOR: u32 = 0x1D;
const TYPES: u32 = 0;
const PARTS: u32 = 3;

/// What the hub says about itself to other apps.
#[derive(Debug, Clone)]
pub struct About {
    /// What people call it there, at first.
    pub name: String,
    pub maker: String,
    pub version: String,
    /// The same for as long as it is the same hub.
    pub serial: String,
}

/// What a bridge has to remember: its code, and who may use it. Whoever has this can take its place, so it belongs in a
/// safe.
#[derive(Clone, Serialize, Deserialize)]
pub struct Kept {
    passcode: u32,
    mark: u16,
    blobs: BTreeMap<u16, Vec<u8>>,
}

impl Default for Kept {
    /// For one that nobody has added yet.
    fn default() -> Self {
        let (passcode, mark) = new_code();
        Self { passcode, mark, blobs: BTreeMap::new() }
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.passcode.zeroize();
        self.blobs.values_mut().for_each(Zeroize::zeroize);
    }
}

impl std::fmt::Debug for Kept {
    /// Without any key, so that none ends up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kept").finish_non_exhaustive()
    }
}

impl Kept {
    fn code(&self) -> BasicCommData {
        BasicCommData { password: self.passcode.to_le_bytes().into(), discriminator: self.mark }
    }
}

/// A device that other apps may use.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bridged {
    /// Its number in the bridge, from [`FIRST`]. It has to stay the same: an app knows the device by it, and with it the name
    /// and the room that somebody chose there.
    pub endpoint: u16,
    /// What it is, in numbers of Matter, and how new each of these types is there. That it's behind a bridge is added here.
    pub types: Vec<(u16, u16)>,
    /// Its values: cluster, attribute and value.
    pub values: Vec<(u32, u32, Value)>,
    /// The commands that it takes: cluster and command.
    pub commands: Vec<(u32, u32)>,
    /// The values that somebody else may change: cluster and attribute.
    pub settings: Vec<(u32, u32)>,
}

/// What somebody wants from a device in an app. The app only hears that the hub has got it.
#[derive(Debug, Clone, PartialEq)]
pub struct Wish {
    /// See [`App::number`].
    pub app: u8,
    pub endpoint: u16,
    pub cluster: u32,
    pub wants: Wants,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Wants {
    Command(u32, Value),
    Setting(u32, Value),
}

/// An app, or rather the home in it, that has added the hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub number: u8,
    /// The number of its maker.
    pub vendor: u16,
    /// What somebody calls their home there, if the app says so.
    pub label: String,
}

/// What others in the network have to hear of to find the hub, as in DNS-SD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    /// Such as `_matter._tcp`.
    pub kind: String,
    pub subtypes: Vec<String>,
    pub details: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Now {
    pub apps: Vec<App>,
    pub services: Vec<Service>,
    /// An app can add the hub now.
    pub is_open: bool,
}

/// Says where the device with this [name](crate::name_of) is. After a restart, the hub tells an app again what changes, and
/// has to find it first.
pub type Finds = Box<dyn Fn(String) -> BoxFuture<'static, Option<SocketAddr>> + Send>;

enum Tell {
    Devices(Vec<Bridged>),
    Refused(u16),
    Invite,
    Close,
    Remove(NonZeroU8),
}

/// The hub as a device. It is gone for other apps when this is dropped, until it is there again.
#[derive(Debug)]
pub struct Bridge {
    tells: mpsc::UnboundedSender<Tell>,
    now: watch::Receiver<Now>,
    code: Invitation,
}

impl Bridge {
    /// `port` is where `wire` hears what comes. `keep` gets what has to be remembered whenever that changes.
    pub fn start(
        about: About,
        kept: Kept,
        keep: impl Fn(&Kept) + Send + 'static,
        port: u16,
        wire: Wire,
        finds: Finds,
        wishes: mpsc::UnboundedSender<Wish>,
    ) -> Result<Self, KeysError> {
        let code = invitation(&kept).map_err(|error| KeysError::Refused(error.to_string()))?;
        let ((tells, told), (says, now)) = (mpsc::unbounded_channel(), watch::channel(Now::default()));
        let run = move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_time().build() else { return };
            let store = Keeps { kept, keep };
            let local = tokio::task::LocalSet::new();
            if let Err(error) = local.block_on(&runtime, live(&about, store, port, wire, finds, wishes, told, says)) {
                tracing::warn!(%error, "Other apps can't use the hub any more");
            }
        };
        std::thread::Builder::new()
            .name("bridge".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(run)
            .map_err(|error| KeysError::Refused(error.to_string()))?;
        Ok(Self { tells, now, code })
    }

    /// All devices that other apps may use, as they are now. Those that aren't in it are gone there.
    pub fn show(&self, devices: Vec<Bridged>) {
        let _ = self.tells.send(Tell::Devices(devices));
    }

    /// What somebody wanted from this device doesn't happen, so the apps hear once more how it is.
    pub fn refuse(&self, endpoint: u16) {
        let _ = self.tells.send(Tell::Refused(endpoint));
    }

    /// Lets an app add the hub for a while, with this code.
    pub fn invite(&self) -> Invitation {
        let _ = self.tells.send(Tell::Invite);
        self.code.clone()
    }

    pub fn close(&self) {
        let _ = self.tells.send(Tell::Close);
    }

    /// This app can't use the hub any more.
    pub fn remove(&self, app: u8) {
        if let Some(number) = NonZeroU8::new(app) {
            let _ = self.tells.send(Tell::Remove(number));
        }
    }

    pub fn now(&self) -> watch::Receiver<Now> {
        self.now.clone()
    }
}

fn invitation(kept: &Kept) -> Result<Invitation, Error> {
    let digits = kept.code().compute_pretty_pairing_code().to_string();
    let way = DiscoveryCapabilities::IP;
    let payload = QrPayload::new(way, CommFlowType::Standard, kept.code(), VENDOR, PRODUCT, "", no_optional_data);
    let qr = payload.emit_chars().collect::<Result<String, _>>()?;
    Ok(Invitation { qr, digits, lasts: OPEN_FOR })
}

struct Keeps<F> {
    kept: Kept,
    keep: F,
}

impl<F: Fn(&Kept)> KvBlobStore for Keeps<F> {
    fn load<'a>(&mut self, key: u16, buffer: &'a mut [u8]) -> Result<Option<&'a [u8]>, Error> {
        let Some(blob) = self.kept.blobs.get(&key) else { return Ok(None) };
        let space = buffer.get_mut(..blob.len()).ok_or(ErrorCode::NoSpace)?;
        space.copy_from_slice(blob);
        Ok(Some(space))
    }

    fn store(&mut self, key: u16, data: &[u8], _: &mut [u8]) -> Result<(), Error> {
        if self.kept.blobs.get(&key).is_none_or(|known| known != data) {
            self.kept.blobs.insert(key, data.to_vec());
            (self.keep)(&self.kept);
        }
        Ok(())
    }

    fn remove(&mut self, key: u16, _: &mut [u8]) -> Result<(), Error> {
        if self.kept.blobs.remove(&key).is_some() {
            (self.keep)(&self.kept);
        }
        Ok(())
    }
}

/// Until nobody needs the bridge any more.
async fn live(
    about: &About,
    store: Keeps<impl Fn(&Kept)>,
    port: u16,
    wire: Wire,
    finds: Finds,
    wishes: mpsc::UnboundedSender<Wish>,
    told: mpsc::UnboundedReceiver<Tell>,
    says: watch::Sender<Now>,
) -> Result<(), Error> {
    let itself = BasicInfoConfig {
        vendor_name: &about.maker,
        vid: VENDOR,
        product_name: &about.name,
        pid: PRODUCT,
        sw_ver_str: &about.version,
        serial_no: &about.serial,
        unique_id: &about.serial,
        device_name: &about.name,
        device_type: Some(AGGREGATOR.0),
        ..TEST_DEV_DET
    };
    let matter = Box::new(Matter::new(&itself, store.kept.code().into(), &TEST_DEV_ATT, port));
    let Ok(number) = Random.try_next_u32();
    matter.with_state(|state| state.sessions.count_from(number as u16));
    let store = matter.kv(store);
    matter.startup(&store)?;

    let hub = Hub::new(&matter, wishes, told);
    let handler = EthSysHandlerBuilder::new().build(&matter, Random).chain(|endpoint, _| endpoint != 0, &hub);
    let Wire { to_devices, from_devices, .. } = wire;
    // Nobody adds it over Bluetooth: it is in the network already.
    let (radio, to_radio) = Radio::new();
    let (out, from) = (Out { to_devices, to_radio }, In::new(from_devices, radio.pieces.clone()));
    let tells = async {
        loop {
            says.send_if_modified(|before| {
                let now = now(&matter);
                let is_new = *before != now;
                *before = now;
                is_new
            });
            matter.transport().wait_mdns().await;
        }
    };
    tokio::select! {
        ended = serve(&matter, (Whole(&hub), handler), &store, out, from) => ended,
        () = tells => Ok(()),
        () = find(&matter, finds) => Ok(()),
    }
}

/// Finds the apps that the hub wants to tell something.
async fn find(matter: &Matter<'_>, finds: Finds) {
    let transport = matter.transport();
    let asked = transport.mdns_responder();
    loop {
        let MatterRemoteService::Operational { compressed_fabric_id, node_id } = asked.wait_resolve_request().await else {
            continue;
        };
        let name = name_of(node_id, compressed_fabric_id);
        let Some(address) = finds(name.clone()).await else { continue };
        let found = MdnsRemoteService {
            instance_name: DottedName(&format!("{name}._matter._tcp.local")),
            port: Some(address.port()),
            addrs: [address.ip()].into_iter(),
            txt: [].into_iter(),
            scope_id: if let SocketAddr::V6(six) = address { six.scope_id() } else { 0 },
        };
        transport.try_deposit_mdns_resolve(&found, &[]);
    }
}

fn now(matter: &Matter<'_>) -> Now {
    let apps = matter.with_state(|state| {
        let apps = state.fabrics.iter().map(|home| App {
            number: home.fab_idx().get(),
            vendor: home.vendor_id(),
            label: home.label().to_owned(),
        });
        apps.collect()
    });
    let mut all = Vec::new();
    // Describing one needs what this has borrowed meanwhile, so that comes afterwards.
    let services = matter.mdns_services(|one| {
        all.push(one);
        Ok(())
    });
    if let Err(error) = services {
        tracing::warn!(%error, "Other apps may not find the hub");
    }
    let is_open = all.iter().any(|one| matches!(one, MatterLocalService::Commissionable { .. }));
    let services = all.iter().filter_map(|one| service(matter, one).ok()).collect();
    Now { apps, services, is_open }
}

fn service(matter: &Matter<'_>, one: &MatterLocalService) -> Result<Service, Error> {
    let mut buffer = [0; 1024];
    let (one, _) = one.service(matter, &mut buffer)?;
    Ok(Service {
        name: one.name.to_owned(),
        kind: one.service_protocol.to_owned(),
        subtypes: one.service_subtypes.map(str::to_owned).collect(),
        details: one.txt_kvs.map(|(name, value)| (name.to_owned(), value.to_owned())).collect(),
    })
}

/// What the hub shows, as Matter sees it.
struct Hub<'a, 'm> {
    matter: &'a Matter<'m>,
    table: RefCell<Table>,
    hopes: RefCell<BTreeMap<Attribute, Hope>>,
    revisions: Revisions,
    wishes: mpsc::UnboundedSender<Wish>,
    told: tokio::sync::Mutex<mpsc::UnboundedReceiver<Tell>>,
}

/// An app has just set this. It would jump back there if the app heard the old value once more, which the device still has
/// for a moment.
struct Hope {
    before: Value,
    wanted: Value,
    until: Instant,
}

/// So long a device may take for it.
const HOPES: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Table {
    values: Values,
    commands: Vec<(u16, u32, u32)>,
    settings: BTreeSet<Attribute>,
}

impl Table {
    fn of(devices: Vec<Bridged>) -> Self {
        let mut table = Self::default();
        let numbers = |numbers: &mut dyn Iterator<Item = u64>| Value::List(numbers.map(Value::Uint).collect());
        let kinds = |kinds: &[(u16, u16)]| {
            let kinds = kinds.iter().map(|(kind, revision)| [(0, *kind), (1, *revision)]);
            let fields = |fields: [(u8, u16); 2]| Value::Struct(fields.map(|(at, one)| (at, Value::Uint(one.into()))).into());
            Value::List(kinds.map(fields).collect())
        };
        let values = &mut table.values;
        values.set(ALL, DESCRIPTOR, TYPES, kinds(&[AGGREGATOR]));
        values.set(ALL, DESCRIPTOR, PARTS, numbers(&mut devices.iter().map(|one| one.endpoint.into())));
        for Bridged { endpoint, mut types, values: own, commands, settings } in devices {
            types.push(BEHIND);
            values.set(endpoint, DESCRIPTOR, TYPES, kinds(&types));
            values.set(endpoint, DESCRIPTOR, PARTS, Value::List(Vec::new()));
            for (cluster, attribute, value) in own {
                values.set(endpoint, cluster, attribute, value);
            }
            table.commands.extend(commands.into_iter().map(|(cluster, command)| (endpoint, cluster, command)));
            let setting = |(cluster, attribute)| Attribute { endpoint, cluster, attribute };
            table.settings.extend(settings.into_iter().map(setting));
        }
        values.complete(&table.commands);
        table
    }
}

impl<'a, 'm> Hub<'a, 'm> {
    fn new(matter: &'a Matter<'m>, wishes: mpsc::UnboundedSender<Wish>, told: mpsc::UnboundedReceiver<Tell>) -> Self {
        let table = RefCell::new(Table::of(Vec::new()));
        let (hopes, revisions) = (RefCell::default(), Revisions::default());
        Self { matter, table, hopes, revisions, wishes, told: tokio::sync::Mutex::new(told) }
    }

    fn show(&self, devices: Vec<Bridged>, to: &impl AttrChangeNotifier) {
        let mut new = Table::of(devices);
        self.hopes.borrow_mut().retain(|at, hope| {
            let waits = new.values.get(at.endpoint, at.cluster, at.attribute) == &hope.before && Instant::now() < hope.until;
            if waits {
                new.values.set(at.endpoint, at.cluster, at.attribute, hope.wanted.clone());
            }
            waits
        });
        let before = std::mem::replace(&mut *self.table.borrow_mut(), new);
        let changed = self.table.borrow().values.different_from(&before.values);
        // The root says which parts there are, too, and finds that out itself.
        let has_others = changed.contains(&Attribute { endpoint: ALL, cluster: DESCRIPTOR, attribute: PARTS });
        self.revisions.tell(changed, to);
        if has_others {
            to.notify_attr_changed(0, DESCRIPTOR, PARTS);
        }
    }
}

impl Hub<'_, '_> {
    /// An app reads back at once what it has written.
    fn hope(&self, at: Attribute, wanted: Value) {
        let values = &mut self.table.borrow_mut().values;
        let before = values.get(at.endpoint, at.cluster, at.attribute).clone();
        values.set(at.endpoint, at.cluster, at.attribute, wanted.clone());
        let mut hopes = self.hopes.borrow_mut();
        // Several in a row, as from a slider, all wait for the first change.
        let before = hopes.remove(&at).map_or(before, |hope| hope.before);
        hopes.insert(at, Hope { before, wanted, until: Instant::now() + HOPES });
    }

    fn refuse(&self, endpoint: u16, to: &impl AttrChangeNotifier) {
        let values = &mut self.table.borrow_mut().values;
        self.hopes.borrow_mut().retain(|at, hope| {
            if at.endpoint == endpoint {
                values.set(endpoint, at.cluster, at.attribute, hope.before.clone());
            }
            at.endpoint != endpoint
        });
        self.revisions.tell(values.at(endpoint), to);
    }
}

/// The hub with everything that it shows.
struct Whole<'a, 'b, 'm>(&'a Hub<'b, 'm>);

impl Metadata for Whole<'_, '_, '_> {
    fn access<F, R>(&self, look: F) -> R
    where
        F: FnOnce(&Node<'_>) -> R,
    {
        const ROOT: Endpoint<'static> = root_endpoint!(eth);
        let table = self.0.table.borrow();
        let parts = parts(&table.values, &table.commands, |attribute| table.settings.contains(attribute));
        let clusters = clusters(&parts);
        let mut endpoints = endpoints(&clusters);
        endpoints.insert(0, ROOT);
        look(&Node::new(&endpoints))
    }
}

impl AsyncHandler for Hub<'_, '_> {
    async fn read(&self, ctx: impl ReadContext, reply: impl ReadReply) -> Result<(), Error> {
        self.revisions.answer(&self.table.borrow().values, ctx.attr(), reply)
    }

    /// The hub decides what becomes of it, and says so with [`Bridge::show`].
    async fn write(&self, ctx: impl WriteContext) -> Result<(), Error> {
        let at = ctx.attr();
        let (endpoint, cluster, attribute) = (at.endpoint_id, at.cluster_id, at.attr_id);
        let value = value::read(ctx.data())?;
        self.hope(Attribute { endpoint, cluster, attribute }, value.clone());
        let wish = Wish { app: at.fab_idx, endpoint, cluster, wants: Wants::Setting(attribute, value) };
        self.wishes.send(wish).map_err(|_| ErrorCode::Busy.into())
    }

    async fn invoke(&self, ctx: impl InvokeContext, _: impl InvokeReply) -> Result<(), Error> {
        let at = ctx.cmd();
        let wants = Wants::Command(at.cmd_id, value::read(ctx.data())?);
        let wish = Wish { app: at.fab_idx, endpoint: at.endpoint_id, cluster: at.cluster_id, wants };
        self.wishes.send(wish).map_err(|_| ErrorCode::Busy.into())
    }

    fn bump_dataver(&self, ctx: impl MatchContext) {
        if let (Some(endpoint), Some(cluster)) = (ctx.endpt(), ctx.cluster()) {
            self.revisions.is_changed(endpoint, cluster);
        }
    }

    async fn run(&self, ctx: impl HandlerContext) -> Result<(), Error> {
        let mut told = self.told.lock().await;
        // Whoever started the bridge doesn't need it any more when nothing can come.
        while let Some(tell) = told.recv().await {
            match tell {
                Tell::Devices(devices) => {
                    self.show(devices, &ctx);
                    continue;
                }
                Tell::Refused(endpoint) => {
                    self.refuse(endpoint, &ctx);
                    continue;
                }
                Tell::Invite => {
                    self.matter.close_comm_window(&ctx)?;
                    let seconds = u16::try_from(OPEN_FOR.as_secs()).unwrap_or(u16::MAX);
                    self.matter.open_basic_comm_window(seconds, crate::crypto(), &ctx)?;
                }
                Tell::Close => drop(self.matter.close_comm_window(&ctx)?),
                Tell::Remove(app) => {
                    if self.matter.remove_fabric(app, None, ctx.kv(), &ctx, &ctx)? {
                        ctx.notify_fabric_removed(app);
                    }
                }
            }
            // What others in the network have to hear of is different.
            self.matter.transport().notify_mdns_changed();
        }
        Ok(())
    }
}
