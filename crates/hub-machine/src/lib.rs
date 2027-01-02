//! How the computer is doing that the hub runs on: how busy, full and warm it is, now and during the last day. It is often
//! a small box without a screen, so the app shows it to whoever looks after the hub.

mod logs;
mod sensors;
mod uses;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    routing::get,
};
use hub_protocol::machine::{LogPage, LogQuery, Machine as Overview, Moment, Space, Use, UsedBy};
use hub_web::{Administrator, ApiError, Gate};
use jiff::Timestamp;
use parking_lot::Mutex;
use sysinfo::{DiskRefreshKind, Disks};

use crate::{logs::Logs, sensors::Sensors};

/// Each look takes some milliseconds.
const PAUSE: Duration = Duration::from_secs(10);
/// So many looks become one moment of the day, which is a quarter of an hour.
const TOGETHER: usize = 90;
const DAY: usize = 24 * 4;
/// How often it goes into the log, for whoever finds out later why a hub was slow. In moments of the day.
const LOGGED: usize = 4;

/// Says the number of the process of the database, which changes when it starts again.
type Database = Arc<dyn Fn() -> Option<u32> + Send + Sync>;

#[derive(Clone)]
pub struct Machine(Arc<Inner>);

struct Inner {
    /// Where the hub keeps its data.
    data: PathBuf,
    database: Database,
    logs: Logs,
    since: Timestamp,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    now: Option<Moment>,
    uses: Vec<Use>,
    /// The looks that haven't become a moment of the day yet.
    last: Vec<Moment>,
    day: VecDeque<Moment>,
}

impl Seen {
    /// Says whether there is another moment of the day now.
    fn add(&mut self, moment: Moment) -> bool {
        self.now = Some(moment);
        self.last.push(moment);
        if self.last.len() < TOGETHER {
            return false;
        }
        self.day.extend(together(&std::mem::take(&mut self.last)));
        if self.day.len() > DAY {
            self.day.pop_front();
        }
        true
    }
}

/// What was usual, except for the heat: that is as bad as it got.
fn together(all: &[Moment]) -> Option<Moment> {
    let last = all.last()?;
    Some(Moment {
        at: last.at,
        busy: all.iter().map(|one| one.busy).sum::<f32>() / all.len() as f32,
        memory: all.iter().map(|one| one.memory).sum::<u64>() / all.len() as u64,
        celsius: all.iter().filter_map(|one| one.celsius).reduce(f32::max),
    })
}

impl Machine {
    /// `data` is the folder of the hub, and `keeper` the one where the keeper writes its log, if there is one. `database`
    /// says the number of the process of the database.
    pub fn new(
        data: &Path,
        keeper: Option<PathBuf>,
        database: impl Fn() -> Option<u32> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Inner {
            data: data.to_owned(),
            database: Arc::new(database),
            logs: Logs::new(data, keeper),
            since: Timestamp::now(),
            seen: Mutex::default(),
        }))
    }

    /// Looks for as long as the hub runs.
    pub async fn work(self) {
        let Some(mut sensors) = Sensors::new(self.0.database.clone()) else { return };
        let mut moments = 0;
        loop {
            tokio::time::sleep(PAUSE).await;
            let now = sensors.look();
            let is_new = {
                let mut seen = self.0.seen.lock();
                seen.uses = sensors.uses().lately();
                seen.add(now)
            };
            if !is_new {
                continue;
            }
            if moments % LOGGED == 0 {
                self.log(&sensors.uses().in_the_last_hour()).await;
            }
            moments += 1;
        }
    }

    async fn log(&self, uses: &[Use]) {
        let Some(Moment { busy, memory, celsius, .. }) = self.0.seen.lock().day.back().copied() else { return };
        let gigabytes = |bytes: u64| bytes as f64 / 1e9;
        let heat = celsius.map(|celsius| format!(", {celsius:.0} °C")).unwrap_or_default();
        let free = self.storage().await.map(|(space, _)| format!(", {:.0} GB of storage free", gigabytes(space.free)));
        tracing::info!(
            "This computer: processor {:.0} % busy, {:.1} GB of memory in use{heat}{}. Used in the last hour by: {}",
            busy * 100.,
            gigabytes(memory),
            free.unwrap_or_default(),
            uses.iter().map(in_log).collect::<Vec<_>>().join(", ")
        );
    }

    /// The disk with the data of the hub, and whether it is a memory card. One that sleeps can take seconds to answer.
    async fn storage(&self) -> Option<(Space, bool)> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || storage_at(&this.0.data)).await.ok().flatten()
    }

    /// What one of the programs has written down.
    pub async fn logs(&self, query: LogQuery) -> LogPage {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.0.logs.read(&query)).await.unwrap_or_default()
    }

    pub async fn overview(&self) -> Overview {
        let about = sensors::about();
        let (storage, on_card) = self.storage().await.unzip();
        let seen = self.0.seen.lock();
        Overview {
            storage,
            on_card: on_card.unwrap_or_default(),
            hub_since: Some(self.0.since),
            now: seen.now,
            day: seen.day.iter().copied().collect(),
            uses: seen.uses.clone(),
            logs: self.0.logs.parts(),
            ..about.clone()
        }
    }
}

