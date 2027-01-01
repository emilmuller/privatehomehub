//! Bluetooth of an app that is somewhere else.
//!
//! A new device is only in reach of whoever stands next to it, and the hub may be in the basement or have no Bluetooth at
//! all. So the app of that person listens, connects and carries packets, and the smart home does everything else. The app
//! asks for tasks and says what it has heard, both with numbers, so that nothing is lost or counts twice when a connection
//! breaks.

use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

use data_encoding::BASE64;
use hub_matter::{Code, Packets};
use hub_protocol::house::{AirHeard, AirReport, AirTask, AirTasks};
use parking_lot::Mutex;
use tokio::{
    sync::{Notify, mpsc},
    time::{sleep, timeout},
};

/// How long an app waits for a task before it asks again.
const WAITS: Duration = Duration::from_secs(20);
/// After the first device that fits, others may be heard that are nearer. Digits have only room for a part of the mark.
const LISTENS_ON: Duration = Duration::from_millis(1200);
/// Windows needs a while to find out what a device can do.
const CONNECTS: Duration = Duration::from_secs(30);
/// More than this in a row can't be said by an app that does what it should.
const MOST: usize = 4096;

/// The link to the app that adds a device.
#[derive(Default)]
pub(crate) struct Air {
    tasks: Mutex<Tasks>,
    has_new: Notify,
    heard: Mutex<Heard>,
    was_heard: Notify,
}

#[derive(Default)]
struct Tasks {
    /// The number of the first one that is still here.
    first: u64,
    here: VecDeque<AirTask>,
}

#[derive(Default)]
struct Heard {
    /// The number of the next one.
    next: u64,
    new: VecDeque<AirHeard>,
}

impl Air {
    fn tell(&self, task: AirTask) {
        self.tasks.lock().here.push_back(task);
        self.has_new.notify_waiters();
    }

    /// Whoever listens is told that nothing comes any more.
    pub fn end(&self) {
        self.tell(AirTask::End);
    }

    /// The tasks from this number on, as soon as there are any. The ones before are done.
    pub async fn tasks(&self, from: u64) -> AirTasks {
        let next = async {
            loop {
                let mut is_new = std::pin::pin!(self.has_new.notified());
                // From here on, no task is missed.
                is_new.as_mut().enable();
                if let Some(tasks) = self.tasks_now(from) {
                    return tasks;
                }
                is_new.await;
            }
        };
        timeout(WAITS, next).await.unwrap_or(AirTasks { first: from, tasks: Vec::new() })
    }

    fn tasks_now(&self, from: u64) -> Option<AirTasks> {
        let mut tasks = self.tasks.lock();
        let done = from.saturating_sub(tasks.first).min(tasks.here.len() as u64);
        tasks.here.drain(..usize::try_from(done).unwrap_or_default());
        tasks.first += done;
        (!tasks.here.is_empty()).then(|| AirTasks { first: tasks.first, tasks: tasks.here.iter().cloned().collect() })
    }

    /// What the app has heard. What is known already counts only once.
    pub fn hears(&self, report: AirReport) {
        let mut heard = self.heard.lock();
        let known = heard.next.saturating_sub(report.first);
        let new = report.heard.into_iter().skip(usize::try_from(known).unwrap_or(usize::MAX));
        for one in new.take(MOST) {
            heard.next += 1;
            if heard.new.len() < MOST {
                heard.new.push_back(one);
            }
        }
        drop(heard);
        self.was_heard.notify_one();
    }

    async fn next(&self) -> AirHeard {
        loop {
            if let Some(one) = self.heard.lock().new.pop_front() {
                return one;
            }
            self.was_heard.notified().await;
        }
    }

    /// Listens for the device with this code, connects to it, and carries packets from then on. Goes on until it has worked.
    pub async fn connect(self: &std::sync::Arc<Self>, code: &Code) -> Packets {
        self.tell(AirTask::Listen);
        loop {
            let address = self.look(code).await;
            tracing::info!("Found the new device over Bluetooth");
            self.tell(AirTask::Connect { address });
            let connected = async {
                loop {
                    match self.next().await {
                        AirHeard::Connected { most } => return Some(most),
                        AirHeard::Lost { problem } => {
                            tracing::info!(%problem, "The new device can't be reached over Bluetooth");
                            return None;
                        }
                        _ => {}
                    }
                }
            };
            if let Ok(Some(most)) = timeout(CONNECTS, connected).await {
                return self.carry(most);
            }
            self.tell(AirTask::Listen);
        }
    }

    /// The address of the device with this code. If there are several, it's the one that is heard best.
    async fn look(&self, code: &Code) -> String {
        let mut found: HashMap<String, i16> = HashMap::new();
        let mut is_over = std::pin::pin!(sleep(Duration::MAX));
        loop {
            tokio::select! {
                heard = self.next() => {
                    let AirHeard::Found { address, about, strength } = heard else { continue };
                    let about = BASE64.decode(about.as_bytes()).unwrap_or_default();
                    let Some(advert) = Advert::read(&about) else { continue };
                    if !code.fits(advert.mark, advert.made) {
                        continue;
                    }
                    if found.is_empty() {
                        is_over.as_mut().reset(tokio::time::Instant::now() + LISTENS_ON);
                    }
                    found.insert(address, strength.unwrap_or(i16::MIN));
                }
                () = &mut is_over => {
                    let nearest = found.into_iter().max_by_key(|(_, strength)| *strength);
                    return nearest.map(|(address, _)| address).unwrap_or_default();
                }
            }
        }
    }

