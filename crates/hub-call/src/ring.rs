//! How a call begins and ends: who rings whom, who answers, and what every device shows because of it.
//!
//! Devices tell each other through signals in the chat, which only its members can open and which are signed. The one
//! that calls already says how it can be reached, and the one that answers says so too. So both know everything after
//! one message each, and people hear each other a moment after somebody picks up.
//!
//! In a group, everybody talks through the hub, so nobody has to know how to reach the others. Whoever comes in says who
//! they are, and the ones who are there already say it back.
//!
//! A meeting is such a call that does not ring. People come when it is time, some of them with a link and without an
//! account, see [`crate::guests`].
//!
//! This part only decides. It sends nothing and draws nothing: [`Rings::hear`] and the others return what to do.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use hub_video::Coding;

use crate::{
    guests::{Admitted, Guest},
    keys::Part,
    line::Terms,
};

/// Somebody's device in a call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Joining {
    pub part: Part,
    pub terms: Terms,
    /// The ways of compressing pictures that this device can open.
    #[serde(default)]
    pub opens: Vec<Coding>,
}

/// What a device lets the others hear and see. Without it, nobody could tell a camera that is off from a bad line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Giving {
    pub voice: bool,
    pub camera: bool,
    pub screen: bool,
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
        /// How to reach the caller. `None` in a group, where everybody goes to the hub.
        joining: Option<Joining>,
    },
    /// In a group: this device is in the call now, or its microphone or camera went on or off.
    Here {
        here: Here,
        /// Said because somebody else came in, so nobody has to say anything back.
        answers: bool,
    },
    Answer {
        joining: Joining,
    },
    /// The caller talks to this device. All others that answered at the same moment stop.
    Taken {
        by: Uuid,
    },
    /// The devices do not reach each other, or this one knows that they will not. So it goes to the hub now, and the
    /// other one should come there too. Can be the answer to a call, and can be said in the middle of one.
    AtHub,
    /// One of the devices of somebody says no for all of them.
    Decline,
    HangUp,
    /// Said again whenever it changes.
    Giving(Giving),
    /// Somebody let a guest in, or removed them.
    Guest {
        guest: Uuid,
        is_in: bool,
    },
    /// From a newer app.
    #[serde(other)]
    Unknown,
}

/// What everybody in a group has to know about a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Here {
    /// By this, the others find the sound and the pictures that belong to it.
    pub part: Part,
    pub giving: Giving,
    pub opens: Vec<Coding>,
    /// Whom somebody let in, for those who came later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guests: Vec<Uuid>,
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
    /// When the caller last said that it rings.
    rang: Instant,
    /// How to reach the caller, as long as it rings here.
    caller: Option<Joining>,
    /// Whether it goes through the hub, because there are more than two people in the chat or somebody lives elsewhere.
    pub group: bool,
    /// Whether this person called the only other one in the chat. Then it is over when that one does not want to.
    pub only_two: bool,
    /// Nobody has to hear it ring: both know of it already, or it is a meeting.
    met: bool,
    /// It rang nowhere, because everybody knew when it begins.
    pub is_meeting: bool,
    /// People can join with a link, so somebody who is alone waits for them.
    pub is_open: bool,
    pub admitted: Admitted,
    /// The line to the other device or to the hub works.
    connected: bool,
    /// The devices of the others. Between two people there is one, once it is clear which.
    pub others: Vec<Other>,
}

/// Somebody else in a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Other {
    pub account: Uuid,
    pub device: Uuid,
    /// What a guest calls themselves. Their account and their device are both [`Guest::id`].
    pub guest: Option<String>,
    /// `None` until it said so.
    pub part: Option<Part>,
    /// What it lets this device hear and see.
    pub giving: Giving,
    /// The ways of compressing pictures that it can open.
    pub opens: Vec<Coding>,
}

impl Other {
    fn new(from: From, joining: Option<&Joining>) -> Self {
        Self {
            account: from.account,
            device: from.device,
            guest: None,
            part: joining.map(|joining| joining.part),
            giving: Giving::default(),
            opens: joining.map(|joining| joining.opens.clone()).unwrap_or_default(),
        }
    }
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
    /// Tell everybody in the group that this device is here, and what it lets them hear and see.
    Introduce {
        call: Uuid,
        answers: bool,
    },
    /// Both called each other at the same moment. Answer this one, as if the person had done it.
    Meet {
        call: Uuid,
    },
    /// Go on through the hub, because the devices do not reach each other.
    GoToHub {
        call: Uuid,
    },
    /// The call is over. Everything that belongs to it stops.
    End {
        call: Call,
        ending: Ending,
    },
}

/// How long it rings.
pub const RINGS: Duration = Duration::from_secs(45);
/// How often the caller says it again. So it also rings for whoever was away for a moment, and it stops ringing when the
/// caller's computer is gone and cannot say so.
const AGAIN: Duration = Duration::from_secs(3);
/// After this long without hearing it again, nobody calls any more.
const SILENT: Duration = Duration::from_secs(10);
/// How long two devices look for a way to each other.
const CONNECTS: Duration = Duration::from_secs(20);
/// After this long, they do it through the hub. At home it takes a small part of a second.
const DIRECTLY: Duration = Duration::from_secs(3);

