//! How the computer of the hub is doing, in words.

use std::ops::Range;

use hub_protocol::machine::{LogLevel, LogLine, LogPart, Machine, Moment, Space, Use, UsedBy};
use hub_words::{Region, day_name, size};
use jiff::{Timestamp, ZonedDateTime};

/// From here on, small computers slow down to cool off.
const HOT: f32 = 85.;
/// The system needs some space for itself, and a database that can't write stops.
const ALMOST_FULL: u64 = 3_000_000_000;

/// Something about the computer that has a share of a whole.
#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub title: &'static str,
    pub words: String,
    /// How much of it is in use, from 0 to 1.
    pub used: f32,
    pub is_bad: bool,
    /// The same during the last day, from 0 to 1.
    pub day: Vec<f32>,
}

/// What it is, such as `Debian GNU/Linux 13, 4 cores. On since yesterday at 14:10.`
pub fn about(machine: &Machine, now: &ZonedDateTime, region: &Region) -> (String, String) {
    let title = if machine.model.is_empty() { "Hub computer".into() } else { machine.model.clone() };
    let cores = (machine.cores > 0).then(|| format!("{} cores", machine.cores));
    let parts = [Some(machine.system.clone()), Some(machine.processor.clone()), cores];
    let mut words = parts.into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
    let since = |what: &str, at: Option<Timestamp>| at.map(|at| format!(" {what} {}.", region.ago(at, now)));
    words.push('.');
    words.extend(since("Turned on", machine.on_since));
    words.extend(since("The hub started", machine.hub_since));
    (title, words.trim_start_matches('.').trim().to_owned())
}

pub fn shares(machine: &Machine) -> Vec<Share> {
    let percent = |share: f32| format!("{:.0}%", share * 100.);
    let of_memory = |moment: &Moment| moment.memory as f32 / machine.memory.max(1) as f32;
    let day = |share: &dyn Fn(&Moment) -> f32| machine.day.iter().map(share).collect::<Vec<_>>();
    let highest = |day: &[f32]| {
        let highest = day.iter().copied().reduce(f32::max);
        highest.map(|highest| format!(" Highest in the last 24 hours: {}.", percent(highest))).unwrap_or_default()
    };
    let now = machine.now.as_ref();
    let processor = now.map(|now| {
        let day = day(&|moment| moment.busy);
        let words = format!("{} in use.{}", percent(now.busy), highest(&day));
        Share { title: "Processor", words, used: now.busy, is_bad: false, day }
    });
    let memory = now.filter(|_| machine.memory > 0).map(|now| {
        let day = day(&of_memory);
        let used = of_memory(now);
        let words = format!("{} of {} in use.{}", size(now.memory as i64), size(machine.memory as i64), highest(&day));
        Share { title: "Memory", words, used, is_bad: used > 0.93, day }
    });
    let storage = machine.storage.filter(|space| space.total > 0).map(|space| Share {
        title: "Storage",
        words: format!(
            "{} of {} available.{}",
            size(space.free as i64),
            size(space.total as i64),
            if machine.on_card {
                " On a memory card, which is slower and wears out sooner than built-in storage."
            } else {
                ""
            }
        ),
        used: 1. - space.free as f32 / space.total as f32,
        is_bad: is_almost_full(space),
        day: Vec::new(),
    });
    [processor, memory, storage].into_iter().flatten().collect()
}

/// What has used the computer lately, each with how much of it. Empty if the hub doesn't say.
pub fn uses(machine: &Machine) -> Vec<(&'static str, Vec<String>)> {
    let words = |one: &Use| {
        let share = match one.busy {
            busy if busy < 0.005 => "Less than 1% of the processor".into(),
            busy => format!("{:.0}% of the processor", busy * 100.),
        };
        match one.memory {
            Some(memory) => format!("{share}, {} of memory", size(memory as i64)),
            None => share,
        }
    };
    let about = |by| {
        Some(match by {
            UsedBy::Models => {
                "They run on the hub for search, photos and recordings. Their memory is part of the hub's."
            }
            UsedBy::Started => "Started by the hub, such as the assistant's browser.",
            UsedBy::Other => "The system and programs that aren't part of your hub.",
            UsedBy::Hub | UsedBy::SmartHome | UsedBy::Database => return None,
        })
    };
    let name = |by| match by {
        UsedBy::Hub => "Hub",
        UsedBy::Models => "AI models",
        UsedBy::SmartHome => "Smart home",
        UsedBy::Database => "Database",
        UsedBy::Started => "Tools",
        UsedBy::Other => "Other",
    };
    let line = |one: &Use| (name(one.by), [Some(words(one)), about(one.by).map(str::to_owned)]);
    machine.uses.iter().map(line).map(|(name, words)| (name, words.into_iter().flatten().collect())).collect()
}

