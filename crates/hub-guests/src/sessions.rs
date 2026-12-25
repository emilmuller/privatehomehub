//! Who is at the door, and what they were told. Knows nothing about networks, and gets the time from outside.
//!
//! See [`hub_meet::talk`] for how both sides keep up with each other although a relay loses things.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use hub_line::Part;
use hub_meet::{
    sealed::Key,
    talk::{Answer, Join, Stage, ToGuest, ToHub, guest_id, read_packet},
};
use hub_protocol::{
    Bytes,
    meet::{Decision, Guest, GuestStage},
};
use hub_relay::{Going, RelayError};
use uuid::Uuid;

/// Says it again after this long, if the guest has not heard it.
const AGAIN: Duration = Duration::from_millis(900);
/// The guest should notice that the hub is still there.
const ALIVE: Duration = Duration::from_secs(5);
/// Somebody who says nothing for so long has closed the page.
const SILENCE: Duration = Duration::from_secs(30);
/// Guests can come to a meeting this many seconds before it starts, and it can last this much longer than planned.
const EARLY: i64 = 15 * 60;
const LATE: i64 = 2 * 60 * 60;
/// How many guests one link lets ask at the same time.
const MOST: usize = 50;

/// A link that leads to a meeting, or did so until a while ago.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub id: Uuid,
    pub chat: Uuid,
    pub key: Key,
    /// A `hub_meet::talk::Card`, which the hub cannot open.
    pub card: Bytes,
    /// Where guests knock.
    pub relay: String,
    pub works: Works,
}

/// When a link works, in seconds since 1970.
#[derive(Debug, Clone, PartialEq)]
pub enum Works {
    Until(i64),
    /// Around the meetings that start and end at these times, in order, and whenever somebody of the family is in the
    /// call, such as earlier than planned.
    AtMeetings(Vec<(i64, i64)>),
}

impl Link {
    /// The second is when the next meeting starts, as long as it is too early for it.
    fn stage(&self, now: i64, is_running: bool) -> (Stage, Option<i64>) {
        let times = match &self.works {
            Works::Until(until) if now < *until => return (Stage::Open, None),
            Works::Until(_) => return (Stage::Expired, None),
            Works::AtMeetings(times) => times,
        };
        match times.iter().find(|(_, ends)| now < ends + LATE) {
            _ if is_running => (Stage::Open, None),
            Some((starts, _)) if now < starts - EARLY => (Stage::Early, Some(*starts)),
            Some(_) => (Stage::Open, None),
            None => (Stage::Expired, None),
        }
    }
}

/// Something that has to happen now.
#[derive(Debug, PartialEq)]
pub enum Act {
    Send {
        relay: String,
        to: [u8; 32],
        packet: Vec<u8>,
    },
    /// The people in this chat should look at their guests.
    Changed {
        chat: Uuid,
    },
    Join {
        chat: Uuid,
        guest: Uuid,
        part: Part,
        offer: serde_json::Value,
    },
    Leave {
        chat: Uuid,
        guest: Uuid,
    },
}

/// The moment something happens: for waiting, and by the clock in seconds since 1970.
#[derive(Debug, Clone, Copy)]
pub struct Now {
    pub instant: Instant,
    pub clock: i64,
}

struct Session {
    link: Uuid,
    /// The browser, as the relay knows it.
    browser: [u8; 32],
    /// The newest thing the guest said.
    heard: u32,
    heard_at: Instant,
    /// What the guest knows, or is told until they do.
    says: ToGuest,
    said_at: Instant,
    /// The number up to which the guest has heard it.
    known: u32,
    visitor: Option<Bytes>,
    /// How the guest wants to connect. Stays until they are in the call.
    join: Option<Join>,
    /// The hub is letting them into the call right now.
    is_joining: bool,
    is_in_call: bool,
}

#[derive(Default)]
pub struct Sessions {
    links: HashMap<Uuid, Link>,
    guests: HashMap<Uuid, Session>,
    /// Servers that tell a browser how it looks from outside.
    servers: Vec<String>,
    /// The chats with a call.
    running: Vec<Uuid>,
}

