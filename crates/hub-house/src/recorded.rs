//! What Home Assistant has recorded, so that the graphs begin with it.
//!
//! It keeps every value for some days, and after that only the average of each hour. Both are in one SQLite file, by the
//! names that Home Assistant gave to values. The registry of these names says which value of which device each of them is.

use std::{collections::BTreeMap, path::Path};

use hub_history::{History, HistoryError, Reading, Series};
use hub_matter::Attribute;
use jiff::Timestamp;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value as Json;

use crate::matter::{Foreign, cluster, recorded};

/// The average of an hour is written with the time at which it began.
const HOUR: f64 = 3600.;
/// The history packs what it got before the next values come.
const AT_ONCE: usize = 50_000;

#[derive(Debug, thiserror::Error)]
pub enum RecordedError {
    #[error("What Home Assistant recorded can't be read: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    History(#[from] HistoryError),
}

/// One value of a Matter device, as Home Assistant calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    /// Such as `sensor.heater_power`.
    pub id: String,
    pub node: u64,
    pub attribute: Attribute,
}

impl Entity {
    /// `unique` says it all, such as `00000000000000AA-000000000000000F-MatterNodeDevice-1-PowerSensor-144-8`.
    pub fn read(id: &str, unique: &str) -> Option<Self> {
        let mut parts = unique.split('-');
        let (_, node, _, endpoint) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let (attribute, cluster) = (parts.next_back()?, parts.next_back()?);
        let endpoint = endpoint.parse().ok()?;
        // A cover is one of many values, and shows how far it is open.
        let attribute = match cluster.parse().ok()? {
            cluster::COVER => Attribute { endpoint, cluster: cluster::COVER, attribute: OPEN },
            cluster => Attribute { endpoint, cluster, attribute: attribute.parse().ok()? },
        };
        Some(Self { id: id.into(), node: u64::from_str_radix(node, 16).ok()?, attribute })
    }
}

/// How far a cover is open, in hundredths of a percent.
const OPEN: u32 = 14;

/// Adds what was recorded in the file `from`. `devices` has the names under which the history knows them. What the hub
/// has recorded itself stays as it is, and what comes from elsewhere ends where that begins, so it can be added twice.
/// Says how many values were added.
pub fn take_over(
    from: &Path,
    entities: &[Entity],
    devices: &BTreeMap<u64, String>,
    history: &History,
) -> Result<usize, RecordedError> {
    let file = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let mut count = 0;
    for entity in entities {
        let Some(device) = devices.get(&entity.node) else { continue };
        let mut values = Values { device, entity, all: BTreeMap::new() };
        let first = values.states(&file)?;
        values.averages(&file, first)?;
        for (series, mut moments) in values.all {
            moments.sort_by(|(one, _), (other, _)| one.total_cmp(other));
            count += add(history, &series, &moments)?;
        }
    }
    history.flush();
    Ok(count)
}

fn add(history: &History, series: &Series, moments: &[(f64, Reading)]) -> Result<usize, HistoryError> {
    let own = history.moments(series, Timestamp::MIN, Timestamp::MAX, 1)?.first().map(|moment| moment.at);
    let mut count = 0;
    let mut last = Reading::Silence;
    for (at, reading) in moments {
        let Ok(at) = Timestamp::from_microsecond((at * 1e6) as i64) else { continue };
        if own.is_some_and(|own| at >= own) {
            break;
        }
        // Home Assistant writes a line whenever anything about a value changes, such as its name.
        if *reading == last {
            continue;
        }
        last = reading.clone();
        history.record(series, at, last.clone());
        count += 1;
        if count % AT_ONCE == 0 {
            history.flush();
        }
    }
    Ok(count)
}

struct Values<'a> {
    device: &'a str,
    entity: &'a Entity,
    all: BTreeMap<Series, Vec<(f64, Reading)>>,
}

