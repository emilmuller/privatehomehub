use std::time::Duration;

use anyhow::Context as _;
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        house::{ChangeDevice, Device, DeviceKind, NewAppliance, OWN, SaveAutomation},
        plugins::BuildPlugin,
        wiki::SaveWikiPage,
    },
};
use uuid::Uuid;

use crate::family::Family;

/// A plugin with devices that are only made up. They remember what they were told, so everything can be tried.
pub async fn build(owner: &Session) -> Result<(), Error> {
    let code = include_str!("house.js").to_owned();
    let why = "So that there is something to switch on".to_owned();
    owner.build_plugin(&BuildPlugin { id: None, code, why }).await.map(drop)
}

/// Lamps that aren't smart themselves: a tree on a plug, and one with two smart bulbs behind another plug.
pub async fn add_lamps(owner: &Session) -> Result<(), Error> {
    const LAMPS: [(&str, &str, &[&str]); 2] = [
        ("Christmas tree", "christmas_tree", &["Christmas tree"]),
        ("Floor lamp", "floor_lamp", &["Plug in the corner", "Upper bulb", "Lower bulb"]),
    ];
    let all = owner.house().await?;
    let is_new = |name: &str| all.iter().all(|device| !(device.is_appliance() && device.name == name));
    for (name, what, parts) in LAMPS.into_iter().filter(|(name, ..)| is_new(name)) {
        let part = |name: &&str| all.iter().find(|device| device.name == *name).map(|device| device.id);
        let parts = parts.iter().filter_map(part).collect();
        let (name, what, kind) = (name.into(), Some(what.into()), DeviceKind::Light);
        owner.add_appliance(&NewAppliance { name, kind, what, parts, room: None }).await?;
    }
    Ok(())
}

