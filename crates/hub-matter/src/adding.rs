//! Adds a new device to the home.
//!
//! The device and the home prove to each other that both know the code that is printed on the device. Then it gets a
//! certificate that this home has signed, hears how to get into the network, and has to answer from there. Until it has,
//! nothing is final: whatever fails is taken back, and a device that hears nothing any more forgets it by itself.

use std::{cell::Cell, future::pending, time::Duration};

use rs_matter::{
    cert::x509::csr::CsrRef,
    crypto::{CanonPkcPublicKey, Crypto},
    error::ErrorCode,
    sc::ExchangeInitiator,
    tlv::TLVElement,
    transport::{
        exchange::Exchange,
        network::{Address, BtAddr},
        session::SessionMode,
    },
};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{Instant, sleep, timeout},
};
use zeroize::Zeroizing;

use crate::{
    Code, MatterError, Place, Value, Where,
    controller::Home,
    keys::VENDOR,
    talk::{self, Command},
    value,
};

const GENERAL: u32 = 0x30;
const NETWORKS: u32 = 0x31;
const INFORMATION: u32 = 0x28;
const CREDENTIALS: u32 = 0x3E;
const FEATURES: u32 = 0xFFFC;

/// So long, a device keeps what isn't final. It is told anew before it goes into the network.
const KEEPS: Duration = Duration::from_secs(180);
/// So long, a device has to come into the network. A sleepy one needs a while to find it.
const COMES: Duration = Duration::from_secs(150);
/// A device tries to get into a network for so long, if it doesn't say how long it takes.
const TRIES: Duration = Duration::from_secs(60);
/// Both sides calculate for a while when they greet each other, small devices for several seconds.
const GREETS: Duration = Duration::from_secs(60);
const ANSWERS: Duration = Duration::from_secs(30);
/// A device talks with only one at a time, and forgets whoever doesn't go on after a minute.
const IS_BUSY: Duration = Duration::from_secs(70);
/// How long a message is on its way to whoever has the Bluetooth, and from there to the device.
const LAST_WORDS: Duration = Duration::from_millis(500);
/// Between two tries to talk with a device that has just come into the network.
const AGAIN: Duration = Duration::from_secs(1);
/// What the home is called at the device.
const NAME: &str = "Private Home Hub";
/// There is only one connection over Bluetooth at a time, so all of them can have the same address.
pub(crate) const PEER: BtAddr = BtAddr([1; 6]);

/// A device that wants to be added.
#[derive(Debug)]
pub struct New {
    /// The number that it gets in this home.
    pub node: u64,
    pub code: Code,
    pub way: Way,
    pub networks: Networks,
}

/// How to reach a device that doesn't belong to this home yet.
#[derive(Debug)]
pub enum Way {
    /// It is in a network already, because it belongs to another home or has a cable.
    Network(Place),
    /// Somebody near it carries packets to it and back.
    Bluetooth(Packets),
}

/// A connection over Bluetooth.
#[derive(Debug)]
pub struct Packets {
    /// How long a packet can be at most, if that is known.
    pub most: Option<u16>,
    /// One after the other. The next one is only taken when the device has got the last one.
    pub to_device: mpsc::Sender<Vec<u8>>,
    /// Ends when the connection is lost.
    pub from_device: mpsc::UnboundedReceiver<Vec<u8>>,
}

impl Packets {
    /// Both ends of a connection, in Tokio.
    #[cfg(feature = "pretend")]
    pub fn pair(most: Option<u16>) -> (Self, Self) {
        let end = || {
            let (to_device, mut goes) = mpsc::channel(1);
            let (says, from_device) = mpsc::unbounded_channel();
            let pass_on = move |to: mpsc::UnboundedSender<Vec<u8>>| async move {
                while let Some(packet) = goes.recv().await {
                    if to.send(packet).is_err() {
                        return;
                    }
                }
            };
            (Self { most, to_device, from_device }, says, pass_on)
        };
        let ((one, to_one, from_one), (other, to_other, from_other)) = (end(), end());
        // When one of them is gone, the other one hears nothing any more.
        tokio::spawn(from_one(to_other));
        tokio::spawn(from_other(to_one));
        (one, other)
    }
}

/// What a new device has to know to get into a network.
#[derive(Clone, Default)]
pub struct Networks {
    /// The dataset of the Thread network.
    pub thread: Option<Zeroizing<Vec<u8>>>,
    pub wifi: Option<Wifi>,
}

#[derive(Clone)]
pub struct Wifi {
    pub name: String,
    pub password: Zeroizing<String>,
}

