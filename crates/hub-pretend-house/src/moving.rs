//! A made-up home in Home Assistant, to try how one moves here. The file with it is like a real backup, and its devices
//! connect after the import one after the other, as real ones do.

use std::{collections::BTreeMap, io, time::Duration};

use hub_house::SmartHome;
use hub_matter::{
    Controller, Keys,
    pretend::{Model, Network, Pretend, home_assistant},
};
use serde_json::{Value as Json, json};
use tar::{Builder, Header};
use tokio::time::sleep;

/// Its devices with their number in the network, their room, and whether that is a bulb or a plug.
const DEVICES: [(u64, &str, &str, bool); 5] = [
    (21, "Smart plug by the sofa", "living", false),
    (22, "Ceiling lamp 1", "living", true),
    (23, "Ceiling lamp 2", "living", true),
    (24, "Kitchen counter", "kitchen", true),
    (IN_THE_BOX, "Smart plug in the box", "kitchen", false),
];
/// Nobody ever hears from this one.
const IN_THE_BOX: u64 = 25;
/// Between two of them.
const PAUSE: Duration = Duration::from_secs(4);

/// An entity as Home Assistant writes it down, with what is special about this one.
fn entity(id: &str, platform: &str, more: Json) -> Json {
    let mut all = json!({ "id": format!("id of {id}"), "entity_id": id, "platform": platform });
    if let (Some(all), Json::Object(more)) = (all.as_object_mut(), more) {
        all.extend(more);
    }
    all
}

fn device((node, name, room, _): (u64, &str, &str, bool)) -> Json {
    let id = format!("deviceid_00000000000000AA-{node:016X}-MatterNodeDevice");
    json!({ "id": format!("d{node}"), "name": name, "identifiers": [["matter", id]], "area_id": room })
}

/// What turns each device on and off.
fn switch(node: u64, is_bulb: bool) -> String {
    format!("{}.device_{node}", if is_bulb { "light" } else { "switch" })
}

fn entity_of((node, _, _, is_bulb): (u64, &str, &str, bool)) -> Json {
    let kind = if is_bulb { "MatterLight" } else { "MatterPlug" };
    let unique = format!("00000000000000AA-{node:016X}-MatterNodeDevice-1-{kind}-6-0");
    let more = json!({ "unique_id": unique, "device_id": format!("d{node}"), "has_entity_name": true });
    entity(&switch(node, is_bulb), "matter", more)
}

/// Lamps that aren't smart themselves, and a group that is none.
fn helpers() -> [(&'static str, &'static str, Json); 4] {
    let shown = |node| json!({ "entity_id": switch(node, false), "invert": false, "target_domain": "light" });
    let group = |parts: [&str; 2], hides| json!({ "entities": parts, "hide_members": hides, "group_type": "light" });
    [
        ("Floor lamp", "light.floor_lamp", shown(21)),
        ("Ceiling lamp", "light.ceiling_lamp", group([&switch(22, true), &switch(23, true)], true)),
        ("Living room", "light.living_room", group(["light.ceiling_lamp", "light.floor_lamp"], false)),
        ("Christmas tree", "light.christmas_tree", shown(25)),
    ]
}

/// What the button did there.
const AUTOMATIONS: &str = "- id: '1'
  alias: Ceiling lamp with the button
  triggers:
  - trigger: state
    entity_id: event.button
  actions:
  - action: light.toggle
    target:
      entity_id: light.ceiling_lamp
";

/// The backup as people download it. Everything in it is made up, also the keys.
pub fn backup() -> io::Result<Vec<u8>> {
    let domain = |options: &Json| if options["entities"].is_array() { "group" } else { "switch_as_x" };
    let entries = helpers().map(|(name, _, options)| {
        json!({ "entry_id": name, "domain": domain(&options), "title": name, "options": options, "source": "user" })
    });
    let shown = helpers().map(|(name, id, options)| {
        entity(id, domain(&options), json!({ "unique_id": name, "original_name": name, "config_entry_id": name }))
    });
    let entities: Vec<Json> = DEVICES.map(entity_of).into_iter().chain(shown).collect();
    let areas = json!([
        { "id": "living", "name": "Living room", "floor_id": "ground" },
        { "id": "kitchen", "name": "Kitchen", "floor_id": "ground" },
    ]);
    let file = |name: &str, what: &str, all: Json| {
        (format!("data/.storage/core.{name}"), json!({ "data": { what: all } }).to_string().into_bytes())
    };
    let inside = archive([
        file("device_registry", "devices", DEVICES.map(device).into()),
        file("entity_registry", "entities", entities.into()),
        file("config_entries", "entries", entries.into()),
        file("area_registry", "areas", areas),
        file("floor_registry", "floors", json!([{ "floor_id": "ground", "name": "Ground floor", "level": 0 }])),
        ("data/automations.yaml".into(), AUTOMATIONS.into()),
    ])?;
    let keys = archive([("data/chip.json".into(), home_assistant().1.to_string().into_bytes())])?;
    let about = json!({ "name": "A made-up home", "protected": false });
    archive([
        ("./backup.json".into(), about.to_string().into_bytes()),
        ("./homeassistant.tar".into(), inside),
        ("./core_matter_server.tar".into(), keys),
    ])
}

fn archive<const COUNT: usize>(files: [(String, Vec<u8>); COUNT]) -> io::Result<Vec<u8>> {
    let mut builder = Builder::new(Vec::new());
    for (name, bytes) in files {
        let mut header = Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        builder.append_data(&mut header, name, bytes.as_slice())?;
    }
    builder.into_inner()
}

/// Lets somebody import the backup, for as long as this is asked. The devices from before stay as they are.
pub(crate) async fn moves_in(home: &SmartHome, network: &Network, keys: &Keys, matter: &Controller) {
    let mut there = BTreeMap::new();
    loop {
        home.begins_anew().await;
        home.change_keys().await;
        for (node, name, _, is_bulb) in DEVICES {
            matter.follow(node, None);
            if there.contains_key(&node) || node == IN_THE_BOX {
                continue;
            }
            sleep(PAUSE).await;
            let model = if is_bulb { Model::lamp(name) } else { Model::switched("Smart plug", 0x010A) };
            match Pretend::start(network, keys, node, model) {
                Ok(device) => {
                    matter.place(node, Some(device.place));
                    there.insert(node, device);
                }
                Err(error) => eprintln!("{name} can't connect: {error}"),
            }
        }
    }
}
