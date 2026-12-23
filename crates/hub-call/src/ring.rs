//! How a call begins and ends: who rings whom, who answers, and what every device shows because of it.
//!
//! Devices tell each other through signals in the chat, which only its members can open and which are signed. The one
//! that calls already says how it can be reached, and the one that answers says so too. So both know everything after
//! one message each, and people hear each other a moment after somebody picks up.
//!
//! This part only decides. It sends nothing and draws nothing: [`Rings::hear`] and the others return what to do.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{keys::Part, line::Terms};

/// Somebody's device in a call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Joining {
    pub part: Part,
    pub terms: Terms,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    pub call: Uuid,
    pub says: Says,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Says {
    Ring {
        video: bool,
        joining: Joining,
    },
    Answer {
        joining: Joining,
    },
    /// The caller talks to this device. All others that answered at the same moment stop.
    Taken {
        by: Uuid,
    },
    /// One of the devices of somebody says no for all of them.
    Decline,
    HangUp,
    /// From a newer app.
    #[serde(other)]
    Unknown,
}

/// Who a signal comes from. The chat has checked that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct From {
    pub chat: Uuid,
    pub account: Uuid,
    pub device: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// Somebody hung up after talking.
    Done {
        lasted: Duration,
    },
    /// Nobody answered, or the caller gave up.
    Missed,
    Declined,
    /// Answered or declined on another device of the same person.
    Elsewhere,
    /// The devices could not reach each other.
    NoWay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// It rings at the others.
    Calling,
    /// It rings here.
    Ringing,
    /// Somebody answered, and the devices look for a way to each other.
    Connecting,
    Talking {
        since: Instant,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub id: Uuid,
    pub chat: Uuid,
    /// The account of the one who called.
    pub by: Uuid,
    pub mine: bool,
    pub video: bool,
    pub stage: Stage,
    since: Instant,
    /// How to reach the caller, as long as it rings here.
    caller: Option<Joining>,
    /// The device at the other end, once it is clear which one.
    with: Option<Uuid>,
}

/// What has to happen because of something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Send {
        chat: Uuid,
        signal: Signal,
    },
    /// Tell the line how to reach the other device, and who it is.
    Agree {
        call: Uuid,
        theirs: Joining,
    },
    /// The call is over. Everything that belongs to it stops.
    End {
        call: Call,
        ending: Ending,
    },
}

/// How long it rings.
pub const RINGS: Duration = Duration::from_secs(45);
/// How long two devices look for a way to each other.
const CONNECTS: Duration = Duration::from_secs(20);

pub struct Rings {
    account: Uuid,
    device: Uuid,
    calls: Vec<Call>,
    /// Calls that ended a short time ago, so that a signal that comes late does not make them ring again.
    over: HashMap<Uuid, Instant>,
}

impl Rings {
    pub fn new(account: Uuid, device: Uuid) -> Self {
        Self { account, device, calls: Vec::new(), over: HashMap::new() }
    }

    /// The calls of this moment. Only one of them can be past ringing here.
    pub fn calls(&self) -> &[Call] {
        &self.calls
    }

    /// The call this device takes part in.
    pub fn active(&self) -> Option<&Call> {
        self.calls.iter().find(|call| call.stage != Stage::Ringing)
    }

    fn end(&mut self, now: Instant, id: Uuid, ending: Ending) -> Option<Act> {
        let at = self.calls.iter().position(|call| call.id == id)?;
        self.over.retain(|_, ended| now < *ended + RINGS * 4);
        self.over.insert(id, now);
        Some(Act::End { call: self.calls.remove(at), ending })
    }

    fn how_it_was(call: &Call, now: Instant) -> Ending {
        match call.stage {
            Stage::Talking { since } => Ending::Done { lasted: now - since },
            Stage::Connecting => Ending::NoWay,
            Stage::Calling | Stage::Ringing => Ending::Missed,
        }
    }

    /// Calls everybody in a chat. Whatever this device was doing ends.
    pub fn call(&mut self, now: Instant, chat: Uuid, video: bool, joining: Joining) -> (Uuid, Vec<Act>) {
        let mut acts: Vec<Act> = self.active().map(|call| call.id).map_or(Vec::new(), |id| self.hang_up(now, id));
        let id = Uuid::new_v4();
        let (by, stage) = (self.account, Stage::Calling);
        self.calls.push(Call { id, chat, by, mine: true, video, stage, since: now, caller: None, with: None });
        acts.push(Act::Send { chat, signal: Signal { call: id, says: Says::Ring { video, joining } } });
        (id, acts)
    }