fn in_log(one: &Use) -> String {
    let who = match one.by {
        UsedBy::Hub => "hub",
        UsedBy::Models => "AI models",
        UsedBy::SmartHome => "smart home",
        UsedBy::Database => "database",
        UsedBy::Started => "programs of the hub",
        UsedBy::Other => "others",
    };
    let memory = one.memory.map(|bytes| format!(" and {:.0} MB", bytes as f64 / 1e6)).unwrap_or_default();
    format!("{who} {:.1} %{memory}", one.busy * 100.)
}

fn storage_at(folder: &Path) -> Option<(Space, bool)> {
    let folder = folder.canonicalize().ok()?;
    // Windows writes long names of folders in a way of its own.
    let folder = PathBuf::from(folder.to_string_lossy().trim_start_matches(r"\\?\"));
    let all = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage()).ok()?;
    let holds = all.iter().filter(|disk| folder.starts_with(disk.mount_point()));
    let disk = holds.max_by_key(|disk| disk.mount_point().as_os_str().len())?;
    Some((Space { total: disk.total_space(), free: disk.available_space() }, is_card(Path::new(disk.name()))))
}

/// Linux says it about the whole card, which the part with the data is in.
fn is_card(part: &Path) -> bool {
    let part = part.file_name().and_then(|name| Path::new("/sys/class/block").join(name).canonicalize().ok());
    let kind = part.and_then(|part| std::fs::read_to_string(part.parent()?.join("device/type")).ok());
    kind.is_some_and(|kind| kind.trim() == "SD")
}

#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    machine: Machine,
}

/// For whoever looks after the hub.
pub fn router(gate: Gate, machine: Machine) -> Router {
    Router::new()
        .route("/hub/computer", get(overview))
        .route("/hub/computer/logs", get(logs))
        .with_state(RouterState { gate, machine })
}

async fn overview(State(machine): State<Machine>, _: Administrator) -> Result<Json<Overview>, ApiError> {
    Ok(Json(machine.overview().await))
}

async fn logs(
    State(machine): State<Machine>,
    _: Administrator,
    Query(query): Query<LogQuery>,
) -> Result<Json<LogPage>, ApiError> {
    Ok(Json(machine.logs(query).await))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(second: i64, busy: f32, celsius: Option<f32>) -> Moment {
        Moment { at: Timestamp::from_second(second).unwrap(), busy, memory: 1000, celsius }
    }

    #[test]
    fn a_day_keeps_what_was_usual_and_how_hot_it_got() {
        let mut seen = Seen::default();
        for turn in 0..TOGETHER * (DAY + 2) {
            let is_hot = turn % TOGETHER == 3;
            let added = seen.add(moment(turn as i64, if turn % 2 == 0 { 0. } else { 1. }, is_hot.then_some(81.)));
            assert_eq!(added, turn % TOGETHER == TOGETHER - 1);
        }
        assert_eq!(seen.day.len(), DAY);
        let last = seen.day.back().unwrap();
        assert_eq!((last.busy, last.memory, last.celsius), (0.5, 1000, Some(81.)));
        assert!(together(&[]).is_none());
    }

    #[test]
    fn this_computer_says_how_it_is() {
        let mut sensors = Sensors::new(Arc::new(|| None)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let now = sensors.look();
        let about = sensors::about();
        assert!((0. ..=1.).contains(&now.busy), "{now:?}");
        assert!(now.memory > 0 && now.memory < about.memory, "{now:?}, {about:?}");
        assert!(about.cores > 0 && !about.system.is_empty());
        let (space, _) = storage_at(Path::new(".")).unwrap();
        assert!(space.free <= space.total && space.total > 0);
    }
}