impl std::fmt::Debug for Networks {
    /// Without any key, so that none ends up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let wifi = self.wifi.as_ref().map(|wifi| &wifi.name);
        f.debug_struct("Networks").field("thread", &self.thread.is_some()).field("wifi", &wifi).finish()
    }
}

/// How far it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// The device and the home prove to each other that they know the code.
    Greets,
    /// It has said what it is, and gets the keys of the home.
    Joins(Introduction),
    /// It is on its way into the network with this name.
    Connects(Option<String>),
    /// It's in the network, and has to answer as a member of the home.
    Appears,
}

/// What a device says about itself before it belongs to anybody.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Introduction {
    pub maker: Option<String>,
    pub name: Option<String>,
}

/// Why a device wasn't added.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddError {
    #[error("The code belongs to another device")]
    WrongCode,
    #[error("The device needs a Thread antenna")]
    NeedsThread,
    #[error("The device needs the name and the password of your Wi-Fi network")]
    NeedsWifi,
    #[error("The device can't find the network “{0}”")]
    NoNetwork(String),
    #[error("The password of the network “{0}” is wrong")]
    WrongPassword(String),
    #[error("The device can't connect to the network ({0})")]
    NotConnected(u64),
    #[error("The device was told how to get into the network, but it didn't show up there")]
    NeverCame,
    #[error("The device belongs to this home already")]
    IsHere,
    #[error("The device belongs to as many homes as it can remember. Remove one of them first")]
    IsFull,
    #[error("The device refused: {0}")]
    Refused(String),
    #[error(transparent)]
    Matter(#[from] MatterError),
}

impl From<rs_matter::error::Error> for AddError {
    fn from(error: rs_matter::error::Error) -> Self {
        Self::Matter(error.into())
    }
}

/// The network that a new device has to get into.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Goal {
    /// None, because it is in one.
    IsIn,
    /// On which part of the device it is set up.
    Thread(u16),
    Wifi(u16),
}

/// Which network a device needs, by what its parts can use. Thread comes first, because its devices need less power.
fn goal(parts: &[(u16, u64)], networks: &Networks) -> Result<Goal, AddError> {
    const WIFI: u64 = 1;
    const THREAD: u64 = 2;
    const CABLE: u64 = 4;
    let part = |can: u64| parts.iter().find(|(_, features)| features & can != 0).map(|(part, _)| *part);
    match (part(THREAD), part(WIFI)) {
        (Some(part), _) if networks.thread.is_some() => Ok(Goal::Thread(part)),
        (_, Some(part)) if networks.wifi.is_some() => Ok(Goal::Wifi(part)),
        (_, _) if part(CABLE).is_some() => Ok(Goal::IsIn),
        (_, Some(_)) => Err(AddError::NeedsWifi),
        (Some(_), None) => Err(AddError::NeedsThread),
        (None, None) => Ok(Goal::IsIn),
    }
}

/// The value of one entry in the dataset of a Thread network.
fn entry(mut dataset: &[u8], kind: u8) -> Option<&[u8]> {
    while let [this, length, rest @ ..] = dataset {
        let (value, rest) = rest.split_at_checked(usize::from(*length))?;
        if *this == kind {
            return Some(value);
        }
        dataset = rest;
    }
    None
}

/// The name of a Thread network, and the number that tells it apart.
fn thread(dataset: &[u8]) -> (Option<String>, Vec<u8>) {
    let name = entry(dataset, 3).map(|name| String::from_utf8_lossy(name).into_owned());
    (name, entry(dataset, 2).unwrap_or_default().to_vec())
}

fn command(cluster: u32, command: u32, fields: Vec<(u8, Value)>) -> Command {
    Command { endpoint: 0, cluster, command, fields: Value::Struct(fields), is_timed: false }
}

/// The device answers commands of these clusters with a number that is 0 if all is well, and often with words.
fn status(answer: &Value) -> (u64, String) {
    let words = answer.field(1).and_then(Value::as_text).filter(|words| !words.is_empty());
    let code = answer.field(0).and_then(Value::as_int).and_then(|code| u64::try_from(code).ok()).unwrap_or(0);
    (code, words.map_or_else(|| format!("status {code}"), str::to_owned))
}

fn general(answer: &Value) -> Result<(), AddError> {
    match status(answer) {
        (0, _) => Ok(()),
        (4, _) => Err(MatterError::Busy.into()),
        (_, words) => Err(AddError::Refused(words)),
    }
}