    /// The person picks up here.
    pub fn answer(&mut self, now: Instant, id: Uuid, joining: Joining) -> Vec<Act> {
        if !self.calls.iter().any(|call| call.id == id && call.stage == Stage::Ringing) {
            return Vec::new();
        }
        let mut acts: Vec<Act> = self.active().map(|call| call.id).map_or(Vec::new(), |id| self.hang_up(now, id));
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id)
            && let Some(theirs) = call.caller.take()
        {
            (call.stage, call.since) = (Stage::Connecting, now);
            acts.push(Act::Send { chat: call.chat, signal: Signal { call: id, says: Says::Answer { joining } } });
            acts.push(Act::Agree { call: id, theirs });
        }
        acts
    }

    /// Hangs up, gives up, or says no, whatever fits.
    pub fn hang_up(&mut self, now: Instant, id: Uuid) -> Vec<Act> {
        let Some(call) = self.calls.iter().find(|call| call.id == id) else { return Vec::new() };
        let chat = call.chat;
        let (says, ending) = match call.stage {
            Stage::Ringing => (Says::Decline, Ending::Declined),
            _ => (Says::HangUp, Self::how_it_was(call, now)),
        };
        let send = Act::Send { chat, signal: Signal { call: id, says } };
        [send].into_iter().chain(self.end(now, id, ending)).collect()
    }

    /// The line works.
    pub fn connected(&mut self, now: Instant, id: Uuid) {
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id && call.stage == Stage::Connecting) {
            call.stage = Stage::Talking { since: now };
        }
    }

    pub fn hear(&mut self, now: Instant, from: From, signal: Signal) -> Vec<Act> {
        if from.device == self.device || self.over.contains_key(&signal.call) {
            return Vec::new();
        }
        let id = signal.call;
        let is_mine = from.account == self.account;
        let Some(call) = self.calls.iter_mut().find(|call| call.id == id) else {
            // Somebody who calls from another device of theirs does not want to be called here.
            if let Says::Ring { video, joining } = signal.says
                && !is_mine
            {
                self.calls.push(Call {
                    id,
                    chat: from.chat,
                    by: from.account,
                    mine: false,
                    video,
                    stage: Stage::Ringing,
                    since: now,
                    caller: Some(joining),
                    with: Some(from.device),
                });
            }
            return Vec::new();
        };
        // Members of other chats cannot end a call, even if they learned its number.
        if call.chat != from.chat {
            return Vec::new();
        }
        let is_partner = call.with == Some(from.device);
        let ending = match signal.says {
            Says::Answer { joining } if call.mine => {
                if call.stage != Stage::Calling {
                    return Vec::new();
                }
                (call.stage, call.since, call.with) = (Stage::Connecting, now, Some(from.device));
                let taken = Signal { call: id, says: Says::Taken { by: from.device } };
                let chat = call.chat;
                return vec![Act::Agree { call: id, theirs: joining }, Act::Send { chat, signal: taken }];
            }
            Says::Answer { .. } if is_mine && call.stage == Stage::Ringing => Ending::Elsewhere,
            Says::Taken { by } if is_partner && by != self.device => Ending::Elsewhere,
            Says::Decline if is_mine && call.stage == Stage::Ringing => Ending::Elsewhere,
            Says::Decline if call.mine && call.stage == Stage::Calling => Ending::Declined,
            Says::HangUp if is_partner => Self::how_it_was(call, now),
            _ => return Vec::new(),
        };
        self.end(now, id, ending).into_iter().collect()
    }

    /// Ends what took too long.
    pub fn tick(&mut self, now: Instant) -> Vec<Act> {
        let is_late = |call: &&Call| match call.stage {
            Stage::Calling | Stage::Ringing => now >= call.since + RINGS,
            Stage::Connecting => now >= call.since + CONNECTS,
            Stage::Talking { .. } => false,
        };
        let late: Vec<_> = self.calls.iter().filter(is_late).map(|call| (call.id, call.stage)).collect();
        let mut acts = Vec::new();
        for (id, stage) in late {
            if stage == Stage::Ringing {
                acts.extend(self.end(now, id, Ending::Missed));
            } else {
                acts.extend(self.hang_up(now, id));
            }
        }
        acts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line::Line;

    struct Device {
        from: From,
        rings: Rings,
    }

    fn device(chat: Uuid, account: Uuid) -> Device {
        let device = Uuid::new_v4();
        Device { from: From { chat, account, device }, rings: Rings::new(account, device) }
    }

    fn joining() -> Joining {
        let line = &mut Line::new(Instant::now(), &[], true);
        Joining { part: crate::keys::new_part(), terms: line.terms() }
    }

    fn signals(acts: &[Act]) -> Vec<Signal> {
        let signal = |act: &Act| match act {
            Act::Send { signal, .. } => Some(signal.clone()),
            _ => None,
        };
        acts.iter().filter_map(signal).collect()
    }

    fn endings(acts: &[Act]) -> Vec<Ending> {
        let ending = |act: &Act| match act {
            Act::End { ending, .. } => Some(*ending),
            _ => None,
        };
        acts.iter().filter_map(ending).collect()
    }

    /// Lets one device do something and everybody else hear of it, until nobody has anything left to say.
    fn spread(devices: &mut [Device], from: usize, acts: Vec<Act>) -> Vec<(usize, Act)> {
        let mut all = Vec::new();
        let mut open: Vec<_> = acts.into_iter().map(|act| (from, act)).collect();
        while let Some((from, act)) = open.pop() {
            for signal in signals(std::slice::from_ref(&act)) {
                // As it travels.
                let signal: Signal = serde_json::from_str(&serde_json::to_string(&signal).unwrap()).unwrap();
                let sender = devices[from].from;
                for (n, device) in devices.iter_mut().enumerate() {
                    let acts = device.rings.hear(Instant::now(), sender, signal.clone());
                    open.extend(acts.into_iter().map(|act| (n, act)));
                }
            }
            all.push((from, act));
        }
        all
    }

    /// Alice with one device and Bob with two.
    fn home() -> Vec<Device> {
        let (chat, alice, bob) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        vec![device(chat, alice), device(chat, bob), device(chat, bob)]
    }

    #[test]
    fn one_device_answers_and_the_other_stops_ringing() {
        let (mut devices, now) = (home(), Instant::now());
        let chat = devices[0].from.chat;
        let (id, acts) = devices[0].rings.call(now, chat, true, joining());
        spread(&mut devices, 0, acts);
        assert!(devices[1..].iter().all(|device| device.rings.calls()[0].stage == Stage::Ringing));

        let acts = devices[1].rings.answer(now, id, joining());
        let happened = spread(&mut devices, 1, acts);
        let agreed: Vec<_> = happened.iter().filter(|(_, act)| matches!(act, Act::Agree { .. })).collect();
        assert_eq!(agreed.len(), 2);
        assert!(devices[2].rings.calls().is_empty());
        for device in &mut devices[..2] {
            device.rings.connected(now, id);
            assert_eq!(device.rings.active().unwrap().stage, Stage::Talking { since: now });
        }

        let acts = devices[0].rings.hang_up(now + Duration::from_secs(9), id);
        assert_eq!(endings(&acts), [Ending::Done { lasted: Duration::from_secs(9) }]);
        spread(&mut devices, 0, acts);
        assert!(devices.iter().all(|device| device.rings.calls().is_empty()));
    }

    #[test]
    fn two_devices_that_answer_at_once() {
        let (mut devices, now) = (home(), Instant::now());
        let chat = devices[0].from.chat;
        let (id, acts) = devices[0].rings.call(now, chat, false, joining());
        spread(&mut devices, 0, acts);
        let first = devices[1].rings.answer(now, id, joining());
        let second = devices[2].rings.answer(now, id, joining());
        let mut happened = spread(&mut devices, 1, first);
        happened.extend(spread(&mut devices, 2, second));
        let ended: Vec<_> =
            happened.iter().filter(|(_, act)| matches!(act, Act::End { .. })).map(|(n, _)| *n).collect();
        assert_eq!(ended, [2]);
        assert!(devices[0].rings.active().is_some() && devices[1].rings.active().is_some());
    }

    #[test]
    fn says_no_for_all_devices() {
        let (mut devices, now) = (home(), Instant::now());
        let chat = devices[0].from.chat;
        let (id, acts) = devices[0].rings.call(now, chat, false, joining());
        spread(&mut devices, 0, acts);
        let acts = devices[2].rings.hang_up(now, id);
        let happened = spread(&mut devices, 2, acts);
        let ended: HashMap<_, _> = happened
            .iter()
            .flat_map(|(n, act)| endings(std::slice::from_ref(act)).into_iter().map(|it| (*n, it)))
            .collect();
        assert_eq!(ended, [(0, Ending::Declined), (1, Ending::Elsewhere), (2, Ending::Declined)].into());
    }

    #[test]
    fn stops_ringing_by_itself_and_never_again() {
        let (mut devices, now) = (home(), Instant::now());
        let chat = devices[0].from.chat;
        let (_, acts) = devices[0].rings.call(now, chat, false, joining());
        let ring = signals(&acts);
        spread(&mut devices, 0, acts);
        let later = Instant::now() + RINGS;
        for device in &mut devices {
            assert_eq!(endings(&device.rings.tick(later)), [Ending::Missed]);
        }
        let caller = devices[0].from;
        assert!(devices[1].rings.hear(later, caller, ring[0].clone()).is_empty());
        assert!(devices[1].rings.calls().is_empty());
    }

    #[test]
    fn nobody_else_can_end_a_call() {
        let (mut devices, now) = (home(), Instant::now());
        let chat = devices[0].from.chat;
        devices.push(device(chat, Uuid::new_v4()));
        let (id, acts) = devices[0].rings.call(now, chat, false, joining());
        spread(&mut devices, 0, acts);
        let acts = devices[1].rings.answer(now, id, joining());
        spread(&mut devices, 1, acts);
        let stranger = devices[3].from;
        let hang_up = Signal { call: id, says: Says::HangUp };
        assert!(devices[0].rings.hear(now, stranger, hang_up.clone()).is_empty());
        let elsewhere = From { chat: Uuid::new_v4(), ..devices[1].from };
        assert!(devices[0].rings.hear(now, elsewhere, hang_up).is_empty());
    }
}
