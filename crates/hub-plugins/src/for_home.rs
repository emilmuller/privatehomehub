//! What there is to say about the house on Home: that something is wrong, stands open, or is on.

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::{
    front::{HomeKind, HomeSize, HomeThing},
    house::{Device, DeviceKind},
};

use crate::Plugins;

impl Offers for Plugins {
    fn name(&self) -> &'static str {
        "house"
    }

    fn offers<'a>(&'a self, _: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async {
            let all = self.devices().await.map_err(|error| error.to_string())?;
            // People look for a lamp, and not for its plug.
            let (parts, devices): (Vec<Device>, Vec<Device>) = all.into_iter().partition(|one| one.part_of.is_some());
            // Somebody may have had the plug there before the lamp was added.
            let as_whole = |part: &Device| {
                let appliance = devices.iter().find(|device| Some(device.id) == part.part_of)?;
                Some(alone(&Device { id: part.id, ..appliance.clone() }))
            };
            let alone = devices.iter().map(alone).chain(parts.iter().filter_map(as_whole));
            Ok(offer(&devices).into_iter().chain(alone).collect())
        })
    }
}

/// One device, for whoever wants to have it there.
fn alone(device: &Device) -> Offer {
    const SIZES: [HomeSize; 3] = [HomeSize::Small, HomeSize::Medium, HomeSize::Large];
    let facts = [device.room.clone(), device.state.clone()].into_iter().flatten().collect::<Vec<_>>().join(". ");
    let thing = HomeThing::new(HomeKind::Device, device.id);
    Offer::new(thing, device.name.clone(), &SIZES).facts(facts).only_wanted()
}

/// None while there are no devices.
fn offer(devices: &[Device]) -> Option<Offer> {
    let there: Vec<&Device> = devices.iter().filter(|device| device.reachable).collect();
    let is = |device: &Device, whats: &[&str]| device.what.as_deref().is_some_and(|what| whats.contains(&what));
    let find = |wanted: &dyn Fn(&Device) -> bool| -> Vec<&Device> {
        there.iter().filter(|device| device.is_on == Some(true) && wanted(device)).copied().collect()
    };
    let seen = |device: &Device| !device.hidden;
    let place = |device: &Device| device.room.clone().unwrap_or_else(|| device.name.clone());

    // This counts for hidden ones too.
    let danger = find(&|device| {
        device.kind == DeviceKind::Sensor && is(device, &["smoke", "gas", "carbon_monoxide", "moisture"])
            || device.kind == DeviceKind::Alarm && device.state.as_deref() == Some("triggered")
    });
    let danger = danger.first().map(|device| {
        let what = match device.what.as_deref() {
            Some("smoke") => "Smoke",
            Some("gas") => "Gas",
            Some("carbon_monoxide") => "Carbon monoxide",
            Some("moisture") => "Water",
            _ => "Alarm",
        };
        format!("{what}: {}", place(device))
    });
    let unlocked = find(&|device| seen(device) && device.kind == DeviceKind::Lock);
    let open = find(&|device| {
        seen(device)
            && match device.kind {
                DeviceKind::Cover => is(device, &["garage", "gate", "door"]),
                DeviceKind::Sensor => is(device, &["door", "window", "opening", "garage_door"]),
                _ => false,
            }
    });
    let mut minds: Vec<String> = unlocked.iter().map(|device| format!("{} is unlocked", device.name)).collect();
    minds.extend(open.iter().map(|device| match &device.room {
        Some(room) => format!("{} is open ({room})", device.name),
        None => format!("{} is open", device.name),
    }));
    let lamps = find(&|device| seen(device) && device.kind == DeviceKind::Light).len();
    let playing = there
        .iter()
        .any(|device| seen(device) && device.kind == DeviceKind::Media && device.state.as_deref() == Some("playing"));
    let mut rest = Vec::new();
    match lamps {
        0 => {}
        1 => rest.push("1 light is on".to_owned()),
        many => rest.push(format!("{many} lights are on")),
    }
    if playing {
        rest.push("Music is playing".into());
    }

    let (worth, why) = match (&danger, minds.first(), rest.first()) {
        // It is a notice, too, which nobody can overlook.
        (Some(danger), _, _) => (Worth::Matters, danger.clone()),
        (None, Some(mind), _) => (Worth::Useful, mind.clone()),
        (None, None, Some(rest)) => (Worth::Usual, rest.clone()),
        _ => (Worth::Little, "Everything is off and closed".to_owned()),
    };
    let facts: Vec<String> = danger.into_iter().chain(minds).chain(rest).collect();
    let facts = if facts.is_empty() { why.clone() } else { facts.join(". ") };
    let offer = Offer::new(HomeKind::House, "Smart home", &[HomeSize::Small, HomeSize::Medium]);
    (!devices.is_empty()).then(|| offer.facts(facts).worth(worth, why))
}
