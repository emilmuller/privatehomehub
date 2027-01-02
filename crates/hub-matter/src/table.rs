//! A device as a table of values, with the commands that it takes. Everything else that Matter wants to know about a
//! device comes from there, so one can be made for every type, and can change while it runs. The hub is one itself for
//! other apps (`bridge`), and so are devices that only exist in tests.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    pin::pin,
};

use hub_matter_standard::Standard;
use rand_core::Rng;
use rs_matter::{
    Matter,
    dm::{
        Access, AttrChangeNotifier, AttrDetails, Attribute as Has, Cluster, Command as Can, DataModel, DeviceType,
        Endpoint, Event as Tells, Quality, ReadReply, Reply,
    },
    error::{Error, ErrorCode},
    im::{InteractionModel, InteractionModelState},
    persist::KvBlobStoreAccess,
    respond::DefaultResponder,
    transport::{MatterBuffers, network::NoNetwork},
};

use crate::{
    Attribute, Random, Value, value,
    wire::{In, Out},
};

/// What every cluster has.
const COMMANDS_IT_SENDS: u32 = 0xFFF8;
const COMMANDS_IT_TAKES: u32 = 0xFFF9;
const ATTRIBUTES: u32 = 0xFFFB;
const FEATURES: u32 = 0xFFFC;
const REVISION: u32 = 0xFFFD;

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

    /// Adds what every cluster has to say about itself. `commands` are those that it takes: endpoint, cluster and command.
    pub(crate) fn complete(&mut self, commands: &[(u16, u32, u32)]) {
        let mut clusters: BTreeMap<(u16, u32), Vec<u64>> = BTreeMap::new();
        for attribute in self.all.keys() {
            clusters.entry((attribute.endpoint, attribute.cluster)).or_default().push(attribute.attribute.into());
        }
        let mut servers: BTreeMap<u16, Vec<Value>> = BTreeMap::new();
        for ((endpoint, cluster), attributes) in clusters {
            servers.entry(endpoint).or_default().push(Value::Uint(cluster.into()));
            let mut add = |attribute, value| {
                self.all.entry(Attribute { endpoint, cluster, attribute }).or_insert(value);
            };
            let takes = commands.iter().filter(|(at, what, _)| (*at, *what) == (endpoint, cluster));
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
            self.all.entry(attribute).or_insert(Value::List(servers));
        }
        self.changed.clear();
    }

    /// What is different from others.
    pub(crate) fn different_from(&self, before: &Self) -> Vec<Attribute> {
        let is_new = |(attribute, value): &(&Attribute, &Value)| before.all.get(attribute) != Some(value);
        self.all.iter().filter(is_new).map(|(attribute, _)| *attribute).collect()
    }

    /// Everything of one part.
    pub(crate) fn at(&self, endpoint: u16) -> Vec<Attribute> {
        self.all.keys().filter(|attribute| attribute.endpoint == endpoint).copied().collect()
    }

    /// What is different since the last time.
    #[cfg(any(test, feature = "pretend"))]
    pub(crate) fn changed(&mut self) -> Vec<Attribute> {
        std::mem::take(&mut self.changed)
    }
}

/// What a cluster has, can do and tells.
type Parts = (Vec<Has>, Vec<Can>, Vec<Tells>);

