//! Devices of the house that haven't answered for a day. Administrators hear of all of them together, and only once. A
//! sensor that would warn of smoke or water doesn't wait that long, and has a notice of its own.

use std::{cmp::Reverse, collections::BTreeSet};

use hub_notice::{Answer, Asked, Lookout};
use hub_plugins::Plugins;
use hub_protocol::{
    house::{Device, DeviceKind, is_offline_with_appliance},
    notices::{Notice, Thing, ThingKind, Weight},
};
use hub_vault::Vault;
use hub_words::{listed, listed_in_short, many};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

/// Batteries are changed and routers restart. Before this, it isn't worth a word.
const PATIENCE: SignedDuration = SignedDuration::from_hours(24);
/// The same for a sensor that would warn of smoke or water. Nobody would hear of that meanwhile.
const PATIENCE_WITH_GUARDS: SignedDuration = SignedDuration::from_hours(2);

pub struct SilentDevices {
    vault: Vault,
    plugins: Plugins,
}

impl SilentDevices {
    pub fn new(vault: Vault, plugins: Plugins) -> Self {
        Self { vault, plugins }
    }
}

fn notices(devices: &[Device], asked: &Asked) -> Vec<Notice> {
    // What an automation makes is only gone when the automation is, and that one says so itself.
    let is_watched = |device: &&Device| {
        !device.reachable
            && !device.hidden
            // TVs and speakers are without power on purpose, for example while everyone is asleep.
            && device.kind != DeviceKind::Media
            && device.details.made_by.is_none()
            && !is_offline_with_appliance(device, devices)
    };
    let mut silent: Vec<(&Device, Timestamp)> =
        devices.iter().filter(is_watched).filter_map(|device| Some((device, device.silent_since?))).collect();
    silent.sort_by_key(|(device, since)| (Reverse(*since), device.id));
    let is_over = |since: Timestamp, patience| asked.now.duration_since(since) >= patience;

    // One device can have several parts, and all of them are silent together.
    let guards: BTreeSet<(Uuid, &str)> =
        silent.iter().filter(|(device, _)| device.watches_for().is_some()).map(|(device, _)| device.whole()).collect();
    let mut told = guards.clone();
    let others = silent.iter().filter(|(device, since)| !device.minor && is_over(*since, PATIENCE));
    let others: Vec<_> = others.filter(|(device, _)| told.insert(device.whole())).copied().collect();

    let parts = |guard: &(Uuid, &str)| -> Vec<_> {
        silent.iter().filter(|(device, _)| device.whole() == *guard).copied().collect()
    };
    let guards = guards.iter().map(parts).filter(|parts| is_over(parts[0].1, PATIENCE_WITH_GUARDS));
    guards.map(|parts| without_guard(&parts, asked)).chain(together(&others, asked)).collect()
}

/// The parts of one sensor that would have warned of something, such as smoke and carbon monoxide.
fn without_guard(parts: &[(&Device, Timestamp)], asked: &Asked) -> Notice {
    let watching = parts.iter().filter_map(|(device, _)| Some((device.name.as_str(), device.watches_for()?.words())));
    let (names, dangers): (Vec<_>, Vec<_>) = watching.map(|(name, words)| (name, words.to_lowercase())).unzip();
    let (device, since) = parts[0];
    let at = asked.at(since).replacen("Today", "today", 1);
    let help = device.help_if_offline();
    let text = format!("It hasn't answered since {at}, so the hub can't warn you of {}. {help}", listed(&dangers));
    offline(device, since, format!("“{}” is offline", names[0]), text, Weight::Urgent)
}

fn together(silent: &[(&Device, Timestamp)], asked: &Asked) -> Option<Notice> {
    let (last, since) = *silent.first()?;
    let (title, text) = match silent {
        [_] => {
            let day = asked.on(asked.day_of(since));
            let since = day.strip_prefix("on ").unwrap_or(&day);
            (format!("“{}” is offline", last.name), format!("Since {since}. {}", last.help_if_offline()))
        }
        several => {
            let names: Vec<_> = several.iter().map(|(device, _)| device.name.as_str()).collect();
            let words = "for more than a day. Check that they have power, or batteries that aren't empty.";
            (
                format!("{} are offline", many(names.len(), "device", "devices")),
                format!("{}, {words}", listed_in_short(&names)),
            )
        }
    };
    Some(offline(last, since, title, text, Weight::Matters))
}

fn offline(device: &Device, since: Timestamp, title: String, text: String, weight: Weight) -> Notice {
    Notice {
        // Whoever has read it hears of it again when another one is silent, and not when one of them is back.
        id: format!("offline:{}@{}", device.id, since.as_second()),
        kind: "offline".into(),
        icon: "🔌".into(),
        title,
        text,
        weight,
        at: Some(since),
        people: vec![],
        private: false,
        about: Some(Thing::new(ThingKind::House, device.id)),
        opens: None,
        presses: vec![],
    }
}

