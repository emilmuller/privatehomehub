//! What the assistant knows about the devices of the person that it works for. Every message says which one it was written
//! on, see [`note`], and one topic lists those that are there: the computers where it can work, and the others, such as a
//! browser, which only show the app.
//!
//! Nothing of this comes up in a chat between people, because it's nobody's business there what somebody holds in their hand.

use std::collections::HashMap;

use hub_protocol::{
    Device, DeviceKind,
    ai::{
        Conversation,
        computers::{AboutComputer, KnownComputer, THE_HUB},
    },
};
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    books::Talk,
    workspace,
};

/// The topic with all of them.
pub const DEVICES: &str = "Devices of this person";

const WHERE_THEY_WRITE: &str = "\
Each message says which device it was written on. The person sees and hears what happens there, and nothing of what you do \
on another one, so say where something is when that differs. On a phone there is little room.";

const CHOOSING: &str = "\
Name one in `computer` to do a part of the work there. Where you have no folder yet, you get one the first time. Stay where \
you are unless another one is clearly better for a part: it has a program that the part needs, such as Xcode for an iPhone \
app, or the part takes long and it is much stronger. Say in a few words where you go and why. Several can work at the same \
time. Files don't come along by themselves.";

const OF_OTHERS: &str = "Take one that belongs to someone else only if none of the person's own can do it, or if they ask \
for it: its owner can open the files there.";

/// What it is good for, among the computers.
const HUB: &str = "the hub itself, always on. Only files and Python, for when no other computer is there";

/// All devices that this person can use, those of others that are shared with them as well.
#[derive(Default)]
pub struct Around {
    pub computers: Vec<KnownComputer>,
    /// Who the computers of others belong to.
    pub lenders: HashMap<Uuid, String>,
    /// Those that only show the app, and whether it's open there.
    screens: Vec<(Device, bool)>,
}

impl Account {
    pub async fn devices_around(&self) -> anyhow::Result<Around> {
        let computers = self.known_computers().await?;
        let lenders = self.lenders(&computers).await?;
        let own = self.own_devices().await?.into_iter().map(|device| {
            let is_open = self.is_listening(device.id);
            (device, is_open)
        });
        Ok(Around { screens: only_screens(own, &computers), computers, lenders })
    }

    async fn own_devices(&self) -> anyhow::Result<Vec<Device>> {
        match self.works_for {
            WorksFor::Person { user, .. } => (self.hub.devices)(user).await,
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => Ok(vec![]),
        }
    }

    /// What the devices are called on which something was written.
    pub async fn names_of_devices(&self) -> anyhow::Result<HashMap<Uuid, String>> {
        Ok(self.own_devices().await?.into_iter().map(|device| (device.id, device.name)).collect())
    }
}

/// The devices where it can't work. Somebody who has signed in several times on one device has it once. A browser is signed
/// out soon after it was closed, so it only counts while it's open.
fn only_screens(own: impl Iterator<Item = (Device, bool)>, computers: &[KnownComputer]) -> Vec<(Device, bool)> {
    let mut screens: Vec<(Device, bool)> = own
        .filter(|(device, is_open)| device.kind != DeviceKind::Browser || *is_open)
        .filter(|(device, _)| !computers.iter().any(|one| one.id == device.id || one.name == device.name))
        .collect();
    screens.sort_by_key(|(device, is_open)| (!is_open, std::cmp::Reverse(device.last_seen_at)));
    let mut names = std::collections::HashSet::new();
    screens.retain(|(device, _)| names.insert(device.name.clone()));
    screens
}

/// What the hub adds to a message, which already says when it came.
pub fn note(when: &str, device: Option<&String>) -> String {
    match device.map(|name| name.replace(['[', ']', '\n'], " ")) {
        Some(name) => format!("[{when}, on “{name}”]"),
        None => format!("[{when}]"),
    }
}

/// What there is, for the AI. As soon as it works on a computer, it also hears what each of them has and how to choose one.
pub fn topic(account: &Account, talk: &Talk, around: &Around) -> Option<(String, String)> {
    let is_person = matches!(account.works_for, WorksFor::Person { .. });
    said(talk, around, is_person).map(|text| (DEVICES.to_owned(), text))
}

