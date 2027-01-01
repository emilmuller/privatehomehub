//! What somebody wants from a device that it has not confirmed yet.
//!
//! A lamp that somebody taps on is on in the app at once. The hub asks the lamp in the meantime, and what the lamp says
//! then counts. While somebody drags, only the newest of what they want is sent, as fast as the device keeps up.

use std::{collections::HashMap, time::Duration};

use hub_protocol::house::{Command, Device, LATER};
use uuid::Uuid;

use super::expect;

/// How long a device has to say how it is after it did something. Lamps that dim take their time.
pub const SETTLES: Duration = Duration::from_millis(2500);

/// Something for the hub, and whether somebody has said that it is on purpose.
pub type ToSend = (Command, bool);

#[derive(Debug, Default)]
pub struct Wishes(HashMap<Uuid, Wish>);

#[derive(Debug, Default)]
struct Wish {
    /// The device is shown as if it had done these.
    shown: Vec<Command>,
    waiting: Vec<ToSend>,
    is_sending: bool,
    /// Counts what was asked, to notice when there is something newer.
    turn: u64,
}

impl Wishes {
    /// Returns what to send now. Nothing while something else is on its way to this device.
    pub fn ask(&mut self, device: Uuid, command: Command, confirmed: bool) -> Option<ToSend> {
        let wish = self.0.entry(device).or_default();
        wish.turn += 1;
        // Each plan is for another time.
        let stays = |before: &Command| before.name != command.name || command.name == LATER;
        wish.shown.retain(stays);
        wish.shown.push(command.clone());
        wish.waiting.retain(|(before, _)| stays(before));
        wish.waiting.push((command, confirmed));
        if wish.is_sending { None } else { wish.next() }
    }

    /// The hub has asked the device. Returns which turn that was, for [`settled`](Self::settled) after [`SETTLES`], and
    /// what to send next.
    pub fn sent(&mut self, device: Uuid) -> Option<(u64, Option<ToSend>)> {
        let wish = self.0.get_mut(&device)?;
        wish.is_sending = false;
        Some((wish.turn, wish.next()))
    }

    /// It did not work. Whatever else was to follow would only fail too.
    pub fn failed(&mut self, device: Uuid) {
        self.0.remove(&device);
    }

    /// From now on, what the device says counts, unless somebody wants something else by now. Returns whether it does.
    pub fn settled(&mut self, device: Uuid, turn: u64) -> bool {
        let is_last = self.0.get(&device).is_some_and(|wish| wish.turn == turn);
        if is_last {
            self.0.remove(&device);
        }
        is_last
    }

    /// The devices the way they are about to be.
    pub fn shown(&self, all: &[Device]) -> Vec<Device> {
        let mut all = all.to_vec();
        for device in &mut all {
            let wish = self.0.get(&device.id);
            wish.iter().flat_map(|wish| &wish.shown).for_each(|command| expect(device, command));
        }
        all
    }
}

impl Wish {
    fn next(&mut self) -> Option<ToSend> {
        let next = (!self.waiting.is_empty()).then(|| self.waiting.remove(0));
        self.is_sending = next.is_some();
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_of_what_somebody_drags_is_sent() {
        let (lamp, mut wishes) = (Uuid::from_u128(1), Wishes::default());
        let level = |level: f64| Command::to("level", level);
        assert_eq!(wishes.ask(lamp, level(10.), false), Some((level(10.), false)));
        assert_eq!(wishes.ask(lamp, level(20.), false), None);
        assert_eq!(wishes.ask(lamp, level(30.), false), None);
        assert_eq!(wishes.sent(lamp), Some((3, Some((level(30.), false)))));
        assert_eq!(wishes.sent(lamp), Some((3, None)));
        wishes.ask(lamp, level(40.), false);
        assert!(!wishes.settled(lamp, 3), "somebody wants something else by now");
        assert!(wishes.settled(lamp, 4));
        wishes.ask(lamp, level(50.), true);
        wishes.ask(lamp, level(60.), true);
        wishes.failed(lamp);
        assert_eq!(wishes.sent(lamp), None);
    }
}