impl Sessions {
    pub fn new(servers: Vec<String>) -> Self {
        Self { servers, ..Self::default() }
    }

    /// All links there are, also those that do not work any more, so that somebody who opens one learns that.
    pub fn keep(&mut self, now: Now, links: Vec<Link>) -> Vec<Act> {
        self.links = links.into_iter().map(|link| (link.id, link)).collect();
        let mut acts = Vec::new();
        self.guests.retain(|_, session| self.links.contains_key(&session.link));
        for guest in self.all() {
            self.update(now, guest, &mut acts);
        }
        acts
    }

    /// Where guests may knock at the moment.
    pub fn relays(&self) -> Vec<String> {
        let mut relays: Vec<String> = self.links.values().map(|link| link.relay.clone()).collect();
        relays.sort_unstable();
        relays.dedup();
        relays
    }

    pub fn is_empty(&self) -> bool {
        self.guests.is_empty()
    }

    fn all(&self) -> Vec<Uuid> {
        self.guests.keys().copied().collect()
    }

    /// The guests of a chat, whoever came first in front.
    pub fn of(&self, chat: Uuid) -> Vec<Guest> {
        let mut guests: Vec<Guest> = self
            .guests
            .iter()
            .filter(|(_, session)| self.links.get(&session.link).is_some_and(|link| link.chat == chat))
            .filter_map(|(id, session)| {
                let stage = match session.says.stage {
                    Stage::Waiting => GuestStage::Waiting,
                    Stage::Admitted | Stage::Full => GuestStage::Admitted,
                    _ => return None,
                };
                let visitor = session.visitor.clone()?;
                Some(Guest { id: *id, chat, link: session.link, visitor, stage, is_in_call: session.is_in_call })
            })
            .collect();
        guests.sort_by_key(|guest| guest.id);
        guests
    }

    /// The chats with somebody at the door.
    pub fn chats(&self) -> Vec<Uuid> {
        let links = self.guests.values().filter_map(|session| self.links.get(&session.link));
        let mut chats: Vec<Uuid> = links.map(|link| link.chat).collect();
        chats.sort_unstable();
        chats.dedup();
        chats
    }

    pub fn arrived(&mut self, now: Now, relay: &str, browser: [u8; 32], packet: &[u8]) -> Vec<Act> {
        let mut acts = Vec::new();
        let Some((id, sealed)) = read_packet(packet) else { return acts };
        let Some(link) = self.links.get(&id).filter(|link| link.relay == relay) else { return acts };
        // Only somebody with the link gets any further.
        let Ok(says) = ToHub::open(&link.key, &browser, sealed) else { return acts };
        let (guest, chat) = (guest_id(id, &browser), link.chat);
        if !self.guests.contains_key(&guest) {
            if says.leaves || self.guests.values().filter(|session| session.link == id).count() >= MOST {
                return acts;
            }
            let is_running = self.running.contains(&chat);
            let (stage, starts) = link.stage(now.clock, is_running);
            let says = ToGuest {
                // The guest may know more than a hub that has just started again.
                number: says.heard.saturating_add(1),
                stage,
                opens: starts.map(|starts| starts - EARLY),
                starts,
                is_running,
                card: Some(link.card.clone()),
                servers: self.servers.clone(),
                ..ToGuest::default()
            };
            let session = Session {
                link: id,
                browser,
                heard: 0,
                heard_at: now.instant,
                says,
                said_at: now.instant,
                known: 0,
                visitor: None,
                join: None,
                is_joining: false,
                is_in_call: false,
            };
            self.guests.insert(guest, session);
        }
        let session = self.guests.get_mut(&guest).expect("it is there now");
        session.heard_at = now.instant;
        session.known = session.known.max(says.heard.min(session.says.number));
        if says.number > session.heard {
            session.heard = says.number;
            session.says.heard = says.number;
            session.says.number += 1;
            if says.leaves {
                self.forget(guest, &mut acts);
                return acts;
            }
            if says.visitor != session.visitor {
                if session.says.stage == Stage::Ended && says.visitor.is_some() {
                    // They want to join again. That is up to the people in the next call.
                    session.says.stage = Stage::Open;
                }
                session.visitor = says.visitor;
                acts.push(Act::Changed { chat });
            }
            if says.closes {
                let was_there = session.is_in_call || session.is_joining;
                (session.is_in_call, session.is_joining, session.join) = (false, false, None);
                if was_there {
                    acts.push(Act::Leave { chat, guest });
                }
                // What a page that comes back hears first.
                self.update(now, guest, &mut acts);
                return acts;
            }
            let is_new = |join: &Join| session.says.answer.as_ref().is_none_or(|answer| answer.part != join.part);
            session.join = says.join.filter(is_new);
            self.update(now, guest, &mut acts);
            self.say(now, guest, &mut acts);
        } else if session.known < session.says.number || now.instant >= session.said_at + ALIVE {
            self.say(now, guest, &mut acts);
        }
        acts
    }

