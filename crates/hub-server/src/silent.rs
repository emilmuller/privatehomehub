//! Devices of the house that haven't answered for a day. Administrators hear of all of them together, and only once.

use std::collections::BTreeMap;

use hub_notice::{Answer, Asked, Lookout};
use hub_plugins::Plugins;
use hub_protocol::{
    house::Device,
    notices::{Notice, Thing, ThingKind, Weight},
};
use hub_vault::Vault;
use hub_words::{listed_in_short, many};
use jiff::{SignedDuration, Timestamp};

/// Batteries are changed and routers restart. Before this, it isn't worth a word.
const PATIENCE: SignedDuration = SignedDuration::from_hours(24);

pub struct SilentDevices {
    vault: Vault,
    plugins: Plugins,
}

impl SilentDevices {
    pub fn new(vault: Vault, plugins: Plugins) -> Self {
        Self { vault, plugins }
    }
}

fn notice(devices: &[Device], asked: &Asked) -> Option<Notice> {
    // One device can have several parts, and all of them are silent together.
    let mut silent: BTreeMap<_, (&Device, Timestamp)> = BTreeMap::new();
    for device in devices.iter().filter(|device| !device.reachable && !device.hidden && !device.minor) {
        let Some(since) = device.silent_since.filter(|since| asked.now.duration_since(*since) >= PATIENCE) else {
            continue;
        };
        silent.entry(device.details.inside.unwrap_or(device.id)).or_insert((device, since));
    }
    let mut silent: Vec<_> = silent.into_values().collect();
    silent.sort_by_key(|(device, since)| (std::cmp::Reverse(*since), device.id));
    let (last, since) = *silent.first()?;
    let (title, text) = match silent.as_slice() {
        [_] => {
            let day = asked.on(asked.day_of(since));
            let since = day.strip_prefix("on ").unwrap_or(&day);
            let words = "Check that it has power, or a battery that isn't empty.";
            (format!("“{}” is offline", last.name), format!("Since {since}. {words}"))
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
    Some(Notice {
        // Whoever has read it hears of it again when another one is silent, and not when one of them is back.
        id: format!("offline:{}@{}", last.id, since.as_second()),
        kind: "offline".into(),
        icon: "🔌".into(),
        title,
        text,
        weight: Weight::Matters,
        at: Some(since),
        people: vec![],
        private: false,
        about: Some(Thing::new(ThingKind::House, last.id)),
        opens: None,
        presses: vec![],
    })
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
            Ok(notice(&devices, asked).into_iter().collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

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
        notice(devices, &asked).map(|notice| (notice.id, notice.title, notice.text))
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
}
