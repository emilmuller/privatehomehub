//! What the house notices: smoke, gas, water where there should be none, and the alarm. Everyone at home hears of it at
//! once. What is only good to know, such as an open window, stays on the page with the house.

use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    house::{Danger, Device},
    notices::{Notice, Thing, ThingKind, Weight},
};

use crate::Plugins;

fn notice(device: &Device, danger: Danger, asked: &Asked) -> Notice {
    let (kind, icon) = match danger {
        Danger::Smoke => ("smoke", "🔥"),
        Danger::Gas => ("gas", "⚠️"),
        Danger::CarbonMonoxide => ("carbon-monoxide", "⚠️"),
        Danger::Water => ("water", "💧"),
        Danger::Alarm => ("alarm", "🚨"),
    };
    let place = device.room.as_ref().unwrap_or(&device.name);
    let since = asked.at(device.changed_at);
    // The room alone does not say which of two sensors it is.
    let text = if *place == device.name { format!("{since}.") } else { format!("{}. {since}.", device.name) };
    Notice {
        // The next time is another matter, also for somebody who has dismissed this one.
        id: format!("{kind}:{}@{}", device.id, device.changed_at.as_second()),
        kind: kind.into(),
        icon: icon.into(),
        title: format!("{}: {place}", danger.words()),
        text,
        weight: Weight::Danger,
        at: Some(device.changed_at),
        people: vec![],
        private: false,
        about: Some(Thing::new(ThingKind::House, device.id)),
        opens: None,
        presses: vec![],
    }
}

fn notices(devices: &[Device], asked: &Asked) -> Vec<Notice> {
    devices.iter().filter_map(|device| Some(notice(device, device.danger()?, asked))).collect()
}

impl Lookout for Plugins {
    fn id(&self) -> &'static str {
        "house"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let devices = self.devices().await.map_err(|error| error.to_string())?;
            Ok(notices(&devices, asked))
        })
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::*;

    fn device(more: Value) -> Device {
        let mut device = json!({
            "id": Uuid::from_u128(1), "plugin": Uuid::nil(), "name": "Smoke detector", "kind": "sensor",
            "what": "smoke", "room": "Kitchen", "state": "on", "is_on": true, "reachable": true,
            "changed_at": "2026-12-24T02:12:00Z",
        });
        let more = more.as_object().unwrap().clone();
        device.as_object_mut().unwrap().extend(more);
        serde_json::from_value(device).unwrap()
    }

    fn seen(more: Value) -> Vec<Notice> {
        let zone = TimeZone::get("Europe/Copenhagen").unwrap();
        let now = "2026-12-24T02:13:00Z".parse().unwrap();
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone, clock_24: true };
        notices(&[device(more)], &asked)
    }

    #[test]
    fn smoke_says_where_and_since_when() {
        let [smoke] = seen(json!({})).try_into().unwrap();
        assert_eq!((smoke.title.as_str(), smoke.weight), ("Smoke: Kitchen", Weight::Danger));
        assert_eq!(smoke.text, "Smoke detector. Today at 03:12.");
        let [alone] = seen(json!({ "room": null })).try_into().unwrap();
        assert_eq!((alone.title.as_str(), alone.text.as_str()), ("Smoke: Smoke detector", "Today at 03:12."));
    }

    #[test]
    fn only_what_is_dangerous_now_counts() {
        assert!(seen(json!({ "is_on": false })).is_empty());
        assert!(seen(json!({ "reachable": false })).is_empty());
        assert!(seen(json!({ "what": "door" })).is_empty());
        assert_eq!(seen(json!({ "hidden": true })).len(), 1, "somebody hides a sensor to tidy up, not to miss this");
        // An alarm that is armed is on as well.
        let guard = |state| seen(json!({ "kind": "alarm", "what": null, "state": state })).len();
        assert_eq!((guard("armed_away"), guard("triggered")), (0, 1));
    }

    #[test]
    fn the_next_time_is_another_matter() {
        let id = |at: &str| seen(json!({ "changed_at": at })).remove(0).id;
        assert_ne!(id("2026-12-24T02:12:00Z"), id("2026-12-24T09:30:00Z"));
    }
}