    /// Brings one guest up to date with everything else, and tells them if anything is different.
    fn update(&mut self, now: Now, guest: Uuid, acts: &mut Vec<Act>) {
        let Some(session) = self.guests.get_mut(&guest) else { return };
        let Some(link) = self.links.get(&session.link) else { return };
        let is_running = self.running.contains(&link.chat);
        let (by_link, starts) = link.stage(now.clock, is_running);
        let stage = match session.says.stage {
            // Nobody who was let in is sent out because it is late.
            Stage::Admitted | Stage::Full if session.says.is_running && !is_running => Stage::Ended,
            Stage::Full if session.join.is_some() => Stage::Admitted,
            stage @ (Stage::Admitted | Stage::Ended | Stage::Full | Stage::Denied | Stage::Removed) => stage,
            _ if by_link != Stage::Open => by_link,
            _ if session.visitor.is_some() => Stage::Waiting,
            _ => Stage::Open,
        };
        session.is_in_call &= is_running;
        let said = &mut session.says;
        if (said.stage, said.is_running, said.starts, said.card.as_ref())
            != (stage, is_running, starts, Some(&link.card))
        {
            if said.stage != stage {
                acts.push(Act::Changed { chat: link.chat });
            }
            (said.stage, said.is_running, said.card) = (stage, is_running, Some(link.card.clone()));
            (said.opens, said.starts) = (starts.map(|starts| starts - EARLY), starts);
            said.number += 1;
            self.say(now, guest, acts);
        }
        self.connect(guest, acts);
    }

    /// Lets a guest into the call who wants to go there and may.
    fn connect(&mut self, guest: Uuid, acts: &mut Vec<Act>) {
        let Some(session) = self.guests.get_mut(&guest) else { return };
        if session.says.stage != Stage::Admitted || !session.says.is_running || session.is_joining {
            return;
        }
        let Some(Join { part, offer }) = session.join.take() else { return };
        // Whoever sends something else has not opened our page.
        let Ok(part) = Part::try_from(part.as_ref()) else { return };
        session.is_joining = true;
        acts.push(Act::Join { chat: self.links[&session.link].chat, guest, part, offer });
    }

    fn say(&mut self, now: Now, guest: Uuid, acts: &mut Vec<Act>) {
        let Some(session) = self.guests.get_mut(&guest) else { return };
        let link = &self.links[&session.link];
        session.said_at = now.instant;
        let packet = session.says.seal(session.link, &link.key, &session.browser);
        // Whatever else is to be said about them is in the last one.
        acts.retain(|act| !matches!(act, Act::Send { to, .. } if *to == session.browser));
        acts.push(Act::Send { relay: link.relay.clone(), to: session.browser, packet });
    }

    fn forget(&mut self, guest: Uuid, acts: &mut Vec<Act>) {
        let Some(session) = self.guests.remove(&guest) else { return };
        let chat = self.links[&session.link].chat;
        if session.is_in_call || session.is_joining {
            acts.push(Act::Leave { chat, guest });
        }
        acts.push(Act::Changed { chat });
    }