impl<C: Crypto> Home<'_, C> {
    /// Adds a device, and says how far it is. It is cancelled when nobody waits for the answer any more.
    pub(crate) async fn add(
        &self,
        New { node, code, way, networks }: New,
        steps: mpsc::UnboundedSender<Step>,
        answer: oneshot::Sender<Result<(), AddError>>,
    ) {
        let (lose, is_lost) = watch::channel(false);
        let adding = |to| Adding { home: self, node, code, to, networks, steps, session: Cell::new(None), is_lost };
        match way {
            Way::Network(place) => adding(Address::Udp(place.address)).run(answer).await,
            Way::Bluetooth(packets) => {
                let mut radio = self.radio.begin(true).await;
                let carry = async {
                    if let Err(error) = radio.carry(packets).await {
                        tracing::debug!(%error, "The connection over Bluetooth has ended");
                    }
                    let _ = lose.send(true);
                    // The device may be in its network by then, and nobody needs Bluetooth any more.
                    pending::<()>().await;
                };
                tokio::select! {
                    () = adding(Address::Btp(PEER)).run(answer) => {}
                    () = carry => {}
                }
            }
        }
    }
}

/// One device on its way into the home.
struct Adding<'h, 'm, C> {
    home: &'h Home<'m, C>,
    node: u64,
    code: Code,
    to: Address,
    networks: Networks,
    steps: mpsc::UnboundedSender<Step>,
    /// The connection in which both have proved that they know the code.
    session: Cell<Option<u32>>,
    /// Whether the connection over Bluetooth is lost.
    is_lost: watch::Receiver<bool>,
}

impl<C: Crypto> Adding<'_, '_, C> {
    async fn run(self, mut answer: oneshot::Sender<Result<(), AddError>>) {
        let done = tokio::select! {
            done = self.go() => Some(done),
            () = answer.closed() => None,
        };
        let is_added = matches!(done, Some(Ok(())));
        if !is_added {
            // Whoever wants to try again doesn't have to wait until the device forgets it by itself.
            if self.session.get().is_some() {
                let _ = self.keep_for(Duration::ZERO).await;
            }
            self.home.leave(self.node);
        }
        self.part();
        if let Some(done) = done {
            let _ = answer.send(done);
        }
    }

    /// Ends the connection that began with the code.
    fn part(&self) {
        let Some(session) = self.session.take() else { return };
        self.home.matter.with_state(|state| {
            state.sessions.expire_where(|one| {
                one.id() == session && matches!(one.get_session_mode(), SessionMode::Pase { .. }) && !one.is_expired()
            });
        });
    }

    fn step(&self, step: Step) {
        let _ = self.steps.send(step);
    }

    async fn go(&self) -> Result<(), AddError> {
        self.step(Step::Greets);
        self.greet().await?;
        let (introduction, goal, tries) = self.meet().await?;
        self.step(Step::Joins(introduction));
        self.keep_for(KEEPS).await?;
        match self.hand_over_keys().await {
            Ok(()) => {}
            Err(error @ (AddError::IsFull | AddError::IsHere | AddError::Matter(MatterError::Silent))) => {
                return Err(error);
            }
            Err(error) => {
                tracing::info!(%error, "Beginning again with the new device");
                // Somebody was interrupted while they added it, and it remembers half of that. When it is told to forget it, it
                // also ends the connection.
                let _ = self.keep_for(Duration::ZERO).await;
                self.part();
                self.greet().await?;
                self.keep_for(KEEPS).await?;
                self.hand_over_keys().await?;
            }
        }
        self.connect(goal, tries).await?;
        self.step(Step::Appears);
        self.appear().await
    }

    /// Something that needs the connection to the device that isn't added yet.
    async fn within<T>(
        &self,
        limit: Duration,
        work: impl Future<Output = Result<T, MatterError>>,
    ) -> Result<T, MatterError> {
        let mut is_lost = self.is_lost.clone();
        let lost = async {
            // Nobody can lose what isn't over Bluetooth.
            if is_lost.wait_for(|is_lost| *is_lost).await.is_err() {
                pending::<()>().await;
            }
        };
        tokio::select! {
            done = timeout(limit, work) => done.unwrap_or(Err(MatterError::Silent)),
            () = lost => Err(MatterError::Silent),
        }
    }

