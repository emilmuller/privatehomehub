//! Who uses the processor and the memory of the computer, for whoever wonders why it is busy.

use std::{
    collections::{HashMap, VecDeque},
    time::Instant,
};

use hub_protocol::machine::{Use, UsedBy};
use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::Database;

/// Everybody who is looked at on their own. What is left is somebody else's.
const KNOWN: [UsedBy; 5] = [UsedBy::Hub, UsedBy::Models, UsedBy::SmartHome, UsedBy::Database, UsedBy::Started];
/// Looks to keep, which is an hour.
const MOST: usize = 360;
/// Looks that an app gets to see, which is five minutes.
const LATELY: usize = 30;

pub struct Uses {
    system: System,
    database: Database,
    /// The time that each program has had so far, in milliseconds.
    had: HashMap<Pid, u64>,
    models_had: u64,
    last: Instant,
    looks: VecDeque<Look>,
    memory: [Option<u64>; KNOWN.len()],
}

/// What happened between two looks, in milliseconds of one core.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Look {
    /// All that there was.
    there: f32,
    /// What all programs together have used of it.
    used: f32,
    by: [f32; KNOWN.len()],
}

impl Uses {
    /// Nothing on a system that doesn't say anything.
    pub fn new(database: Database) -> Option<Self> {
        let mut this = Self {
            system: System::new().ok()?,
            database,
            had: HashMap::new(),
            models_had: 0,
            last: Instant::now(),
            looks: VecDeque::new(),
            memory: Default::default(),
        };
        this.look(0., 1);
        // Nobody knows how long that took.
        this.looks.clear();
        Some(this)
    }

    /// `busy` is how much of the processor was in use since the last look.
    pub fn look(&mut self, busy: f32, cores: usize) {
        // Otherwise each thread would count as another process with all the memory of its program.
        let what = ProcessRefreshKind::nothing().without_tasks().with_cpu().with_memory();
        self.system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
        let passed = std::mem::replace(&mut self.last, Instant::now()).elapsed().as_secs_f32();
        let there = passed * 1000. * cores.max(1) as f32;
        let mut look = Look { there, used: there * busy, by: Default::default() };
        let database = (self.database)().map(Pid::from_u32);
        let (mut own, mut shared) = ([0; KNOWN.len()], [0; KNOWN.len()]);
        let mut had = HashMap::new();
        for (pid, process) in self.system.processes() {
            let Some(place) = self.whose(process, database).and_then(place) else { continue };
            let time = process.accumulated_cpu_time();
            had.insert(*pid, time);
            let is_new = process.run_time() as f32 <= passed + 1.;
            let before = self.had.get(pid).copied().unwrap_or(if is_new { 0 } else { time });
            look.by[place] += time.saturating_sub(before) as f32;
            let memory = memory(*pid, process);
            own[place] += memory.own;
            // All processes of a database have the same piece of memory in common.
            shared[place] = memory.shared.max(shared[place]);
        }
        self.had = had;
        let models = models();
        if let (Some(models), Some(at), Some(hub)) = (models, place(UsedBy::Models), place(UsedBy::Hub)) {
            // Their threads end when nobody has needed them for a while.
            let time = models.saturating_sub(std::mem::replace(&mut self.models_had, models)) as f32;
            look.by[at] = time.min(look.by[hub]);
            look.by[hub] -= look.by[at];
        }
        self.memory = std::array::from_fn(|at| Some(own[at] + shared[at]).filter(|all| *all > 0));
        self.looks.push_back(look);
        if self.looks.len() > MOST {
            self.looks.pop_front();
        }
    }

    /// During the last minutes, the most first.
    pub fn lately(&self) -> Vec<Use> {
        self.during(LATELY)
    }

    /// During the last hour, or as long as there is.
    pub fn in_the_last_hour(&self) -> Vec<Use> {
        self.during(MOST)
    }

    fn during(&self, looks: usize) -> Vec<Use> {
        let mut uses = shares(self.looks.iter().rev().take(looks));
        for one in &mut uses {
            one.memory = place(one.by).and_then(|at| self.memory[at]);
        }
        // Who neither runs nor has run is not there.
        uses.retain(|one| one.memory.is_some() || one.busy > 0.);
        uses
    }

    fn whose(&self, process: &Process, database: Option<Pid>) -> Option<UsedBy> {
        let hub = Pid::from_u32(std::process::id());
        if process.pid() == hub {
            return Some(UsedBy::Hub);
        }
        // Linux cuts long names off.
        if process.name().to_string_lossy().starts_with("homehub-smart-h") {
            return Some(UsedBy::SmartHome);
        }
        let parent = |process: &&Process| process.parent().and_then(|parent| self.system.process(parent));
        // What starts the database ends right away, so the hub isn't above it.
        std::iter::successors(Some(process), parent).take(20).find_map(|process| match process.pid() {
            pid if Some(pid) == database => Some(UsedBy::Database),
            pid if pid == hub => Some(UsedBy::Started),
            _ => None,
        })
    }
}

fn place(by: UsedBy) -> Option<usize> {
    KNOWN.iter().position(|known| *known == by)
}

