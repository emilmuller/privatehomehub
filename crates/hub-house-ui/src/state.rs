//! All devices in the house, for every window that shows some of them.
//!
//! A lamp that somebody clicks on is on in the app at once. The hub asks the lamp in the meantime, and what the lamp says
//! then counts. While somebody drags, only the newest of what they want is sent, as fast as the device keeps up.

use std::{collections::HashMap, time::Duration};

use gpui_kit::{App, Context, Entity, SharedString, Window};
use hub_app::{Account, Loaded, failure, keep, online};
use hub_client::protocol::house::{ChangeDevice, Command, Device, DeviceKind, HOUSE};
use hub_ui::Sure;
use uuid::Uuid;

use crate::words;

/// How long a device has to say how it is after it did something. Lamps that dim take their time.
const SETTLES: Duration = Duration::from_millis(2500);
/// How long words about something that did not work stay.
const COMPLAINS: Duration = Duration::from_secs(7);

pub struct House {
    all: Loaded<Vec<Device>>,
    wishes: HashMap<Uuid, Wish>,
    trouble: HashMap<Uuid, SharedString>,
}

/// What somebody wants from a device that it has not confirmed yet.
#[derive(Default)]
struct Wish {
    /// The device is shown as if it had done these.
    shown: Vec<Command>,
    waiting: Vec<(Command, bool)>,
    is_sending: bool,
    /// Counts what was asked, to notice when there is something newer.
    turn: u64,
}

impl House {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let fetch = |session: hub_client::Session| async move { session.house().await };
            Loaded::follow(cx, &[HOUSE], |this: &mut Self| &mut this.all, fetch);
            Self { all: Loaded::Loading, wishes: HashMap::new(), trouble: HashMap::new() }
        })
    }

    /// To say what is going on as long as there are none.
    pub fn loaded(&self) -> &Loaded<Vec<Device>> {
        &self.all
    }

    /// Everything there is, the way it is about to be. None until the hub has answered.
    pub fn devices(&self) -> Option<Vec<Device>> {
        let mut all = self.all.ready()?.clone();
        for device in &mut all {
            let wish = self.wishes.get(&device.id);
            wish.iter().flat_map(|wish| &wish.shown).for_each(|command| expect(device, command));
        }
        Some(all)
    }

    pub fn device(&self, id: Uuid) -> Option<Device> {
        self.devices()?.into_iter().find(|device| device.id == id)
    }

    /// Why the last thing that somebody wanted from it did not work.
    pub fn trouble(&self, id: Uuid) -> Option<SharedString> {
        self.trouble.get(&id).cloned()
    }

    /// The names of all rooms, in the order of the alphabet.
    pub fn rooms(&self) -> Vec<String> {
        let mut rooms: Vec<_> =
            self.all.ready().into_iter().flatten().filter_map(|device| device.room.clone()).collect();
        rooms.sort_by_key(|room| room.to_lowercase());
        rooms.dedup();
        rooms
    }

    /// Sets the level while somebody drags. What is between two whole percent is not worth telling anybody.
    pub fn slide(&mut self, id: Uuid, share: f32, cx: &mut Context<Self>) {
        let level = f64::from((share.clamp(0., 1.) * 100.).round());
        if self.device(id).is_some_and(|device| device.level.unwrap_or(0.) != level || device.is_on != Some(level > 0.))
        {
            self.ask(id, Command::to("level", level), false, cx);
        }
    }

    fn ask(&mut self, id: Uuid, command: Command, confirmed: bool, cx: &mut Context<Self>) {
        self.trouble.remove(&id);
        let wish = self.wishes.entry(id).or_default();
        wish.turn += 1;
        wish.shown.retain(|before| before.name != command.name);
        wish.shown.push(command.clone());
        wish.waiting.retain(|(before, _)| before.name != command.name);
        wish.waiting.push((command, confirmed));
        if !wish.is_sending {
            self.send(id, cx);
        }
        cx.notify();
    }

    fn send(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(wish) = self.wishes.get_mut(&id).filter(|wish| !wish.waiting.is_empty()) else { return };
        let (command, confirmed) = wish.waiting.remove(0);
        wish.is_sending = true;
        let session = Account::session(cx);
        let answer = online(cx, async move { session.use_device(id, &command, confirmed).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let turn = this.update(cx, |this, cx| this.sent(id, answer, cx))?;
            let wait = if turn.is_some() { SETTLES } else { COMPLAINS };
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                match turn {
                    // Unless somebody wants something else by now.
                    Some(turn) if this.wishes.get(&id).is_some_and(|wish| wish.turn == turn) => {
                        this.wishes.remove(&id);
                    }
                    Some(_) => return,
                    None => drop(this.trouble.remove(&id)),
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Returns which turn it was, or nothing if it did not work.
    fn sent(&mut self, id: Uuid, answer: Result<(), hub_client::Error>, cx: &mut Context<Self>) -> Option<u64> {
        cx.notify();
        if let Err(error) = answer {
            // Whatever else was to follow would only fail too.
            self.wishes.remove(&id);
            self.trouble.insert(id, failure(&error, cx));
            return None;
        }
        let wish = self.wishes.get_mut(&id)?;
        wish.is_sending = false;
        let turn = wish.turn;
        self.send(id, cx);
        Some(turn)
    }

    /// For everybody at home.
    pub fn change(&mut self, id: Uuid, change: ChangeDevice, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.change_device(id, &change).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    let words = failure(&error, cx);
                    this.trouble.insert(id, words);
                    cx.notify();
                }
            })
        })
        .detach();
    }
}

