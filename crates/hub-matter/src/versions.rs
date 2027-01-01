//! What a home knows of a device already, so that after a break the device says only what has changed meanwhile.
//!
//! A device gives each of its clusters a version, which changes with every value in it. It leaves out those clusters
//! whose version the home names when it asks for everything. Most of what a device has to say never changes, and saying it
//! takes the biggest part of a new connection over a radio network, and the most from a battery.

use std::{collections::BTreeMap, ops::RangeInclusive};

use hub_matter_standard::Standard;
use rs_matter::im::{ClusterPath, DataVersionFilter};
use serde::{Deserialize, Serialize};

/// The question goes into one message, and that has room for about so many of them.
const MOST: usize = 45;

/// What a device counts for whoever looks for a problem: its memory, and everything that it sends and receives. With Thread,
/// that is more than all the rest of it, and nobody waits for it, so it's left out as well. Whoever wants it asks for it.
const COUNTED: RangeInclusive<u32> = 0x34..=0x37;

/// The version of each cluster of a device of which the home has all values, by endpoint and cluster.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(u16, u32, u32)>", into = "Vec<(u16, u32, u32)>")]
pub struct Versions(BTreeMap<(u16, u32), u32>);

/// Which clusters a report is about, each with its version. None is one that got another version while it was said.
pub(crate) type Told = BTreeMap<(u16, u32), Option<u32>>;

impl From<Vec<(u16, u32, u32)>> for Versions {
    fn from(all: Vec<(u16, u32, u32)>) -> Self {
        Self(all.into_iter().map(|(endpoint, cluster, version)| ((endpoint, cluster), version)).collect())
    }
}

impl From<Versions> for Vec<(u16, u32, u32)> {
    fn from(all: Versions) -> Self {
        all.0.into_iter().map(|((endpoint, cluster), version)| (endpoint, cluster, version)).collect()
    }
}

impl Versions {
    /// The device has said all that it has, except for what is known already.
    pub(crate) fn all_told(&mut self, told: &Told) {
        for (at, version) in told {
            match version.filter(|_| says_what_changes(at.1) || COUNTED.contains(&at.1)) {
                Some(version) => self.0.insert(*at, version),
                None => self.0.remove(at),
            };
        }
    }

    /// The device has said what has changed. Whether that is everything up to the new version, only a full answer tells.
    pub(crate) fn some_told(&mut self, told: &Told) {
        self.0.retain(|at, version| told.get(at).is_none_or(|told| *told == Some(*version)));
    }

    /// Whether all values of a cluster are known. If a device says everything and not these, they are still the same.
    pub fn has(&self, endpoint: u16, cluster: u32) -> bool {
        self.0.contains_key(&(endpoint, cluster)) && says_what_changes(cluster)
    }

    /// What the device can leave out.
    pub(crate) fn known(&self) -> Vec<DataVersionFilter> {
        let one = |(&(endpoint, cluster), &data_ver): (&(u16, u32), &u32)| DataVersionFilter {
            path: ClusterPath { node: None, endpoint, cluster },
            data_ver,
        };
        self.0.iter().take(MOST).map(one).collect()
    }
}

/// Whether a cluster gets another version with every value that changes. Counters, the time and the voltage of a battery
/// don't do that, and neither may what a maker has added to the standard.
fn says_what_changes(cluster: u32) -> bool {
    /// Who may use the device, and the keys for that. Each change of them also changes something that has a version.
    const ACCESS: [u32; 3] = [0x1F, 0x3E, 0x3F];
    ACCESS.contains(&cluster) || Standard::get().cluster(cluster).is_some_and(|known| !known.has_silent())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON_OFF: u32 = 0x06;

    #[test]
    fn only_what_is_known_for_sure_is_left_out() {
        let mut versions = Versions::default();
        let (battery, network, of_a_maker) = (0x2F, 0x36, 0x115F_FC7C);
        let told = [(ON_OFF, Some(1)), (battery, Some(2)), (network, Some(3)), (of_a_maker, Some(4)), (0x08, None)];
        versions.all_told(&told.map(|(cluster, version)| ((1, cluster), version)).into());
        assert_eq!(Vec::from(versions.clone()), [(1, ON_OFF, 1), (1, network, 3)]);
        assert!(versions.has(1, ON_OFF) && !versions.has(1, network), "only what it counts has changed without a word");
        // It repeats what it has said.
        versions.some_told(&[((1, network), Some(3))].into());
        versions.all_told(&[((2, ON_OFF), Some(7))].into());
        versions.some_told(&[((1, ON_OFF), Some(2))].into());
        assert_eq!(Vec::from(versions.clone()), [(1, network, 3), (2, ON_OFF, 7)]);
        let kept = serde_json::to_string(&versions).unwrap();
        assert_eq!(serde_json::from_str::<Versions>(&kept).unwrap(), versions);
    }
}