    /// The hub tried to let a guest into the call.
    pub fn joined(&mut self, now: Now, guest: Uuid, part: Part, answer: Result<String, RelayError>) -> Vec<Act> {
        let mut acts = Vec::new();
        let Some(session) = self.guests.get_mut(&guest) else { return acts };
        if !std::mem::take(&mut session.is_joining) {
            // Somebody removed them in the meantime, or they closed the page.
            acts.extend(answer.is_ok().then(|| Act::Leave { chat: self.links[&session.link].chat, guest }));
            return acts;
        }
        match answer {
            Ok(sdp) => {
                session.is_in_call = true;
                session.says.answer = Some(Answer { part: part.to_vec().into(), sdp });
            }
            Err(RelayError::Full) => session.says.stage = Stage::Full,
            Err(RelayError::Empty) => session.says.stage = Stage::Ended,
            // Their page tries again after a while.
            Err(error) => tracing::warn!(%error, "a guest cannot join a call"),
        }
        session.says.number += 1;
        acts.push(Act::Changed { chat: self.links[&session.link].chat });
        self.say(now, guest, &mut acts);
        self.connect(guest, &mut acts);
        acts
    }

    /// Somebody in the chat decided about a guest. Returns `None` if there is no such guest any more.
    pub fn decide(&mut self, now: Now, chat: Uuid, guest: Uuid, decision: Decision) -> Option<Vec<Act>> {
        let session = self.guests.get_mut(&guest).filter(|it| self.links[&it.link].chat == chat)?;
        let stage = match (decision, session.says.stage) {
            // They are in already.
            (Decision::Admit, Stage::Admitted | Stage::Full) => return Some(Vec::new()),
            (Decision::Admit, _) => Stage::Admitted,
            // Somebody else was faster.
            (Decision::Deny, Stage::Denied | Stage::Removed) => return Some(Vec::new()),
            (Decision::Deny, Stage::Waiting) => Stage::Denied,
            (Decision::Deny, _) => Stage::Removed,
        };
        let mut acts = Vec::new();
        if stage != Stage::Admitted {
            if session.is_in_call || session.is_joining {
                acts.push(Act::Leave { chat, guest });
            }
            (session.is_in_call, session.is_joining, session.join) = (false, false, None);
            (session.says.room, session.says.answer) = (None, None);
        }
        session.says.stage = stage;
        session.says.number += 1;
        acts.push(Act::Changed { chat });
        self.say(now, guest, &mut acts);
        self.connect(guest, &mut acts);
        Some(acts)
    }

    /// A device tells a guest about the call. Only the guest can open it.
    pub fn tell(&mut self, now: Now, chat: Uuid, guest: Uuid, room: Bytes) -> Option<Vec<Act>> {
        let session = self.guests.get_mut(&guest).filter(|it| self.links[&it.link].chat == chat)?;
        if !matches!(session.says.stage, Stage::Admitted | Stage::Full) {
            return None;
        }
        session.says.room = Some(room);
        session.says.number += 1;
        let mut acts = Vec::new();
        self.say(now, guest, &mut acts);
        Some(acts)
    }

    /// Which calls there are now, and who is in them.
    pub fn look_at_calls(&mut self, now: Now, going: &[Going]) -> Vec<Act> {
        self.running = going.iter().map(|call| call.chat).collect();
        let mut acts = Vec::new();
        for guest in self.all() {
            let is_there = going.iter().any(|call| call.guests.contains(&guest));
            self.update(now, guest, &mut acts);
            let session = &mut self.guests.get_mut(&guest).expect("nobody is forgotten here");
            if session.is_in_call && !is_there && !session.is_joining {
                // Their line broke, and their page is about to try again.
                session.is_in_call = false;
                acts.push(Act::Changed { chat: self.links[&session.link].chat });
            }
        }
        acts
    }

    /// To be called every now and then, as long as there is anybody.
    pub fn tick(&mut self, now: Now) -> Vec<Act> {
        let mut acts = Vec::new();
        for guest in self.all() {
            let session = &self.guests[&guest];
            if now.instant >= session.heard_at + SILENCE && !session.is_in_call {
                self.forget(guest, &mut acts);
                continue;
            }
            self.update(now, guest, &mut acts);
            let session = &self.guests[&guest];
            if session.known < session.says.number && now.instant >= session.said_at + AGAIN {
                self.say(now, guest, &mut acts);
            }
        }
        acts
    }
}

