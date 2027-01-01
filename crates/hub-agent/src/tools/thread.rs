//! Who passes the messages of the Thread devices on, and how well they hear each other. The assistant sees the same as
//! people do in the app.

use std::time::Duration;

use hub_protocol::house::{Device, ThreadKind, ThreadNetwork, ThreadState};
use hub_views::house::network::{Contact, Finding, Map, Node, Who, health, signal, strength};
use jiff::{Timestamp, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::time::{Instant, sleep};

use super::{Failure, Job, Output, Work};
use crate::clock;

pub const LOOK_AT_THREAD: &str = "look_at_thread_network";
/// A large network needs longer until everyone has answered. Then what is known by now has to do.
const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Deserialize, JsonSchema)]
pub struct ThreadInput {}

pub struct LookAtThread;

impl Job for LookAtThread {
    type Input = ThreadInput;
    const NAME: &'static str = LOOK_AT_THREAD;
    const ABOUT: &'static str = "Shows the Thread network that connects many of the smart home devices: how healthy it \
        is, through which routers the messages of each device go to the hub, how strong each connection is, and how often \
        devices lost it. Use it when several devices are slow or offline, when a battery device is unreliable, or to \
        decide where another router helps.";

    fn title(_: &Self::Input) -> String {
        "Checking the Thread network".into()
    }

    async fn run(work: &Work, _: Self::Input) -> Result<Output, Failure> {
        let plugins = &work.account.hub.plugins;
        let gives_up = Instant::now() + PATIENCE;
        let mut network = plugins.thread_network(false).await?;
        if network.state == ThreadState::None {
            return Err(Failure("This home has no Thread network".into()));
        }
        while network.state == ThreadState::Joined && !network.is_complete && Instant::now() < gives_up {
            sleep(PAUSE).await;
            network = plugins.thread_network(true).await?;
        }
        let zone = clock::zone(&work.account.time_zone().await?);
        Ok(described(&network, &plugins.devices().await?, Timestamp::now(), &zone).into())
    }
}

fn described(network: &ThreadNetwork, all: &[Device], now: Timestamp, zone: &TimeZone) -> String {
    let map = Map::new(network, all);
    let health = health(network, &map, now);
    let grade = health.grade.map_or("not known yet, not every router has answered", |grade| grade.words());
    let mut lines = vec![format!("Thread network {}, channel {}. Health: {grade}", network.name, network.channel)];
    lines.extend(health.findings.iter().map(|finding| found(finding, &map)));
    lines.extend(
        network
            .air
            .map(|air| format!("Transmissions of the hub that had to wait: {}%. Sent again: {}%", air.busy, air.again)),
    );
    lines.push("\nname | room | what it is | route to the hub | connection to the next one | state".into());
    lines.extend((0..map.nodes.len()).map(|place| member(&map, place)));
    let others = map.lines.iter().filter(|line| !line.is_way);
    let others = others.map(|line| {
        let [one, other] = line.ends.map(|end| map.nodes[end].name.as_str());
        format!("{one} | {other} | {}", connection(&line.link))
    });
    let others: Vec<String> = others.collect();
    if !others.is_empty() {
        lines.push("\nOther connections, which the network can use when a route fails".into());
        lines.extend(others);
    }
    if !map.absent.is_empty() {
        lines.push("\nDevices of this home that aren't in the network now: name | room | state".into());
        lines.extend(map.absent.iter().map(|one| {
            let state = match one.own.contact {
                Contact::Connected => "connected, place not known yet".into(),
                Contact::Connecting => "connecting: the smart home has just started and looks for it".into(),
                Contact::Offline(Some(since)) => format!("offline since {}", super::device::at(since, zone)),
                Contact::Offline(None) => "offline".into(),
            };
            format!("{} | {} | {state}", one.name, one.room.as_deref().unwrap_or_default())
        }));
    }
    lines.join("\n")
}

fn found(finding: &Finding, map: &Map) -> String {
    let about = finding.nodes.iter().map(|(node, says)| format!("{}: {says}", map.nodes[*node].name));
    let about: Vec<String> = about.chain(finding.absent.iter().map(|one| map.absent[*one].name.clone())).collect();
    let about = if about.is_empty() { String::new() } else { format!(" ({})", about.join("; ")) };
    format!("- {:?}: {}. {}{about}", finding.severity, finding.title, finding.text)
}

fn member(map: &Map, place: usize) -> String {
    let node: &Node = &map.nodes[place];
    let kind = match node.kind {
        ThreadKind::Router if node.is_border_router => "border router",
        ThreadKind::Router => "router",
        ThreadKind::Sleeping => "battery device that sleeps",
        ThreadKind::Awake => "device that is always on, not a router",
    };
    let way: Vec<&str> = map.way(place).into_iter().skip(1).map(|one| map.nodes[one].name.as_str()).collect();
    let next = node.next.as_ref().map(|(_, link)| connection(link)).unwrap_or_default();
    let state = match &node.who {
        Who::Hub => "the hub itself".to_owned(),
        Who::Unknown => "not a device of this hub".to_owned(),
        Who::Device(own) => {
            let state = match own.contact {
                Contact::Connected => "connected",
                Contact::Connecting => "connecting",
                Contact::Offline(_) => "not responding",
            };
            format!("{state}, disconnected {} times in the last 24 hours", own.drops)
        }
    };
    let room = node.room.as_deref().unwrap_or_default();
    format!("{} | {room} | {kind} | {} | {next} | {state}", node.name, way.join(" > "))
}

fn connection(link: &hub_protocol::house::ThreadLink) -> String {
    let strength = strength(link).map_or_else(|| "not known".to_owned(), |strength| strength.words().to_lowercase());
    let signal = link.signal.map(|dbm| format!(", {}", signal(dbm))).unwrap_or_default();
    let lost = link.lost.map(|lost| format!(", {lost}% lost")).unwrap_or_default();
    format!("{strength}{signal}{lost}")
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::{ThreadLink, ThreadMember};

    use super::*;

    #[test]
    fn it_says_who_passes_messages_on() {
        let link = |to, quality, signal| ThreadLink { to, quality: Some(quality), signal: Some(signal), lost: Some(0) };
        let member = |address, kind, product: &str, links| ThreadMember {
            address,
            kind,
            is_hub: product.is_empty(),
            product: Some(product.into()),
            links,
            ..ThreadMember::default()
        };
        let network = ThreadNetwork {
            state: ThreadState::Joined,
            name: "Home".into(),
            channel: 15,
            is_complete: true,
            members: vec![
                member(1, ThreadKind::Router, "", vec![link(2, 3, -50)]),
                member(2, ThreadKind::Router, "Plug", vec![link(1, 3, -52)]),
                member(3, ThreadKind::Sleeping, "Sensor", vec![link(2, 1, -93)]),
            ],
            ..ThreadNetwork::default()
        };
        let said = described(&network, &[], Timestamp::now(), &TimeZone::UTC);
        assert!(said.starts_with("Thread network Home, channel 15. Health: "), "{said}");
        let sensor = "Sensor |  | battery device that sleeps | Plug > Your hub | weak, −93 dBm, 0% lost | not a device";
        assert!(said.contains(sensor), "{said}");
        assert!(said.contains("Sensor has a weak connection"), "{said}");
    }
}
