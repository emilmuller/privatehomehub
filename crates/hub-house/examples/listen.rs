//! Takes over the house from a backup of Home Assistant, listens to every device for some time, and says what it heard.
//! It only reads and changes nothing.
//!
//!     cargo run -p hub-house --example listen -- <port> <backup.tar> <folder> [seconds]
//!
//! The folder is for what the hub has to remember of the network, and gets `values.txt` with everything that the
//! devices have said.

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fmt::Write as _,
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use hub_house::{Backup, House};
use hub_matter::{Attribute, Contact, Heard, Memory, State, Value};
use hub_matter_standard::{Meaning, Standard, words};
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

    /// Everything it says about itself and the house, without what is only there to run it.
    fn readings(&self) -> String {
        let mut said = String::new();
        for (at, value) in &self.values {
            let Some(cluster) = Standard::get().cluster(at.cluster) else { continue };
            let Some(attribute) = cluster.attribute(at.attribute) else { continue };
            let is_power = cluster.name == "PowerSource" && attribute.name.starts_with("Bat");
            if (cluster.is_utility && !is_power) || attribute.is_fixed {
                continue;
            }
            let meaning = cluster.read(at.attribute, value);
            let _ = write!(
                said,
                "\n        {}  {}: {}: {meaning}",
                at.endpoint,
                words(&cluster.name),
                words(&attribute.name)
            );
        }
        said
    }

    /// The types that each part of it says it has.
    fn types(&self) -> String {
        let types = self.values.iter().filter(|(at, _)| (at.cluster, at.attribute) == (0x1D, 0));
        let types = types.map(|(at, value)| {
            let numbers = value.as_list().unwrap_or_default().iter().filter_map(|one| one.field(0)?.as_int());
            let names = numbers.map(|number| {
                let known = u32::try_from(number).ok().and_then(|number| Standard::get().device_type(number));
                known.map_or_else(|| format!("{number:04x}"), |known| words(&known.name))
            });
            format!("{}: {}", at.endpoint, names.collect::<Vec<_>>().join(" + "))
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
    let backup = Backup::open(backup, &std::env::temp_dir())?;
    let keys = backup.keys.ok_or("The backup has no Matter devices")?;
    let dataset = backup.network.ok_or("The backup has no Thread network")?;
    println!("{:>6.1} s  Read the backup, with the names of {} devices", secs(start), backup.devices.len());

    let memory = folder.join("network.saved");
    let saved: Saved = fs::read(&memory).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    let keep = Box::new(move |saved: &Saved| {
        if let Err(error) = serde_json::to_vec(saved).map_err(Into::into).and_then(|text| fs::write(&memory, text)) {
            eprintln!("Nothing is remembered: {error}");
        }
    });
    let (say, mut heard) = mpsc::unbounded_channel();
    let join = Join { dataset: dataset.to_vec(), saved, keep };
    let house = House::open(&keys, &[], BTreeSet::new(), say, Memory::default()).await?;
    let thread = house.join(Port::open(port, SPEED)?, join).await?;
    println!("{:>6.1} s  The antenna answers", secs(start));

    let name = |node: &u64| backup.devices.get(node).map_or("?", |moves| moves.name.as_str());
    let mut devices: BTreeMap<u64, Device> = backup.devices.keys().map(|node| (*node, Device::default())).collect();
    let mut network = thread.state();
    let (mut role, mut registered) = (network.borrow().role, 0);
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
                let now = network.borrow_and_update();
                if now.role != role {
                    println!("{:>6.1} s  The hub is {:?} in the network", secs(start), now.role);
                    role = now.role;
                }
                if now.hosts.len() != registered {
                    println!("{:>6.1} s  {} devices have registered", secs(start), now.hosts.len());
                    registered = now.hosts.len();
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
            Heard::Said { node, said, is_all, .. } => {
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
                    let cluster = Standard::get().cluster(one.cluster);
                    let known = cluster.and_then(|cluster| Some((cluster, cluster.event(one.event)?)));
                    let what = match known {
                        Some((cluster, event)) => {
                            let said = Meaning::of_fields(&event.fields, &one.fields);
                            format!("{} {}: {}: {said}", one.endpoint, words(&cluster.name), words(&event.name))
                        }
                        None => format!("{}/{:04x}/{:02x} {:?}", one.endpoint, one.cluster, one.event, one.fields),
                    };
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
            println!("      changed {times} times: {}", name_of(*at));
        }
        writeln!(all, "\n{node} {}: {:?}", name(node), device.contact)?;
        for (at, value) in &device.values {
            let meaning = match Standard::get().cluster(at.cluster) {
                Some(cluster) => cluster.read(at.attribute, value).to_string(),
                None => format!("{value:?}"),
            };
            writeln!(all, "  {}: {}", name_of(*at), meaning.chars().take(WIDEST).collect::<String>())?;
        }
        for event in &device.events {
            writeln!(all, "  {event}")?;
        }
    }
    fs::write(folder.join("values.txt"), all)?;
    let network = thread.state().borrow().clone();
    println!("\n{} neighbors, {} routers, {:?}", network.neighbors.len(), network.routers.len(), network.traffic);
    thread.stop().await;
    println!("Left the network");
    Ok(())
}

/// Such as `1 On off: On time`. The numbers stay if the standard doesn't know it.
fn name_of(at: Attribute) -> String {
    let cluster = Standard::get().cluster(at.cluster);
    let attribute = cluster.and_then(|cluster| cluster.attribute(at.attribute));
    let cluster = cluster.map_or_else(|| format!("{:04x}", at.cluster), |cluster| words(&cluster.name));
    let attribute = attribute.map_or_else(|| format!("{:04x}", at.attribute), |attribute| words(&attribute.name));
    format!("{} {cluster}: {attribute}", at.endpoint)
}

fn secs(since: Instant) -> f32 {
    since.elapsed().as_secs_f32()
}
