//! What a change of an automation would do, as days that people can compare: one line for each day, and what the device
//! did from morning to evening.

use hub_protocol::house::{DeviceKind, Preview, PreviewDevice, PreviewStep};
use hub_words::Region;
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};

use super::{exactly, measure, plain};

/// A day, and what the device did on it before the change and after it.
#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    pub label: String,
    pub before: Vec<Stretch>,
    pub after: Vec<Stretch>,
}

impl Day {
    pub fn is_different(&self) -> bool {
        self.before != self.after
    }
}

/// A part of the day in which a device was the same all the time. Whatever is off isn't there.
#[derive(Debug, Clone, PartialEq)]
pub struct Stretch {
    /// Shares of the day, from 0 at midnight to 1.
    pub from: f32,
    pub to: f32,
    /// How much of it, up to 1: a lamp at 40% is 0.4.
    pub strength: f32,
    /// What it was, if on and off don't say enough, such as `21°`.
    pub label: Option<String>,
}

/// How a device is at a step: how much of it there is, and what it's called. None if it's off.
fn look(step: &PreviewStep, kind: DeviceKind, unit: Option<&str>, region: &Region) -> Option<(f32, Option<String>)> {
    if step.is_on == Some(false) {
        return None;
    }
    if let Some(target) = step.target {
        let strength = match (kind, unit) {
            (_, Some("%")) => target / 100.,
            // Homes are between 5° and 25°, which is 41 °F and 77 °F.
            (DeviceKind::Climate, Some("°F")) => (target - 41.) / 36.,
            (DeviceKind::Climate, _) => (target - 5.) / 20.,
            _ => 0.6,
        };
        return Some((strength.clamp(0.2, 1.) as f32, Some(measure(target, unit, region))));
    }
    if let Some(mode) = &step.mode
        && (kind == DeviceKind::Setting || step.is_on.is_none())
    {
        return Some((0.6, Some(plain(mode))));
    }
    match step.level {
        Some(level) if level <= 0. => None,
        Some(level) if level < 100. => {
            Some((level as f32 / 100., Some(exactly(&level.round().into(), Some("%"), region))))
        }
        _ => (step.is_on == Some(true) || step.level.is_some()).then_some((1., None)),
    }
}

fn start(day: Date, zone: &TimeZone) -> Timestamp {
    zone.to_timestamp(day.at(0, 0, 0, 0)).unwrap_or_default()
}

/// What the steps are between two moments.
fn stretches(
    steps: &[PreviewStep],
    device: &PreviewDevice,
    (from, to): (Timestamp, Timestamp),
    until: Timestamp,
    region: &Region,
) -> Vec<Stretch> {
    let share = |at: Timestamp| (at.duration_since(from).as_secs_f64() / to.duration_since(from).as_secs_f64()) as f32;
    let mut all: Vec<Stretch> = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let end = steps.get(index + 1).map_or(until, |next| next.at).min(to).min(until);
        let begin = step.at.max(from);
        let Some((strength, label)) = look(step, device.kind, device.unit.as_deref(), region).filter(|_| begin < end)
        else {
            continue;
        };
        let new = Stretch { from: share(begin), to: share(end), strength, label };
        match all.last_mut() {
            Some(last) if last.to == new.from && (last.strength, &last.label) == (new.strength, &new.label) => {
                last.to = new.to
            }
            _ => all.push(new),
        }
    }
    all
}

/// Such as `Today` or `Tue 29`, because many of them stand below each other.
fn short_day(day: Date, today: Date) -> String {
    match (today - day).get_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => day.strftime("%a %-d").to_string(),
    }
}

/// The days of a preview, the newest first. The ones after it was stopped aren't there.
pub fn days(device: &PreviewDevice, preview: &Preview, zone: &TimeZone, region: &Region) -> Vec<Day> {
    let day_of = |at: Timestamp| zone.to_datetime(at).date();
    let (first, today) = (day_of(preview.from), day_of(preview.to));
    let mut days = Vec::new();
    let mut day = day_of(preview.end());
    while day >= first {
        let next = day.saturating_add(1.day());
        let span = (start(day, zone), start(next, zone));
        let of = |steps: &[PreviewStep]| stretches(steps, device, span, preview.end(), region);
        days.push(Day { label: short_day(day, today), before: of(&device.before), after: of(&device.after) });
        day = day.saturating_sub(1.day());
    }
    days
}

/// For how many hours of a day a device was on, on average.
fn hours(steps: &[PreviewStep], preview: &Preview) -> f64 {
    let all = preview.end().duration_since(preview.from).as_secs_f64();
    let on = steps.iter().enumerate().filter(|(_, step)| step.is_on == Some(true)).map(|(index, step)| {
        let end = steps.get(index + 1).map_or(preview.end(), |next| next.at);
        end.duration_since(step.at).as_secs_f64()
    });
    if all > 0. { on.sum::<f64>() / all * 24. } else { 0. }
}