pub struct Rings {
    account: Uuid,
    device: Uuid,
    calls: Vec<Call>,
    /// Calls that ended a short time ago, so that a signal that comes late does not make them ring again.
    over: HashMap<Uuid, Instant>,
    /// How this device rings at the others.
    ringing: Option<Ringing>,
    /// By chat: who came with a link, as the hub says.
    guests: HashMap<Uuid, Vec<Guest>>,
}

struct Ringing {
    signal: Signal,
    until: Instant,
    again: Instant,
}

impl Rings {
    pub fn new(account: Uuid, device: Uuid) -> Self {
        Self { account, device, calls: Vec::new(), over: HashMap::new(), ringing: None, guests: HashMap::new() }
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

    /// Calls the other person in a chat. Whatever this device was doing ends.
    pub fn call(&mut self, now: Instant, id: Uuid, chat: Uuid, video: bool, joining: Joining) -> Vec<Act> {
        let mut acts = self.begin(now, id, chat, video, false);
        acts.push(self.ring(now, chat, id, Says::Ring { video, joining: Some(joining) }));
        acts
    }

    /// Calls a group. It only rings at the others once the hub is ready, see [`Rings::joined`].
    pub fn call_group(&mut self, now: Instant, id: Uuid, chat: Uuid, video: bool, only_two: bool) -> Vec<Act> {
        let acts = self.begin(now, id, chat, video, true);
        self.calls.iter_mut().filter(|call| call.id == id).for_each(|call| call.only_two = only_two);
        acts
    }

    /// Begins a meeting, or joins the one that goes on. It rings nowhere.
    pub fn meet(&mut self, now: Instant, id: Uuid, chat: Uuid, video: bool) -> Vec<Act> {
        let acts = self.begin(now, id, chat, video, true);
        for call in self.calls.iter_mut().filter(|call| call.id == id) {
            (call.stage, call.met, call.is_meeting) = (Stage::Connecting, true, true);
        }
        acts
    }

    /// Says whether people can join the calls of a chat with a link.
    pub fn open(&mut self, chat: Uuid, is_open: bool) {
        self.calls.iter_mut().filter(|call| call.chat == chat).for_each(|call| call.is_open = is_open);
    }

    /// Whoever came with a link to this chat, as the hub says.
    pub fn guests(&self, chat: Uuid) -> &[Guest] {
        self.guests.get(&chat).map_or(&[], Vec::as_slice)
    }

    /// The hub says who came with a link to a chat.
    pub fn at_door(&mut self, now: Instant, chat: Uuid, guests: Vec<Guest>) {
        if guests.is_empty() {
            self.guests.remove(&chat)
        } else {
            self.guests.insert(chat, guests)
        };
        self.seat_guests(now, chat);
    }

    /// The person lets a guest into the call of this moment, or removes them.
    pub fn decide(&mut self, now: Instant, guest: Uuid, is_in: bool) -> Vec<Act> {
        let call = self.calls.iter_mut().find(|call| !matches!(call.stage, Stage::Ringing | Stage::Calling));
        let Some(call) = call else { return Vec::new() };
        call.admitted.decide(guest, is_in);
        let (chat, signal) = (call.chat, Signal { call: call.id, says: Says::Guest { guest, is_in } });
        self.seat_guests(now, chat);
        vec![Act::Send { chat, signal }]
    }

    /// Those whom somebody let in are in the call like everybody else, as soon as they connect.
    fn seat_guests(&mut self, now: Instant, chat: Uuid) {
        let known = self.guests.get(&chat).map_or(&[][..], Vec::as_slice);
        for call in self.calls.iter_mut().filter(|call| call.chat == chat && call.group) {
            let mut others = std::mem::take(&mut call.others);
            others.retain(|other| other.guest.is_none());
            for guest in known.iter().filter(|guest| call.admitted.has(guest.id)) {
                // Nobody can pass for somebody else.
                if guest.part.is_some() && others.iter().all(|other| other.part != guest.part) {
                    others.push(Other {
                        account: guest.id,
                        device: guest.id,
                        guest: Some(guest.name.clone()),
                        part: guest.part,
                        giving: guest.giving,
                        opens: guest.opens.clone(),
                    });
                }
            }
            call.video |= others.iter().any(|other| other.guest.is_some() && other.giving.camera);
            call.others = others;
            if call.others.iter().any(|other| other.guest.is_some()) {
                call.talk(now);
            }
        }
    }

    /// The hub does not let this device in.
    pub fn not_joined(&mut self, now: Instant, id: Uuid) -> Vec<Act> {
        self.end(now, id, Ending::NoWay).into_iter().collect()
    }

    /// The hub let this device into the call of a group. `really` is the number of that call, which is another one than
    /// asked for if there was one already.
    pub fn joined(&mut self, now: Instant, id: Uuid, really: Uuid, is_first: bool) -> Vec<Act> {
        // It rang here before, or this person was in it already.
        self.over.remove(&really);
        if really != id {
            self.calls.retain(|call| call.id != really);
        }
        let Some(call) = self.calls.iter_mut().find(|call| call.id == id) else { return Vec::new() };
        call.id = really;
        let rings = is_first && !std::mem::replace(&mut call.met, true);
        let (chat, video) = (call.chat, call.video);
        let mut acts = Vec::new();
        if rings {
            acts.push(self.ring(now, chat, really, Says::Ring { video, joining: None }));
        } else if call.stage == Stage::Calling && !is_first {
            // Somebody was faster, or the others talk already.
            (call.stage, call.since, call.mine) = (Stage::Connecting, now, false);
        }
        acts.push(Act::Introduce { call: really, answers: false });
        self.seat_guests(now, chat);
        acts
    }

    fn ring(&mut self, now: Instant, chat: Uuid, call: Uuid, says: Says) -> Act {
        let signal = Signal { call, says };
        self.ringing = Some(Ringing { signal: signal.clone(), until: now + RINGS, again: now + AGAIN });
        Act::Send { chat, signal }
    }

    /// Rings once more at whoever has not answered yet. All others take no notice.
    fn ring_again(&mut self, now: Instant) -> Option<Act> {
        let ringing = self.ringing.as_mut().filter(|ringing| now < ringing.until)?;
        let call = self.calls.iter().find(|call| call.id == ringing.signal.call && call.mine)?;
        // In a group, others may still come when the first ones talk already.
        if call.stage != Stage::Calling && (!call.group || call.only_two) {
            return None;
        }
        ringing.again = now + AGAIN;
        Some(Act::Send { chat: call.chat, signal: ringing.signal.clone() })
    }

    /// A device came into the chat. It cannot open what was said before, so it rings there when it is said again.
    pub fn somebody_came(&mut self, now: Instant) -> Option<Act> {
        self.ring_again(now)
    }

    /// This device does not hear any more what others say. So nobody can answer here, and nobody knows whether they still
    /// call. If they do, it rings again as soon as they are heard.
    pub fn out_of_touch(&mut self) -> Vec<Act> {
        self.forget(|call| call.stage == Stage::Ringing)
    }

    /// Stops ringing here, but not for good.
    fn forget(&mut self, which: impl Fn(&Call) -> bool) -> Vec<Act> {
        self.calls.extract_if(.., |call| which(call)).map(|call| Act::End { call, ending: Ending::Missed }).collect()
    }

    /// The hub says that a device is not in the call of a group any more, although it said nothing.
    pub fn gone(&mut self, id: Uuid, part: Part) {
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id && call.group) {
            call.others.retain(|other| other.part != Some(part));
        }
    }