/// Lets a device do something, after asking if it has to be on purpose.
pub fn act(device: &Device, command: Command, window: &mut Window, cx: &mut App) {
    let id = device.id;
    if !device.needs_care(&command.name) {
        return House::of(cx).update(cx, |house, cx| house.ask(id, command, false, cx));
    }
    let (title, yes) = words::question(device, &command);
    let act = move |cx: &mut App| {
        House::of(cx).update(cx, |house, cx| house.ask(id, command.clone(), true, cx));
    };
    Sure::ask(title, "This happens immediately, even if someone is there.", yes, "Cancel", act, window, cx);
}

/// How a device will be once it has done something. What nobody can know stays as it is.
fn expect(device: &mut Device, command: &Command) {
    let number = command.to.as_f64();
    let words = command.to.as_str().map(str::to_owned);
    let state = |device: &mut Device, state: &str| device.state = Some(state.into());
    match command.name.as_str() {
        "on" | "off" => {
            let is_on = command.name == "on";
            // A lamp that comes on is as bright as it was before, which only the lamp knows.
            if device.is_on != Some(is_on) {
                device.level = device.level.filter(|_| device.kind != DeviceKind::Light);
            }
            device.is_on = Some(is_on);
            state(device, &command.name);
        }
        "level" => {
            device.level = number;
            let is_some = number.is_some_and(|level| level > 0.);
            match device.kind {
                DeviceKind::Media => {}
                DeviceKind::Cover | DeviceKind::Valve => {
                    device.is_on = Some(is_some);
                    state(device, if is_some { "open" } else { "closed" });
                }
                _ => {
                    device.is_on = Some(is_some);
                    state(device, if is_some { "on" } else { "off" });
                }
            }
        }
        "target" => device.target = number,
        "mode" => {
            if let (DeviceKind::Climate, Some(mode)) = (device.kind, &words) {
                device.is_on = Some(mode != "off");
                state(device, mode);
            }
            device.mode = words;
        }
        "warmth" => (device.details.warmth, device.details.color, device.is_on) = (number, None, Some(true)),
        "color" => (device.details.color, device.details.warmth, device.is_on) = (words, None, Some(true)),
        "open" if device.kind == DeviceKind::Cover => state(device, "opening"),
        "close" if device.kind == DeviceKind::Cover => state(device, "closing"),
        // Whether a door is locked is nothing to guess about.
        "lock" => state(device, "locking"),
        "unlock" => state(device, "unlocking"),
        "play" => state(device, "playing"),
        "pause" => state(device, "paused"),
        _ => {}
    }
}

#[cfg(test)]
pub mod tests {
    use serde_json::{Value, json};

    use super::*;

    pub fn device(more: Value) -> Device {
        let mut whole = json!({
            "id": Uuid::nil(), "plugin": Uuid::nil(), "name": "Ceiling", "kind": "light", "reachable": true,
            "changed_at": "2026-12-24T12:00:00Z",
        });
        whole.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(whole).unwrap()
    }

    #[test]
    fn devices_look_the_way_they_are_about_to_be() {
        let mut lamp = device(json!({ "is_on": false, "state": "off" }));
        expect(&mut lamp, &Command::to("level", 40.));
        assert_eq!((lamp.is_on, lamp.level, lamp.state.as_deref()), (Some(true), Some(40.), Some("on")));
        expect(&mut lamp, &Command::new("off"));
        assert_eq!((lamp.is_on, lamp.level), (Some(false), None));

        let mut heater = device(json!({ "kind": "climate", "is_on": true, "mode": "heat", "target": 20 }));
        expect(&mut heater, &Command::to("mode", "off"));
        assert_eq!((heater.is_on, heater.mode.as_deref()), (Some(false), Some("off")));

        // A door is only unlocked when the lock says so.
        let mut door = device(json!({ "kind": "lock", "is_on": false, "state": "locked" }));
        expect(&mut door, &Command::new("unlock"));
        assert_eq!((door.is_on, door.state.as_deref()), (Some(false), Some("unlocking")));
    }
}