#[cfg(test)]
mod tests {
    use hub_meet::{Keys, link::new_secret, talk::Visitor};

    use super::*;

    const RELAY: &str = "http://relay.example/";
    const BROWSER: [u8; 32] = [7; 32];

    struct Door {
        sessions: Sessions,
        keys: Keys,
        chat: Uuid,
        now: Now,
        /// The guest's side.
        says: ToHub,
        knows: ToGuest,
    }

    impl Door {
        fn new(works: Works) -> Self {
            let (keys, chat) = (Keys::of(&new_secret()), Uuid::new_v4());
            let now = Now { instant: Instant::now(), clock: 1000 };
            let mut sessions = Sessions::default();
            let link =
                Link { id: keys.id, chat, key: keys.door.clone(), card: vec![1].into(), relay: RELAY.into(), works };
            sessions.keep(now, vec![link]);
            Self { sessions, keys, chat, now, says: ToHub::default(), knows: ToGuest::default() }
        }

        fn guest(&self) -> Uuid {
            guest_id(self.keys.id, &BROWSER)
        }

        fn wait(&mut self, time: Duration) -> Vec<Act> {
            self.now = Now { instant: self.now.instant + time, clock: self.now.clock + time.as_secs() as i64 };
            self.sessions.tick(self.now)
        }

        /// The guest says something that arrives.
        fn say(&mut self, change: impl FnOnce(&mut ToHub)) -> Vec<Act> {
            change(&mut self.says);
            self.says.number += 1;
            self.repeat()
        }

        fn repeat(&mut self) -> Vec<Act> {
            self.says.heard = self.knows.number;
            let packet = self.says.seal(self.keys.id, &self.keys.door, &BROWSER);
            self.sessions.arrived(self.now, RELAY, BROWSER, &packet)
        }

        /// What the hub said arrives. Returns everything else that it wants to happen.
        fn hear(&mut self, acts: Vec<Act>) -> Vec<Act> {
            let (said, others): (Vec<Act>, Vec<Act>) =
                acts.into_iter().partition(|act| matches!(act, Act::Send { .. }));
            for act in said {
                let Act::Send { packet, .. } = act else { unreachable!() };
                let (_, sealed) = read_packet(&packet).unwrap();
                self.knows = ToGuest::open(&self.keys.door, &BROWSER, sealed).unwrap();
            }
            others
        }

        fn ask(&mut self) -> Vec<Act> {
            let visitor = Visitor {
                name: "Maria".into(),
                key: vec![].into(),
                part: None,
                gives: Default::default(),
                opens: Vec::new(),
            };
            let visitor = visitor.seal(&self.keys.room, self.guest());
            self.say(|says| says.visitor = Some(visitor))
        }

        fn call(&self, guests: Vec<Uuid>) -> Going {
            Going { chat: self.chat, call: self.chat, video: true, people: vec![], guests, lasted: Duration::ZERO }
        }
    }

