//! Whether the Thread network is fine, and what somebody can do where it isn't.

use hub_protocol::house::{RESTART_IT, ThreadNetwork, ThreadState};
use hub_words::{listed_in_short, many};
use jiff::{SignedDuration, Timestamp};

use super::{Absent, Contact, Map, Strength, strength};

/// How the network is as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    Good,
    Fair,
    Poor,
}

impl Grade {
    pub fn words(self) -> &'static str {
        match self {
            Self::Good => "Good",
            Self::Fair => "Fair",
            Self::Poor => "Poor",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Everything works. This would make it better.
    Tip,
    /// Something doesn't work as well as it should.
    Problem,
    /// It concerns all devices.
    Outage,
}

/// Something to know about the network.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub severity: Severity,
    /// The name of an icon in `hub-icons`.
    pub icon: &'static str,
    pub title: String,
    pub text: String,
    /// Those in the picture that it is about, as places in [`Map::nodes`], with what there is to say about each.
    pub nodes: Vec<(usize, String)>,
    /// The same for those that aren't in the picture, as places in [`Map::absent`].
    pub absent: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Health {
    /// None until everyone has been asked.
    pub grade: Option<Grade>,
    /// The most important first.
    pub findings: Vec<Finding>,
}

/// So many of a hundred messages can get lost before somebody notices.
const LOST: u8 = 10;
/// Once can be an update, and twice somebody who cleans.
const DROPS: u32 = 3;
/// A device that has been offline for longer isn't news. It may be in the cellar until summer.
const OLD_NEWS: SignedDuration = SignedDuration::from_hours(7 * 24);
/// In a hundred transmissions.
const BUSY: u8 = 15;
const AGAIN: u8 = 35;
/// Out of this share of the devices, problems aren't about single ones any more.
const MOST: usize = 3;

pub fn health(network: &ThreadNetwork, map: &Map, now: Timestamp) -> Health {
    let only = |title: &str, text: &str, icon| Health {
        grade: Some(Grade::Poor),
        findings: vec![Finding {
            severity: Severity::Outage,
            icon,
            title: title.into(),
            text: text.into(),
            nodes: Vec::new(),
            absent: Vec::new(),
        }],
    };
    match network.state {
        ThreadState::NoAntenna => {
            let text = "Your hub can't reach any Thread devices without it. Connect the antenna to a USB port of the computer that runs your hub.";
            return only("The Thread antenna isn't connected", text, "unlink");
        }
        ThreadState::Searching => {
            let text =
                "Your hub isn't connected to any other Thread device yet. After a restart, this can take a minute.";
            return only("Looking for the Thread network", text, "search");
        }
        ThreadState::Joined | ThreadState::None => {}
    }
    let findings = [offline(map, now), silent(map), weak(map), drops(map), busy(network), alone(map)];
    let mut findings: Vec<Finding> = findings.into_iter().flatten().collect();
    findings.sort_by_key(|one| std::cmp::Reverse(one.severity));
    Health { grade: network.is_complete.then(|| grade(map, &findings)), findings }
}

fn grade(map: &Map, findings: &[Finding]) -> Grade {
    let problems = || findings.iter().filter(|one| one.severity >= Severity::Problem);
    let mut nodes: Vec<usize> = problems().flat_map(|one| one.nodes.iter().map(|(node, _)| *node)).collect();
    nodes.sort_unstable();
    nodes.dedup();
    let absent: usize = problems().map(|one| one.absent.len()).sum();
    match problems().map(|one| one.severity).max() {
        None => Grade::Good,
        Some(Severity::Outage) => Grade::Poor,
        Some(_) if (nodes.len() + absent) * MOST >= (map.nodes.len() - 1 + map.absent.len()).max(MOST + 1) => {
            Grade::Poor
        }
        Some(_) => Grade::Fair,
    }
}

/// Such as `Window sensor is offline` and `3 devices are offline`.
fn about(names: &[&str], is: &str, are: &str) -> String {
    match names {
        [name] => format!("{name} {is}"),
        many => format!("{} devices {are}", many.len()),
    }
}

fn names<'a>(map: &'a Map, nodes: &[(usize, String)]) -> Vec<&'a str> {
    nodes.iter().map(|(node, _)| map.nodes[*node].name.as_str()).collect()
}