impl Values<'_> {
    fn add(&mut self, at: f64, value: &Foreign) {
        if let Some((series, reading)) = recorded(self.device, self.entity.attribute, value) {
            self.all.entry(series).or_default().push((at, reading));
        }
    }

    /// Nobody knows how it went on after this.
    fn end(&mut self, at: f64) {
        for moments in self.all.values_mut() {
            moments.push((at, Reading::Silence));
        }
    }

    /// Every value of the last days. Says when that begins.
    fn states(&mut self, file: &Connection) -> rusqlite::Result<Option<f64>> {
        let mut found = file.prepare_cached(
            "select s.last_updated_ts, s.state, a.shared_attrs \
             from states s join states_meta m on m.metadata_id = s.metadata_id \
             left join state_attributes a on a.attributes_id = s.attributes_id \
             where m.entity_id = ?1 and s.last_updated_ts is not null order by s.last_updated_ts",
        )?;
        let mut rows = found.query([&self.entity.id])?;
        let (mut first, mut last) = (None, None);
        while let Some(row) = rows.next()? {
            let (at, state): (f64, Option<String>) = (row.get(0)?, row.get(1)?);
            first.get_or_insert(at);
            last = Some(at);
            let about: Option<String> = row.get(2)?;
            let about: Json = about.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
            match state.as_deref() {
                None | Some("unavailable" | "unknown") => self.end(at),
                Some(state) => {
                    if let Some(value) = self.meaning(state, &about) {
                        self.add(at, &value);
                    }
                }
            }
        }
        // It was so until the backup was made.
        if last.is_some() {
            let until = "select max(last_updated_ts) from states";
            let until: Option<f64> = file.prepare_cached(until)?.query_row([], |row| row.get(0))?;
            self.end(until.unwrap_or_default());
        }
        Ok(first)
    }

    fn meaning(&self, state: &str, about: &Json) -> Option<Foreign> {
        if self.entity.attribute.cluster == cluster::COVER {
            return Some(Foreign::Number(about["current_position"].as_f64()?, Some("%".into())));
        }
        match state {
            // An open door is "on" in Home Assistant, and a contact sensor says that it is closed.
            "on" | "off" => {
                let is_contact = self.entity.attribute.cluster == cluster::YES_OR_NO
                    && matches!(about["device_class"].as_str(), Some("door" | "window" | "opening" | "garage_door"));
                Some(Foreign::YesOrNo((state == "on") != is_contact))
            }
            state => {
                Some(Foreign::Number(state.parse().ok()?, about["unit_of_measurement"].as_str().map(str::to_owned)))
            }
        }
    }

    /// The averages of all hours before that, or the last value of the hour for what only grows, such as energy.
    fn averages(&mut self, file: &Connection, until: Option<f64>) -> rusqlite::Result<()> {
        let about =
            "select id, unit_of_measurement from statistics_meta where statistic_id = ?1 and source = 'recorder'";
        let about = file.prepare_cached(about)?.query_row([&self.entity.id], |row| Ok((row.get(0)?, row.get(1)?)));
        let Some((id, unit)): Option<(i64, Option<String>)> = about.optional()? else { return Ok(()) };
        let mut found = file.prepare_cached(
            "select start_ts, mean, state from statistics where metadata_id = ?1 and start_ts is not null order by start_ts",
        )?;
        let mut rows = found.query([id])?;
        let mut over = None;
        while let Some(row) = rows.next()? {
            let (begins, mean, state): (f64, Option<f64>, Option<f64>) = (row.get(0)?, row.get(1)?, row.get(2)?);
            if until.is_some_and(|until| begins + HOUR > until) {
                break;
            }
            if let Some(over) = over.filter(|over| begins > *over) {
                self.end(over);
            }
            let known = mean.map(|mean| (begins, mean)).or(state.map(|state| (begins + HOUR, state)));
            if let Some((at, number)) = known {
                self.add(at, &Foreign::Number(number, unit.clone()));
            }
            over = Some(begins + HOUR);
        }
        // The next value comes at `until`, and is a real one again.
        if let Some(over) = over.filter(|over| until.is_none_or(|until| *over < until)) {
            self.end(over);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use hub_history::Kind;

    use super::*;

    fn file(lines: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("recorded.db");
        let file = Connection::open(&path).unwrap();
        file.execute_batch(
            "create table states_meta (metadata_id integer primary key, entity_id text);
             create table state_attributes (attributes_id integer primary key, shared_attrs text);
             create table states (state_id integer primary key, metadata_id integer, state text, last_updated_ts float,
                attributes_id integer);
             create table statistics_meta (id integer primary key, statistic_id text, source text, unit_of_measurement text);
             create table statistics (id integer primary key, metadata_id integer, start_ts float, mean float, state float);",
        )
        .unwrap();
        file.execute_batch(lines).unwrap();
        (folder, path)
    }

    fn moments(history: &History, name: &str) -> Vec<(i64, Reading)> {
        let series = history.series("plug").into_iter().find(|series| series.name == name).unwrap();
        let all = history.moments(&series, Timestamp::MIN, Timestamp::MAX, 100).unwrap();
        all.into_iter().map(|moment| (moment.at.as_second(), moment.reading)).collect()
    }

    #[test]
    fn its_names_say_which_value_it_is() {
        let unique = "00000000000000AA-000000000000000F-MatterNodeDevice-2-PowerSensor-144-8";
        let entity = Entity::read("sensor.heater_power", unique).unwrap();
        assert_eq!((entity.node, entity.attribute), (15, Attribute { endpoint: 2, cluster: 144, attribute: 8 }));
        let cover = "00000000000000AA-000000000000000F-MatterNodeDevice-1-MatterCover-258-10";
        assert_eq!(Entity::read("cover.blind", cover).unwrap().attribute.attribute, 14);
        assert!(Entity::read("sensor.odd", "something-else").is_none());
    }

    #[test]
    fn values_and_averages_become_one_history() {
        let (_folder, path) = file(
            "insert into states_meta values (1, 'sensor.power'), (2, 'switch.plug'), (3, 'cover.blind'), (4, 'sensor.other');
             insert into state_attributes values (1, '{\"unit_of_measurement\":\"kW\"}'), (2, '{\"current_position\":30}');
             insert into states (metadata_id, state, last_updated_ts, attributes_id) values
                (1, '1.5', 100000, 1), (1, '1.5', 100010, 1), (1, 'unavailable', 100020, null), (1, '0.5', 100030, 1),
                (2, 'on', 100001, null), (2, 'off', 100005, null), (3, 'open', 100002, 2), (4, '7', 100100, null);
             insert into statistics_meta values (1, 'sensor.power', 'recorder', 'W');
             insert into statistics (metadata_id, start_ts, mean) values (1, 3600, 10), (1, 7200, 20), (1, 18000, 30),
                (1, 97200, 1);",
        );
        let entity = |id: &str, cluster, attribute| Entity {
            id: id.into(),
            node: 1,
            attribute: Attribute { endpoint: 1, cluster, attribute },
        };
        let entities = [entity("sensor.power", 144, 8), entity("switch.plug", 6, 0), entity("cover.blind", 258, 14)];
        let devices = BTreeMap::from([(1, "plug".to_owned())]);
        let history = History::in_memory().unwrap();
        // What the hub has said itself is still so.
        let own = Series { device: "plug".into(), name: "1/6/0".into(), unit: None, kind: Kind::Holds };
        history.record(&own, "1970-01-02T03:46:43Z".parse().unwrap(), Reading::YesOrNo(true));

        let count = take_over(&path, &entities, &devices, &history).unwrap();
        let power = [
            (3600, Reading::Number(10.)),
            (7200, Reading::Number(20.)),
            (10800, Reading::Silence),
            (18000, Reading::Number(30.)),
            (21600, Reading::Silence),
            (100_000, Reading::Number(1500.)),
            (100_020, Reading::Silence),
            (100_030, Reading::Number(500.)),
            (100_100, Reading::Silence),
        ];
        assert_eq!(moments(&history, "1/144/8"), power);
        assert_eq!(moments(&history, "1/6/0"), [(100_001, Reading::YesOrNo(true)), (100_003, Reading::YesOrNo(true))]);
        assert_eq!(moments(&history, "1/258/14"), [(100_002, Reading::Number(30.)), (100_100, Reading::Silence)]);
        assert_eq!(count, 12);
        assert_eq!(take_over(&path, &entities, &devices, &history).unwrap(), 0, "it is all there");
    }
}
