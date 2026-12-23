//! The calls of groups, on the hub.
//!
//! `hub-line` decides what to pass on to whom. This gives it a thread and sockets, for as long as there is a call.
//! Nothing here can be opened: sound and pictures are sealed with a key that only the members of the chat have.

mod far;

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{
        atomic::{AtomicU16, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

use hub_line::{
    Part,
    line::Terms,
    relay::{Relay, Task},
};
use hub_protocol::chats::Address;
use hub_sockets::{Punctual, Sockets};
use tokio::sync::{mpsc::UnboundedSender, oneshot};
use uuid::Uuid;

pub use far::{Passing, Way};

#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    #[error("there are too many devices in this call")]
    Full,
    #[error("this makes no sense: {0}")]
    Terms(String),
    #[error("calls do not work on this hub at the moment")]
    Closed,
}

/// A device that is in a call now.
#[derive(Debug, Clone)]
pub struct Joined {
    /// The call of the chat, which may be an older one than the device wanted to begin.
    pub call: Uuid,
    pub seat: u16,
    /// How to reach the hub, as `hub_line::line::Terms`.
    pub terms: serde_json::Value,
    /// Everybody who is in it already.
    pub others: Vec<Address>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left {
    /// Whether nobody is there any more.
    pub was_last: bool,
    /// How long at least two people were in the call. `None` if nobody else ever came.
    pub lasted: Option<Duration>,
}

/// A call that is going on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Going {
    pub chat: Uuid,
    pub call: Uuid,
    pub video: bool,
    pub people: Vec<Address>,
    pub lasted: Duration,
}

/// Who wants to come in, and with what.
#[derive(Debug, Clone)]
pub struct Joining {
    pub chat: Uuid,
    /// The number of the call, if this device begins it.
    pub call: Uuid,
    pub video: bool,
    pub who: Address,
    pub device: Uuid,
    pub part: Part,
    pub terms: serde_json::Value,
}

type Answer<T> = oneshot::Sender<T>;

enum Input {
    Arrived {
        from: SocketAddr,
        to: SocketAddr,
        data: Box<[u8]>,
    },
    Join(Box<Joining>, Option<(u16, Way)>, Answer<Result<Joined, RelayError>>),
    /// From a device in another home.
    ArrivedFromAfar {
        device: u16,
        packet: Box<[u8]>,
    },
    Leave {
        chat: Uuid,
        who: Address,
        device: Uuid,
        answer: Answer<Option<Left>>,
    },
    Going(Answer<Vec<Going>>),
}

/// The calls of this hub. Cheap to clone. The thread ends with the last one.
#[derive(Clone)]
pub struct Calls(mpsc::Sender<Input>);

impl Calls {
    /// `changed` hears of every chat in whose call somebody came or went. `places` limits the addresses, for tests.
    pub fn start(changed: UnboundedSender<Uuid>, places: Option<Vec<IpAddr>>) -> std::io::Result<Self> {
        let (sender, inputs) = mpsc::channel();
        // Only the ones who use the hub keep the thread going, and sockets are only open during calls.
        let own = sender.clone();
        let work = Work { calls: HashMap::new(), sockets: None, own, places, changed, punctual: None };
        std::thread::Builder::new().name("group calls".into()).spawn(move || work.run(&inputs))?;
        Ok(Self(sender))
    }

    async fn ask<T>(&self, input: impl FnOnce(Answer<T>) -> Input) -> Option<T> {
        let (answer, answered) = oneshot::channel();
        self.0.send(input(answer)).ok()?;
        answered.await.ok()
    }

    /// Lets a device into the call of a chat, and begins one if there is none. Whether it may is decided before.
    pub async fn join(&self, joining: Joining) -> Result<Joined, RelayError> {
        self.ask(|answer| Input::Join(Box::new(joining), None, answer)).await.unwrap_or(Err(RelayError::Closed))
    }

    /// The same for a device in another home, whose hub is at the end of `way` with a [`Passing`]. What comes from there
    /// goes to [`Afar::arrived`].
    pub async fn join_from_afar(&self, joining: Joining, way: Way) -> Result<(Joined, Afar), RelayError> {
        static NEXT: AtomicU16 = AtomicU16::new(0);
        let device = NEXT.fetch_add(1, Relaxed);
        let joined = self.ask(|answer| Input::Join(Box::new(joining), Some((device, way)), answer)).await;
        Ok((joined.unwrap_or(Err(RelayError::Closed))?, Afar { calls: self.0.clone(), device }))
    }

    pub async fn leave(&self, chat: Uuid, who: Address, device: Uuid) -> Option<Left> {
        self.ask(|answer| Input::Leave { chat, who, device, answer }).await?
    }

    pub async fn going(&self) -> Vec<Going> {
        self.ask(Input::Going).await.unwrap_or_default()
    }
}

/// A device in another home that is in a call here.
pub struct Afar {
    calls: mpsc::Sender<Input>,
    device: u16,
}

impl Afar {
    pub fn arrived(&self, packet: &[u8]) {
        _ = self.calls.send(Input::ArrivedFromAfar { device: self.device, packet: packet.into() });
    }
}

struct Sitting {
    who: Address,
    device: Uuid,
    /// The number and the way of a device in another home.
    afar: Option<(u16, Way)>,
}

struct Call {
    id: Uuid,
    video: bool,
    relay: Relay,
    seats: HashMap<u16, Sitting>,
    /// Since when there are at least two.
    together: Option<Instant>,
    until: Instant,
}

struct Work {
    /// By chat.
    calls: HashMap<Uuid, Call>,
    sockets: Option<Sockets>,
    own: mpsc::Sender<Input>,
    places: Option<Vec<IpAddr>>,
    changed: UnboundedSender<Uuid>,
    punctual: Option<Punctual>,
}

impl Work {
    fn run(mut self, inputs: &mpsc::Receiver<Input>) {
        loop {
            let until = self.calls.values().map(|call| call.until).min();
            let wait = until.map_or(Duration::from_secs(5), |until| until.saturating_duration_since(Instant::now()));
            match inputs.recv_timeout(wait) {
                Ok(input) => self.take(input),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            // Whatever else is there already, before anything is sent.
            for input in inputs.try_iter().take(64) {
                self.take(input);
            }
            self.work(Instant::now());
            if self.calls.is_empty() {
                (self.sockets, self.punctual) = (None, None);
                if self.changed.is_closed() {
                    return;
                }
            }
        }
    }

    fn take(&mut self, input: Input) {
        let now = Instant::now();
        match input {
            Input::Arrived { from, to, data } => self.arrived(now, from, to, &data),
            Input::ArrivedFromAfar { device, packet } => {
                if let Some((pair, data)) = packet.split_first() {
                    self.arrived(now, far::address(device, *pair), far::HERE, data);
                }
            }
            Input::Join(joining, afar, answer) => {
                let chat = joining.chat;
                let joined = self.join(now, *joining, afar);
                let is_in = joined.is_ok();
                _ = answer.send(joined);
                if is_in {
                    _ = self.changed.send(chat);
                }
            }
            Input::Leave { chat, who, device, answer } => _ = answer.send(self.leave(now, chat, who, device)),
            Input::Going(answer) => {
                let going = self.calls.iter().map(|(chat, call)| Going {
                    chat: *chat,
                    call: call.id,
                    video: call.video,
                    people: call.seats.values().map(|sits| sits.who).collect(),
                    lasted: now - call.together.unwrap_or(now),
                });
                _ = answer.send(going.collect());
            }
        }
    }

    fn arrived(&mut self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) {
        let call = self.calls.values_mut().find_map(|call| call.relay.arrived(now, from, to, data).then_some(call));
        if let Some(call) = call {
            call.until = now;
        }
    }

    fn join(&mut self, now: Instant, joining: Joining, afar: Option<(u16, Way)>) -> Result<Joined, RelayError> {
        let Joining { chat, call, video, who, device, part, terms } = joining;
        let mut terms: Terms = serde_json::from_value(terms).map_err(|error| RelayError::Terms(error.to_string()))?;
        if afar.is_some() {
            // Its addresses mean nothing here, or something else.
            terms = terms.through(&[]);
        }
        let sockets = self.sockets.get_or_insert_with(|| {
            let own = self.own.clone();
            Sockets::open(self.places.as_deref(), move |from, to, data| {
                own.send(Input::Arrived { from, to, data }).is_ok()
            })
        });
        self.punctual.get_or_insert_with(Punctual::new);
        let new =
            || Call { id: call, video, relay: Relay::new(now), seats: HashMap::new(), together: None, until: now };
        let call = self.calls.entry(chat).or_insert_with(new);
        // A device that lost its way and comes back does not sit there twice.
        call.stand_up(now, who, device);
        let places = if afar.is_some() { vec![far::HERE] } else { sockets.places() };
        let joined = call.relay.join(now, part, &terms, &places);
        let (seat, terms) = joined.map_err(|error| RelayError::Terms(error.to_string()))?.ok_or(RelayError::Full)?;
        let others = call.seats.values().map(|sits| sits.who).collect();
        call.seats.insert(seat, Sitting { who, device, afar });
        if call.seats.len() > 1 {
            call.together.get_or_insert(now);
        }
        call.until = now;
        let terms = serde_json::to_value(terms).expect("plain data");
        Ok(Joined { call: call.id, seat, terms, others })
    }

    fn leave(&mut self, now: Instant, chat: Uuid, who: Address, device: Uuid) -> Option<Left> {
        let call = self.calls.get_mut(&chat)?;
        call.stand_up(now, who, device)?;
        let left = Left { was_last: call.seats.is_empty(), lasted: call.together.map(|since| now - since) };
        call.until = now;
        if left.was_last {
            self.calls.remove(&chat);
        }
        _ = self.changed.send(chat);
        Some(left)
    }

    fn work(&mut self, now: Instant) {
        let mut empty = Vec::new();
        for (&chat, call) in self.calls.iter_mut().filter(|(_, call)| call.until <= now) {
            loop {
                match call.relay.step(now) {
                    Task::Wait(until) => break call.until = until,
                    Task::Transmit { from, to, data } => {
                        if let Some((device, pair)) = far::device_at(to) {
                            let mut afar = call.seats.values().filter_map(|sits| sits.afar.as_ref());
                            if let Some((_, way)) = afar.find(|(number, _)| *number == device) {
                                way(&[&[pair], &*data].concat());
                            }
                        } else if let Some(sockets) = &self.sockets {
                            sockets.send(from, to, &data);
                        }
                    }
                    Task::Gone { seat } => {
                        call.relay.leave(now, seat);
                        call.seats.remove(&seat);
                        _ = self.changed.send(chat);
                    }
                }
            }
            if call.seats.is_empty() {
                empty.push(chat);
            }
        }
        empty.iter().for_each(|chat| drop(self.calls.remove(chat)));
    }
}

impl Call {
    fn stand_up(&mut self, now: Instant, who: Address, device: Uuid) -> Option<()> {
        // Each home makes up the numbers of its devices, so they only mean something together with it.
        let sits_there = |sits: &Sitting| (sits.who.home, sits.device) == (who.home, device);
        let seat = self.seats.iter().find(|(_, sits)| sits_there(sits)).map(|(seat, _)| *seat)?;
        self.seats.remove(&seat);
        self.relay.leave(now, seat);
        Some(())
    }
}