    #[test]
    fn a_guest_waits_until_somebody_lets_them_in() {
        let mut door = Door::new(Works::Until(2000));
        let (chat, guest) = (door.chat, door.guest());
        let acts = door.say(|_| {});
        assert_eq!(door.hear(acts), []);
        assert_eq!((door.knows.stage, door.knows.is_running), (Stage::Open, false));
        let acts = door.ask();
        assert!(door.hear(acts).contains(&Act::Changed { chat }));
        assert_eq!(door.knows.stage, Stage::Waiting);
        assert_eq!(door.sessions.of(chat)[0].stage, GuestStage::Waiting);
        // Wanting to join is not enough.
        let join = Join { part: vec![3; 16].into(), offer: "offer".into() };
        let acts = door.say(|says| says.join = Some(join.clone()));
        assert_eq!(door.hear(acts), []);
        assert!(door.sessions.tell(door.now, chat, guest, vec![9].into()).is_none());

        let acts = door.sessions.decide(door.now, chat, guest, Decision::Admit).unwrap();
        assert_eq!(door.hear(acts), [Act::Changed { chat }]);
        assert_eq!(door.knows.stage, Stage::Admitted);
        // As soon as there is a call, they are in it.
        let acts = door.sessions.look_at_calls(door.now, &[door.call(vec![])]);
        assert_eq!(door.hear(acts), [Act::Join { chat, guest, part: [3; 16], offer: "offer".into() }]);
        let acts = door.sessions.joined(door.now, guest, [3; 16], Ok("answer".into()));
        door.hear(acts);
        assert_eq!(door.knows.answer, Some(Answer { part: join.part, sdp: "answer".into() }));
        assert!(door.sessions.of(chat)[0].is_in_call);
        // The hub does not let them in twice.
        let acts = door.say(|_| {});
        assert_eq!(door.hear(acts), []);
        let acts = door.sessions.look_at_calls(door.now, &[door.call(vec![guest])]);
        assert_eq!(door.hear(acts), []);
        let acts = door.sessions.look_at_calls(door.now, &[]);
        assert_eq!(door.hear(acts), [Act::Changed { chat }]);
        assert_eq!(door.knows.stage, Stage::Ended);
        assert_eq!(door.sessions.of(chat), []);
        // Whoever is in the next call decides again.
        let acts = door.say(|says| says.visitor = Some(vec![7].into()));
        door.hear(acts);
        assert_eq!((door.knows.stage, door.sessions.of(chat)[0].stage), (Stage::Waiting, GuestStage::Waiting));
    }

    #[test]
    fn everything_arrives_although_the_relay_loses_things() {
        let mut door = Door::new(Works::Until(2000));
        door.say(|_| {});
        // The answer was lost, and there is another one after a moment.
        assert_eq!(door.wait(Duration::from_millis(300)), []);
        let acts = door.wait(AGAIN);
        door.hear(acts);
        assert_eq!(door.knows.heard, 1);
        // From here on both know everything, and nobody says anything.
        assert_eq!(door.repeat(), []);
        assert_eq!(door.wait(AGAIN), []);
        // But the guest hears that the hub is still there.
        door.wait(ALIVE);
        assert!(matches!(door.repeat()[..], [Act::Send { .. }]));
        // Something old changes nothing.
        let old = door.says.clone();
        let acts = door.ask();
        door.hear(acts);
        let packet = old.seal(door.keys.id, &door.keys.door, &BROWSER);
        door.sessions.arrived(door.now, RELAY, BROWSER, &packet);
        assert_eq!(door.sessions.of(door.chat).len(), 1);
        // Whoever closes the page without a word is forgotten.
        door.wait(SILENCE);
        assert!(door.sessions.is_empty());
    }

    #[test]
    fn links_only_work_when_they_should() {
        let first = 1000 + EARLY + 100;
        let second = first + 60 + LATE + EARLY + 1000;
        let mut door = Door::new(Works::AtMeetings(vec![(first, first + 60), (second, second + 60)]));
        let acts = door.ask();
        door.hear(acts);
        assert_eq!((door.knows.stage, door.knows.opens, door.knows.starts), (Stage::Early, Some(1100), Some(first)));
        assert_eq!(door.sessions.of(door.chat), []);
        let wait = |door: &mut Door, seconds| {
            for _ in 0..seconds / 10 {
                door.repeat();
                let acts = door.wait(Duration::from_secs(10));
                door.hear(acts);
            }
            door.knows.stage
        };
        assert_eq!(wait(&mut door, 100), Stage::Waiting);
        assert_eq!(wait(&mut door, EARLY + LATE), Stage::Waiting);
        assert_eq!(wait(&mut door, 100), Stage::Early);
        assert_eq!(door.knows.starts, Some(second));
        // Somebody from the chat is there earlier than planned.
        let acts = door.sessions.look_at_calls(door.now, &[door.call(vec![])]);
        door.hear(acts);
        assert_eq!(door.knows.stage, Stage::Waiting);
        // Somebody revokes it.
        let link = Link { works: Works::Until(door.now.clock), ..door.sessions.links[&door.keys.id].clone() };
        let acts = door.sessions.keep(door.now, vec![link]);
        door.hear(acts);
        assert_eq!(door.knows.stage, Stage::Expired);
    }

