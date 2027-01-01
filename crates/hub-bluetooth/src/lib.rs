//! Lends the Bluetooth of this computer to the hub.
//!
//! A new device of the smart home has no network yet, so somebody next to it has to talk with it over Bluetooth. That is
//! whoever adds it, and the hub may be in another room or have no Bluetooth. So the app does what the hub says
//! ([`AirTask`]) and tells it what it has heard ([`AirHeard`]). What goes back and forth is encrypted between the hub and the
//! device, and this only carries it.

use std::{future::pending, pin::Pin, time::Duration};

use btleplug::{
    api::{Central, CentralEvent, CentralState, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType},
    platform::{Adapter, Manager, Peripheral, PeripheralId},
};
use data_encoding::BASE64;
use futures::{Stream, StreamExt};
use hub_protocol::house::{AirHeard, AirReport, AirTask, AirTasks};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::{sleep, timeout},
};
use uuid::{Uuid, uuid};

/// Everything of Matter, and in it what a device hears and what it says.
const MATTER: Uuid = uuid!("0000fff6-0000-1000-8000-00805f9b34fb");
const HEARS: Uuid = uuid!("18ee2ef5-263d-4559-959f-4f9c429f9d11");
const SAYS: Uuid = uuid!("18ee2ef5-263d-4559-959f-4f9c429f9d12");

const CONNECTS: Duration = Duration::from_secs(15);
/// Until the hub is asked again after an answer is lost.
const AGAIN: Duration = Duration::from_millis(500);
/// So many times in a row, the hub can be out of reach before nobody waits for it any more.
const PATIENCE: u32 = 20;

/// The way to the hub.
pub trait Hub: Sync {
    /// The tasks from this number on. None if the hub can't be reached.
    fn tasks(&self, from: u64) -> impl Future<Output = Option<AirTasks>> + Send;
    /// Says what was heard. False if the hub can't be reached.
    fn heard(&self, report: AirReport) -> impl Future<Output = bool> + Send;
}

/// Why there is no Bluetooth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Deaf {
    #[error("This computer has no Bluetooth")]
    Missing,
    #[error("Bluetooth is turned off on this computer")]
    Off,
    #[error("This app isn't allowed to use Bluetooth")]
    Forbidden,
}

/// The Bluetooth of this computer, if there is one and it's on.
pub async fn open() -> Result<Bluetooth, Deaf> {
    let of = |error: btleplug::Error| {
        tracing::info!(%error, "Bluetooth can't be used");
        if matches!(error, btleplug::Error::PermissionDenied) { Deaf::Forbidden } else { Deaf::Missing }
    };
    let manager = Manager::new().await.map_err(of)?;
    let adapter = manager.adapters().await.map_err(of)?.into_iter().next().ok_or(Deaf::Missing)?;
    match adapter.adapter_state().await {
        Ok(CentralState::PoweredOff) => Err(Deaf::Off),
        _ => Ok(Bluetooth(adapter)),
    }
}

pub struct Bluetooth(Adapter);

impl Bluetooth {
    /// Does what the hub says until there is nothing more to do. Whoever drops this stops it.
    pub async fn lend(self, hub: &impl Hub) {
        let (says, said) = unbounded_channel();
        tokio::select! {
            () = report(hub, said) => {}
            () = Work { adapter: self.0, says, link: None }.go(hub) => {}
        }
    }
}

/// Tells the hub what was heard, in this order. Ends when it can't be reached any more.
async fn report(hub: &impl Hub, mut said: UnboundedReceiver<AirHeard>) {
    let mut first = 0;
    while let Some(one) = said.recv().await {
        let mut heard = vec![one];
        while let Ok(one) = said.try_recv() {
            heard.push(one);
        }
        let count = heard.len() as u64;
        let mut tries = 0;
        while !hub.heard(AirReport { first, heard: heard.clone() }).await {
            tries += 1;
            if tries > PATIENCE {
                return;
            }
            sleep(AGAIN).await;
        }
        first += count;
    }
}

type Events = Pin<Box<dyn Stream<Item = CentralEvent> + Send>>;

struct Work {
    adapter: Adapter,
    says: UnboundedSender<AirHeard>,
    link: Option<Link>,
}

struct Link {
    device: Peripheral,
    hears: Characteristic,
    speaks: Characteristic,
    packets: Pin<Box<dyn Stream<Item = btleplug::api::ValueNotification> + Send>>,
    /// A device only answers the very first packet when somebody listens after it.
    is_heard: bool,
}

impl Work {
    fn say(&self, heard: AirHeard) {
        let _ = self.says.send(heard);
    }