/// Such as `4 h 30 min`.
fn length(hours: f64) -> String {
    let minutes = (hours * 60.).round() as i64;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// What it comes to, in a sentence: `On for 4 h a day instead of 6 h`. With the same before and after, only how it is.
pub fn sum(device: &PreviewDevice, preview: &Preview) -> String {
    let is_switched = |steps: &[PreviewStep]| steps.iter().any(|step| step.is_on.is_some());
    let changes = |steps: &[PreviewStep]| match steps.len().saturating_sub(1) {
        0 => "No changes".to_owned(),
        1 => "1 change".to_owned(),
        more => format!("{more} changes"),
    };
    let (before, after) = (&device.before[..], &device.after[..]);
    if !(is_switched(before) || is_switched(after)) {
        return match device.is_different {
            true if changes(before) != changes(after) => {
                format!("{} instead of {}", changes(after), changes(before).to_lowercase())
            }
            true => "Changes at other times".into(),
            false => changes(after),
        };
    }
    let word = match device.kind {
        DeviceKind::Cover | DeviceKind::Valve => "Open",
        _ => "On",
    };
    let (was, is) = (length(hours(before, preview)), length(hours(after, preview)));
    match device.is_different {
        true if before.is_empty() => format!("{word} for {is} a day"),
        true if was != is => format!("{word} for {is} a day instead of {was}"),
        true => format!("{word} for {is} a day, at other times"),
        false => format!("{word} for {is} a day"),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::PreviewStep;

    use super::*;

    fn at(text: &str) -> Timestamp {
        format!("{text}:00+01:00").parse().unwrap()
    }

    fn steps(all: &[(&str, bool)]) -> Vec<PreviewStep> {
        all.iter()
            .map(|(text, is_on)| PreviewStep { at: at(text), is_on: Some(*is_on), ..PreviewStep::default() })
            .collect()
    }

    fn preview() -> Preview {
        Preview { from: at("2026-12-29T12:00"), to: at("2026-12-31T12:00"), ..Preview::default() }
    }

    #[test]
    fn each_day_has_a_line() {
        let zone = TimeZone::fixed(jiff::tz::offset(1));
        let before = steps(&[("2026-12-29T12:00", false), ("2026-12-29T18:00", true), ("2026-12-30T06:00", false)]);
        let after = steps(&[("2026-12-29T12:00", false), ("2026-12-29T21:00", true), ("2026-12-30T06:00", false)]);
        let device =
            PreviewDevice { kind: DeviceKind::Light, is_different: true, before, after, ..PreviewDevice::default() };
        let days = days(&device, &preview(), &zone, &Region::from_locale("en-GB"));
        assert_eq!(days.iter().map(|day| day.label.as_str()).collect::<Vec<_>>()[..2], ["Today", "Yesterday"]);
        let spans = |all: &[Stretch]| all.iter().map(|one| (one.from, one.to)).collect::<Vec<_>>();
        assert_eq!((spans(&days[2].before), spans(&days[2].after)), (vec![(0.75, 1.)], vec![(0.875, 1.)]));
        assert_eq!(spans(&days[1].before), [(0., 0.25)]);
        assert!(days[2].is_different() && !days[1].is_different() && days[0].before.is_empty());
        assert_eq!(sum(&device, &preview()), "On for 4 h 30 min a day instead of 6 h");
    }

    /// What took too long ends earlier, and nobody mistakes its last day for today.
    #[test]
    fn a_replay_can_end_earlier() {
        let zone = TimeZone::fixed(jiff::tz::offset(1));
        let stopped = Preview { stopped_at: Some(at("2026-12-30T12:00")), ..preview() };
        let after = steps(&[("2026-12-29T12:00", false), ("2026-12-30T06:00", true)]);
        let device = PreviewDevice { kind: DeviceKind::Light, after, ..PreviewDevice::default() };
        let days = days(&device, &stopped, &zone, &Region::from_locale("en-GB"));
        assert_eq!(days.iter().map(|day| day.label.as_str()).collect::<Vec<_>>(), ["Yesterday", "Tue 29"]);
        assert_eq!((days[0].after[0].from, days[0].after[0].to), (0.25, 0.5));
        assert_eq!(sum(&device, &stopped), "On for 6 h a day");
    }

    #[test]
    fn what_a_device_was_set_to_is_in_it() {
        let region = Region::from_locale("nb-NO");
        let warm = PreviewStep { target: Some(21.), is_on: Some(true), ..PreviewStep::default() };
        assert_eq!(look(&warm, DeviceKind::Climate, Some("°C"), &region), Some((0.8, Some("21°".into()))));
        let dim = PreviewStep { level: Some(40.), is_on: Some(true), ..PreviewStep::default() };
        assert_eq!(look(&dim, DeviceKind::Light, None, &region), Some((0.4, Some("40%".into()))));
        let bright = PreviewStep { target: Some(40.), ..PreviewStep::default() };
        assert_eq!(look(&bright, DeviceKind::Setting, Some("%"), &region), Some((0.4, Some("40%".into()))));
        let mode = PreviewStep { mode: Some("Vacation".into()), ..PreviewStep::default() };
        assert_eq!(look(&mode, DeviceKind::Setting, None, &region), Some((0.6, Some("Vacation".into()))));
        let off = PreviewStep { is_on: Some(false), level: Some(40.), ..PreviewStep::default() };
        assert_eq!(look(&off, DeviceKind::Light, None, &region), None);
        let step = |hour: u32, mode: &str| PreviewStep {
            at: at(&format!("2026-12-30T{hour:02}:00")),
            mode: Some(mode.into()),
            ..PreviewStep::default()
        };
        let (before, after) =
            (vec![step(1, "Normal")], vec![step(1, "Normal"), step(8, "Vacation"), step(9, "Normal")]);
        let device =
            PreviewDevice { kind: DeviceKind::Setting, is_different: true, before, after, ..PreviewDevice::default() };
        assert_eq!(sum(&device, &preview()), "2 changes instead of no changes");
    }
}