    fn begin(&mut self, now: Instant, id: Uuid, chat: Uuid, video: bool, group: bool) -> Vec<Act> {
        let acts: Vec<Act> = self.active().map(|call| call.id).map_or(Vec::new(), |id| self.hang_up(now, id));
        let (by, stage) = (self.account, Stage::Calling);
        self.calls.push(Call {
            id,
            chat,
            by,
            mine: true,
            video,
            stage,
            since: now,
            rang: now,
            caller: None,
            group,
            only_two: false,
            met: false,
            is_meeting: false,
            is_open: false,
            admitted: Admitted::default(),
            connected: false,
            others: Vec::new(),
        });
        acts
    }

    /// The person picks up here.
    pub fn answer(&mut self, now: Instant, id: Uuid, joining: Joining) -> Vec<Act> {
        let mut acts = self.make_room(now, id);
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id && call.stage == Stage::Ringing)
            && let Some(theirs) = call.caller.take()
        {
            (call.stage, call.since) = (Stage::Connecting, now);
            acts.push(Act::Send { chat: call.chat, signal: Signal { call: id, says: Says::Answer { joining } } });
            acts.push(Act::Agree { call: id, theirs });
        }
        acts
    }

    /// The same on a device that knows it can only be reached through the hub. It has to go there next.
    pub fn answer_at_hub(&mut self, now: Instant, id: Uuid) -> Vec<Act> {
        let mut acts = self.make_room(now, id);
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id && call.stage == Stage::Ringing) {
            (call.stage, call.since) = (Stage::Connecting, now);
            call.go_to_hub();
            acts.push(Act::Send { chat: call.chat, signal: Signal { call: id, says: Says::AtHub } });
        }
        acts
    }

    /// Two devices that talk directly, or try to, do not reach each other. They go on through the hub.
    pub fn go_to_hub(&mut self, id: Uuid) -> Vec<Act> {
        let talks = |call: &&mut Call| matches!(call.stage, Stage::Connecting | Stage::Talking { .. });
        let call = self.calls.iter_mut().find(|call| call.id == id && !call.group).filter(talks);
        let Some(call) = call else { return Vec::new() };
        call.go_to_hub();
        vec![Act::Send { chat: call.chat, signal: Signal { call: id, says: Says::AtHub } }, Act::GoToHub { call: id }]
    }

    /// Ends what this device does when the person picks up another call.
    fn make_room(&mut self, now: Instant, id: Uuid) -> Vec<Act> {
        if !self.calls.iter().any(|call| call.id == id && call.stage == Stage::Ringing) {
            return Vec::new();
        }
        let chat = self.calls.iter().find(|call| call.id == id).map(|call| call.chat);
        let meets = |call: &Call| call.stage == Stage::Calling && Some(call.chat) == chat;
        match self.active().map(|call| (call.id, meets(call))) {
            // The other side has never heard of that one, because it called too.
            Some((mine, true)) => self.end(now, mine, Ending::Elsewhere).into_iter().collect(),
            Some((other, false)) => self.hang_up(now, other),
            None => Vec::new(),
        }
    }

    /// The person goes into the call of a group that rings here. The hub is asked next, see [`Rings::joined`].
    pub fn answer_group(&mut self, now: Instant, id: Uuid) -> Vec<Act> {
        let acts = self.active().map(|call| call.id).map_or(Vec::new(), |id| self.hang_up(now, id));
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id && call.stage == Stage::Ringing) {
            (call.stage, call.since) = (Stage::Connecting, now);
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

    /// Somebody turned a camera on, so from now on it is a call with video.
    pub fn films(&mut self, id: Uuid) {
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id) {
            call.video = true;
        }
    }

    /// The line works.
    pub fn connected(&mut self, now: Instant, id: Uuid) {
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id) {
            call.connected = true;
            call.talk(now);
        }
    }

    pub fn hear(&mut self, now: Instant, from: From, signal: Signal) -> Vec<Act> {
        if from.device == self.device || self.over.contains_key(&signal.call) {
            return Vec::new();
        }
        let id = signal.call;
        let is_mine = from.account == self.account;
        // Both sides see both calls, and both take the one with the smaller number.
        let mine = self.calls.iter().find(|call| call.mine && call.chat == from.chat && call.stage == Stage::Calling);
        let mine = mine.filter(|_| matches!(signal.says, Says::Ring { .. }) && !is_mine).map(|call| call.id);
        if mine.is_some_and(|mine| mine < id) {
            return Vec::new();
        }
        let meets = mine.is_some();
        let is_waiting = |call: &Call| call.group && call.chat == from.chat && call.stage == Stage::Calling;
        if self.calls.iter().any(|call| call.id != id && is_waiting(call)) {
            // The hub is about to say that somebody else was faster.
            return Vec::new();
        }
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
                    rang: now,
                    group: joining.is_none(),
                    only_two: false,
                    met: false,
                    is_meeting: false,
                    is_open: false,
                    admitted: Admitted::default(),
                    connected: false,
                    others: vec![Other::new(from, joining.as_ref())],
                    caller: joining,
                });
            }
            return meets.then_some(Act::Meet { call: id }).into_iter().collect();
        };
        // Members of other chats cannot end a call, even if they learned its number.
        if call.chat != from.chat {
            return Vec::new();
        }
        if matches!(signal.says, Says::Ring { .. }) {
            call.rang = now;
            return Vec::new();
        }
        if call.group {
            return self.hear_group(now, id, from, signal.says);
        }
        let is_partner = call.others.iter().any(|other| other.device == from.device);
        let ending = match signal.says {
            Says::Answer { joining } if call.mine => {
                if call.stage != Stage::Calling {
                    return Vec::new();
                }
                (call.stage, call.since) = (Stage::Connecting, now);
                call.others = vec![Other::new(from, Some(&joining))];
                let taken = Signal { call: id, says: Says::Taken { by: from.device } };
                let chat = call.chat;
                return vec![Act::Agree { call: id, theirs: joining }, Act::Send { chat, signal: taken }];
            }
            Says::AtHub if call.mine && call.stage == Stage::Calling => {
                (call.stage, call.since) = (Stage::Connecting, now);
                call.others = vec![Other::new(from, None)];
                call.go_to_hub();
                let taken = Signal { call: id, says: Says::Taken { by: from.device } };
                return vec![Act::Send { chat: call.chat, signal: taken }, Act::GoToHub { call: id }];
            }
            Says::AtHub if is_partner && matches!(call.stage, Stage::Connecting | Stage::Talking { .. }) => {
                call.go_to_hub();
                return vec![Act::GoToHub { call: id }];
            }
            Says::Answer { .. } | Says::AtHub if is_mine && call.stage == Stage::Ringing => Ending::Elsewhere,
            Says::Taken { by } if is_partner && by != self.device => Ending::Elsewhere,
            Says::Decline if is_mine && call.stage == Stage::Ringing => Ending::Elsewhere,
            Says::Decline if call.mine && call.stage == Stage::Calling => Ending::Declined,
            Says::HangUp if is_partner => Self::how_it_was(call, now),
            Says::Giving(giving) if is_partner => {
                call.others.iter_mut().for_each(|other| other.giving = giving);
                call.video |= giving.camera;
                return Vec::new();
            }
            _ => return Vec::new(),
        };
        self.end(now, id, ending).into_iter().collect()
    }

    fn hear_group(&mut self, now: Instant, id: Uuid, from: From, says: Says) -> Vec<Act> {
        let Some(call) = self.calls.iter_mut().find(|call| call.id == id) else { return Vec::new() };
        let rings_here = call.stage == Stage::Ringing;
        let ending = match says {
            // Another device of this person does it for all of them.
            Says::Here { .. } | Says::Decline if from.account == self.account && rings_here => Ending::Elsewhere,
            // Two devices of the other person picked up, and the caller took the other one.
            Says::Taken { by } if by != self.device && call.others.iter().any(|other| other.device == from.device) => {
                Ending::Elsewhere
            }
            Says::Decline if call.only_two && call.stage == Stage::Calling => Ending::Declined,
            Says::Guest { guest, is_in } if !rings_here => {
                call.admitted.decide(guest, is_in);
                self.seat_guests(now, from.chat);
                return Vec::new();
            }
            Says::Here { here: Here { part, giving, opens, guests }, answers } => {
                let (account, device) = (from.account, from.device);
                let other = Other { account, device, guest: None, part: Some(part), giving, opens };
                call.video |= giving.camera;
                call.admitted.learn(guests);
                let is_new = match call.others.iter_mut().find(|known| known.device == from.device) {
                    // The caller is known before it said this.
                    Some(known) => std::mem::replace(known, other).part != Some(part),
                    None => {
                        call.others.push(other);
                        true
                    }
                };
                call.talk(now);
                let should_answer = is_new && !answers && !rings_here;
                self.seat_guests(now, from.chat);
                return should_answer.then_some(Act::Introduce { call: id, answers: true }).into_iter().collect();
            }
            Says::HangUp => {
                let before = call.others.len();
                call.others.retain(|other| other.device != from.device);
                // The hub may have said a moment earlier that the last one is gone.
                let talks = matches!(call.stage, Stage::Talking { .. });
                if before == 0 && !talks || !call.others.is_empty() {
                    return Vec::new();
                }
                if !rings_here {
                    // Nobody is left to talk to, unless somebody can still come.
                    return if call.is_open { Vec::new() } else { self.hang_up(now, id) };
                }
                Ending::Missed
            }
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
        let is_stuck = |call: &&Call| call.stage == Stage::Connecting && !call.group && now >= call.since + DIRECTLY;
        let stuck: Vec<Uuid> = self.calls.iter().filter(is_stuck).map(|call| call.id).collect();
        let mut acts: Vec<Act> = stuck.into_iter().flat_map(|id| self.go_to_hub(id)).collect();
        for (id, stage) in late {
            if stage == Stage::Ringing {
                acts.extend(self.end(now, id, Ending::Missed));
            } else {
                acts.extend(self.hang_up(now, id));
            }
        }
        acts.extend(self.forget(|call| call.stage == Stage::Ringing && now >= call.rang + SILENT));
        if self.ringing.as_ref().is_some_and(|ringing| now >= ringing.again) {
            acts.extend(self.ring_again(now));
        }
        acts
    }
}