fn offline(map: &Map, now: Timestamp) -> Option<Finding> {
    let is_news =
        |one: &Absent| matches!(one.own.contact, Contact::Offline(Some(since)) if now.duration_since(since) < OLD_NEWS);
    let absent = map.absent.iter().enumerate().filter(|(_, one)| is_news(one));
    let absent: Vec<usize> = absent.map(|(place, _)| place).collect();
    let names: Vec<&str> = absent.iter().map(|place| map.absent[*place].name.as_str()).collect();
    let text = match absent.len() {
        0 => return None,
        1 => "It isn't in the Thread network any more. Check that it has power, or a battery that isn't empty.",
        _ => "They aren't in the Thread network any more. Check that they have power, or batteries that aren't empty.",
    };
    Some(Finding {
        severity: Severity::Problem,
        icon: "power",
        title: about(&names, "is offline", "are offline"),
        text: text.into(),
        nodes: Vec::new(),
        absent,
    })
}

/// In the network, and yet the hub can't talk with it.
fn silent(map: &Map) -> Option<Finding> {
    let is_silent = |node: &super::Node| node.own().is_some_and(|own| matches!(own.contact, Contact::Offline(_)));
    let nodes = map.nodes.iter().enumerate().filter(|(_, node)| is_silent(node));
    let nodes: Vec<_> = nodes.map(|(place, _)| (place, "In the network, but not responding".to_owned())).collect();
    (!nodes.is_empty()).then(|| Finding {
        severity: Severity::Problem,
        icon: "warning",
        title: about(&names(map, &nodes), "isn't responding", "aren't responding"),
        text: format!("The Thread connection works, but your hub gets no answer. {RESTART_IT}"),
        nodes,
        absent: Vec::new(),
    })
}

fn weak(map: &Map) -> Option<Finding> {
    let nodes = map.nodes.iter().enumerate().filter_map(|(place, node)| {
        let (next, link) = node.next.as_ref()?;
        let lost = link.lost.filter(|lost| *lost >= LOST);
        let is_weak = strength(link) == Some(Strength::Weak);
        // Another route of a router may be better, and then it takes that one.
        let to = &map.nodes[*next].name;
        let signal = link.signal.map(|signal| format!(" ({})", super::signal(signal))).unwrap_or_default();
        let says = match (is_weak, lost) {
            (true, None) => format!("Weak signal to {to}{signal}"),
            (true, Some(lost)) => format!("Weak signal to {to}{signal}, {lost}% of messages lost"),
            (false, Some(lost)) => format!("{lost}% of messages lost on the way to {to}"),
            (false, None) => return None,
        };
        Some((place, says))
    });
    let nodes: Vec<_> = nodes.collect();
    let text = match nodes.as_slice() {
        [] => return None,
        [(place, _)] => {
            let next = map.nodes[*place].next.as_ref().map(|(next, _)| map.nodes[*next].name.as_str());
            let next = if next == Some("Your hub") { "your hub" } else { next.unwrap_or("the next router") };
            format!("Move it closer to {next}, or add a Thread device that is always plugged in between them, such as a smart plug.")
        }
        _ => "Move them closer to their routers, or add a Thread device that is always plugged in between them, such as a smart plug.".into(),
    };
    Some(Finding {
        severity: Severity::Problem,
        icon: "router",
        title: about(&names(map, &nodes), "has a weak connection", "have a weak connection"),
        text,
        nodes,
        absent: Vec::new(),
    })
}

fn drops(map: &Map) -> Option<Finding> {
    let nodes = map.nodes.iter().enumerate().filter_map(|(place, node)| {
        let drops = node.own()?.drops;
        (drops >= DROPS).then(|| (place, format!("Disconnected {drops} times in the last 24 hours")))
    });
    let nodes: Vec<_> = nodes.collect();
    (!nodes.is_empty()).then(|| Finding {
        severity: Severity::Problem,
        icon: "refresh",
        title: about(&names(map, &nodes), "often loses its connection", "often lose their connection"),
        text: "This usually comes from a weak signal, an almost empty battery, or a router that is unplugged at times."
            .into(),
        nodes,
        absent: Vec::new(),
    })
}

fn busy(network: &ThreadNetwork) -> Option<Finding> {
    let air = network.air.filter(|air| air.busy >= BUSY || air.again >= AGAIN)?;
    let (title, what) = if air.busy >= BUSY {
        (
            "The radio channel is busy",
            format!("{}% of the messages from your hub had to wait for other devices", air.busy),
        )
    } else {
        ("Many messages are sent twice", format!("{}% of the messages from your hub weren't confirmed", air.again))
    };
    Some(Finding {
        severity: Severity::Problem,
        icon: "waveform",
        title: title.into(),
        text: format!(
            "{what} on channel {}. Wi-Fi and USB 3 devices use the same frequencies. A USB extension cable that keeps the antenna away from the computer and the Wi-Fi router often helps.",
            network.channel
        ),
        nodes: Vec::new(),
        absent: Vec::new(),
    })
}

