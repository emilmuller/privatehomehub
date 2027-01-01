//! What devices say, put together from the pieces in which it comes.

use rs_matter::{
    error::Error,
    im::{
        AttrPath, AttrResp, EventPath,
        encoding::{EventDataTimestamp, EventPriority, EventResp, ReportDataResp},
    },
};
use serde::{Deserialize, Serialize};

use crate::{Value, value, versions::Told};

/// One value of a device. An endpoint is a part of it, such as one of two sockets, and a cluster is what that part can
/// do, such as being switched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Attribute {
    pub endpoint: u16,
    pub cluster: u32,
    pub attribute: u32,
}

/// One value of a device or many: whatever is left out can be any.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Where {
    pub endpoint: Option<u16>,
    pub cluster: Option<u32>,
    pub attribute: Option<u32>,
}

impl From<Attribute> for Where {
    fn from(from: Attribute) -> Self {
        Self { endpoint: Some(from.endpoint), cluster: Some(from.cluster), attribute: Some(from.attribute) }
    }
}

impl From<&Where> for AttrPath {
    fn from(from: &Where) -> Self {
        Self { endpoint: from.endpoint, cluster: from.cluster, attr: from.attribute, ..Self::default() }
    }
}

/// A value, as a device has confirmed it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Said {
    pub attribute: Attribute,
    pub value: Value,
}

/// Something that has happened at a device, such as a press of a button.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Happened {
    pub endpoint: u16,
    pub cluster: u32,
    pub event: u32,
    /// Each event of a device has a higher number than the one before.
    pub number: u64,
    pub priority: Priority,
    pub at: Clock,
    pub fields: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Debug,
    Info,
    Critical,
}

/// When something happened, by the clock of the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clock {
    /// Milliseconds since 1970.
    Time(u64),
    /// Milliseconds since the device started. Many know nothing better.
    SinceStart(u64),
}

/// Collects a report that can come in several pieces. A long list comes in pieces as well.
#[derive(Default)]
pub(crate) struct Report {
    pub said: Vec<Said>,
    pub happened: Vec<Happened>,
    /// Values that the device doesn't give, with why.
    pub refused: Vec<(Where, u8)>,
    pub versions: Told,
}

impl Report {
    pub fn add(&mut self, piece: &ReportDataResp<'_>) -> Result<(), Error> {
        for answer in piece.attr_reports.iter().flat_map(|answers| answers.iter()) {
            match answer? {
                AttrResp::Data(data) => {
                    let (Some(endpoint), Some(cluster), Some(attribute)) =
                        (data.path.endpoint, data.path.cluster, data.path.attr)
                    else {
                        continue;
                    };
                    let attribute = Attribute { endpoint, cluster, attribute };
                    let version = self.versions.entry((endpoint, cluster)).or_insert(data.data_ver);
                    *version = version.filter(|version| data.data_ver == Some(*version));
                    // What can't be read says nothing about the others.
                    let Ok(value) = value::read(&data.data) else { continue };
                    let is_next_item = data.path.list_index.is_some();
                    match self.said.last_mut().filter(|last| is_next_item && last.attribute == attribute) {
                        Some(Said { value: Value::List(items), .. }) => items.push(value),
                        _ => self.said.push(Said { attribute, value }),
                    }
                }
                AttrResp::Status(refused) => {
                    let AttrPath { endpoint, cluster, attr: attribute, .. } = refused.path;
                    self.refused.push((Where { endpoint, cluster, attribute }, refused.status.status as u8));
                }
            }
        }
        for event in piece.event_reports.iter().flat_map(|events| events.iter()) {
            let EventResp::Data(event) = event? else { continue };
            let EventPath { endpoint: Some(endpoint), cluster: Some(cluster), event: Some(kind), .. } = event.path
            else {
                continue;
            };
            let before = self.happened.last().map(|last| last.at);
            self.happened.push(Happened {
                endpoint,
                cluster,
                event: kind,
                number: event.event_number,
                priority: match event.priority {
                    EventPriority::Debug => Priority::Debug,
                    EventPriority::Info => Priority::Info,
                    EventPriority::Critical => Priority::Critical,
                },
                at: match (event.timestamp, before) {
                    (EventDataTimestamp::EpochTimestamp(at), _) => Clock::Time(at),
                    (EventDataTimestamp::SystemTimestamp(at), _) => Clock::SinceStart(at),
                    // Only how much later than the one before.
                    (EventDataTimestamp::DeltaEpochTimestamp(later), Some(Clock::Time(at))) => Clock::Time(at + later),
                    (EventDataTimestamp::DeltaSystemTimestamp(later), Some(Clock::SinceStart(at))) => {
                        Clock::SinceStart(at + later)
                    }
                    (EventDataTimestamp::DeltaEpochTimestamp(at), _) => Clock::Time(at),
                    (EventDataTimestamp::DeltaSystemTimestamp(at), _) => Clock::SinceStart(at),
                },
                fields: value::read(&event.data)?,
            });
        }
        Ok(())
    }
}