/// Nothing if the computer doesn't say how warm it is.
pub fn heat(machine: &Machine, region: &Region) -> Option<(String, bool)> {
    let now = machine.now?.celsius?;
    let highest = machine.day.iter().filter_map(|moment| moment.celsius).fold(now, f32::max);
    let degrees = |celsius: f32| region.temperature(celsius.into());
    let words = format!("{}. Highest in the last 24 hours: {}.", degrees(now), degrees(highest));
    Some((words, now >= HOT))
}

/// What somebody should do something about, a title and how.
pub fn troubles(machine: &Machine) -> Vec<(&'static str, String)> {
    let full = machine.storage.filter(|space| is_almost_full(*space)).map(|space| {
        let words = format!(
            "Only {} is available. Without storage, the hub can't save anything. Delete files you don't need, or move \
             your files to an external disk.",
            size(space.free as i64)
        );
        ("The hub's storage is almost full", words)
    });
    let hot = machine.now.and_then(|now| now.celsius).filter(|celsius| *celsius >= HOT).map(|_| {
        let words = "It slows down to cool off. Put it where air can move around it, and not on top of other devices.";
        ("The hub computer is too hot", words.to_owned())
    });
    [full, hot].into_iter().flatten().collect()
}

fn is_almost_full(space: Space) -> bool {
    space.free < ALMOST_FULL.min(space.total / 10)
}

/// What people call a program that has a log.
pub fn log_name(part: LogPart) -> &'static str {
    match part {
        LogPart::Hub => "Hub",
        LogPart::SmartHome => "Smart home",
        LogPart::Keeper => "Startup and updates",
        LogPart::Other => "Other",
    }
}

/// A log as one text, to read, search and copy.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogText {
    pub text: String,
    /// How many rows it has.
    pub rows: usize,
    /// The rows of each warning and error.
    pub problems: Vec<(Range<usize>, LogLevel)>,
}

impl LogText {
    /// Every day has a heading, and every line the time that it is for whoever reads it.
    pub fn of(lines: &[LogLine], now: &ZonedDateTime, region: &Region) -> Self {
        let clock = if region.clock_24 { "%H:%M:%S" } else { "%-I:%M:%S %P" };
        let (mut rows, mut problems, mut day) = (Vec::new(), Vec::new(), None);
        for line in lines {
            let at = line.at.to_zoned_datetime(now.time_zone().clone());
            if day != Some(at.date()) {
                if day.is_some() {
                    rows.push(String::new());
                }
                day = Some(at.date());
                rows.push(day_name(at.date(), now.date()));
            }
            let level = match line.level {
                LogLevel::Error => "Error: ",
                LogLevel::Warning => "Warning: ",
                LogLevel::Info | LogLevel::Detail => "",
            };
            let first = rows.len();
            let mut words = line.words.lines();
            rows.push(format!("{}  {level}{}", at.strftime(clock), words.next().unwrap_or_default()));
            rows.extend(words.map(|more| format!("    {more}")));
            if line.level.is_problem() {
                problems.push((first..rows.len(), line.level));
            }
        }
        Self { text: rows.join("\n"), rows: rows.len(), problems }
    }