    async fn go(mut self, hub: &impl Hub) {
        let mut events = match self.adapter.events().await {
            Ok(events) => events,
            Err(error) => return self.say(AirHeard::Deaf { problem: error.to_string() }),
        };
        let mut next = 0;
        let mut misses = 0;
        loop {
            let tasks = tokio::select! {
                tasks = hub.tasks(next) => tasks,
                () = self.listen(&mut events) => continue,
            };
            let Some(AirTasks { first, tasks }) = tasks else {
                misses += 1;
                if misses > PATIENCE {
                    break;
                }
                sleep(AGAIN).await;
                continue;
            };
            misses = 0;
            let known = next.saturating_sub(first);
            for task in tasks.into_iter().skip(usize::try_from(known).unwrap_or(usize::MAX)) {
                next += 1;
                match task {
                    AirTask::Listen => self.search().await,
                    AirTask::Connect { address } => self.connect(&address, &mut events).await,
                    AirTask::Send { packet } => self.send(&BASE64.decode(packet.as_bytes()).unwrap_or_default()).await,
                    AirTask::End => return self.part().await,
                    AirTask::Other => {}
                }
            }
        }
        self.part().await;
    }

    /// Passes on what comes from Bluetooth. Returns when the connection is lost, and otherwise never.
    async fn listen(&mut self, events: &mut Events) {
        loop {
            let packet = async {
                match &mut self.link {
                    Some(link) => link.packets.next().await,
                    None => pending().await,
                }
            };
            tokio::select! {
                packet = packet => match packet {
                    Some(packet) if packet.uuid == SAYS => {
                        let _ = self.says.send(AirHeard::Packet { packet: BASE64.encode(&packet.value) });
                    }
                    Some(_) => {}
                    None => return self.lost("the connection has ended"),
                },
                event = events.next() => match event {
                    Some(CentralEvent::ServiceDataAdvertisement { id, service_data }) => {
                        if let Some(about) = service_data.get(&MATTER) {
                            self.found(&id, about).await;
                        }
                    }
                    Some(CentralEvent::DeviceDisconnected(id))
                        if self.link.as_ref().is_some_and(|link| link.device.id() == id) =>
                    {
                        return self.lost("the device has ended the connection");
                    }
                    Some(_) => {}
                    None => pending().await,
                },
            }
        }
    }

    async fn found(&mut self, id: &PeripheralId, about: &[u8]) {
        if self.link.is_some() {
            return;
        }
        let strength = match self.adapter.peripheral(id).await {
            Ok(device) => device.properties().await.ok().flatten().and_then(|about| about.rssi),
            Err(_) => None,
        };
        let address = id.to_string();
        self.say(AirHeard::Found { address, about: BASE64.encode(about), strength });
    }

    fn lost(&mut self, problem: &str) {
        self.link = None;
        self.say(AirHeard::Lost { problem: problem.into() });
    }

    async fn search(&mut self) {
        self.part().await;
        // Not every system can filter by what a device says about itself, so everything is looked at.
        if let Err(error) = self.adapter.start_scan(ScanFilter::default()).await {
            self.say(AirHeard::Deaf { problem: error.to_string() });
        }
    }

    async fn connect(&mut self, address: &str, events: &mut Events) {
        // Many can't connect while they search.
        let _ = self.adapter.stop_scan().await;
        match timeout(CONNECTS, self.reach(address)).await {
            Ok(Ok(link)) => {
                let most = link.device.mtu();
                self.link = Some(link);
                self.say(AirHeard::Connected { most: Some(most) });
            }
            Ok(Err(error)) => self.lost(&error.to_string()),
            Err(_) => self.lost("it takes too long"),
        }
        // What came in the meantime was about the search.
        while let Ok(Some(_)) = timeout(Duration::ZERO, events.next()).await {}
    }

    async fn reach(&mut self, address: &str) -> btleplug::Result<Link> {
        let all = self.adapter.peripherals().await?;
        let device = all.into_iter().find(|device| device.id().to_string() == address);
        let device = device.ok_or(btleplug::Error::DeviceNotFound)?;
        device.connect().await?;
        let parts = async {
            device.discover_services().await?;
            let find = |id: Uuid| device.characteristics().into_iter().find(|one| one.uuid == id);
            let (hears, speaks) = find(HEARS).zip(find(SAYS)).ok_or(btleplug::Error::NoSuchCharacteristic)?;
            Ok((hears, speaks, device.notifications().await?))
        };
        match parts.await {
            Ok((hears, speaks, packets)) => {
                Ok(Link { device: device.clone(), hears, speaks, packets, is_heard: false })
            }
            Err(error) => {
                let _ = device.disconnect().await;
                Err(error)
            }
        }
    }

    async fn send(&mut self, packet: &[u8]) {
        let Some(link) = &mut self.link else { return self.lost("there is no connection") };
        let sent = async {
            link.device.write(&link.hears, packet, WriteType::WithResponse).await?;
            if !link.is_heard {
                link.device.subscribe(&link.speaks).await?;
                link.is_heard = true;
            }
            btleplug::Result::Ok(())
        };
        match timeout(CONNECTS, sent).await {
            Ok(Ok(())) => self.say(AirHeard::Sent),
            Ok(Err(error)) => self.lost(&error.to_string()),
            Err(_) => self.lost("it takes too long"),
        }
    }

    async fn part(&mut self) {
        let _ = self.adapter.stop_scan().await;
        if let Some(link) = self.link.take() {
            let _ = link.device.disconnect().await;
        }
    }
}
