//! How the computer of the hub is doing, in words.

use hub_protocol::machine::{Machine, Moment, Space};
use hub_words::{Region, size};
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
}