/// What each part of a device can do. Its description borrows from this. `can_change` says which values somebody else may
/// change.
pub(crate) fn parts(
    values: &Values,
    commands: &[(u16, u32, u32)],
    can_change: impl Fn(&Attribute) -> bool,
) -> BTreeMap<u16, BTreeMap<u32, Parts>> {
    let mut parts: BTreeMap<u16, BTreeMap<u32, Parts>> = BTreeMap::new();
    for (attribute, value) in &values.all {
        let cluster = parts.entry(attribute.endpoint).or_default().entry(attribute.cluster).or_default();
        let quality = if matches!(value, Value::List(_)) { Quality::A } else { Quality::NONE };
        let access = if can_change(attribute) { Access::RWVM } else { Access::RV };
        cluster.0.push(Has::new(attribute.attribute, access, quality));
        if cluster.2.is_empty() {
            cluster.2.extend((0..16).map(|event| Tells::new(event, Access::RV)));
        }
    }
    for (endpoint, id, command) in commands {
        let cluster = parts.entry(*endpoint).or_default().entry(*id).or_default();
        let known = Standard::get().cluster(*id).and_then(|cluster| cluster.command(*command));
        let in_time = if known.is_some_and(|known| known.is_timed) { Access::TIMED_ONLY } else { Access::empty() };
        cluster.1.push(Can::new(*command, None, Access::WO | in_time));
    }
    parts
}

pub(crate) fn clusters(parts: &BTreeMap<u16, BTreeMap<u32, Parts>>) -> Vec<(u16, Vec<Cluster<'_>>)> {
    parts.iter().map(|(endpoint, clusters)| (*endpoint, clusters_of(clusters))).collect()
}

fn clusters_of(clusters: &BTreeMap<u32, Parts>) -> Vec<Cluster<'_>> {
    let clusters = clusters.iter().map(|(id, (has, can, tells))| {
        Cluster::new(*id, 1, 0, has, can, tells, |_, _, _| true, |_, _, _| true, |_, _, _| true)
    });
    clusters.collect()
}

pub(crate) fn endpoints<'a>(clusters: &'a [(u16, Vec<Cluster<'a>>)]) -> Vec<Endpoint<'a>> {
    const TYPES: &[DeviceType] = &[DeviceType { dtype: 0x16, drev: 1 }];
    clusters.iter().map(|(endpoint, clusters)| Endpoint::new(*endpoint, TYPES, clusters)).collect()
}

/// Lives until the device says that nobody needs it any more.
pub(crate) async fn serve(
    matter: &Matter<'_>,
    model: impl DataModel,
    store: impl KvBlobStoreAccess,
    out: Out,
    from: In,
) -> Result<(), Error> {
    let crypto = crate::crypto();
    let buffers = Box::new(MatterBuffers::<10>::new());
    let state = Box::new(InteractionModelState::<32>::new());
    let talks = InteractionModel::new(matter, &crypto, &*buffers, model, &store, &state);
    // Whoever had subscribed before a restart hears the next news without asking again.
    talks.startup().await?;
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

/// One number for each cluster, which changes whenever a value in it does. Whoever knows it already doesn't have to read
/// the values again.
#[derive(Debug, Default)]
pub(crate) struct Revisions(RefCell<HashMap<(u16, u32), u32>>);

impl Revisions {
    fn of(&self, endpoint: u16, cluster: u32) -> u32 {
        *self.0.borrow_mut().entry((endpoint, cluster)).or_insert_with(|| Random.next_u32())
    }

    pub fn is_changed(&self, endpoint: u16, cluster: u32) {
        let next = self.of(endpoint, cluster).wrapping_add(1);
        self.0.borrow_mut().insert((endpoint, cluster), next);
    }

    /// Tells everybody who has subscribed what has changed.
    pub fn tell(&self, mut changed: Vec<Attribute>, to: &impl AttrChangeNotifier) {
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

    /// Answers whoever asks for a value.
    pub fn answer(&self, values: &Values, asked: &AttrDetails, reply: impl ReadReply) -> Result<(), Error> {
        let Some(mut reply) = reply.with_dataver(self.of(asked.endpoint_id, asked.cluster_id))? else { return Ok(()) };
        let whole = values.get(asked.endpoint_id, asked.cluster_id, asked.attr_id);
        let empty = Value::List(Vec::new());
        // A list that is too long for one message is asked for item by item, after an empty one.
        let value = match (asked.list_index.clone().map(|index| index.into_option()), whole) {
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
}