    fn carry(self: &std::sync::Arc<Self>, most: Option<u16>) -> Packets {
        let (to_device, mut goes) = mpsc::channel::<Vec<u8>>(1);
        let (came, from_device) = mpsc::unbounded_channel();
        let air = self.clone();
        tokio::spawn(async move {
            let mut is_on_its_way = false;
            loop {
                tokio::select! {
                    packet = goes.recv(), if !is_on_its_way => {
                        let Some(packet) = packet else { break };
                        air.tell(AirTask::Send { packet: BASE64.encode(&packet) });
                        is_on_its_way = true;
                    }
                    () = came.closed() => break,
                    heard = air.next() => match heard {
                        AirHeard::Sent => is_on_its_way = false,
                        AirHeard::Packet { packet } => {
                            let _ = came.send(BASE64.decode(packet.as_bytes()).unwrap_or_default());
                        }
                        AirHeard::Lost { .. } | AirHeard::Deaf { .. } => break,
                        _ => {}
                    }
                }
            }
            air.end();
        });
        Packets { most, to_device, from_device }
    }
}

/// What a device says over Bluetooth while it waits to be added.
#[derive(Debug, PartialEq, Eq)]
struct Advert {
    mark: u16,
    made: Option<(u16, u16)>,
}

impl Advert {
    fn read(about: &[u8]) -> Option<Self> {
        // First what kind of message it is, and 0 is a device that can be added.
        let [0, mark_low, mark_high, maker_low, maker_high, product_low, product_high, ..] = *about else {
            return None;
        };
        let number = |low, high| u16::from_le_bytes([low, high]);
        let made = (number(maker_low, maker_high), number(product_low, product_high));
        // The last four bits say which version this is.
        Some(Self { mark: number(mark_low, mark_high) & 0xFFF, made: (made != (0, 0)).then_some(made) })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn found(address: &str, mark: u16, strength: i16) -> AirHeard {
        let [low, high] = mark.to_le_bytes();
        let about = BASE64.encode(&[0, low, high, 0xF1, 0xFF, 0x00, 0x80, 0]);
        AirHeard::Found { address: address.into(), about, strength: Some(strength) }
    }

    #[tokio::test]
    async fn finds_connects_and_carries() {
        let code = Code::read("3497-011-2332").unwrap();
        let air = Arc::new(Air::default());
        let connect = tokio::spawn({
            let air = air.clone();
            async move { air.connect(&code).await }
        });
        assert_eq!(air.tasks(0).await, AirTasks { first: 0, tasks: vec![AirTask::Listen] });
        let heard = vec![found("other", 12, -20), found("far", 3840, -80), found("near", 3841, -40)];
        air.hears(AirReport { first: 0, heard });
        let connects = |to: &str| vec![AirTask::Connect { address: to.into() }];
        assert_eq!(air.tasks(1).await, AirTasks { first: 1, tasks: connects("near") });
        // It is asked again when the answer was lost.
        assert_eq!(air.tasks(1).await, AirTasks { first: 1, tasks: connects("near") });
        air.hears(AirReport { first: 3, heard: vec![AirHeard::Lost { problem: "gone".into() }] });
        assert_eq!(air.tasks(2).await.tasks, [AirTask::Listen]);
        air.hears(AirReport { first: 4, heard: vec![found("near", 3841, -40)] });
        assert_eq!(air.tasks(3).await.tasks, connects("near"));
        air.hears(AirReport { first: 5, heard: vec![AirHeard::Connected { most: Some(244) }] });

        let mut packets = connect.await.unwrap();
        assert_eq!(packets.most, Some(244));
        for packet in [1, 2] {
            packets.to_device.send(vec![packet]).await.unwrap();
        }
        assert_eq!(air.tasks(4).await.tasks, [AirTask::Send { packet: "AQ==".into() }], "one after the other");
        let sent = AirReport { first: 6, heard: vec![AirHeard::Sent, AirHeard::Packet { packet: "BwgJ".into() }] };
        air.hears(sent.clone());
        // The app didn't hear that this has arrived, and says it again.
        air.hears(sent);
        assert_eq!(packets.from_device.recv().await, Some(vec![7, 8, 9]));
        assert_eq!(air.tasks(5).await.tasks, [AirTask::Send { packet: "Ag==".into() }]);
        drop(packets);
        assert_eq!(air.tasks(6).await.tasks, [AirTask::End]);
        assert!(timeout(Duration::from_millis(50), air.tasks(7)).await.is_err(), "there is nothing more to do");
    }
}