impl Call {
    /// Goes on as the calls of groups do.
    fn go_to_hub(&mut self) {
        (self.group, self.met, self.connected, self.caller) = (true, true, false, None);
        self.only_two = self.mine;
        // They say it again there.
        self.others.iter_mut().for_each(|other| other.part = None);
    }

    /// Somebody can be heard as soon as the line works and there is somebody.
    fn talk(&mut self, now: Instant) {
        let is_ready = match self.stage {
            Stage::Connecting => true,
            Stage::Calling => self.group && !self.others.is_empty(),
            _ => false,
        };
        if self.connected && is_ready {
            self.stage = Stage::Talking { since: now };
        }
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
        Joining { part: crate::keys::new_part(), terms: line.terms(), opens: vec![Coding::H264] }
    }

    fn here(n: usize) -> Here {
        Here { part: [n as u8; 16], giving: Giving::default(), opens: Vec::new(), guests: Vec::new() }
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

    /// Stands in for the hub: whoever wants to come in is in at once.
    fn enter(devices: &mut [Device], who: usize, id: Uuid, really: Uuid, is_first: bool) -> Vec<(usize, Act)> {
        let now = Instant::now();
        let mut acts = devices[who].rings.joined(now, id, really, is_first);
        devices[who].rings.connected(now, really);
        let mut happened = Vec::new();
        while !acts.is_empty() {
            let mut next = Vec::new();
            for (n, act) in spread(devices, who, std::mem::take(&mut acts)) {
                if let Act::Introduce { call, answers } = act {
                    let signal = Signal { call, says: Says::Here { here: here(n), answers } };
                    let chat = devices[n].from.chat;
                    next.extend(spread(devices, n, vec![Act::Send { chat, signal }]));
                } else {
                    happened.push((n, act));
                }
            }
            for (n, act) in next {
                if let Act::Introduce { call, answers } = act {
                    let signal = Signal { call, says: Says::Here { here: here(n), answers } };
                    let chat = devices[n].from.chat;
                    let more = spread(devices, n, vec![Act::Send { chat, signal }]);
                    assert!(!more.iter().any(|(_, act)| matches!(act, Act::Introduce { .. })), "it never ends");
                }
            }
        }
        happened
    }

    #[test]
    fn a_group_comes_together_and_the_last_one_does_not_wait_alone() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        // Alice, Bob with two devices, and Carla.
        let bob = Uuid::new_v4();
        let mut devices: Vec<Device> =
            [Uuid::new_v4(), bob, bob, Uuid::new_v4()].map(|account| device(chat, account)).into();
        devices[0].rings.call_group(now, id, chat, true, false);
        assert_eq!(devices[0].rings.active().unwrap().stage, Stage::Calling);
        enter(&mut devices, 0, id, id, true);
        assert!(devices[1..].iter().all(|it| it.rings.calls()[0].stage == Stage::Ringing && it.rings.calls()[0].group));
        assert_eq!(devices[0].rings.active().unwrap().stage, Stage::Calling);

        devices[1].rings.answer_group(now, id);
        enter(&mut devices, 1, id, id, false);
        assert!(devices[2].rings.calls().is_empty(), "Bob is there already");
        // Carla calls instead of answering, and lands in the same call.
        let mine = Uuid::new_v4();
        devices[3].rings.call_group(now, mine, chat, false, false);
        enter(&mut devices, 3, mine, id, false);
        for (n, others) in [(0, 2), (1, 2), (3, 2)] {
            let call = devices[n].rings.active().unwrap();
            assert!(matches!(call.stage, Stage::Talking { .. }), "{n} {:?}", call.stage);
            let known = call.others.iter().filter(|other| other.part.is_some()).count();
            assert_eq!((call.id, known, devices[n].rings.calls().len()), (id, others, 1), "{n}");
        }

        let acts = devices[0].rings.hang_up(now, id);
        spread(&mut devices, 0, acts);
        assert_eq!(devices[1].rings.active().unwrap().others.len(), 1);
        let acts = devices[3].rings.hang_up(now, id);
        let happened = spread(&mut devices, 3, acts);
        assert!(happened.iter().any(|(n, act)| *n == 1 && matches!(act, Act::End { .. })));
        assert!(devices.iter().all(|device| device.rings.calls().is_empty()));
    }