impl Lookout for SilentDevices {
    fn id(&self) -> &'static str {
        "silent-devices"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let in_charge = self.vault.in_charge().await.map_err(|error| error.to_string())?;
            // The others see it on the page of the house.
            if in_charge.iter().all(|(user, _)| *user != asked.user) {
                return Ok(vec![]);
            }
            let devices = self.plugins.devices().await.map_err(|error| error.to_string())?;
            Ok(notices(&devices, asked))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;
    use serde_json::json;

    fn device(number: u128, name: &str, silent_since: Option<&str>) -> Device {
        serde_json::from_value(json!({
            "id": Uuid::from_u128(number), "plugin": Uuid::nil(), "name": name, "kind": "switch", "reachable": silent_since.is_none(),
            "changed_at": "2026-06-23T12:00:00Z", "silent_since": silent_since,
        }))
        .unwrap()
    }

    fn seen(devices: &[Device]) -> Option<(String, String, String)> {
        let now = "2026-12-24T12:00:00Z".parse().unwrap();
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true };
        let mut all = notices(devices, &asked).into_iter();
        let first = all.next().map(|notice| (notice.id, notice.title, notice.text));
        assert_eq!(all.count(), 0);
        first
    }

    #[test]
    fn silent_devices_are_told_of_together_after_a_day() {
        let (long, today) = (Some("2026-12-22T11:00:00Z"), Some("2026-12-24T08:00:00Z"));
        assert_eq!(seen(&[device(1, "Lamp", None), device(2, "Plug", today)]), None);
        let (first, title, text) = seen(&[device(1, "Lamp", None), device(2, "Plug", long)]).unwrap();
        assert_eq!(title, "“Plug” is offline");
        assert!(text.starts_with("Since 22 December. "), "{text}");
        let two = [device(2, "Plug", long), device(3, "Blind", Some("2026-12-23T10:00:00Z"))];
        let (second, title, text) = seen(&two).unwrap();
        assert_eq!(title, "2 devices are offline");
        assert!(text.starts_with("Blind and Plug, for more than a day."), "{text}");
        assert_ne!(first, second, "another one is news");
        let hidden = Device { hidden: true, ..device(4, "Old", long) };
        assert_eq!(seen(&[hidden]), None);
    }

    #[test]
    fn parts_of_one_device_count_once() {
        let since = Some("2026-12-22T11:00:00Z");
        let mut parts = [device(1, "Sensor", since), device(2, "Sensor, humidity", since)];
        parts.iter_mut().for_each(|part| part.details.inside = Some(Uuid::from_u128(9)));
        assert_eq!(seen(&parts).unwrap().1, "“Sensor” is offline");
    }
    #[test]
    fn a_smoke_alarm_does_not_wait_a_day() {
        let guard = |number, name: &str, what: &str, since| {
            let mut device = device(number, name, Some(since));
            (device.kind, device.what) = (DeviceKind::Sensor, Some(what.into()));
            device.details.inside = Some(Uuid::from_u128(9));
            device
        };
        let recently = [guard(1, "Alarm in the hallway", "smoke", "2026-12-24T11:00:00Z")];
        assert_eq!(seen(&recently), None, "it may be a new battery");
        let since = "2026-12-24T08:00:00Z";
        let parts = [guard(1, "Alarm in the hallway", "smoke", since), guard(2, "Alarm, CO", "carbon_monoxide", since)];
        let (_, title, text) = seen(&parts).unwrap();
        assert_eq!(title, "“Alarm in the hallway” is offline");
        let expected =
            "It hasn't answered since today at 08:00, so the hub can't warn you of smoke and carbon monoxide.";
        assert!(text.starts_with(expected), "{text}");
    }

    #[test]
    fn a_lamp_is_offline_and_not_its_plug_as_well() {
        let since = Some("2026-12-22T11:00:00Z");
        let (mut lamp, mut plug) = (device(1, "Floor lamp", since), device(2, "Plug", since));
        (lamp.parts, plug.part_of) = (Some(vec![plug.id]), Some(lamp.id));
        assert_eq!(seen(&[lamp, plug]).unwrap().1, "“Floor lamp” is offline");
    }

    #[test]
    fn devices_of_automations_are_not_out_of_battery() {
        let mut made = device(1, "Thermostat upstairs", Some("2026-12-22T11:00:00Z"));
        made.details.made_by = Some("thermostats".into());
        assert_eq!(seen(&[made]), None);
    }

    #[test]
    fn a_tv_may_be_without_power() {
        let mut tv = device(1, "TV", Some("2026-12-22T11:00:00Z"));
        tv.kind = DeviceKind::Media;
        assert_eq!(seen(&[tv]), None);
    }
}