    pub fn level_of(&self, row: usize) -> Option<LogLevel> {
        let at = self.problems.partition_point(|(rows, _)| rows.end <= row);
        self.problems.get(at).filter(|(rows, _)| rows.contains(&row)).map(|(_, level)| *level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> Machine {
        let at = Timestamp::from_second(1_800_000_000).unwrap();
        let moment = |busy, memory, celsius| Moment { at, busy, memory, celsius: Some(celsius) };
        Machine {
            model: "Home Assistant Green".into(),
            system: "Debian GNU/Linux 13".into(),
            cores: 4,
            memory: 4_000_000_000,
            storage: Some(Space { total: 32_000_000_000, free: 20_000_000_000 }),
            on_since: Some(at),
            hub_since: Some(at),
            now: Some(moment(0.12, 1_000_000_000, 51.)),
            day: vec![moment(0.1, 900_000_000, 48.), moment(0.8, 2_000_000_000, 62.)],
            ..Default::default()
        }
    }

    #[test]
    fn a_small_computer_in_words() {
        let now = Timestamp::from_second(1_800_000_120).unwrap().to_zoned_datetime(jiff::tz::TimeZone::UTC);
        let machine = machine();
        let (title, words) = about(&machine, &now, &Region::from_locale("nb-NO"));
        assert_eq!(title, "Home Assistant Green");
        assert_eq!(words, "Debian GNU/Linux 13, 4 cores. Turned on 2 minutes ago. The hub started 2 minutes ago.");
        let words: Vec<_> =
            shares(&machine).into_iter().map(|share| (share.title, share.words, share.is_bad)).collect();
        assert_eq!(
            words,
            [
                ("Processor", "12% in use. Highest in the last 24 hours: 80%.".into(), false),
                ("Memory", "1.0 GB of 4.0 GB in use. Highest in the last 24 hours: 50%.".into(), false),
                ("Storage", "20.0 GB of 32.0 GB available.".to_owned(), false),
            ]
        );
        assert_eq!(
            heat(&machine, &Region::from_locale("nb-NO")).unwrap(),
            ("51°. Highest in the last 24 hours: 62°.".into(), false)
        );
        assert!(troubles(&machine).is_empty());
    }

    #[test]
    fn it_says_what_uses_it() {
        let uses = [
            Use { by: UsedBy::Hub, busy: 0.124, memory: Some(410_000_000) },
            Use { by: UsedBy::Models, busy: 0.05, memory: None },
            Use { by: UsedBy::SmartHome, busy: 0.004, memory: Some(60_000_000) },
        ];
        let words = super::uses(&Machine { uses: uses.into(), ..machine() });
        assert_eq!(words[0], ("Hub", vec!["12% of the processor, 410 MB of memory".to_owned()]));
        assert_eq!((words[1].0, words[1].1[0].as_str()), ("AI models", "5% of the processor"));
        assert_eq!(words[2].1, ["Less than 1% of the processor, 60 MB of memory"]);
        assert!(super::uses(&machine()).is_empty());
    }

    #[test]
    fn what_goes_wrong_is_said() {
        let mut machine = machine();
        machine.storage = Some(Space { total: 32_000_000_000, free: 1_000_000_000 });
        machine.now.as_mut().unwrap().celsius = Some(90.);
        assert_eq!(troubles(&machine).len(), 2);
        // A computer that says nothing about itself.
        let silent = Machine::default();
        assert!(shares(&silent).is_empty() && troubles(&silent).is_empty());
        assert!(heat(&silent, &Region::from_locale("nb-NO")).is_none());
    }

    #[test]
    fn a_log_says_when_it_was_for_whoever_reads_it() {
        let line = |at: &str, level, words: &str| LogLine { at: at.parse().unwrap(), level, words: words.into() };
        let lines = [
            line("2026-12-31T22:59:59Z", LogLevel::Info, "Before midnight"),
            line("2026-12-31T23:00:01Z", LogLevel::Error, "it crashed\nat a place"),
            line("2027-01-01T12:00:00Z", LogLevel::Warning, "The antenna is gone"),
        ];
        let now: ZonedDateTime = "2027-01-01T15:00[Europe/Oslo]".parse().unwrap();
        let log = LogText::of(&lines, &now, &Region::from_locale("nb-NO"));
        let text = "Yesterday\n23:59:59  Before midnight\n\nToday\n00:00:01  Error: it crashed\n    at a place\n\
                    13:00:00  Warning: The antenna is gone";
        assert_eq!((log.text.as_str(), log.rows), (text, 7));
        let levels: Vec<_> = (0..log.rows).map(|row| log.level_of(row)).collect();
        let (error, warning) = (Some(LogLevel::Error), Some(LogLevel::Warning));
        assert_eq!(levels, [None, None, None, None, error, error, warning]);
    }
}