/// Routers that others can't do without.
fn alone(map: &Map) -> Option<Finding> {
    let mut all: Vec<(usize, Vec<usize>)> = (0..map.nodes.len())
        .map(|one| (one, map.cut_off_without(one)))
        .filter(|(_, cut_off)| !cut_off.is_empty())
        .collect();
    // In a chain, the first one says it for all others.
    let inner: Vec<usize> = all.iter().flat_map(|(_, cut_off)| cut_off.clone()).collect();
    all.retain(|(one, _)| !inner.contains(one));
    let names = |all: &[usize]| all.iter().map(|one| map.nodes[*one].name.as_str()).collect::<Vec<_>>();
    let (title, text) = match all.as_slice() {
        [] => return None,
        [(one, cut_off)] => {
            let (name, others) = (&map.nodes[*one].name, names(cut_off));
            let they = if others.len() == 1 { "it has" } else { "they have" };
            (
                format!("{} only connected through {name}", many_are(&others)),
                format!("Without {name}, {they} no route to your hub. Another Thread device nearby that is always plugged in would add a second one."),
            )
        }
        many => (
            format!("{} routers are the only route for other devices", many.len()),
            "Without one of them, some devices have no route to your hub. More Thread devices that are always plugged in would add other routes.".into(),
        ),
    };
    let nodes = all.iter().map(|(one, cut_off)| (*one, format!("Only route for {}", listed_in_short(&names(cut_off)))));
    Some(Finding { severity: Severity::Tip, icon: "idea", title, text, nodes: nodes.collect(), absent: Vec::new() })
}

fn many_are(names: &[&str]) -> String {
    match names {
        [name] => format!("{name} is"),
        all => format!("{} are", many(all.len(), "device", "devices")),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::ThreadAir;

    use super::{super::tests::home, *};

    fn now() -> Timestamp {
        "2027-01-01T10:00:00Z".parse().unwrap()
    }

    #[test]
    fn says_what_is_wrong_and_what_helps() {
        let (mut network, mut all) = home();
        let check = |network: &ThreadNetwork, all: &[_]| health(network, &Map::new(network, all), now());
        let titles = |health: &Health| health.findings.iter().map(|one| one.title.clone()).collect::<Vec<_>>();
        let first = check(&network, &all);
        assert_eq!(first.grade, Some(Grade::Fair));
        assert_eq!(titles(&first), ["Window has a weak connection", "2 devices are only connected through Lamp"]);
        assert_eq!(first.findings[0].nodes[0].1, "Weak signal to Heater");

        network.members[2].links[0].quality = Some(3);
        let good = check(&network, &all);
        assert_eq!((good.grade, good.findings.len()), (Some(Grade::Good), 1), "a tip isn't a problem");

        network.members[2].links[0].lost = Some(12);
        network.members[2].links[0].signal = Some(-71);
        network.devices[4].drops = 5;
        all[5].silent_since = Some("2026-12-31T10:00:00Z".parse().unwrap());
        let poor = check(&network, &all);
        let expected = [
            "Garage plug is offline",
            "Window has a weak connection",
            "Motion often loses its connection",
            "2 devices are only connected through Lamp",
        ];
        assert_eq!((poor.grade, titles(&poor)), (Some(Grade::Poor), expected.map(String::from).to_vec()));
        assert_eq!(poor.findings[1].nodes[0].1, "12% of messages lost on the way to Heater");

        all[5].silent_since = Some("2026-12-01T10:00:00Z".parse().unwrap());
        assert_eq!(check(&network, &all).findings.len(), 3, "that is no news");

        // The smart home has just started, and hasn't found everyone yet.
        all[5].silent_since = Some("2026-12-31T10:00:00Z".parse().unwrap());
        all[5].reachable = false;
        all[5].details.connecting_until = Some(Timestamp::now() + SignedDuration::from_mins(1));
        assert_eq!(check(&network, &all).findings.len(), 3, "nobody knows yet whether it's offline");
    }

    #[test]
    fn what_concerns_all_comes_first() {
        let (mut network, all) = home();
        network.air = Some(ThreadAir { busy: 22, again: 5 });
        network.channel = 15;
        let busy = health(&network, &Map::new(&network, &all), now());
        assert!(busy.findings.iter().any(|one| one.text.starts_with("22% of the messages")));
        network.is_complete = false;
        assert_eq!(health(&network, &Map::new(&network, &all), now()).grade, None);
        network.state = ThreadState::NoAntenna;
        let gone = health(&network, &Map::new(&network, &all), now());
        assert_eq!((gone.grade, gone.findings.len()), (Some(Grade::Poor), 1));
    }
}