/// Each share of the whole processor, the most first.
fn shares<'a>(looks: impl Iterator<Item = &'a Look>) -> Vec<Use> {
    let mut all = Look::default();
    for look in looks {
        all.there += look.there;
        all.used += look.used;
        all.by.iter_mut().zip(look.by).for_each(|(all, one)| *all += one);
    }
    if all.there <= 0. {
        return Vec::new();
    }
    let others = (all.used - all.by.iter().sum::<f32>()).max(0.);
    let uses = KNOWN.into_iter().zip(all.by).chain([(UsedBy::Other, others)]);
    let share = |(by, time): (UsedBy, f32)| Use { by, busy: (time / all.there).clamp(0., 1.), memory: None };
    let mut uses: Vec<_> = uses.map(share).collect();
    uses.sort_by(|one, other| other.busy.total_cmp(&one.busy));
    uses
}

/// In bytes.
struct Memory {
    own: u64,
    /// What others can have as well.
    shared: u64,
}

fn memory(pid: Pid, process: &Process) -> Memory {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok().filter(|_| cfg!(target_os = "linux"));
    let Some(status) = status else {
        // On Windows, this is what belongs to nobody else.
        let own = if cfg!(windows) { process.virtual_memory() } else { process.memory() };
        return Memory { own, shared: 0 };
    };
    let kilobytes = |name: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or_default()
    };
    Memory { own: kilobytes("RssAnon:") * 1024, shared: (kilobytes("RssFile:") + kilobytes("RssShmem:")) * 1024 }
}

/// The time that the threads of the models have had so far, in milliseconds. Only Linux says it.
fn models() -> Option<u64> {
    let threads = std::fs::read_dir("/proc/self/task").ok()?;
    let time =
        threads.flatten().filter_map(|thread| time_of(&std::fs::read_to_string(thread.path().join("stat")).ok()?));
    Some(time.sum())
}

/// The name is in parentheses, and can have some of its own.
fn time_of(stat: &str) -> Option<u64> {
    /// On every kind of computer.
    const MILLISECONDS: u64 = 10;
    let (name, rest) = stat.split_once('(')?.1.rsplit_once(')')?;
    if !["rten-", "vision-"].iter().any(|model| name.starts_with(model)) {
        return None;
    }
    let mut times = rest.split_whitespace().skip(11).map(|time| time.parse::<u64>().ok());
    Some((times.next()?? + times.next()??) * MILLISECONDS)
}

#[cfg(test)]
mod tests {
    use std::{process::Command, sync::Arc, time::Duration};

    use super::*;

    #[test]
    fn what_is_left_is_somebody_elses() {
        let look = |hub, database| Look { there: 40_000., used: 20_000., by: [hub, 0., 0., database, 0.] };
        let shares = shares([look(4000., 12_000.), look(0., 12_000.)].iter());
        let shares: Vec<_> = shares.iter().map(|one| (one.by, one.busy)).take(3).collect();
        assert_eq!(shares, [(UsedBy::Database, 0.3), (UsedBy::Other, 0.15), (UsedBy::Hub, 0.05)]);
        assert!(super::shares([].iter()).is_empty());
    }

    #[test]
    fn only_threads_of_models_count() {
        let stat = |name: &str| format!("6251 ({name}) S 1 6251 6251 0 -1 4194304 6 0 0 0 120 30 0 0 20 0 1 0 99");
        assert_eq!(time_of(&stat("rten-0")), Some(1500));
        assert_eq!(time_of(&stat("tokio-rt-worker")), None);
        assert_eq!(time_of(&stat("odd) name (")), None);
    }

    #[test]
    fn this_program_uses_something() {
        let mut uses = Uses::new(Arc::new(|| None)).unwrap();
        let began = Instant::now();
        let mut turns = 0_u64;
        while began.elapsed().as_millis() < 400 {
            turns = std::hint::black_box(turns + 1);
        }
        uses.look(1., 1);
        let now = uses.lately();
        let hub = now.iter().find(|one| one.by == UsedBy::Hub).unwrap();
        assert!(hub.busy > 0.3 && hub.memory.is_some_and(|memory| memory > 100_000), "{now:?}");
    }

    #[test]
    fn programs_are_told_apart_and_threads_are_none() {
        // A second one that waits, and only ends when somebody ends it.
        let wait = |program: &str, arguments: &[&str]| {
            Command::new(program).args(arguments).stdin(std::process::Stdio::piped()).spawn().unwrap()
        };
        let start = || if cfg!(windows) { wait("cmd", &["/Q", "/K"]) } else { wait("sleep", &["60"]) };
        let _thread = std::thread::spawn(|| std::thread::sleep(Duration::from_secs(5)));
        let who = |uses: &mut Uses| {
            std::thread::sleep(Duration::from_millis(50));
            uses.look(0.5, 4);
            let mut all: Vec<_> = uses.lately().into_iter().filter(|one| one.memory.is_some()).collect();
            all.sort_by_key(|one| place(one.by));
            all.into_iter().map(|one| one.by).collect::<Vec<_>>()
        };

        let mut database = start();
        let number = database.id();
        let mut uses = Uses::new(Arc::new(move || Some(number))).unwrap();
        assert_eq!(who(&mut uses), [UsedBy::Hub, UsedBy::Database]);

        let mut tool = start();
        assert_eq!(who(&mut uses), [UsedBy::Hub, UsedBy::Database, UsedBy::Started]);
        for program in [&mut database, &mut tool] {
            program.kill().unwrap();
            program.wait().unwrap();
        }
    }
}