    #[test]
    fn whoever_was_removed_stays_out() {
        let mut door = Door::new(Works::Until(2000));
        let (chat, guest) = (door.chat, door.guest());
        door.ask();
        door.sessions.decide(door.now, chat, guest, Decision::Admit).unwrap();
        door.sessions.look_at_calls(door.now, &[door.call(vec![])]);
        door.say(|says| says.join = Some(Join { part: vec![3; 16].into(), offer: "offer".into() }));
        door.sessions.joined(door.now, guest, [3; 16], Ok("answer".into()));
        // Nobody from another chat can do that.
        assert_eq!(door.sessions.decide(door.now, Uuid::nil(), guest, Decision::Deny), None);
        let acts = door.sessions.decide(door.now, chat, guest, Decision::Deny).unwrap();
        assert!(acts.contains(&Act::Leave { chat, guest }));
        let acts = door.say(|says| says.join = Some(Join { part: vec![4; 16].into(), offer: "again".into() }));
        assert_eq!(door.hear(acts), []);
        assert_eq!((door.knows.stage, &door.knows.answer), (Stage::Removed, &None));
        assert_eq!(door.sessions.of(chat), []);
    }

    #[test]
    fn whoever_closes_the_page_is_gone_at_once_but_can_open_it_again() {
        let mut door = Door::new(Works::Until(2000));
        let (chat, guest) = (door.chat, door.guest());
        let close = |door: &mut Door| {
            let says = ToHub { number: door.says.number + 1, closes: true, ..ToHub::default() };
            let packet = says.seal(door.keys.id, &door.keys.door, &BROWSER);
            let acts = door.sessions.arrived(door.now, RELAY, BROWSER, &packet);
            let acts = door.hear(acts);
            (door.says, door.knows) = (ToHub::default(), ToGuest::default());
            acts
        };
        door.ask();
        assert!(close(&mut door).contains(&Act::Changed { chat }));
        assert_eq!(door.sessions.of(chat), []);

        let acts = door.say(|_| {});
        door.hear(acts);
        assert_eq!(door.knows.stage, Stage::Open);
        door.says.number = door.knows.heard;
        door.ask();
        door.sessions.decide(door.now, chat, guest, Decision::Admit).unwrap();
        door.sessions.look_at_calls(door.now, &[door.call(vec![])]);
        door.say(|says| says.join = Some(Join { part: vec![3; 16].into(), offer: "offer".into() }));
        door.sessions.joined(door.now, guest, [3; 16], Ok("answer".into()));
        assert!(close(&mut door).contains(&Act::Leave { chat, guest }));
        assert_eq!(door.sessions.of(chat), []);
        // Nobody has to admit them a second time.
        let acts = door.say(|_| {});
        door.hear(acts);
        assert_eq!(door.knows.stage, Stage::Admitted);
        // Unless they stay away.
        close(&mut door);
        door.wait(SILENCE);
        assert!(door.sessions.is_empty());
    }

    #[test]
    fn a_new_page_or_a_new_hub_goes_on_where_the_old_one_was() {
        let mut door = Door::new(Works::Until(2000));
        for _ in 0..5 {
            let acts = door.ask();
            door.hear(acts);
        }
        // The guest loads the page again, and learns from the first answer how far it was.
        let before = (door.says.number, door.knows.number);
        (door.says, door.knows) = (ToHub::default(), ToGuest::default());
        let acts = door.say(|_| {});
        door.hear(acts);
        assert_eq!((door.knows.heard, door.knows.number), before);
        assert_eq!(door.knows.stage, Stage::Waiting);
        // A hub that starts again knows nobody, but its first word is news for the guest.
        let link = door.sessions.links[&door.keys.id].clone();
        door.sessions = Sessions::default();
        door.sessions.keep(door.now, vec![link]);
        door.says.number = before.0;
        let acts = door.say(|_| {});
        let known = door.knows.number;
        door.hear(acts);
        assert!(door.knows.number > known);
    }
}
