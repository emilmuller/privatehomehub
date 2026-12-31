//! Takes over the house from a backup of Home Assistant, listens to every device for some time, and says what it heard.
//! It only reads and changes nothing.
//!
//!     cargo run -p hub-house --example listen -- <port> <backup.tar> <folder> [seconds]
//!
//! The folder is for what the hub has to remember of the network, and gets `values.txt` with everything that the
//! devices have said.

use std::{
    collections::BTreeMap,
    env,
    fmt::Write as _,
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use hub_house::{Backup, House};
use hub_matter::{Attribute, Contact, Heard, State, Value};
use hub_thread::{Join, Port, SPEED, Saved};
use tokio::sync::mpsc;

/// How long a value is at most in the output.
const WIDEST: usize = 300;

#[derive(Default)]
struct Device {
    contact: Contact,
    is_heard_after: Option<f32>,
    tries: u32,
    values: BTreeMap<Attribute, Value>,
    messages: u32,
    changes: BTreeMap<Attribute, u32>,
    events: Vec<String>,
}

impl Device {
    fn text(&self, attribute: u32) -> &str {
        let at = Attribute { endpoint: 0, cluster: 0x28, attribute };
        self.values.get(&at).and_then(Value::as_text).unwrap_or_default().trim()
    }

    /// What people look at first, of all parts of the device.
    fn readings(&self) -> String {
        let mut said = String::new();
        for (at, value) in &self.values {
            let number = value.as_number();
            let one = match (at.cluster, at.attribute) {
                (0x06, 0) => value.as_bool().map(|is_on| if is_on { "on".into() } else { "off".into() }),
                (0x08, 0) => number.map(|level| format!("level {level}")),
                (0x2F, 12) => number.map(|half| format!("battery {} %", half / 2.0)),
                (0x3B, 1) => number.map(|at| format!("position {at}")),
                (0x45, 0) => value.as_bool().map(|is_so| format!("contact {is_so}")),
                (0x5B, 0) => number.map(|quality| format!("air quality {quality}")),
                (0x90, 8) => number.map(|power| format!("{} W", power / 1000.0)),
                (0x91, 1) => value.field(0).and_then(Value::as_number).map(|energy| format!("{} kWh", energy / 1e6)),
                (0x201, 0) => number.map(|degrees| format!("thermostat {} °C", degrees / 100.0)),
                (0x400, 0) => number.map(|light| format!("{:.0} lx", 10_f64.powf((light - 1.0) / 10_000.0))),
                (0x402, 0) => number.map(|degrees| format!("{} °C", degrees / 100.0)),
                (0x405, 0) => number.map(|humidity| format!("{} % humidity", humidity / 100.0)),
                (0x406, 0) => number.map(|seen| format!("occupancy {seen}")),
                (0x40D, 0) => number.map(|parts| format!("{parts} ppm CO2")),
                (0x42A, 0) => number.map(|dust| format!("{dust} µg/m³ PM2.5")),
                _ => None,
            };
            if let Some(one) = one {
                let _ = write!(said, "{}{one} ({})", if said.is_empty() { "" } else { ", " }, at.endpoint);
            }
        }
        said
    }

    /// The types that each part of it says it has.
    fn types(&self) -> String {
        let types = self.values.iter().filter(|(at, _)| (at.cluster, at.attribute) == (0x1D, 0));
        let types = types.map(|(at, value)| {
            let numbers = value.as_list().unwrap_or_default().iter().filter_map(|one| one.field(0)?.as_int());
            let numbers: Vec<_> = numbers.map(|number| format!("{number:04x}")).collect();
            format!("{}: {}", at.endpoint, numbers.join("+"))
        });
        types.collect::<Vec<_>>().join(", ")
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let given: Vec<String> = env::args().skip(1).collect();
    let [port, backup, folder, rest @ ..] = given.as_slice() else {
        return Err("Usage: listen <port> <backup.tar> <folder> [seconds]".into());
    };
    let seconds = rest.first().map_or(Ok(300), |text| text.parse())?;
    let folder = PathBuf::from(folder);

    let start = Instant::now();
    let backup = Backup::open(backup)?;
    let keys = backup.keys.ok_or("The backup has no Matter devices")?;
    let dataset = backup.network.ok_or("The backup has no Thread network")?;
    println!("{:>6.1} s  Read the backup, with the names of {} devices", secs(start), backup.names.len());

    let memory = folder.join("network.saved");
    let saved: Saved = fs::read(&memory).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    let keep = Box::new(move |saved: &Saved| {
        if let Err(error) = serde_json::to_vec(saved).map_err(Into::into).and_then(|text| fs::write(&memory, text)) {
            eprintln!("Nothing is remembered: {error}");
        }
    });
    let (say, mut heard) = mpsc::unbounded_channel();
    let join = Join { dataset: dataset.to_vec(), saved, keep };
    let house = House::open(Port::open(port, SPEED)?, join, &keys, say).await?;
    println!("{:>6.1} s  The antenna answers", secs(start));

    let name = |node: &u64| backup.names.get(node).map_or("?", String::as_str);
    let mut devices: BTreeMap<u64, Device> = backup.names.keys().map(|node| (*node, Device::default())).collect();
    let mut network = house.network();
    let mut role = network.borrow().role;
    let end = tokio::time::sleep(Duration::from_secs(seconds));
    tokio::pin!(end);
    loop {
        let one = tokio::select! {
            () = &mut end => break,
            _ = tokio::signal::ctrl_c() => break,
            changed = network.changed() => {
                if changed.is_err() {
                    println!("{:>6.1} s  The antenna is gone", secs(start));
                    break;
                }
                let now = network.borrow_and_update().role;
                if now != role {
                    println!("{:>6.1} s  The hub is {now:?} in the network", secs(start));
                    role = now;
                }
                continue;
            }
            one = heard.recv() => one.ok_or("Matter has ended")?,
        };
        let at = secs(start);
        match one {
            Heard::Contact { node, contact } => {
                let device = devices.entry(node).or_default();
                if contact.state != device.contact.state || contact.failed != device.contact.failed {
                    let problem = contact.problem.as_ref().map(|problem| format!(": {problem}")).unwrap_or_default();
                    println!("{at:>6.1} s  {node:>3} {}  {:?}{problem}", name(&node), contact.state);
                }
                if contact.state == State::Connected {
                    device.is_heard_after.get_or_insert(at);
                }
                device.tries = device.tries.max(contact.failed);
                device.contact = contact;
            }
            Heard::Said { node, said, is_all } => {
                let device = devices.entry(node).or_default();
                device.messages += 1;
                for one in said {
                    if !is_all {
                        *device.changes.entry(one.attribute).or_default() += 1;
                    }
                    device.values.insert(one.attribute, one.value);
                }
            }
            Heard::Happened { node, happened } => {
                let device = devices.entry(node).or_default();
                for one in happened {
                    let what = format!("{}/{:04x}/{:02x} {:?}", one.endpoint, one.cluster, one.event, one.fields);
                    device.events.push(format!("{at:.1} s, number {}, at {:?}: {what}", one.number, one.at));
                }
            }
        }
    }

    println!("\nAfter {:.0} s", secs(start));
    let mut all = String::new();
    for (node, device) in &devices {
        let after = device.is_heard_after.map_or("never".into(), |after| format!("after {after:.1} s"));
        println!(
            "{node:>3} {}\n      {} {}, version {}; types {}\n      {:?}, connected {after}, {} failed tries, promises a sign every {:?} s, {:?}\n      {} values, {} messages, {} events: {}",
            name(node),
            device.text(1),
            device.text(3),
            device.text(10),
            device.types(),
            device.contact.state,
            device.tries,
            device.contact.every,
            device.contact.place.map(|place| place.pace),
            device.values.len(),
            device.messages,
            device.events.len(),
            device.readings(),
        );
        for (at, times) in &device.changes {
            println!("      changed {times} times: {}/{:04x}/{:04x}", at.endpoint, at.cluster, at.attribute);
        }
        writeln!(all, "\n{node} {}: {:?}", name(node), device.contact)?;
        for (at, value) in &device.values {
            let value: String = format!("{value:?}").chars().take(WIDEST).collect();
            writeln!(all, "  {}/{:04x}/{:04x} {value}", at.endpoint, at.cluster, at.attribute)?;
        }
        for event in &device.events {
            writeln!(all, "  {event}")?;
        }
    }
    fs::write(folder.join("values.txt"), all)?;
    println!("\n{:?}", house.network().borrow().traffic);
    house.close().await;
    println!("Left the network");
    Ok(())
}

fn secs(since: Instant) -> f32 {
    since.elapsed().as_secs_f32()
}
