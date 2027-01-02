use std::collections::{BTreeMap, BTreeSet};

use hub_matter::{Attribute, Said, Value, Versions};
use hub_matter_standard::Standard;
use jiff::Timestamp;

use super::{COMMANDS, FEATURES, cluster};

/// For how many seconds a device has been running.
pub const RUNS_FOR: Attribute = Attribute { endpoint: 0, cluster: cluster::DIAGNOSTICS, attribute: 2 };

/// What its maker calls this one device and no other: the numbers of the maker and of the product, and the serial number. It
/// stays the same when somebody resets the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity(i64, i64, String);

impl Identity {
    /// None if the device says too little, or has a serial number that others surely have as well, such as `00000000`.
    pub fn of<'a>(get: impl Fn(u32) -> Option<&'a Value>) -> Option<Self> {
        let serial = get(0xF)?.as_text()?.trim();
        let is_unique = serial.len() >= 4 && serial.chars().collect::<BTreeSet<_>>().len() > 1;
        is_unique.then_some(Self(get(2)?.as_int()?, get(4)?.as_int()?, serial.to_owned()))
    }

    pub fn in_report(said: &[Said]) -> Option<Self> {
        let about = |attribute| Attribute { endpoint: 0, cluster: cluster::INFORMATION, attribute };
        Self::of(|attribute| Some(&said.iter().find(|one| one.attribute == about(attribute))?.value))
    }
}

/// What a device last said of each of its values, and when.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Values(pub BTreeMap<Attribute, (Value, Timestamp)>);

impl Values {
    pub fn take(&mut self, said: Said, at: Timestamp) {
        self.0.insert(said.attribute, (said.value, at));
    }

    /// What a device has just confirmed by leaving it out of everything that it has `said`.
    pub fn still(&self, versions: &Versions, said: &[Said]) -> Vec<Said> {
        let said: BTreeSet<_> = said.iter().map(|one| (one.attribute.endpoint, one.attribute.cluster)).collect();
        let is_same =
            |at: &Attribute| versions.has(at.endpoint, at.cluster) && !said.contains(&(at.endpoint, at.cluster));
        // This one goes on by itself, and was only right when the device said it.
        let is_same = |at: &Attribute| *at != RUNS_FOR && is_same(at);
        let same = self.0.iter().filter(|(at, _)| is_same(at));
        same.map(|(at, (value, _))| Said { attribute: *at, value: value.clone() }).collect()
    }

    /// Null is nothing: the device has it and doesn't know it.
    pub fn get(&self, endpoint: u16, cluster: u32, attribute: u32) -> Option<&Value> {
        let (value, _) = self.0.get(&Attribute { endpoint, cluster, attribute })?;
        (*value != Value::Null).then_some(value)
    }

    pub fn identity(&self) -> Option<Identity> {
        Identity::of(|attribute| self.get(0, cluster::INFORMATION, attribute))
    }

    /// With its unit, if it has one: 21.5 for 2150.
    pub fn number(&self, endpoint: u16, cluster: u32, attribute: u32) -> Option<f64> {
        let value = self.get(endpoint, cluster, attribute)?;
        let read = Standard::get().cluster(cluster).map(|cluster| cluster.read(attribute, value));
        match read {
            Some(hub_matter_standard::Meaning::Measured(number, _)) => Some(number),
            _ => value.as_number(),
        }
    }

    pub fn int(&self, endpoint: u16, cluster: u32, attribute: u32) -> Option<i64> {
        self.get(endpoint, cluster, attribute)?.as_int()
    }

    pub fn yes(&self, endpoint: u16, cluster: u32, attribute: u32) -> Option<bool> {
        self.get(endpoint, cluster, attribute)?.as_bool()
    }

    pub fn text(&self, endpoint: u16, cluster: u32, attribute: u32) -> Option<&str> {
        self.get(endpoint, cluster, attribute)?.as_text().map(str::trim).filter(|text| !text.is_empty())
    }

    pub fn list(&self, endpoint: u16, cluster: u32, attribute: u32) -> &[Value] {
        self.get(endpoint, cluster, attribute).and_then(Value::as_list).unwrap_or_default()
    }

    pub fn has(&self, endpoint: u16, cluster: u32) -> bool {
        let (attribute, last) = (0, u32::MAX);
        let from = Attribute { endpoint, cluster, attribute };
        self.0.range(from..=Attribute { attribute: last, ..from }).next().is_some()
    }

    /// Whether this feature of a cluster is there, by its bit.
    pub fn can(&self, endpoint: u16, cluster: u32, feature: u32) -> bool {
        self.int(endpoint, cluster, FEATURES).is_some_and(|features| features >> feature & 1 == 1)
    }

    /// Whether it takes this command. Devices have to say so, but nobody should lose a button because one forgot.
    pub fn takes(&self, endpoint: u16, cluster: u32, command: i64) -> bool {
        let known = self.list(endpoint, cluster, COMMANDS);
        self.has(endpoint, cluster) && (known.is_empty() || known.iter().any(|one| one.as_int() == Some(command)))
    }

    /// The parts of the device.
    pub fn endpoints(&self) -> Vec<u16> {
        let mut endpoints: Vec<u16> = self.0.keys().map(|at| at.endpoint).collect();
        endpoints.dedup();
        endpoints
    }

    /// The clusters of a part.
    pub fn clusters(&self, endpoint: u16) -> Vec<u32> {
        let all = self.0.keys().filter(|at| at.endpoint == endpoint).map(|at| at.cluster);
        let mut clusters: Vec<u32> = all.collect();
        clusters.dedup();
        clusters
    }

    /// The device types that a part says it has.
    pub fn types(&self, endpoint: u16) -> Vec<u32> {
        let types = self.list(endpoint, cluster::DESCRIPTOR, 0).iter();
        types.filter_map(|kind| kind.field(0)?.as_int()?.try_into().ok()).collect()
    }

    /// The part that this one belongs to and that is a device of its own behind a bridge, if there is one.
    pub fn bridged(&self, endpoint: u16) -> Option<u16> {
        if self.has(endpoint, cluster::BRIDGED) {
            return Some(endpoint);
        }
        let is_above = |above: &u16| {
            let parts = self.list(*above, cluster::DESCRIPTOR, 3).iter();
            self.has(*above, cluster::BRIDGED)
                && parts.filter_map(Value::as_int).any(|part| part == i64::from(endpoint))
        };
        self.endpoints().into_iter().find(is_above)
    }
}

#[cfg(test)]
impl Values {
    pub fn of(said: &[(u16, u32, u32, Value)]) -> Self {
        let mut values = Self::default();
        for (endpoint, cluster, attribute, value) in said {
            let attribute = Attribute { endpoint: *endpoint, cluster: *cluster, attribute: *attribute };
            values.take(Said { attribute, value: value.clone() }, Timestamp::UNIX_EPOCH);
        }
        values
    }
}