    async fn greet(&self) -> Result<(), AddError> {
        let home = self.home;
        let begun = Instant::now();
        loop {
            let establish = async {
                let session = Exchange::establish_pase(home.matter, &home.crypto, self.to, self.code.passcode).await;
                Ok(session.map_err(|error| (error.code(), MatterError::from(error))))
            };
            match self.within(GREETS, establish).await? {
                Ok(session) => {
                    self.session.set(Some(session));
                    return Ok(());
                }
                Err((ErrorCode::Invalid, _)) => {
                    // The device has to hear that it's over, or it waits for a minute and refuses the right code.
                    sleep(LAST_WORDS).await;
                    return Err(AddError::WrongCode);
                }
                // It still waits for the end of an attempt that was interrupted, for a minute at most.
                Err((ErrorCode::Busy, _)) if begun.elapsed() < IS_BUSY => sleep(AGAIN * 3).await,
                Err((_, error)) => return Err(error.into()),
            }
        }
    }

    fn exchange(&self) -> Result<Exchange<'_>, MatterError> {
        let session = self.session.get().ok_or(MatterError::Silent)?;
        Ok(Exchange::initiate_for_session(self.home.matter.transport(), &self.home.crypto, session)?)
    }

    async fn command(&self, command: Command) -> Result<Value, MatterError> {
        self.within(ANSWERS, async { talk::command(self.exchange()?, &command).await }).await
    }

    /// Has the device keep what isn't final for this long from now, or forget it at once.
    async fn keep_for(&self, time: Duration) -> Result<(), AddError> {
        let fields = vec![(0, Value::Uint(time.as_secs())), (1, Value::Uint(0))];
        general(&self.command(command(GENERAL, 0, fields)).await?)
    }

    /// What the device is, which network it needs, and how long it tries to get into one.
    async fn meet(&self) -> Result<(Introduction, Goal, Duration), AddError> {
        let attribute =
            |cluster, attribute| Where { endpoint: None, cluster: Some(cluster), attribute: Some(attribute) };
        let what = [
            attribute(INFORMATION, 1),
            attribute(INFORMATION, 3),
            attribute(NETWORKS, FEATURES),
            attribute(NETWORKS, 3),
        ];
        let said = self.within(ANSWERS, async { talk::read(self.exchange()?, &what).await }).await?.said;
        let find = |cluster: u32, attribute: u32| {
            said.iter().filter(move |said| (said.attribute.cluster, said.attribute.attribute) == (cluster, attribute))
        };
        let text = |attribute: u32| {
            let text = find(INFORMATION, attribute).find_map(|said| said.value.as_text());
            text.map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned)
        };
        let number = |value: &Value| value.as_int().and_then(|number| u64::try_from(number).ok());
        let parts = find(NETWORKS, FEATURES).filter_map(|said| Some((said.attribute.endpoint, number(&said.value)?)));
        let goal = match self.to {
            // It couldn't be reached otherwise.
            Address::Udp(_) => Goal::IsIn,
            _ => goal(&parts.collect::<Vec<_>>(), &self.networks)?,
        };
        let tries = find(NETWORKS, 3).filter_map(|said| number(&said.value)).max();
        let tries = tries.map_or(TRIES, |tries| Duration::from_secs(tries.clamp(20, 180)));
        Ok((Introduction { maker: text(1), name: text(3) }, goal, tries))
    }

    /// Makes the device a member of the home.
    async fn hand_over_keys(&self) -> Result<(), AddError> {
        let keys = &self.home.keys;
        let mut nonce = vec![0; 32];
        hub_primitives::random(&mut nonce);
        let answer = self.command(command(CREDENTIALS, 4, vec![(0, Value::Bytes(nonce.clone()))])).await?;
        let strange = || MatterError::Strange("its request for a certificate can't be read".into());
        let elements = answer.field(0).and_then(Value::as_bytes).ok_or_else(strange)?;
        let elements = value::read(&TLVElement::new(elements)).map_err(MatterError::from)?;
        let field = |number: u8| elements.field(number).and_then(Value::as_bytes);
        // An old answer would be of no use to the device, but to whoever has recorded it.
        let request = field(1).filter(|_| field(2) == Some(nonce.as_slice())).ok_or_else(strange)?;
        let public = {
            let request = CsrRef::new(request)?;
            request.verify(&self.home.crypto)?;
            CanonPkcPublicKey::from(request.pubkey()?)
        };
        let certificate = keys.sign(self.node, &public).map_err(|error| AddError::Refused(error.to_string()))?;

        self.command(command(CREDENTIALS, 0x0B, vec![(0, Value::Bytes(keys.root.clone()))])).await?;
        let mut fields = vec![(0, Value::Bytes(certificate))];
        if !keys.intermediate.is_empty() {
            fields.push((1, Value::Bytes(keys.intermediate.clone())));
        }
        fields.push((2, Value::Bytes(keys.group_key.to_vec())));
        fields.extend([(3, Value::Uint(keys.node)), (4, Value::Uint(VENDOR.into()))]);
        let answer = self.command(command(CREDENTIALS, 6, fields)).await?;
        let words = answer.field(2).and_then(Value::as_text).unwrap_or_default();
        match answer.field(0).and_then(Value::as_int) {
            Some(0) => Ok(()),
            Some(5) => Err(AddError::IsFull),
            Some(9) => Err(AddError::IsHere),
            code => Err(AddError::Refused(format!("its certificate, {words} ({code:?})"))),
        }
    }

    /// Brings the device into its network.
    async fn connect(&self, goal: Goal, tries: Duration) -> Result<(), AddError> {
        let none = || Value::Uint(0);
        let (part, name, id, add) = match (goal, &self.networks) {
            (Goal::Thread(part), Networks { thread: Some(dataset), .. }) => {
                let (name, id) = thread(dataset);
                (part, name, id, (3, vec![(0, Value::Bytes(dataset.to_vec())), (1, none())]))
            }
            (Goal::Wifi(part), Networks { wifi: Some(Wifi { name, password }), .. }) => {
                let id = name.as_bytes().to_vec();
                let password = Value::Bytes(password.as_bytes().to_vec());
                (part, Some(name.clone()), id.clone(), (2, vec![(0, Value::Bytes(id)), (1, password), (2, none())]))
            }
            _ => return Ok(()),
        };
        self.step(Step::Connects(name.clone()));
        let name = name.unwrap_or_default();
        let check = |answer: &Value| match status(answer) {
            (0, _) => Ok(()),
            (5, _) => Err(AddError::NoNetwork(name.clone())),
            (7, _) => Err(AddError::WrongPassword(name.clone())),
            (code, _) => Err(AddError::NotConnected(code)),
        };
        let at = |(number, fields)| Command { endpoint: part, ..command(NETWORKS, number, fields) };
        check(&self.command(at(add)).await?)?;
        self.keep_for(KEEPS).await?;
        let connect = at((6, vec![(0, Value::Bytes(id)), (1, none())]));
        let tried = self.within(tries + ANSWERS, async { talk::command(self.exchange()?, &connect).await }).await;
        match tried {
            Ok(answer) => check(&answer),
            // One with a single radio can't answer over Bluetooth while it is in the network, so it has to show up there.
            Err(MatterError::Silent) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Waits until the device answers as a member of the home. With that, everything is final.
    async fn appear(&self) -> Result<(), AddError> {
        let device = self.home.device(self.node);
        let appears = async {
            loop {
                let _ = device.place.subscribe().wait_for(Option::is_some).await;
                let done = command(GENERAL, 4, Vec::new());
                match self.home.within(&device, async |exchange| talk::command(exchange, &done).await).await {
                    Ok(answer) => return general(&answer),
                    // It has just come into the network, and may not hear everything yet.
                    Err(MatterError::Silent | MatterError::NotFound | MatterError::Busy) => sleep(AGAIN).await,
                    Err(error) => return Err(error.into()),
                }
            }
        };
        timeout(COMES, appears).await.unwrap_or(Err(AddError::NeverCame))?;
        // Other homes that the device belongs to show this name. It works without it.
        let name = command(CREDENTIALS, 9, vec![(0, NAME.into())]);
        let _ = self.home.within(&device, async |exchange| talk::command(exchange, &name).await).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_gets_the_network_that_it_can_use() {
        let wifi = Wifi { name: "Home".into(), password: Zeroizing::new("secret".into()) };
        let both = Networks { thread: Some(Zeroizing::new(vec![0])), wifi: Some(wifi) };
        let none = Networks::default();
        assert!(!format!("{both:?}").contains("secret"));
        assert_eq!(goal(&[(0, 2)], &both), Ok(Goal::Thread(0)));
        assert_eq!(goal(&[(0, 1), (3, 2)], &both), Ok(Goal::Thread(3)));
        assert_eq!(goal(&[(0, 1), (3, 2)], &none), Err(AddError::NeedsWifi));
        assert_eq!(goal(&[(0, 2)], &none), Err(AddError::NeedsThread));
        assert_eq!((goal(&[(0, 4), (1, 1)], &none), goal(&[], &none)), (Ok(Goal::IsIn), Ok(Goal::IsIn)));
    }

    #[test]
    fn finds_the_name_of_a_thread_network() {
        let dataset = [&[0, 3, 0, 0, 15, 3, 4][..], b"Home", &[2, 8, 1, 2, 3, 4, 5, 6, 7, 8]].concat();
        assert_eq!(thread(&dataset), (Some("Home".into()), vec![1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(thread(&[2, 200, 1]), (None, Vec::new()));
    }
}