/// Whether the smart home of `hub-house` runs next to it, see its example `pretend`.
pub async fn has_smart_home(owner: &Session) -> bool {
    for _ in 0..50 {
        if owner.house().await.is_ok_and(|all| all.iter().any(|device| device.plugin == OWN)) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

const EVENING: &str = r#"import { keep, observable, percent, sun, time } from "home";
import { sofaLamp } from "devices";

export const brightness = observable(percent(40), { label: "Brightness in the evening" });

// From sunset until the last of us goes to bed.
keep(sofaLamp.isOn, () => sun.isDown() && time.isBetween("15:00", "23:30"), { label: "Light in the evening" });
keep(sofaLamp.level, brightness);
"#;

const EVENING_AND_MORNING: &str = r#"import { keep, observable, percent, sun, time } from "home";
import { sofaLamp } from "devices";

export const brightness = observable(percent(40), { label: "Brightness in the evening" });

// From sunset until the last of us goes to bed.
const isEvening = () => time.isBetween("15:00", "23:30");
// Emma gets up first, and it's dark until nine in winter.
const isMorning = () => time.isBetween("06:15", "08:00");

keep(sofaLamp.isOn, () => sun.isDown() && (isEvening() || isMorning()), { label: "Light when it's dark" });
keep(sofaLamp.level, () => (isMorning() ? percent(100) : brightness()));
"#;

const HALLWAY: &str = r#"import { celsius, keep, Mode, observable, tell, whenever } from "home";
import { bathroomHeating, heaterInTheHallway, outside } from "devices";

export const house = new Mode("House", ["At home", "Vacation"]);
export const coldFrom = observable(celsius(0), { label: "Heat the hallway below" });

// The pipe behind the hallway froze in January. It needs the heater when it's cold, also when nobody is there.
keep(heaterInTheHallway.isOn, () => outside.temperature() < coldFrom());

keep(bathroomHeating.targetTemperature, () => (house() === "Vacation" ? celsius(16) : undefined));
whenever(() => house() === "Vacation", () => tell("everyone", "The home is in vacation mode"), { label: "Vacation begins" });
"#;

const FRONT_DOOR: &str = r#"import { delayAsync, expect, tell, test, whenever } from "home";
import { frontDoor } from "devices";

whenever(frontDoor.opened, async () => {
  await delayAsync("10 min");
  if (frontDoor.isOpen()) tell("Bob", "The front door has been open for 10 minutes");
});

test("When the front door has been open for 10 minutes, Bob gets a notification", async (home) => {
  await home.setAsync(frontDoor.isOpen, true);
  await home.waitAsync("9 min");
  expect(home.messages.length === 0);
  await home.waitAsync("1 min");
  expect(home.messages.length === 1);
});

test("When somebody closes it before that, nobody gets one", async (home) => {
  await home.setAsync(frontDoor.isOpen, true);
  await home.waitAsync("5 min");
  await home.setAsync(frontDoor.isOpen, false);
  await home.waitAsync("1 h");
  expect(home.messages.length === 0);
});
"#;

async fn save(who: &Session, new: SaveAutomation) -> anyhow::Result<Uuid> {
    let name = new.name.clone();
    let saved = who.save_automation(&new).await?;
    let automation = saved.automation.with_context(|| format!("{name:?}: {:?}", saved.checked.mistakes))?;
    Ok(automation.id)
}

/// Where the devices of the simulated smart home are. Nobody has said it for the plug in the garage yet.
pub async fn arrange(owner: &Session) -> Result<(), Error> {
    const PLACES: [(&str, &str); 8] = [
        ("Heater in the hallway", "Hall"),
        ("Front door", "Hall"),
        ("Smoke alarm", "Hall"),
        ("Sofa lamp", "Living room"),
        ("Bedroom blind", "Bedroom"),
        ("Button at the bed", "Bedroom"),
        ("Bathroom heating", "Bathroom"),
        ("Outside", "Garden"),
    ];
    let all = owner.house().await?;
    for (name, room) in PLACES {
        // Such as “Outside temperature”. The other parts of it come along.
        let is_it = |device: &&Device| device.name.starts_with(name) && device.room.is_none() && device.plugin == OWN;
        if let Some(device) = all.iter().find(is_it) {
            let change = ChangeDevice { room: Some(room.into()), ..ChangeDevice::default() };
            owner.change_device(device.id, &change).await?;
        }
    }
    Ok(())
}

/// What the simulated smart home does automatically, with an earlier version, and a page of the wiki that shows one.
pub async fn automate(family: &Family) -> anyhow::Result<()> {
    let new = |name: &str, about: &str, code: &str, why: &str| SaveAutomation {
        name: Some(name.into()),
        about: Some(about.into()),
        code: Some(code.into()),
        why: why.into(),
        audience: Some(Audience::Home),
        ..SaveAutomation::default()
    };
    let light = new(
        "Light in the living room",
        "Turns on the sofa lamp when it gets dark, until 23:30.",
        EVENING,
        "Light in the evening",
    );
    let light = save(&family.bob, light).await?;
    let change = SaveAutomation {
        id: Some(light),
        about: Some("Turns on the sofa lamp when it's dark, in the morning and in the evening.".into()),
        code: Some(EVENING_AND_MORNING.into()),
        why: "Light in the morning, too, because Emma gets up at 06:15".into(),
        ..SaveAutomation::default()
    };
    save(&family.alice, change).await?;
    let hallway = new(
        "Frost protection",
        "Heats the hallway when it's freezing outside, and lowers the heating in the bathroom during a vacation.",
        HALLWAY,
        "The pipe froze last January",
    );
    let hallway = save(&family.bob, hallway).await?;
    let door = new("Open front door", "Tells me when the front door stays open.", FRONT_DOOR, "Not to forget it");
    save(&family.bob, SaveAutomation { audience: Some(Audience::Private), ..door }).await?;
    let text = format!(
        "The water pipe behind the wall of the hallway froze in January. The plumber said it needs warmth from 0 °C on.\n\n\
         ```live\nconst view = () => automation(\"{hallway}\", {{ code: true }})\n```\n"
    );
    let page = SaveWikiPage {
        of: Audience::Home,
        id: None,
        folder: "House".into(),
        name: "Hallway".into(),
        about: "Why the hallway is heated".into(),
        always: false,
        applies_to: None,
        private: false,
        text,
        version: 0,
        shown: Vec::new(),
        sources: Vec::new(),
    };
    family.bob.save_wiki_page(&page).await?;
    Ok(())
}