    /// The hub of the call started again while it rang.
    #[test]
    fn a_new_line_to_the_hub_is_no_answer() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        let mut devices: Vec<Device> = (0..2).map(|_| device(chat, Uuid::new_v4())).collect();
        devices[0].rings.call_group(now, id, chat, false, true);
        enter(&mut devices, 0, id, id, true);
        assert!(enter(&mut devices, 0, id, id, true).is_empty());
        assert_eq!(devices[0].rings.active().unwrap().stage, Stage::Calling);
        assert!(!signals(&devices[0].rings.tick(now + AGAIN * 2)).is_empty(), "it does not ring any more");
        devices[1].rings.answer_group(now, id);
        enter(&mut devices, 1, id, id, false);
        assert!(devices.iter().all(|it| matches!(it.rings.active().unwrap().stage, Stage::Talking { .. })));
    }

    #[test]
    fn whoever_hung_up_comes_back_and_whoever_vanished_is_gone() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        let mut devices: Vec<Device> = (0..3).map(|_| device(chat, Uuid::new_v4())).collect();
        devices[0].rings.call_group(now, id, chat, false, false);
        enter(&mut devices, 0, id, id, true);
        devices[1].rings.answer_group(now, id);
        enter(&mut devices, 1, id, id, false);
        let known = |device: &Device| {
            let call = device.rings.active().unwrap();
            call.others.iter().filter(|other| other.part.is_some()).count()
        };
        // One did not want to, and one leaves. Both come back with the button in the chat.
        for (who, others) in [(2, 2), (1, 2)] {
            let acts = devices[who].rings.hang_up(now, id);
            spread(&mut devices, who, acts);
            assert!(devices[who].rings.calls().is_empty());
            let mine = Uuid::new_v4();
            devices[who].rings.call_group(now, mine, chat, false, false);
            enter(&mut devices, who, mine, id, false);
            assert_eq!(devices.iter().map(known).collect::<Vec<_>>(), [others; 3], "{who}");
        }
        devices[0].rings.gone(id, [2; 16]);
        assert_eq!(known(&devices[0]), 1);
    }

    #[test]
    fn a_meeting_waits_and_only_takes_in_guests_whom_somebody_admits() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        let mut devices: Vec<Device> = (0..3).map(|_| device(chat, Uuid::new_v4())).collect();
        assert!(signals(&devices[0].rings.meet(now, id, chat, true)).is_empty());
        devices[0].rings.open(chat, true);
        let acts = enter(&mut devices, 0, id, id, true);
        assert!(acts.is_empty() && devices[1].rings.calls().is_empty(), "it rings nowhere");
        let known = |device: &Device| {
            let call = device.rings.active().unwrap();
            assert!(matches!(call.stage, Stage::Talking { .. }));
            call.others.iter().map(|other| other.guest.clone().unwrap_or_default()).collect::<Vec<_>>()
        };
        assert!(known(&devices[0]).is_empty());

        // The hub says that somebody has let Maria in, but nobody has.
        let maria = Guest {
            id: Uuid::new_v4(),
            name: "Maria".into(),
            part: Some([9; 16]),
            giving: Giving::default(),
            opens: vec![Coding::H264],
            is_admitted: true,
        };
        devices.iter_mut().for_each(|it| it.rings.at_door(now, chat, vec![maria.clone()]));
        assert!(known(&devices[0]).is_empty());
        let mine = Uuid::new_v4();
        devices[1].rings.meet(now, mine, chat, false);
        enter(&mut devices, 1, mine, id, false);
        let acts = devices[1].rings.decide(now, maria.id, true);
        spread(&mut devices, 1, acts);
        assert_eq!([known(&devices[0]), known(&devices[1])], [["", "Maria"], ["", "Maria"]]);

        // Whoever comes later hears of her from the others, once they are told so themselves.
        let guests = devices[0].rings.active().unwrap().admitted.all();
        assert_eq!(guests, [maria.id]);
        let acts = devices[0].rings.decide(now, maria.id, false);
        spread(&mut devices, 0, acts);
        assert_eq!([known(&devices[0]), known(&devices[1])], [[""], [""]]);

        // The last one still waits for others, because the link works.
        let acts = devices[1].rings.hang_up(now, id);
        spread(&mut devices, 1, acts);
        assert!(known(&devices[0]).is_empty());
        let as_anna = Guest { part: Some([1; 16]), ..maria };
        let mine = Uuid::new_v4();
        devices[1].rings.meet(now, mine, chat, false);
        enter(&mut devices, 1, mine, id, false);
        let acts = devices[1].rings.decide(now, as_anna.id, true);
        spread(&mut devices, 1, acts);
        devices[0].rings.at_door(now, chat, vec![as_anna]);
        assert_eq!(known(&devices[0]), [""], "nobody can pass for somebody else");
    }

    #[test]
    fn rings_at_a_device_that_came_into_the_chat_a_moment_later() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        let [mut anna, mut bert, mut late] = std::array::from_fn(|_| device(chat, Uuid::new_v4()));
        let acts = anna.rings.call(now, id, chat, true, joining());
        bert.rings.hear(now, anna.from, signals(&acts).remove(0));
        let again = signals(&[anna.rings.somebody_came(now).unwrap()]).remove(0);
        for device in [&mut bert, &mut late] {
            assert_eq!(device.rings.hear(now, anna.from, again.clone()), []);
            assert_eq!(device.rings.calls().len(), 1);
            assert_eq!(device.rings.calls()[0].stage, Stage::Ringing);
        }
        let answer = signals(&bert.rings.answer(now, id, joining())).remove(0);
        anna.rings.hear(now, bert.from, answer);
        assert_eq!(anna.rings.somebody_came(now), None);
    }

    #[test]
    fn rings_only_as_long_as_somebody_calls() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        let later = |ms: u64| now + Duration::from_millis(ms);
        for group in [false, true] {
            let [mut anna, mut bert] = std::array::from_fn(|_| device(chat, Uuid::new_v4()));
            let acts = if group {
                anna.rings.call_group(now, id, chat, true, false);
                anna.rings.joined(now, id, id, true)
            } else {
                anna.rings.call(now, id, chat, true, joining())
            };
            bert.rings.hear(now, anna.from, signals(&acts).remove(0));
            // It is said again all the time, and changes nothing.
            for ms in (0..20_000).step_by(100) {
                for signal in signals(&anna.rings.tick(later(ms))) {
                    assert_eq!(bert.rings.hear(later(ms), anna.from, signal), []);
                }
                assert_eq!(bert.rings.tick(later(ms)), []);
            }
            // Bert's hub is gone for a while, and Anna still calls when it is back.
            assert_eq!(endings(&bert.rings.out_of_touch()), [Ending::Missed]);
            let again = signals(&anna.rings.tick(later(24_000))).remove(0);
            bert.rings.hear(later(24_000), anna.from, again);
            assert_eq!(bert.rings.calls()[0].stage, Stage::Ringing);
            // Then her computer is gone, and nobody says so.
            assert_eq!(bert.rings.tick(later(33_000)), []);
            assert_eq!(endings(&bert.rings.tick(later(34_000))), [Ending::Missed]);
            assert!(bert.rings.calls().is_empty());
            // Nobody is called for longer than this.
            assert_eq!(signals(&anna.rings.tick(now + RINGS)).last().map(|it| &it.says), Some(&Says::HangUp));
            assert_eq!(signals(&anna.rings.tick(now + RINGS + AGAIN)), []);
        }
    }

    #[test]
    fn nobody_waits_alone_when_the_hub_was_faster_than_the_goodbye() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        let mut devices: Vec<Device> = (0..2).map(|_| device(chat, Uuid::new_v4())).collect();
        devices[0].rings.call_group(now, id, chat, false, false);
        enter(&mut devices, 0, id, id, true);
        devices[1].rings.answer_group(now, id);
        enter(&mut devices, 1, id, id, false);
        let part = devices[0].rings.active().unwrap().others[0].part.unwrap();
        devices[0].rings.gone(id, part);
        let acts = devices[1].rings.hang_up(now, id);
        spread(&mut devices, 1, acts);
        assert!(devices[0].rings.calls().is_empty());
    }

    #[test]
    fn a_group_stops_ringing_when_the_caller_gives_up() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        let mut devices: Vec<Device> = (0..3).map(|_| device(chat, Uuid::new_v4())).collect();
        devices[0].rings.call_group(now, id, chat, false, false);
        enter(&mut devices, 0, id, id, true);
        let acts = devices[2].rings.hang_up(now, id);
        spread(&mut devices, 2, acts);
        assert!(devices[0].rings.active().is_some(), "one who does not want to is not all");
        let acts = devices[0].rings.hang_up(now, id);
        let happened = spread(&mut devices, 0, acts);
        assert!(happened.iter().any(|(n, act)| *n == 1 && endings(std::slice::from_ref(act)) == [Ending::Missed]));
    }

    #[test]
    fn it_is_over_when_the_only_other_one_does_not_want_to() {
        let (chat, now, id) = (Uuid::new_v4(), Instant::now(), Uuid::new_v4());
        for only_two in [true, false] {
            let mut devices: Vec<Device> = (0..2).map(|_| device(chat, Uuid::new_v4())).collect();
            devices[0].rings.call_group(now, id, chat, false, only_two);
            enter(&mut devices, 0, id, id, true);
            let acts = devices[1].rings.hang_up(now, id);
            spread(&mut devices, 1, acts);
            assert_eq!(devices[0].rings.active().is_none(), only_two);
        }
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
        let id = Uuid::new_v4();
        let acts = devices[0].rings.call(now, id, chat, true, joining());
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
        let id = Uuid::new_v4();
        let acts = devices[0].rings.call(now, id, chat, false, joining());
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
        let id = Uuid::new_v4();
        let acts = devices[0].rings.call(now, id, chat, false, joining());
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
        let id = Uuid::new_v4();
        let acts = devices[0].rings.call(now, id, chat, false, joining());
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
        let id = Uuid::new_v4();
        let acts = devices[0].rings.call(now, id, chat, false, joining());
        spread(&mut devices, 0, acts);
        let acts = devices[1].rings.answer(now, id, joining());
        spread(&mut devices, 1, acts);
        let stranger = devices[3].from;
        let hang_up = Signal { call: id, says: Says::HangUp };
        assert!(devices[0].rings.hear(now, stranger, hang_up.clone()).is_empty());
        let elsewhere = From { chat: Uuid::new_v4(), ..devices[1].from };
        assert!(devices[0].rings.hear(now, elsewhere, hang_up).is_empty());
    }

    #[test]
    fn two_people_who_call_each_other_at_once_just_talk() {
        let (mut devices, now) = (home(), Instant::now());
        let chat = devices[0].from.chat;
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
        for turned in [false, true] {
            let mine = ids[usize::from(turned)];
            let first = devices[0].rings.call(now, mine, chat, false, joining());
            let second = devices[1].rings.call(now, ids[usize::from(!turned)], chat, true, joining());
            let mut happened = spread(&mut devices, 0, first);
            happened.extend(spread(&mut devices, 1, second));
            let met: Vec<_> = happened.iter().filter(|(_, act)| matches!(act, Act::Meet { .. })).cloned().collect();
            let who = usize::from(!turned);
            assert_eq!(met, [(who, Act::Meet { call: ids[0] })]);
            let acts = devices[who].rings.answer(now, ids[0], joining());
            spread(&mut devices, who, acts);
            for device in &devices[..2] {
                assert_eq!(device.rings.active().map(|call| call.id), Some(ids[0]));
                assert_eq!(device.rings.calls().len(), 1);
            }
            let acts = devices[0].rings.hang_up(now, ids[0]);
            spread(&mut devices, 0, acts);
            // Fresh ones for the second round.
            devices = devices
                .into_iter()
                .map(|it| Device { rings: Rings::new(it.from.account, it.from.device), ..it })
                .collect();
        }
    }
}