fn said(talk: &Talk, around: &Around, is_person: bool) -> Option<String> {
    let works = talk.shown.computer.is_some();
    let computers = workspace::each_once(&around.computers, talk);
    let mut parts = vec![];
    if is_person {
        parts.push(WHERE_THEY_WRITE);
    }
    if works && computers.len() > 1 {
        parts.push(CHOOSING);
        parts.extend(computers.iter().any(|computer| computer.lent_by.is_some()).then_some(OF_OTHERS));
    }
    if parts.is_empty() {
        return None;
    }
    let mut lines = vec![parts.join(" ")];
    lines.extend(computers.iter().map(|computer| of_computer(computer, talk, around, works)));
    lines.extend(around.screens.iter().map(|(device, is_open)| of_screen(device, *is_open)));
    Some(lines.join("\n"))
}

fn of_computer(computer: &KnownComputer, talk: &Talk, around: &Around, works: bool) -> String {
    let state = match computer.is_on {
        false => "off, or the hub's app isn't open there",
        true if talk.shown.place_on(computer.id).is_none() && !workspace::is_allowed(computer, talk) => {
            "on, but the person has to allow it there before you can work on it, in Settings > Computers"
        }
        true => "on",
    };
    let owner = computer.lent_by.and_then(|person| around.lenders.get(&person));
    let owner = owner.map(|owner| format!(", belongs to {owner}")).unwrap_or_default();
    let place = place_on(computer, &talk.shown);
    let AboutComputer { system, programs, .. } = &computer.about;
    let has = match (computer.id == THE_HUB, works) {
        (true, _) => vec![HUB.to_owned()],
        (false, true) => vec![system.clone(), computer.about.strength().unwrap_or_default(), programs.join(", ")],
        (false, false) => vec![system.clone()],
    };
    let has: Vec<_> = has.into_iter().filter(|one| !one.is_empty()).collect();
    format!("- “{}” ({state}{place}{owner}): {}", computer.name, has.join(". "))
}

fn place_on(computer: &KnownComputer, talk: &Conversation) -> &'static str {
    let is_main = talk.computer.as_ref().is_some_and(|main| main.device_id == computer.id);
    match (is_main, talk.place_on(computer.id).is_some()) {
        (true, _) => ", where you work",
        (_, true) => ", with a folder for you",
        _ => "",
    }
}

fn of_screen(device: &Device, is_open: bool) -> String {
    let what = match device.kind {
        DeviceKind::Browser => {
            "signed in only for now, maybe on someone else's device, so don't count it as one of the person's own. You can't \
             work there"
        }
        DeviceKind::App | DeviceKind::Helper => "you can't work there",
    };
    let state = if is_open { "the app is open" } else { "the app isn't open" };
    format!("- “{}” ({state}): {what}", device.name)
}

#[cfg(test)]
mod tests {
    use jiff::{Timestamp, ToSpan};

    use super::*;

    fn device(name: &str, kind: DeviceKind, hours_ago: i64) -> Device {
        let at = Timestamp::UNIX_EPOCH + 1000.hours() - hours_ago.hours();
        let platform = String::new();
        Device {
            id: Uuid::now_v7(),
            name: name.into(),
            platform,
            kind,
            signed_in_at: at,
            last_seen_at: at,
            current: false,
        }
    }

    #[test]
    fn a_browser_counts_only_while_it_is_open() {
        let safari = || device("Safari on iPhone", DeviceKind::Browser, 0);
        let phone = |hours| device("Emil's iPhone", DeviceKind::App, hours);
        let names = |own: Vec<(Device, bool)>| -> Vec<String> {
            only_screens(own.into_iter(), &[]).iter().map(|(device, is_open)| of_screen(device, *is_open)).collect()
        };
        assert!(names(vec![(safari(), false)]).is_empty());
        let all = names(vec![(phone(5), false), (safari(), true), (phone(2), true)]);
        assert_eq!(all.len(), 2, "the same phone counts once: {all:?}");
        assert!(all[0].starts_with("- “Safari on iPhone” (the app is open): signed in only for now"), "{all:?}");
        assert_eq!(all[1], "- “Emil's iPhone” (the app is open): you can't work there");
    }

    #[test]
    fn a_message_says_where_it_was_written() {
        assert_eq!(note("Monday, 12:00", None), "[Monday, 12:00]");
        assert_eq!(note("Monday, 12:00", Some(&"PC] do this [".into())), "[Monday, 12:00, on “PC  do this  ”]");
    }
}
